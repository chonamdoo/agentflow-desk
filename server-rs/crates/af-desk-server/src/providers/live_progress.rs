use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use af_desk_db::truncate_utf8_chars;
use af_protocol::session_todos::{
    SESSION_TODO_MAX_CURSOR_CHARS, SESSION_TODO_MAX_ENTRIES, SESSION_TODO_MAX_ENTRY_ID_CHARS,
    SESSION_TODO_MAX_TEXT_CHARS,
};
use af_redact::{
    contains_known_plaintext_secret_prefix, inspect_plain_text_clean,
    redact_sensitive_text_untruncated, sha256_hex, strip_untrusted_control_and_bidi_chars,
};
use serde_json::{Map, Value, json};

use crate::providers::StreamDialect;

use super::stream_tool_calls::StreamToolCalls;
use super::team_records::TeamRecordRef;
use super::team_usage::MemberUsage;
use super::tool_calls::NormalizedToolCall;

const MAX_ID_CHARS: usize = 200;
const MAX_TODO_ID_CHARS: usize = SESSION_TODO_MAX_ENTRY_ID_CHARS;
const MAX_TODO_TEXT_CHARS: usize = SESSION_TODO_MAX_TEXT_CHARS;
const MAX_AGENT_TYPE_CHARS: usize = 96;
pub const CLAUDE_HAND_BACK_TOOL: &str = "SubagentHandback";
const MAX_RAW_SUBAGENT_TEXT_CHARS: usize = 4_096;
const MAX_TODO_ENTRIES: usize = SESSION_TODO_MAX_ENTRIES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructuredProgressSupport {
    Supported,
    Unsupported,
}

impl StructuredProgressSupport {
    pub const fn is_supported(self) -> bool {
        match self {
            Self::Supported => true,
            Self::Unsupported => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalizedTodoStatus {
    Pending,
    InProgress,
    Completed,
}

impl NormalizedTodoStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
        }
    }

    pub const fn to_protocol_status(self) -> af_protocol::session_todos::TodoStepStatus {
        match self {
            Self::Pending => af_protocol::session_todos::TodoStepStatus::Pending,
            Self::InProgress => af_protocol::session_todos::TodoStepStatus::InProgress,
            Self::Completed => af_protocol::session_todos::TodoStepStatus::Completed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalizedTodoChangeSemantics {
    ReplaceComplete,
    PatchById,
    ExplicitClear,
    IncompleteSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTodoBatch {
    pub todos: Vec<NormalizedTodoEntry>,
    pub complete_input: bool,
    pub truncated_count: usize,
    pub skipped_count: usize,
    pub malformed_count: usize,
    pub explicit_empty: bool,
    pub raw_count: usize,
}

impl ParsedTodoBatch {
    pub const fn snapshot_semantics(&self) -> NormalizedTodoChangeSemantics {
        if !self.complete_input {
            NormalizedTodoChangeSemantics::IncompleteSnapshot
        } else if self.explicit_empty {
            NormalizedTodoChangeSemantics::ExplicitClear
        } else {
            NormalizedTodoChangeSemantics::ReplaceComplete
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedTodoPlanChange {
    pub provider_item_id: Option<String>,
    pub item_status: NormalizedItemStatus,
    pub semantics: NormalizedTodoChangeSemantics,
    pub entries: Vec<NormalizedTodoEntry>,
    pub remove_ids: Vec<String>,
    pub complete_input: bool,
    pub confirmed: bool,
    pub explicit_empty: bool,
    pub truncated_count: usize,
    pub skipped_count: usize,
    pub malformed_count: usize,
    pub source_cursor: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TodoEnvelopeContext<'a> {
    pub session_id: &'a str,
    pub root_thread_id: &'a str,
    pub turn_id: &'a str,
    pub attempt_id: &'a str,
    pub generation: u64,
    pub plan_id: &'a str,
    pub source: af_protocol::session_todos::TodoPlanSource,
    pub operation_id: &'a str,
    pub base_revision: u64,
    pub correlation_id: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoEnvelopeError {
    Unconfirmed,
    IncompleteSnapshot,
    InvalidClearState,
    EmptyPatch,
    MissingPatchEntryId,
    Validation(af_protocol::session_todos::TodoValidationError),
}

impl NormalizedTodoPlanChange {
    pub fn from_snapshot_batch(
        provider_item_id: Option<String>,
        item_status: NormalizedItemStatus,
        batch: ParsedTodoBatch,
        confirmed: bool,
        source_cursor: Option<String>,
    ) -> Self {
        let semantics = batch.snapshot_semantics();
        Self {
            provider_item_id,
            item_status,
            semantics,
            entries: batch.todos,
            remove_ids: Vec::new(),
            complete_input: batch.complete_input,
            confirmed,
            explicit_empty: batch.explicit_empty,
            truncated_count: batch.truncated_count,
            skipped_count: batch.skipped_count,
            malformed_count: batch.malformed_count,
            source_cursor,
        }
    }

    pub fn to_envelope(
        &self,
        ctx: &TodoEnvelopeContext<'_>,
    ) -> Result<af_protocol::session_todos::TodoPlanChangeEnvelope, TodoEnvelopeError> {
        use af_protocol::session_todos::{
            TodoPlanChangeEnvelope, TodoPlanChangeSemantics, TodoPlanEntry,
        };
        if !self.confirmed {
            return Err(TodoEnvelopeError::Unconfirmed);
        }
        let (semantics, entries, remove, complete_input) = match self.semantics {
            NormalizedTodoChangeSemantics::IncompleteSnapshot => {
                return Err(TodoEnvelopeError::IncompleteSnapshot);
            }
            NormalizedTodoChangeSemantics::ExplicitClear => {
                if !self.complete_input
                    || !self.explicit_empty
                    || !self.entries.is_empty()
                    || !self.remove_ids.is_empty()
                {
                    return Err(TodoEnvelopeError::InvalidClearState);
                }
                (TodoPlanChangeSemantics::Clear, Vec::new(), Vec::new(), true)
            }
            NormalizedTodoChangeSemantics::ReplaceComplete => {
                if !self.complete_input || self.explicit_empty || !self.remove_ids.is_empty() {
                    return Err(TodoEnvelopeError::IncompleteSnapshot);
                }
                let native_ids: Vec<Option<String>> = self
                    .entries
                    .iter()
                    .map(|entry| {
                        entry.id.as_deref().and_then(|raw| {
                            passthrough_or_sanitize_todo_token(raw, MAX_TODO_ID_CHARS)
                        })
                    })
                    .collect();
                let mut reserved = HashSet::with_capacity(native_ids.len());
                for id in native_ids.iter().flatten() {
                    reserved.insert(id.clone());
                }
                let mut used_ids = HashSet::with_capacity(native_ids.len());
                let mut entries = Vec::with_capacity(self.entries.len());
                for (index, (entry, native_id)) in self.entries.iter().zip(native_ids).enumerate() {
                    let entry_id = match native_id.as_deref() {
                        Some(id) if used_ids.insert(id.to_string()) => id.to_string(),
                        Some(id) => {
                            let mut suffix_num = 1usize;
                            loop {
                                let suffix = format!("-{suffix_num}");
                                let base_max = MAX_TODO_ID_CHARS.saturating_sub(suffix.len());
                                let candidate =
                                    format!("{}{}", truncate_utf8_chars(id, base_max), suffix);
                                if !reserved.contains(&candidate)
                                    && used_ids.insert(candidate.clone())
                                {
                                    break candidate;
                                }
                                suffix_num = suffix_num.saturating_add(1);
                            }
                        }
                        None => {
                            let mut step_num = index;
                            loop {
                                let candidate = format!("step-{step_num}");
                                if !reserved.contains(&candidate)
                                    && used_ids.insert(candidate.clone())
                                {
                                    break candidate;
                                }
                                step_num = step_num.saturating_add(1);
                            }
                        }
                    };
                    entries.push(TodoPlanEntry {
                        entry_id,
                        native_id,
                        position: u32::try_from(index).unwrap_or(u32::MAX),
                        entry_revision: 1,
                        text: entry.text.clone(),
                        status: entry.status.to_protocol_status(),
                        source: ctx.source,
                        supersedes_id: None,
                    });
                }
                (
                    TodoPlanChangeSemantics::ReplaceComplete,
                    entries,
                    Vec::new(),
                    true,
                )
            }
            NormalizedTodoChangeSemantics::PatchById => {
                if self.entries.is_empty() && self.remove_ids.is_empty() {
                    return Err(TodoEnvelopeError::EmptyPatch);
                }
                let mut entries = Vec::with_capacity(self.entries.len());
                for (index, entry) in self.entries.iter().enumerate() {
                    let native_id = entry
                        .id
                        .as_deref()
                        .and_then(|raw| passthrough_or_sanitize_todo_token(raw, MAX_TODO_ID_CHARS))
                        .ok_or(TodoEnvelopeError::MissingPatchEntryId)?;
                    entries.push(TodoPlanEntry {
                        entry_id: native_id.clone(),
                        native_id: Some(native_id),
                        position: u32::try_from(index).unwrap_or(u32::MAX),
                        entry_revision: 1,
                        text: entry.text.clone(),
                        status: entry.status.to_protocol_status(),
                        source: ctx.source,
                        supersedes_id: None,
                    });
                }
                let mut seen_remove = HashSet::new();
                let mut remove = Vec::new();
                for raw in &self.remove_ids {
                    let id = passthrough_or_sanitize_todo_token(raw, MAX_TODO_ID_CHARS)
                        .ok_or(TodoEnvelopeError::MissingPatchEntryId)?;
                    if seen_remove.insert(id.clone()) {
                        remove.push(id);
                    }
                }
                (TodoPlanChangeSemantics::Patch, entries, remove, false)
            }
        };
        let envelope = TodoPlanChangeEnvelope {
            session_id: ctx.session_id.to_string(),
            root_thread_id: ctx.root_thread_id.to_string(),
            turn_id: ctx.turn_id.to_string(),
            attempt_id: ctx.attempt_id.to_string(),
            generation: ctx.generation,
            plan_id: ctx.plan_id.to_string(),
            source: ctx.source,
            source_cursor: self.source_cursor.as_deref().and_then(|raw| {
                passthrough_or_sanitize_todo_token(raw, SESSION_TODO_MAX_CURSOR_CHARS)
            }),
            operation_id: ctx.operation_id.to_string(),
            base_revision: ctx.base_revision,
            semantics,
            entries,
            remove,
            complete_input,
            confirmed: self.confirmed,
            correlation_id: ctx.correlation_id.to_string(),
        };
        envelope.validate().map_err(TodoEnvelopeError::Validation)?;
        Ok(envelope)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalizedItemStatus {
    InProgress,
    Completed,
    Failed,
    Declined,
    Cancelled,
}

impl NormalizedItemStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Declined => "declined",
            Self::Cancelled => "cancelled",
        }
    }

    pub const fn is_terminal(self) -> bool {
        match self {
            Self::InProgress => false,
            Self::Completed | Self::Failed | Self::Declined | Self::Cancelled => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedTodoEntry {
    pub id: Option<String>,
    pub text: String,
    pub status: NormalizedTodoStatus,
}

impl NormalizedTodoEntry {
    pub fn to_wire_json(&self) -> Value {
        let mut obj = Map::new();
        if let Some(id) = &self.id {
            obj.insert("id".to_string(), Value::String(id.clone()));
        }
        obj.insert("text".to_string(), Value::String(self.text.clone()));
        obj.insert(
            "status".to_string(),
            Value::String(self.status.as_str().to_string()),
        );
        Value::Object(obj)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NormalizedSubagentStats {
    pub total_tokens: Option<u64>,
    pub tool_uses: Option<u64>,
    pub duration_ms: Option<u64>,
}

impl NormalizedSubagentStats {
    pub fn is_empty(&self) -> bool {
        self.total_tokens.is_none() && self.tool_uses.is_none() && self.duration_ms.is_none()
    }

    pub fn to_wire_json(&self) -> Option<Value> {
        if self.is_empty() {
            return None;
        }
        let mut obj = Map::new();
        if let Some(total_tokens) = self.total_tokens {
            obj.insert("totalTokens".to_string(), json!(total_tokens));
        }
        if let Some(tool_uses) = self.tool_uses {
            obj.insert("toolUses".to_string(), json!(tool_uses));
        }
        if let Some(duration_ms) = self.duration_ms {
            obj.insert("durationMs".to_string(), json!(duration_ms));
        }
        Some(Value::Object(obj))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentWait {
    Turn,
    Approval,
    UsageLimit,
}

impl SubagentWait {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Turn => "turn",
            Self::Approval => "approval",
            Self::UsageLimit => "usage_limit",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentState {
    Working,
    Waiting(SubagentWait),
    Completed,
    Failed,
    Declined,
    Cancelled,
    Unconfirmed,
}

impl SubagentState {
    pub const fn item_status(self) -> NormalizedItemStatus {
        match self {
            Self::Working | Self::Waiting(_) => NormalizedItemStatus::InProgress,
            Self::Completed => NormalizedItemStatus::Completed,
            Self::Failed => NormalizedItemStatus::Failed,
            Self::Declined => NormalizedItemStatus::Declined,
            Self::Cancelled | Self::Unconfirmed => NormalizedItemStatus::Cancelled,
        }
    }

    pub const fn is_terminal(self) -> bool {
        self.item_status().is_terminal()
    }
}

impl From<NormalizedItemStatus> for SubagentState {
    fn from(status: NormalizedItemStatus) -> Self {
        match status {
            NormalizedItemStatus::InProgress => Self::Working,
            NormalizedItemStatus::Completed => Self::Completed,
            NormalizedItemStatus::Failed => Self::Failed,
            NormalizedItemStatus::Declined => Self::Declined,
            NormalizedItemStatus::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubagentMember {
    pub model: Option<String>,
    pub lead: Option<String>,
    pub record_id: Option<String>,
    pub record: Option<TeamRecordRef>,
    pub usage: MemberUsage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NormalizedProgressEvent {
    TodoList {
        provider_item_id: Option<String>,
        status: NormalizedItemStatus,
        todos: Vec<NormalizedTodoEntry>,
    },
    TodoPlanChange(Box<NormalizedTodoPlanChange>),
    Subagent {
        child_id: String,
        parent_child_id: Option<String>,
        status: SubagentState,
        child_started: bool,
        agent_type: Option<String>,
        description: Option<Arc<str>>,
        summary: Option<Arc<str>>,
        stats: Option<NormalizedSubagentStats>,
        claude_stop_task_id: Option<String>,
        member: Box<SubagentMember>,
    },
    ToolCall(Box<NormalizedToolCall>),
}

enum PendingClaudeTodoOp {
    Replace(ParsedTodoBatch),
    Create {
        text: String,
        status: NormalizedTodoStatus,
    },
    Update {
        task_id: String,
        status: Option<NormalizedTodoStatus>,
        text: Option<String>,
        deleted: bool,
    },
}

struct ClaudeWorkflowMember {
    team_id: String,
    lead: Option<String>,
    status: NormalizedItemStatus,
    tool_uses: Option<u64>,
}

#[derive(Debug, Clone, Default)]
struct TrackedClaudeSubagent {
    parent_child_id: Option<String>,
    agent_type: Option<String>,
    description: Option<Arc<str>>,
    report: Option<Arc<str>>,
    started: bool,
}

#[derive(Default)]
struct CodexTeam {
    children: BTreeMap<String, NormalizedProgressEvent>,
    finish_notices: HashSet<String>,
    unproven: bool,
}

impl CodexTeam {
    fn observe_tool_call(&mut self, item: &Map<String, Value>, events: &[NormalizedProgressEvent]) {
        let field = |key| item.get(key).and_then(Value::as_str);
        self.unproven |= match (field("tool"), field("status")) {
            (Some("spawn_agent"), Some("completed")) => events.is_empty(),
            (Some("spawn_agent"), Some("in_progress")) => false,
            (Some("wait"), Some("in_progress" | "completed")) => false,
            _ => true,
        };
        for event in events {
            if let NormalizedProgressEvent::Subagent { child_id, .. } = event {
                self.children.insert(child_id.clone(), event.clone());
            }
        }
    }

    fn observe_activity(&mut self, item: &Map<String, Value>) {
        let completed = item.get("kind").and_then(Value::as_str) == Some("completed");
        let notice_id = item.get("id").and_then(value_to_id).filter(|_| completed);
        self.unproven |= notice_id.is_none();
        self.finish_notices.extend(notice_id);
    }

    fn close(self, out: &mut Vec<NormalizedProgressEvent>) {
        let proven = !self.unproven && self.finish_notices.len() == self.children.len();
        for mut event in self.children.into_values() {
            if let NormalizedProgressEvent::Subagent { status, .. } = &mut event
                && !status.is_terminal()
            {
                *status = if proven {
                    SubagentState::Completed
                } else {
                    SubagentState::Unconfirmed
                };
                out.push(event);
            }
        }
    }
}

pub struct LiveProgressParser {
    dialect: StreamDialect,
    claude_workflow_members: BTreeMap<String, ClaudeWorkflowMember>,
    pending_claude_todos: HashMap<String, PendingClaudeTodoOp>,
    claude_todos: Vec<NormalizedTodoEntry>,
    next_claude_task_seq: u64,
    claude_subagents: HashMap<String, TrackedClaudeSubagent>,
    claude_subagent_aliases: HashMap<String, String>,
    known_ambient_task_ids: std::collections::HashSet<String>,
    codex_team: CodexTeam,
    tool_calls: StreamToolCalls,
}

impl LiveProgressParser {
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(dialect: StreamDialect) -> Self {
        Self::new_with_initial_todos(dialect, Vec::new())
    }

    pub fn new_with_initial_todos(
        dialect: StreamDialect,
        initial_todos: Vec<NormalizedTodoEntry>,
    ) -> Self {
        let mut parser = Self {
            dialect,
            claude_workflow_members: BTreeMap::new(),
            pending_claude_todos: HashMap::new(),
            claude_todos: initial_todos,
            next_claude_task_seq: 1,
            claude_subagents: HashMap::new(),
            claude_subagent_aliases: HashMap::new(),
            known_ambient_task_ids: std::collections::HashSet::new(),
            codex_team: CodexTeam::default(),
            tool_calls: StreamToolCalls::default(),
        };
        parser.bump_task_seq_past_existing();
        parser
    }

    pub fn observe_value(&mut self, val: &Value) -> Vec<NormalizedProgressEvent> {
        let mut plan_changes = Vec::new();
        let mut out = self.observe_value_into_plan_changes(val, Some(&mut plan_changes));
        out.extend(
            plan_changes
                .into_iter()
                .map(|change| NormalizedProgressEvent::TodoPlanChange(Box::new(change))),
        );
        out
    }

    pub fn observe_value_into_plan_changes(
        &mut self,
        val: &Value,
        plan_changes: Option<&mut Vec<NormalizedTodoPlanChange>>,
    ) -> Vec<NormalizedProgressEvent> {
        let mut out = Vec::new();
        self.observe_value_into(val, &mut out, plan_changes);
        out
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn observe_value_with_plan_changes(
        &mut self,
        val: &Value,
    ) -> (Vec<NormalizedProgressEvent>, Vec<NormalizedTodoPlanChange>) {
        let mut plan_changes = Vec::new();
        let out = self.observe_value_into_plan_changes(val, Some(&mut plan_changes));
        (out, plan_changes)
    }

    fn observe_value_into(
        &mut self,
        val: &Value,
        out: &mut Vec<NormalizedProgressEvent>,
        mut plan_changes: Option<&mut Vec<NormalizedTodoPlanChange>>,
    ) {
        match val {
            Value::Array(items) => {
                for item in items {
                    if item.is_object() {
                        self.observe_object(item, out, plan_changes.as_deref_mut());
                    }
                }
            }
            Value::Object(_) => self.observe_object(val, out, plan_changes),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    fn observe_object(
        &mut self,
        val: &Value,
        out: &mut Vec<NormalizedProgressEvent>,
        plan_changes: Option<&mut Vec<NormalizedTodoPlanChange>>,
    ) {
        match self.dialect {
            StreamDialect::CodexJsonl => self.observe_codex(val, out, plan_changes),
            StreamDialect::ClaudeStreamJson => self.observe_claude(val, out, plan_changes),
        }
    }

    fn observe_codex(
        &mut self,
        val: &Value,
        out: &mut Vec<NormalizedProgressEvent>,
        plan_changes: Option<&mut Vec<NormalizedTodoPlanChange>>,
    ) {
        let Some(event_type) = val
            .get("type")
            .or_else(|| val.get("method"))
            .and_then(Value::as_str)
        else {
            return;
        };

        if matches!(
            event_type,
            "turn/plan/updated" | "turn.plan.updated" | "plan.updated"
        ) {
            let container = val.get("params").filter(|v| v.is_object()).unwrap_or(val);
            if let Some(arr) = container
                .get("plan")
                .or_else(|| container.get("items"))
                .or_else(|| container.get("todos"))
                .and_then(Value::as_array)
            {
                let provider_item_id = container
                    .get("planId")
                    .or_else(|| container.get("plan_id"))
                    .or_else(|| container.get("id"))
                    .and_then(value_to_todo_id);
                let batch = parse_todo_entries_with_completeness(arr, false);
                if let Some(changes) = plan_changes {
                    let source_cursor = extract_todo_source_cursor(container)
                        .or_else(|| extract_todo_source_cursor(val));
                    out.push(NormalizedProgressEvent::TodoList {
                        provider_item_id: provider_item_id.clone(),
                        status: NormalizedItemStatus::InProgress,
                        todos: batch.todos.clone(),
                    });
                    changes.push(NormalizedTodoPlanChange::from_snapshot_batch(
                        provider_item_id,
                        NormalizedItemStatus::InProgress,
                        batch,
                        true,
                        source_cursor,
                    ));
                } else {
                    out.push(NormalizedProgressEvent::TodoList {
                        provider_item_id,
                        status: NormalizedItemStatus::InProgress,
                        todos: batch.todos,
                    });
                }
            }
            return;
        }

        if let Some(suffix) = event_type
            .strip_prefix("subAgentActivity.")
            .or_else(|| event_type.strip_prefix("sub_agent_activity."))
        {
            let Some(status) = map_subagent_activity_suffix(suffix) else {
                return;
            };
            let container = val.get("params").filter(|v| v.is_object()).unwrap_or(val);
            let Some(child_id) = extract_child_id(container) else {
                return;
            };
            let agent_type = extract_agent_type(container);
            let description = extract_description(container);
            let summary = if status.is_terminal() {
                extract_summary(container)
            } else {
                None
            };
            let stats = extract_subagent_stats(container.get("stats").unwrap_or(container));
            out.push(NormalizedProgressEvent::Subagent {
                child_id,
                parent_child_id: None,
                status: status.into(),
                child_started: status != NormalizedItemStatus::Declined,
                agent_type,
                description,
                summary,
                stats,
                claude_stop_task_id: None,
                member: Box::default(),
            });
            return;
        }

        if matches!(event_type, "turn.completed" | "turn.failed") {
            std::mem::take(&mut self.codex_team).close(out);
            return;
        }

        if !matches!(
            event_type,
            "item.started" | "item.updated" | "item.completed"
        ) {
            return;
        }
        let Some(item) = val.get("item").and_then(Value::as_object) else {
            return;
        };
        let item_val = Value::Object(item.clone());
        match item.get("type").and_then(Value::as_str) {
            Some("todo_list") => {
                if let Some(arr) = item
                    .get("items")
                    .or_else(|| item.get("todos"))
                    .or_else(|| item.get("plan"))
                    .and_then(Value::as_array)
                {
                    let status = parse_item_status_for_event(
                        event_type,
                        item.get("status").and_then(Value::as_str),
                    );
                    let provider_item_id = item.get("id").and_then(value_to_todo_id);
                    let batch = parse_todo_entries_with_completeness(arr, false);
                    if let Some(changes) = plan_changes {
                        let source_cursor = extract_todo_source_cursor(&item_val)
                            .or_else(|| extract_todo_source_cursor(val));
                        let confirmed = !matches!(
                            status,
                            NormalizedItemStatus::Failed
                                | NormalizedItemStatus::Declined
                                | NormalizedItemStatus::Cancelled
                        );
                        out.push(NormalizedProgressEvent::TodoList {
                            provider_item_id: provider_item_id.clone(),
                            status,
                            todos: batch.todos.clone(),
                        });
                        changes.push(NormalizedTodoPlanChange::from_snapshot_batch(
                            provider_item_id,
                            status,
                            batch,
                            confirmed,
                            source_cursor,
                        ));
                    } else {
                        out.push(NormalizedProgressEvent::TodoList {
                            provider_item_id,
                            status,
                            todos: batch.todos,
                        });
                    }
                }
            }
            Some("plan") => {
                if let Some(arr) = item
                    .get("items")
                    .or_else(|| item.get("plan"))
                    .or_else(|| item.get("todos"))
                    .and_then(Value::as_array)
                {
                    let status = parse_item_status_for_event(
                        event_type,
                        item.get("status").and_then(Value::as_str),
                    );
                    let provider_item_id = item.get("id").and_then(value_to_todo_id);
                    let batch = parse_todo_entries_with_completeness(arr, false);
                    if let Some(changes) = plan_changes {
                        let source_cursor = extract_todo_source_cursor(&item_val)
                            .or_else(|| extract_todo_source_cursor(val));
                        let confirmed = !matches!(
                            status,
                            NormalizedItemStatus::Failed
                                | NormalizedItemStatus::Declined
                                | NormalizedItemStatus::Cancelled
                        );
                        out.push(NormalizedProgressEvent::TodoList {
                            provider_item_id: provider_item_id.clone(),
                            status,
                            todos: batch.todos.clone(),
                        });
                        changes.push(NormalizedTodoPlanChange::from_snapshot_batch(
                            provider_item_id,
                            status,
                            batch,
                            confirmed,
                            source_cursor,
                        ));
                    } else {
                        out.push(NormalizedProgressEvent::TodoList {
                            provider_item_id,
                            status,
                            todos: batch.todos,
                        });
                    }
                }
            }
            Some("collab_agent_tool_call" | "collabAgentToolCall") => {
                self.observe_codex_collab_item(item, out);
            }
            Some("collab_tool_call") => {
                let first_new = out.len();
                self.observe_codex_collab_item(item, out);
                self.codex_team.observe_tool_call(item, &out[first_new..]);
            }
            Some("sub_agent_activity") => self.codex_team.observe_activity(item),
            Some("subagent" | "sub_agent") => {
                let Some(child_id) = extract_child_id(&item_val) else {
                    return;
                };
                let status = parse_item_status_for_event(
                    event_type,
                    item.get("status").and_then(Value::as_str),
                );
                let agent_type = extract_agent_type(&item_val);
                let description = extract_description(&item_val);
                let summary = if status.is_terminal() {
                    extract_summary(&item_val)
                } else {
                    None
                };
                let stats = extract_subagent_stats(item.get("stats").unwrap_or(&item_val));
                out.push(NormalizedProgressEvent::Subagent {
                    child_id,
                    parent_child_id: None,
                    status: status.into(),
                    child_started: status != NormalizedItemStatus::Declined,
                    agent_type,
                    description,
                    summary,
                    stats,
                    claude_stop_task_id: None,
                    member: Box::default(),
                });
            }
            Some(_) | None => out.extend(self.tool_calls.codex_item(event_type, &item_val)),
        }
    }

    fn observe_codex_collab_item(
        &self,
        item: &Map<String, Value>,
        out: &mut Vec<NormalizedProgressEvent>,
    ) {
        let tool = item
            .get("tool")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let item_status = item
            .get("status")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase());
        let agents_states = item
            .get("agents_states")
            .or_else(|| item.get("agentsStates"))
            .and_then(Value::as_object);

        let mut child_ids = Vec::new();
        let mut seen = HashSet::new();
        for key in ["receiver_thread_ids", "receiverThreadIds"] {
            if let Some(arr) = item.get(key).and_then(Value::as_array) {
                for entry in arr {
                    if let Some(cid) = value_to_id(entry)
                        && seen.insert(cid.clone())
                    {
                        child_ids.push(cid);
                    }
                }
            }
        }
        for key in [
            "receiver_thread_id",
            "receiverThreadId",
            "agent_thread_id",
            "agentThreadId",
            "child_thread_id",
            "childThreadId",
        ] {
            if let Some(cid) = item.get(key).and_then(value_to_id)
                && seen.insert(cid.clone())
            {
                child_ids.push(cid);
            }
        }
        if let Some(states) = agents_states {
            let mut extra_keys: Vec<&String> = states.keys().collect();
            extra_keys.sort();
            for raw_key in extra_keys {
                if let Some(cid) = sanitize_id(raw_key)
                    && seen.insert(cid.clone())
                {
                    child_ids.push(cid);
                }
            }
        }
        if child_ids.is_empty() {
            return;
        }

        let item_val = Value::Object(item.clone());
        let fallback_agent_type = extract_agent_type(&item_val);
        let fallback_description = extract_description(&item_val);
        let mut fallback_summary: Option<Option<Arc<str>>> = None;

        for child_id in child_ids {
            let state_val = agents_states.and_then(|states| states.get(&child_id));
            let explicit_state_status = state_val
                .and_then(|s| s.get("status"))
                .and_then(Value::as_str);

            let Some((status, child_started)) =
                resolve_codex_collab_status(tool, item_status.as_deref(), explicit_state_status)
            else {
                continue;
            };

            let agent_type = state_val
                .and_then(extract_agent_type)
                .or_else(|| fallback_agent_type.clone());
            let description = state_val
                .and_then(extract_description)
                .or_else(|| fallback_description.clone());
            let summary = if status.is_terminal() {
                state_val.and_then(extract_summary).or_else(|| {
                    fallback_summary
                        .get_or_insert_with(|| extract_summary(&item_val))
                        .clone()
                })
            } else {
                None
            };
            let stats = state_val
                .and_then(|s| extract_subagent_stats(s.get("stats").unwrap_or(s)))
                .or_else(|| extract_subagent_stats(item.get("stats").unwrap_or(&item_val)));

            out.push(NormalizedProgressEvent::Subagent {
                child_id,
                parent_child_id: None,
                status: status.into(),
                child_started,
                agent_type,
                description,
                summary,
                stats,
                claude_stop_task_id: None,
                member: Box::default(),
            });
        }
    }

    fn observe_claude(
        &mut self,
        val: &Value,
        out: &mut Vec<NormalizedProgressEvent>,
        plan_changes: Option<&mut Vec<NormalizedTodoPlanChange>>,
    ) {
        match val.get("type").and_then(Value::as_str) {
            Some("assistant") => self.observe_claude_assistant(val, out),
            Some("user") => self.observe_claude_user(val, out, plan_changes),
            Some("system") => self.observe_claude_system(val, out),
            Some(_) | None => {}
        }
    }

    fn ensure_claude_subagent_started(
        &mut self,
        parent_tool_use_id: Option<&str>,
        out: &mut Vec<NormalizedProgressEvent>,
    ) {
        let Some(pid) = parent_tool_use_id else {
            return;
        };
        let Some(child_id) = self.resolve_claude_subagent_key(Some(pid), None) else {
            return;
        };
        let Some(tracked) = self.claude_subagents.get_mut(&child_id) else {
            return;
        };
        if tracked.started {
            return;
        }
        tracked.started = true;
        out.push(NormalizedProgressEvent::Subagent {
            child_id,
            parent_child_id: tracked.parent_child_id.clone(),
            status: SubagentState::Working,
            child_started: true,
            agent_type: tracked.agent_type.clone(),
            description: tracked.description.clone(),
            summary: None,
            stats: None,
            claude_stop_task_id: None,
            member: Box::default(),
        });
    }

    fn observe_claude_assistant(&mut self, val: &Value, out: &mut Vec<NormalizedProgressEvent>) {
        let parent_tool_use_id = val.get("parent_tool_use_id").and_then(value_to_id);
        self.ensure_claude_subagent_started(parent_tool_use_id.as_deref(), out);
        let Some(content) = val
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
        else {
            return;
        };

        for block in content {
            if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            let Some(tool_use_id) = block.get("id").and_then(value_to_id) else {
                continue;
            };
            let Some(tool_name) = block.get("name").and_then(Value::as_str) else {
                continue;
            };
            let input = block.get("input");

            match tool_name {
                "TodoWrite" if parent_tool_use_id.is_none() => {
                    if let Some(arr) = input.and_then(|i| i.get("todos")).and_then(Value::as_array)
                    {
                        self.pending_claude_todos.insert(
                            tool_use_id,
                            PendingClaudeTodoOp::Replace(parse_todo_entries_with_completeness(
                                arr, false,
                            )),
                        );
                    }
                }
                "TaskCreate" if parent_tool_use_id.is_none() => {
                    if let Some(text) = input.and_then(|i| {
                        first_display_text(
                            i,
                            &["subject", "title", "text", "description"],
                            MAX_TODO_TEXT_CHARS,
                        )
                    }) {
                        let status = input
                            .and_then(|i| i.get("status"))
                            .and_then(Value::as_str)
                            .map(normalize_todo_status)
                            .unwrap_or(NormalizedTodoStatus::Pending);
                        self.pending_claude_todos
                            .insert(tool_use_id, PendingClaudeTodoOp::Create { text, status });
                    }
                }
                "TaskUpdate" if parent_tool_use_id.is_none() => {
                    if let Some(task_id) = input.and_then(|i| {
                        i.get("taskId")
                            .or_else(|| i.get("task_id"))
                            .or_else(|| i.get("id"))
                            .and_then(value_to_todo_id)
                    }) {
                        let raw_status = input
                            .and_then(|i| i.get("status"))
                            .and_then(Value::as_str)
                            .map(|s| s.trim().to_ascii_lowercase());
                        let deleted = raw_status.as_deref() == Some("deleted");
                        let status = raw_status
                            .as_deref()
                            .filter(|s| *s != "deleted")
                            .map(normalize_todo_status);
                        let text = input.and_then(|i| {
                            first_display_text(
                                i,
                                &["subject", "title", "text"],
                                MAX_TODO_TEXT_CHARS,
                            )
                        });
                        self.pending_claude_todos.insert(
                            tool_use_id,
                            PendingClaudeTodoOp::Update {
                                task_id,
                                status,
                                text,
                                deleted,
                            },
                        );
                    }
                }
                "Agent" | "Task" => {
                    let agent_type = input.and_then(|i| {
                        first_display_text(
                            i,
                            &["subagent_type", "agent_type", "agentType", "name"],
                            MAX_AGENT_TYPE_CHARS,
                        )
                    });
                    let description =
                        input.and_then(|i| first_raw_text(i, &["description", "title"]));
                    let parent_child_id = parent_tool_use_id
                        .as_deref()
                        .and_then(|pid| self.resolve_claude_subagent_key(Some(pid), None));
                    self.claude_subagents.insert(
                        tool_use_id,
                        TrackedClaudeSubagent {
                            parent_child_id,
                            agent_type,
                            description,
                            report: None,
                            started: false,
                        },
                    );
                }
                _ => {
                    let parent_child_id =
                        self.resolve_claude_subagent_key(parent_tool_use_id.as_deref(), None);
                    if tool_name == CLAUDE_HAND_BACK_TOOL
                        && let Some(teammate) = parent_child_id
                            .as_ref()
                            .and_then(|id| self.claude_subagents.get_mut(id))
                    {
                        teammate.report = input.and_then(|i| first_raw_text(i, &["message"]));
                    }
                    out.extend(self.tool_calls.claude_started(
                        tool_use_id,
                        tool_name,
                        input,
                        parent_child_id,
                    ));
                }
            }
        }
    }

    fn observe_claude_user(
        &mut self,
        val: &Value,
        out: &mut Vec<NormalizedProgressEvent>,
        mut plan_changes: Option<&mut Vec<NormalizedTodoPlanChange>>,
    ) {
        let parent_tool_use_id = val.get("parent_tool_use_id").and_then(value_to_id);
        self.ensure_claude_subagent_started(parent_tool_use_id.as_deref(), out);
        let Some(content) = val
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
        else {
            return;
        };
        let top_tool_use_result = val.get("tool_use_result");
        let tool_result_count = content
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
            .count();

        for block in content {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            let Some(tool_use_id) = block.get("tool_use_id").and_then(value_to_id) else {
                continue;
            };
            let is_error = block
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let tool_use_result = resolve_tool_use_result(
                top_tool_use_result,
                block,
                &tool_use_id,
                tool_result_count,
            );

            if let Some(op) = self.pending_claude_todos.remove(&tool_use_id) {
                if !is_failed_claude_tool_result(is_error, tool_use_result) {
                    let source_cursor = if plan_changes.is_some() {
                        tool_use_result
                            .and_then(extract_todo_source_cursor)
                            .or_else(|| extract_todo_source_cursor(block))
                            .or_else(|| extract_todo_source_cursor(val))
                    } else {
                        None
                    };
                    self.apply_claude_todo_op(
                        op,
                        tool_use_result,
                        block.get("content"),
                        source_cursor,
                        out,
                        plan_changes.as_deref_mut(),
                    );
                }
                continue;
            }

            if let Some(ended) = self.tool_calls.claude_ended(
                &tool_use_id,
                block.get("content"),
                is_error,
                tool_use_result,
            ) {
                out.push(ended);
                continue;
            }

            if let Some(child_id) = self.resolve_claude_subagent_key(Some(&tool_use_id), None) {
                let agent_id = tool_use_result.and_then(|r| {
                    r.get("agentId")
                        .or_else(|| r.get("agent_id"))
                        .or_else(|| r.get("taskId"))
                        .or_else(|| r.get("task_id"))
                        .and_then(value_to_id)
                });
                if let Some(agent_id) = &agent_id {
                    self.claude_subagent_aliases
                        .insert(agent_id.clone(), child_id.clone());
                }
                let member = Box::new(SubagentMember {
                    lead: val.get("session_id").and_then(value_to_id),
                    record_id: agent_id,
                    ..SubagentMember::default()
                });

                let result_status = claude_tool_result_status(tool_use_result);
                if !is_error && matches_any_ascii_ci(result_status, &["async_launched"]) {
                    if let Some(tracked) = self.claude_subagents.get_mut(&child_id)
                        && !tracked.started
                    {
                        tracked.started = true;
                        out.push(NormalizedProgressEvent::Subagent {
                            child_id,
                            parent_child_id: tracked.parent_child_id.clone(),
                            status: SubagentState::Working,
                            child_started: true,
                            agent_type: tracked.agent_type.clone(),
                            description: tracked.description.clone(),
                            summary: None,
                            stats: None,
                            claude_stop_task_id: None,
                            member,
                        });
                    }
                    continue;
                }

                let content_text = extract_tool_result_text(block.get("content"));
                let status =
                    if is_error || matches_any_ascii_ci(result_status, &["failed", "error"]) {
                        if content_text
                            .as_deref()
                            .is_some_and(looks_like_permission_denial)
                        {
                            NormalizedItemStatus::Declined
                        } else {
                            NormalizedItemStatus::Failed
                        }
                    } else if matches_any_ascii_ci(
                        result_status,
                        &["stopped", "cancelled", "canceled", "interrupted"],
                    ) {
                        NormalizedItemStatus::Cancelled
                    } else {
                        NormalizedItemStatus::Completed
                    };

                let child_started = match status {
                    NormalizedItemStatus::Completed => {
                        if let Some(tracked) = self.claude_subagents.get_mut(&child_id) {
                            tracked.started = true;
                        }
                        true
                    }
                    NormalizedItemStatus::Declined
                    | NormalizedItemStatus::Failed
                    | NormalizedItemStatus::Cancelled => self
                        .claude_subagents
                        .get(&child_id)
                        .is_some_and(|t| t.started),
                    NormalizedItemStatus::InProgress => true,
                };

                let report = self
                    .claude_subagents
                    .get(&child_id)
                    .and_then(|tracked| tracked.report.clone());
                let summary = report
                    .or_else(|| {
                        tool_use_result.and_then(|r| first_raw_text(r, &["summary", "message"]))
                    })
                    .or_else(|| content_text.as_deref().and_then(non_empty_raw_text));
                let stats = tool_use_result.and_then(extract_subagent_stats);
                let tracked = self
                    .claude_subagents
                    .get(&child_id)
                    .cloned()
                    .unwrap_or_default();
                out.push(NormalizedProgressEvent::Subagent {
                    child_id,
                    parent_child_id: tracked.parent_child_id,
                    status: status.into(),
                    child_started,
                    agent_type: tracked.agent_type,
                    description: tracked.description,
                    summary,
                    stats,
                    claude_stop_task_id: None,
                    member,
                });
            }
        }
    }

    fn bump_task_seq_past_id(&mut self, id: &str) {
        if let Ok(parsed) = id.parse::<u64>()
            && let Some(next) = parsed.checked_add(1)
            && next > self.next_claude_task_seq
        {
            self.next_claude_task_seq = next;
        }
    }

    fn bump_task_seq_past_existing(&mut self) {
        let existing_ids: Vec<String> = self
            .claude_todos
            .iter()
            .filter_map(|e| e.id.clone())
            .collect();
        for id in existing_ids {
            self.bump_task_seq_past_id(&id);
        }
    }

    fn allocate_unique_task_id(&mut self) -> String {
        for _ in 0..=self.claude_todos.len().min(MAX_TODO_ENTRIES) + 1 {
            let candidate = self.next_claude_task_seq.to_string();
            self.next_claude_task_seq = self.next_claude_task_seq.checked_add(1).unwrap_or(1);
            if !self
                .claude_todos
                .iter()
                .any(|entry| entry.id.as_deref() == Some(candidate.as_str()))
            {
                return candidate;
            }
        }
        format!("task-{}", self.claude_todos.len() + 1)
    }

    fn apply_claude_todo_op(
        &mut self,
        op: PendingClaudeTodoOp,
        tool_use_result: Option<&Value>,
        content: Option<&Value>,
        source_cursor: Option<String>,
        out: &mut Vec<NormalizedProgressEvent>,
        plan_changes: Option<&mut Vec<NormalizedTodoPlanChange>>,
    ) {
        let mut emit_legacy_event = true;
        match op {
            PendingClaudeTodoOp::Replace(batch) => {
                if batch.complete_input {
                    if plan_changes.is_some() {
                        self.claude_todos = batch.todos.clone();
                    } else {
                        self.claude_todos = batch.todos;
                        self.bump_task_seq_past_existing();
                        out.push(NormalizedProgressEvent::TodoList {
                            provider_item_id: None,
                            status: NormalizedItemStatus::InProgress,
                            todos: self.claude_todos.clone(),
                        });
                        return;
                    }
                    self.bump_task_seq_past_existing();
                } else {
                    emit_legacy_event = false;
                }
                if let Some(changes) = plan_changes {
                    changes.push(NormalizedTodoPlanChange::from_snapshot_batch(
                        None,
                        NormalizedItemStatus::InProgress,
                        batch,
                        true,
                        source_cursor,
                    ));
                }
            }
            PendingClaudeTodoOp::Create { text, status } => {
                let task_id = match extract_created_task_id(tool_use_result, content) {
                    Some(explicit_id) => {
                        self.bump_task_seq_past_id(&explicit_id);
                        explicit_id
                    }
                    None => self.allocate_unique_task_id(),
                };
                let plan_change_entry = if let Some(existing) = self
                    .claude_todos
                    .iter_mut()
                    .find(|item| item.id.as_deref() == Some(task_id.as_str()))
                {
                    let entry = plan_changes.is_some().then(|| NormalizedTodoEntry {
                        id: Some(task_id),
                        text: text.clone(),
                        status,
                    });
                    existing.text = text;
                    existing.status = status;
                    entry
                } else if self.claude_todos.len() < MAX_TODO_ENTRIES {
                    if plan_changes.is_some() {
                        let entry = NormalizedTodoEntry {
                            id: Some(task_id),
                            text,
                            status,
                        };
                        self.claude_todos.push(entry.clone());
                        Some(entry)
                    } else {
                        self.claude_todos.push(NormalizedTodoEntry {
                            id: Some(task_id),
                            text,
                            status,
                        });
                        None
                    }
                } else {
                    plan_changes.is_some().then_some(NormalizedTodoEntry {
                        id: Some(task_id),
                        text,
                        status,
                    })
                };
                if let (Some(changes), Some(entry)) = (plan_changes, plan_change_entry) {
                    changes.push(NormalizedTodoPlanChange {
                        provider_item_id: None,
                        item_status: NormalizedItemStatus::InProgress,
                        semantics: NormalizedTodoChangeSemantics::PatchById,
                        entries: vec![entry],
                        remove_ids: Vec::new(),
                        complete_input: false,
                        confirmed: true,
                        explicit_empty: false,
                        truncated_count: 0,
                        skipped_count: 0,
                        malformed_count: 0,
                        source_cursor,
                    });
                }
            }
            PendingClaudeTodoOp::Update {
                task_id,
                status,
                text,
                deleted,
            } => {
                if deleted {
                    self.claude_todos
                        .retain(|entry| entry.id.as_deref() != Some(task_id.as_str()));
                    if let Some(changes) = plan_changes {
                        changes.push(NormalizedTodoPlanChange {
                            provider_item_id: None,
                            item_status: NormalizedItemStatus::InProgress,
                            semantics: NormalizedTodoChangeSemantics::PatchById,
                            entries: Vec::new(),
                            remove_ids: vec![task_id],
                            complete_input: false,
                            confirmed: true,
                            explicit_empty: false,
                            truncated_count: 0,
                            skipped_count: 0,
                            malformed_count: 0,
                            source_cursor,
                        });
                    }
                } else if let Some(existing) = self
                    .claude_todos
                    .iter_mut()
                    .find(|entry| entry.id.as_deref() == Some(task_id.as_str()))
                {
                    let has_text = text.is_some();
                    if let Some(next_status) = status {
                        existing.status = next_status;
                    }
                    if let Some(next_text) = text {
                        existing.text = next_text;
                    }
                    if let Some(changes) = plan_changes
                        && (status.is_some() || has_text)
                    {
                        changes.push(NormalizedTodoPlanChange {
                            provider_item_id: None,
                            item_status: NormalizedItemStatus::InProgress,
                            semantics: NormalizedTodoChangeSemantics::PatchById,
                            entries: vec![existing.clone()],
                            remove_ids: Vec::new(),
                            complete_input: false,
                            confirmed: true,
                            explicit_empty: false,
                            truncated_count: 0,
                            skipped_count: 0,
                            malformed_count: 0,
                            source_cursor,
                        });
                    }
                } else {
                    emit_legacy_event = false;
                    if let Some(next_text) = text {
                        let entry = NormalizedTodoEntry {
                            id: Some(task_id.clone()),
                            text: next_text,
                            status: status.unwrap_or(NormalizedTodoStatus::Pending),
                        };
                        self.bump_task_seq_past_id(&task_id);
                        if self.claude_todos.len() < MAX_TODO_ENTRIES {
                            if let Some(changes) = plan_changes {
                                self.claude_todos.push(entry.clone());
                                changes.push(NormalizedTodoPlanChange {
                                    provider_item_id: None,
                                    item_status: NormalizedItemStatus::InProgress,
                                    semantics: NormalizedTodoChangeSemantics::PatchById,
                                    entries: vec![entry],
                                    remove_ids: Vec::new(),
                                    complete_input: false,
                                    confirmed: true,
                                    explicit_empty: false,
                                    truncated_count: 0,
                                    skipped_count: 0,
                                    malformed_count: 0,
                                    source_cursor,
                                });
                            } else {
                                self.claude_todos.push(entry);
                            }
                        } else if let Some(changes) = plan_changes {
                            changes.push(NormalizedTodoPlanChange {
                                provider_item_id: None,
                                item_status: NormalizedItemStatus::InProgress,
                                semantics: NormalizedTodoChangeSemantics::PatchById,
                                entries: vec![entry],
                                remove_ids: Vec::new(),
                                complete_input: false,
                                confirmed: true,
                                explicit_empty: false,
                                truncated_count: 0,
                                skipped_count: 0,
                                malformed_count: 0,
                                source_cursor,
                            });
                        }
                    }
                }
            }
        }
        if emit_legacy_event {
            out.push(NormalizedProgressEvent::TodoList {
                provider_item_id: None,
                status: NormalizedItemStatus::InProgress,
                todos: self.claude_todos.clone(),
            });
        }
    }

    fn observe_claude_system(&mut self, val: &Value, out: &mut Vec<NormalizedProgressEvent>) {
        let Some(subtype) = val.get("subtype").and_then(Value::as_str) else {
            return;
        };
        let task_id = val
            .get("task_id")
            .or_else(|| val.get("taskId"))
            .and_then(value_to_id);
        let tool_use_id = val
            .get("tool_use_id")
            .or_else(|| val.get("toolUseId"))
            .and_then(value_to_id);
        let task_type = val
            .get("task_type")
            .or_else(|| val.get("taskType"))
            .and_then(Value::as_str);

        if is_explicit_non_subagent_task_type(task_type) {
            return;
        }
        if val.get("ambient").and_then(Value::as_bool) == Some(true) {
            if let Some(tid) = task_id.as_deref() {
                self.known_ambient_task_ids.insert(tid.to_string());
            }
            return;
        }
        if task_id
            .as_deref()
            .is_some_and(|tid| self.known_ambient_task_ids.contains(tid))
        {
            return;
        }

        if matches!(subtype, "task_progress" | "task_notification")
            && let Some(team_id) = task_id.as_deref()
            && let Some(entries) = val.get("workflow_progress").and_then(Value::as_array)
        {
            let lead = val.get("session_id").and_then(value_to_id);
            self.observe_claude_workflow_members(team_id, lead, entries, out);
        }

        let member = Box::new(SubagentMember {
            lead: val.get("session_id").and_then(value_to_id),
            record_id: task_id.clone(),
            ..SubagentMember::default()
        });
        match subtype {
            "task_started" => {
                let claude_stop_task_id = if task_type.map(str::trim) == Some("local_agent") {
                    task_id.clone().filter(|tid| !tid.trim().is_empty())
                } else {
                    None
                };
                let description = first_raw_text(val, &["description", "title"]);
                let agent_type = first_display_text(
                    val,
                    &["agent_type", "agentType", "subagent_type"],
                    MAX_AGENT_TYPE_CHARS,
                );
                if let Some(child_id) =
                    self.resolve_claude_subagent_key(tool_use_id.as_deref(), task_id.as_deref())
                {
                    if let Some(tid) = task_id {
                        self.claude_subagent_aliases.insert(tid, child_id.clone());
                    }
                    if let Some(tuid) = tool_use_id {
                        self.claude_subagent_aliases.insert(tuid, child_id.clone());
                    }
                    let tracked = self.claude_subagents.entry(child_id.clone()).or_default();
                    tracked.started = true;
                    if tracked.description.is_none() && description.is_some() {
                        tracked.description = description;
                    }
                    if tracked.agent_type.is_none() && agent_type.is_some() {
                        tracked.agent_type = agent_type;
                    }
                    out.push(NormalizedProgressEvent::Subagent {
                        child_id,
                        parent_child_id: tracked.parent_child_id.clone(),
                        status: SubagentState::Working,
                        child_started: true,
                        agent_type: tracked.agent_type.clone(),
                        description: tracked.description.clone(),
                        summary: None,
                        stats: None,
                        claude_stop_task_id,
                        member: member.clone(),
                    });
                } else if is_claude_subagent_task_type(task_type)
                    && let Some(child_id) = task_id.clone().or(tool_use_id.clone())
                {
                    if let Some(tid) = task_id {
                        self.claude_subagent_aliases.insert(tid, child_id.clone());
                    }
                    if let Some(tuid) = tool_use_id {
                        self.claude_subagent_aliases.insert(tuid, child_id.clone());
                    }
                    self.claude_subagents.insert(
                        child_id.clone(),
                        TrackedClaudeSubagent {
                            parent_child_id: None,
                            agent_type: agent_type.clone(),
                            description: description.clone(),
                            report: None,
                            started: true,
                        },
                    );
                    out.push(NormalizedProgressEvent::Subagent {
                        child_id,
                        parent_child_id: None,
                        status: SubagentState::Working,
                        child_started: true,
                        agent_type,
                        description,
                        summary: None,
                        stats: None,
                        claude_stop_task_id,
                        member: member.clone(),
                    });
                }
            }
            "task_progress" => {
                let Some(child_id) =
                    self.resolve_claude_subagent_key(tool_use_id.as_deref(), task_id.as_deref())
                else {
                    return;
                };
                let description = first_raw_text(val, &["description", "title"]);
                let tracked = self.claude_subagents.entry(child_id.clone()).or_default();
                tracked.started = true;
                if tracked.description.is_none() {
                    tracked.description = description;
                }
                let stats = val.get("usage").and_then(extract_subagent_stats);
                out.push(NormalizedProgressEvent::Subagent {
                    child_id,
                    parent_child_id: tracked.parent_child_id.clone(),
                    status: SubagentState::Working,
                    child_started: true,
                    agent_type: tracked.agent_type.clone(),
                    description: tracked.description.clone(),
                    summary: None,
                    stats,
                    claude_stop_task_id: None,
                    member: member.clone(),
                });
            }
            "task_notification" => {
                let Some(status) = val
                    .get("status")
                    .and_then(Value::as_str)
                    .and_then(map_claude_task_notification_status)
                else {
                    return;
                };
                if let Some(team_id) = task_id.as_deref() {
                    self.close_claude_workflow_members(team_id, status, out);
                }
                let child_id = match self
                    .resolve_claude_subagent_key(tool_use_id.as_deref(), task_id.as_deref())
                {
                    Some(existing) => existing,
                    None if is_claude_subagent_task_type(task_type) => {
                        let Some(cid) = task_id.or(tool_use_id) else {
                            return;
                        };
                        self.claude_subagents.entry(cid.clone()).or_default();
                        cid
                    }
                    None => return,
                };
                if let Some(tracked) = self.claude_subagents.get_mut(&child_id) {
                    tracked.started = true;
                }
                let tracked = self
                    .claude_subagents
                    .get(&child_id)
                    .cloned()
                    .unwrap_or_default();
                let summary = tracked
                    .report
                    .or_else(|| first_raw_text(val, &["summary", "message"]));
                let stats = val.get("usage").and_then(extract_subagent_stats);
                out.push(NormalizedProgressEvent::Subagent {
                    child_id,
                    parent_child_id: tracked.parent_child_id,
                    status: status.into(),
                    child_started: true,
                    agent_type: tracked.agent_type,
                    description: tracked.description,
                    summary,
                    stats,
                    claude_stop_task_id: None,
                    member: member.clone(),
                });
            }
            _ => {}
        }
    }

    fn observe_claude_workflow_members(
        &mut self,
        team_id: &str,
        lead: Option<String>,
        entries: &[Value],
        out: &mut Vec<NormalizedProgressEvent>,
    ) {
        for entry in entries {
            let Some(child_id) = entry.get("agentId").and_then(value_to_id) else {
                continue;
            };
            let Some(status) = workflow_member_status(entry) else {
                continue;
            };
            let tool_uses = entry.get("toolCalls").and_then(Value::as_u64);
            if self
                .claude_workflow_members
                .get(&child_id)
                .is_some_and(|known| {
                    known.status.is_terminal()
                        || (known.status == status && known.tool_uses == tool_uses)
                })
            {
                continue;
            }
            self.claude_workflow_members.insert(
                child_id.clone(),
                ClaudeWorkflowMember {
                    team_id: team_id.to_string(),
                    lead: lead.clone(),
                    status,
                    tool_uses,
                },
            );
            let stats = NormalizedSubagentStats {
                total_tokens: None,
                tool_uses,
                duration_ms: entry.get("durationMs").and_then(Value::as_u64),
            };
            let has_started = entry.get("startedAt").is_some_and(|at| !at.is_null());
            let state = if status == NormalizedItemStatus::InProgress && !has_started {
                SubagentState::Waiting(SubagentWait::Turn)
            } else {
                status.into()
            };
            out.push(NormalizedProgressEvent::Subagent {
                child_id,
                parent_child_id: None,
                status: state,
                child_started: true,
                agent_type: None,
                description: first_raw_text(entry, &["label"]),
                summary: first_raw_text(entry, &["error", "resultPreview"]),
                stats: (!stats.is_empty()).then_some(stats),
                claude_stop_task_id: None,
                member: Box::new(SubagentMember {
                    model: first_display_text(entry, &["model"], MAX_AGENT_TYPE_CHARS),
                    lead: lead.clone(),
                    record_id: None,
                    record: None,
                    usage: MemberUsage::Unread,
                }),
            });
        }
    }

    fn close_claude_workflow_members(
        &mut self,
        team_id: &str,
        team_status: NormalizedItemStatus,
        out: &mut Vec<NormalizedProgressEvent>,
    ) {
        let unfinished_status = if team_status == NormalizedItemStatus::Completed {
            NormalizedItemStatus::Cancelled
        } else {
            team_status
        };
        for (child_id, member) in &mut self.claude_workflow_members {
            if member.team_id != team_id || member.status.is_terminal() {
                continue;
            }
            member.status = unfinished_status;
            out.push(NormalizedProgressEvent::Subagent {
                child_id: child_id.clone(),
                parent_child_id: None,
                status: unfinished_status.into(),
                child_started: true,
                agent_type: None,
                description: None,
                summary: None,
                stats: None,
                claude_stop_task_id: None,
                member: Box::new(SubagentMember {
                    lead: member.lead.clone(),
                    ..SubagentMember::default()
                }),
            });
        }
    }

    fn resolve_claude_subagent_key(
        &self,
        tool_use_id: Option<&str>,
        task_id: Option<&str>,
    ) -> Option<String> {
        for candidate in [tool_use_id, task_id].into_iter().flatten() {
            if self.claude_subagents.contains_key(candidate) {
                return Some(candidate.to_string());
            }
            if let Some(canonical) = self.claude_subagent_aliases.get(candidate) {
                return Some(canonical.clone());
            }
        }
        None
    }
}

pub fn parse_persisted_todo_entries(item: &Value) -> Vec<NormalizedTodoEntry> {
    item.get("todos")
        .and_then(Value::as_array)
        .map(|arr| parse_todo_entries_inner(arr, false, true).todos)
        .unwrap_or_default()
}

fn claude_tool_result_status(tool_use_result: Option<&Value>) -> Option<&str> {
    tool_use_result
        .and_then(|r| r.get("status"))
        .and_then(Value::as_str)
        .map(str::trim)
}

fn matches_any_ascii_ci(raw: Option<&str>, candidates: &[&str]) -> bool {
    raw.is_some_and(|value| {
        candidates
            .iter()
            .any(|candidate| value.eq_ignore_ascii_case(candidate))
    })
}

fn is_failed_claude_tool_result(is_error: bool, tool_use_result: Option<&Value>) -> bool {
    if is_error {
        return true;
    }
    if tool_use_result
        .and_then(|r| r.get("is_error").or_else(|| r.get("isError")))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    matches_any_ascii_ci(
        claude_tool_result_status(tool_use_result),
        &[
            "failed",
            "error",
            "errored",
            "rejected",
            "declined",
            "denied",
            "stopped",
            "cancelled",
            "canceled",
            "interrupted",
            "aborted",
        ],
    )
}

fn is_generated_todo_token(raw: &str) -> bool {
    let rest = raw
        .strip_prefix("alias-")
        .or_else(|| raw.strip_prefix("redacted-"));
    rest.is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}

fn domain_tagged_hash(prefix: &str, domain: &str, value: &str, max_chars: usize) -> String {
    let mut material = String::with_capacity(domain.len() + 1 + value.len());
    material.push_str(domain);
    material.push(':');
    material.push_str(value);
    truncate_utf8_chars(
        &format!("{prefix}-{}", sha256_hex(material.as_bytes())),
        max_chars,
    )
    .to_string()
}

pub fn sanitize_bounded_todo_token(raw: &str, max_chars: usize) -> Option<String> {
    let cleaned = strip_untrusted_control_and_bidi_chars(raw, false);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    if inspect_plain_text_clean(trimmed).is_err()
        || contains_known_plaintext_secret_prefix(trimmed)
        || redact_sensitive_text_untruncated(trimmed) != trimmed
    {
        return Some(domain_tagged_hash("redacted", "sec", trimmed, max_chars));
    }
    if trimmed.chars().count() > max_chars {
        return Some(domain_tagged_hash("alias", "len", trimmed, max_chars));
    }
    if trimmed.starts_with("alias-") || trimmed.starts_with("redacted-") {
        return Some(domain_tagged_hash("alias", "lit", trimmed, max_chars));
    }
    Some(trimmed.to_string())
}

pub fn passthrough_or_sanitize_todo_token(raw: &str, max_chars: usize) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= max_chars && is_generated_todo_token(trimmed) {
        return Some(trimmed.to_string());
    }
    sanitize_bounded_todo_token(raw, max_chars)
}

pub(crate) fn sanitize_todo_native_id(raw: &str) -> Option<String> {
    sanitize_bounded_todo_token(raw, MAX_TODO_ID_CHARS)
}

pub(super) fn sanitize_todo_source_cursor(raw: &str) -> Option<String> {
    sanitize_bounded_todo_token(raw, SESSION_TODO_MAX_CURSOR_CHARS)
}

pub(super) fn value_to_todo_id(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => sanitize_todo_native_id(s),
        Value::Number(n) => sanitize_todo_native_id(&n.to_string()),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

pub(super) fn extract_todo_source_cursor(val: &Value) -> Option<String> {
    for key in [
        "sourceCursor",
        "source_cursor",
        "cursor",
        "seq",
        "sequence",
        "eventId",
        "event_id",
        "revision",
    ] {
        if let Some(raw) = val.get(key) {
            let candidate = match raw {
                Value::String(s) => sanitize_todo_source_cursor(s),
                Value::Number(n) => sanitize_todo_source_cursor(&n.to_string()),
                Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
            };
            if candidate.is_some() {
                return candidate;
            }
        }
    }
    None
}

pub(crate) fn sanitize_id(raw: &str) -> Option<String> {
    let cleaned = strip_untrusted_control_and_bidi_chars(raw, false);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(truncate_utf8_chars(trimmed, MAX_ID_CHARS).to_string())
}

fn resolve_tool_use_result<'a>(
    top: Option<&'a Value>,
    block: &'a Value,
    tool_use_id: &str,
    tool_result_count: usize,
) -> Option<&'a Value> {
    if let Some(local) = block.get("tool_use_result") {
        return Some(local);
    }
    let top = top?;
    match top {
        Value::Object(map) => {
            if let Some(scoped) = map.get(tool_use_id).filter(|v| v.is_object()) {
                return Some(scoped);
            }
            if let Some(id_val) = map.get("tool_use_id").or_else(|| map.get("toolUseId")) {
                return id_val
                    .as_str()
                    .and_then(sanitize_id)
                    .filter(|id| id == tool_use_id)
                    .map(|_| top);
            }
            (tool_result_count <= 1).then_some(top)
        }
        Value::Array(items) => {
            if let Some(matched) = items.iter().find(|entry| {
                entry
                    .get("tool_use_id")
                    .or_else(|| entry.get("toolUseId"))
                    .and_then(value_to_id)
                    .is_some_and(|id| id == tool_use_id)
            }) {
                return Some(matched);
            }
            let has_keyed_entries = items.iter().any(|entry| {
                entry
                    .get("tool_use_id")
                    .or_else(|| entry.get("toolUseId"))
                    .is_some()
            });
            (tool_result_count <= 1 && !has_keyed_entries).then_some(top)
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            (tool_result_count <= 1).then_some(top)
        }
    }
}

fn resolve_codex_collab_status(
    tool: &str,
    item_status: Option<&str>,
    explicit_state_status: Option<&str>,
) -> Option<(NormalizedItemStatus, bool)> {
    if let Some(raw_state) = explicit_state_status {
        return map_collab_agent_state_status(raw_state);
    }
    if matches!(tool, "close_agent" | "closeAgent") && item_status == Some("completed") {
        return Some((NormalizedItemStatus::Cancelled, true));
    }
    if matches!(tool, "spawn_agent" | "spawnAgent") {
        return match item_status {
            Some("declined" | "denied") => Some((NormalizedItemStatus::Declined, false)),
            Some("failed" | "errored" | "error") => Some((NormalizedItemStatus::Failed, false)),
            Some("cancelled" | "canceled" | "interrupted" | "stopped" | "shutdown") => {
                Some((NormalizedItemStatus::Cancelled, false))
            }
            Some("in_progress" | "inprogress" | "completed" | "running" | "starting") | None => {
                Some((NormalizedItemStatus::InProgress, true))
            }
            Some(_) => None,
        };
    }
    None
}

pub(super) fn value_to_id(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => sanitize_id(s),
        Value::Number(n) => sanitize_id(&n.to_string()),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

pub fn sanitize_display_text(raw: &str, max_chars: usize) -> Option<String> {
    let redacted = redact_sensitive_text_untruncated(raw);
    let cleaned = strip_untrusted_control_and_bidi_chars(&redacted, false);
    let collapsed: String = cleaned
        .chars()
        .map(|ch| {
            if matches!(ch, '\r' | '\n' | '\t') {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(truncate_utf8_chars(trimmed, max_chars).to_string())
}

fn first_display_text(val: &Value, keys: &[&str], max_chars: usize) -> Option<String> {
    keys.iter().find_map(|key| {
        val.get(*key)
            .and_then(Value::as_str)
            .and_then(|s| sanitize_display_text(s, max_chars))
    })
}

fn non_empty_raw_text(raw: &str) -> Option<Arc<str>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_RAW_SUBAGENT_TEXT_CHARS * 4 {
        return None;
    }
    if trimmed.chars().count() > MAX_RAW_SUBAGENT_TEXT_CHARS {
        return None;
    }
    let cleaned = strip_untrusted_control_and_bidi_chars(trimmed, false);
    if cleaned.trim().is_empty() {
        return None;
    }
    Some(Arc::from(trimmed))
}

fn first_raw_text(val: &Value, keys: &[&str]) -> Option<Arc<str>> {
    keys.iter().find_map(|key| {
        val.get(*key)
            .and_then(Value::as_str)
            .and_then(non_empty_raw_text)
    })
}

fn normalize_todo_status(raw: &str) -> NormalizedTodoStatus {
    match raw.trim().to_ascii_lowercase().as_str() {
        "completed" | "done" => NormalizedTodoStatus::Completed,
        "in_progress" | "inprogress" | "in-progress" | "running" | "active" => {
            NormalizedTodoStatus::InProgress
        }
        _ => NormalizedTodoStatus::Pending,
    }
}

pub(super) fn parse_todo_entries_with_completeness(
    entries: &[Value],
    filter_skipped: bool,
) -> ParsedTodoBatch {
    parse_todo_entries_inner(entries, filter_skipped, false)
}

fn parse_todo_entries_inner(
    entries: &[Value],
    filter_skipped: bool,
    allow_generated_tokens: bool,
) -> ParsedTodoBatch {
    let raw_count = entries.len();
    let explicit_empty = raw_count == 0;
    let mut todos = Vec::new();
    let mut truncated_count = 0usize;
    let mut skipped_count = 0usize;
    let mut malformed_count = 0usize;

    for entry in entries {
        if filter_skipped
            && entry
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("skipped"))
        {
            skipped_count = skipped_count.saturating_add(1);
            continue;
        }
        if todos.len() >= MAX_TODO_ENTRIES {
            truncated_count = truncated_count.saturating_add(1);
            continue;
        }
        if !entry.is_object() {
            malformed_count = malformed_count.saturating_add(1);
            continue;
        }
        let Some(text) = first_display_text(
            entry,
            &["text", "step", "content", "title", "subject"],
            MAX_TODO_TEXT_CHARS,
        ) else {
            malformed_count = malformed_count.saturating_add(1);
            continue;
        };
        let id = entry.get("id").and_then(|val| {
            if allow_generated_tokens {
                match val {
                    Value::String(s) => passthrough_or_sanitize_todo_token(s, MAX_TODO_ID_CHARS),
                    Value::Number(n) => {
                        passthrough_or_sanitize_todo_token(&n.to_string(), MAX_TODO_ID_CHARS)
                    }
                    Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
                }
            } else {
                value_to_todo_id(val)
            }
        });
        let status = match entry.get("status") {
            Some(Value::String(raw_status)) => normalize_todo_status(raw_status),
            Some(Value::Null) | None => match entry.get("completed") {
                Some(Value::Bool(completed)) => {
                    if *completed {
                        NormalizedTodoStatus::Completed
                    } else {
                        NormalizedTodoStatus::Pending
                    }
                }
                Some(Value::Null) | None => NormalizedTodoStatus::Pending,
                Some(_) => {
                    malformed_count = malformed_count.saturating_add(1);
                    NormalizedTodoStatus::Pending
                }
            },
            Some(_) => {
                malformed_count = malformed_count.saturating_add(1);
                NormalizedTodoStatus::Pending
            }
        };
        todos.push(NormalizedTodoEntry { id, text, status });
    }

    let complete_input = truncated_count == 0 && skipped_count == 0 && malformed_count == 0;
    ParsedTodoBatch {
        todos,
        complete_input,
        truncated_count,
        skipped_count,
        malformed_count,
        explicit_empty,
        raw_count,
    }
}

pub(super) fn parse_item_status_for_event(
    event_type: &str,
    explicit_status: Option<&str>,
) -> NormalizedItemStatus {
    if let Some(raw) = explicit_status {
        match raw.trim().to_ascii_lowercase().as_str() {
            "completed" | "done" | "succeeded" => return NormalizedItemStatus::Completed,
            "failed" | "errored" | "error" => return NormalizedItemStatus::Failed,
            "declined" | "denied" => return NormalizedItemStatus::Declined,
            "cancelled" | "canceled" | "interrupted" | "stopped" | "shutdown" => {
                return NormalizedItemStatus::Cancelled;
            }
            "in_progress" | "inprogress" | "running" | "starting" | "pending" => {
                return NormalizedItemStatus::InProgress;
            }
            _ => {}
        }
    }
    if event_type == "item.completed" {
        NormalizedItemStatus::Completed
    } else {
        NormalizedItemStatus::InProgress
    }
}

fn map_collab_agent_state_status(raw: &str) -> Option<(NormalizedItemStatus, bool)> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "completed" | "done" | "succeeded" => Some((NormalizedItemStatus::Completed, true)),
        "errored" | "error" | "failed" => Some((NormalizedItemStatus::Failed, true)),
        "shutdown" | "interrupted" | "cancelled" | "canceled" | "killed" | "stopped" => {
            Some((NormalizedItemStatus::Cancelled, true))
        }
        "declined" | "denied" => Some((NormalizedItemStatus::Declined, false)),
        "running" | "pending_init" | "pendinginit" | "in_progress" | "inprogress" | "starting"
        | "idle" | "waiting" => Some((NormalizedItemStatus::InProgress, true)),
        _ => None,
    }
}

fn map_subagent_activity_suffix(suffix: &str) -> Option<NormalizedItemStatus> {
    match suffix.trim().to_ascii_lowercase().as_str() {
        "started" | "updated" | "progress" => Some(NormalizedItemStatus::InProgress),
        "completed" | "done" => Some(NormalizedItemStatus::Completed),
        "failed" | "error" | "errored" => Some(NormalizedItemStatus::Failed),
        "interrupted" | "cancelled" | "canceled" | "stopped" | "shutdown" => {
            Some(NormalizedItemStatus::Cancelled)
        }
        "declined" | "denied" => Some(NormalizedItemStatus::Declined),
        _ => None,
    }
}

pub(super) fn map_claude_task_notification_status(raw: &str) -> Option<NormalizedItemStatus> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "completed" | "done" => Some(NormalizedItemStatus::Completed),
        "failed" | "error" => Some(NormalizedItemStatus::Failed),
        "stopped" | "cancelled" | "canceled" | "interrupted" => {
            Some(NormalizedItemStatus::Cancelled)
        }
        _ => None,
    }
}

fn workflow_member_status(entry: &Value) -> Option<NormalizedItemStatus> {
    match entry.get("state").and_then(Value::as_str)? {
        "start" | "progress" => Some(NormalizedItemStatus::InProgress),
        "done" => Some(NormalizedItemStatus::Completed),
        "error" if entry.get("endedWithRun").and_then(Value::as_str) == Some("stopped") => {
            Some(NormalizedItemStatus::Cancelled)
        }
        "error" => Some(NormalizedItemStatus::Failed),
        _ => None,
    }
}

fn is_explicit_non_subagent_task_type(task_type: Option<&str>) -> bool {
    matches!(
        task_type.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("local_bash" | "bash" | "shell" | "command" | "remote_bash" | "remote_agent_bash")
    )
}

fn is_claude_subagent_task_type(task_type: Option<&str>) -> bool {
    matches!(
        task_type.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("local_agent" | "subagent" | "agent" | "in_process_teammate" | "remote_agent")
    )
}

fn extract_child_id(val: &Value) -> Option<String> {
    for key in [
        "childThreadId",
        "child_thread_id",
        "agentThreadId",
        "agent_thread_id",
        "receiverThreadId",
        "receiver_thread_id",
        "threadId",
        "thread_id",
        "id",
    ] {
        if let Some(id) = val.get(key).and_then(value_to_id) {
            return Some(id);
        }
    }
    None
}

fn extract_agent_type(val: &Value) -> Option<String> {
    first_display_text(
        val,
        &["agentType", "agent_type", "subagent_type", "role"],
        MAX_AGENT_TYPE_CHARS,
    )
}

fn extract_description(val: &Value) -> Option<Arc<str>> {
    first_raw_text(val, &["description", "title", "nickname", "name"])
}

fn extract_summary(val: &Value) -> Option<Arc<str>> {
    first_raw_text(val, &["summary", "message"])
}

fn extract_subagent_stats(val: &Value) -> Option<NormalizedSubagentStats> {
    let obj = val.as_object()?;
    let total_tokens = obj
        .get("totalTokens")
        .or_else(|| obj.get("total_tokens"))
        .and_then(Value::as_u64);
    let tool_uses = obj
        .get("toolUses")
        .or_else(|| obj.get("tool_uses"))
        .or_else(|| obj.get("totalToolUseCount"))
        .or_else(|| obj.get("total_tool_use_count"))
        .and_then(Value::as_u64);
    let duration_ms = obj
        .get("durationMs")
        .or_else(|| obj.get("duration_ms"))
        .or_else(|| obj.get("totalDurationMs"))
        .or_else(|| obj.get("total_duration_ms"))
        .and_then(Value::as_u64);
    let stats = NormalizedSubagentStats {
        total_tokens,
        tool_uses,
        duration_ms,
    };
    (!stats.is_empty()).then_some(stats)
}

fn extract_tool_result_text(content: Option<&Value>) -> Option<String> {
    let val = content?;
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Array(blocks) => {
            let mut joined = String::new();
            for block in blocks {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    if !joined.is_empty() {
                        joined.push(' ');
                    }
                    joined.push_str(text);
                }
            }
            (!joined.is_empty()).then_some(joined)
        }
        Value::Object(map) => map
            .get("text")
            .or_else(|| map.get("message"))
            .and_then(Value::as_str)
            .map(ToString::to_string),
        Value::Null | Value::Bool(_) | Value::Number(_) => None,
    }
}

fn looks_like_permission_denial(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("permission denied")
        || lower.contains("user denied")
        || lower.contains("declined")
        || lower.contains("not allowed")
        || lower.contains("blocked by")
}

fn extract_created_task_id(
    tool_use_result: Option<&Value>,
    content: Option<&Value>,
) -> Option<String> {
    if let Some(res) = tool_use_result
        && let Some(id) = res
            .get("task")
            .and_then(|t| t.get("id"))
            .or_else(|| res.get("taskId"))
            .or_else(|| res.get("task_id"))
            .or_else(|| res.get("id"))
            .and_then(value_to_todo_id)
    {
        return Some(id);
    }
    if let Some(text) = extract_tool_result_text(content) {
        if let Ok(parsed) = serde_json::from_str::<Value>(&text)
            && let Some(id) = parsed
                .get("task")
                .and_then(|t| t.get("id"))
                .or_else(|| parsed.get("taskId"))
                .or_else(|| parsed.get("task_id"))
                .or_else(|| parsed.get("id"))
                .and_then(value_to_todo_id)
        {
            return Some(id);
        }
        if let Some(idx) = text.find("Task #") {
            let digits: String = text[idx + 6..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty() {
                return sanitize_todo_native_id(&digits);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_task_create_without_id_never_overwrites_explicit_id_one() {
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let _ = parser.observe_value(&json!({
            "type": "assistant",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu-create-explicit",
                    "name": "TaskCreate",
                    "input": { "subject": "Explicit task one" }
                }]
            }
        }));
        let _ = parser.observe_value(&json!({
            "type": "user",
            "message": {
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": "tu-create-explicit",
                    "is_error": false,
                    "content": "Task #1 created"
                }]
            }
        }));
        let _ = parser.observe_value(&json!({
            "type": "assistant",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu-create-noid",
                    "name": "TaskCreate",
                    "input": { "subject": "Second task without id" }
                }]
            }
        }));
        let applied = parser.observe_value(&json!({
            "type": "user",
            "message": {
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": "tu-create-noid",
                    "is_error": false,
                    "content": "created"
                }]
            }
        }));
        let todo_events: Vec<_> = applied
            .iter()
            .filter(|ev| matches!(ev, NormalizedProgressEvent::TodoList { .. }))
            .collect();
        assert_eq!(todo_events.len(), 1);
        assert!(applied.iter().any(|ev| matches!(
            ev,
            NormalizedProgressEvent::TodoPlanChange(change)
                if change.semantics == NormalizedTodoChangeSemantics::PatchById
        )));
        match todo_events[0] {
            NormalizedProgressEvent::TodoList { todos, .. } => {
                assert_eq!(todos.len(), 2);
                assert_eq!(todos[0].id.as_deref(), Some("1"));
                assert_eq!(todos[0].text, "Explicit task one");
                assert_eq!(todos[1].id.as_deref(), Some("2"));
                assert_eq!(todos[1].text, "Second task without id");
            }
            NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::Subagent { .. }
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected todo list")
            }
        }
    }

    #[test]
    fn claude_task_create_after_u64_max_explicit_id_terminates_without_collision() {
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let max_minus_one = (u64::MAX - 1).to_string();
        let max_id = u64::MAX.to_string();

        for (tu_id, explicit_id, subject) in [
            ("tu-near-max", max_minus_one.as_str(), "Near max task"),
            ("tu-max", max_id.as_str(), "Max u64 task"),
        ] {
            let _ = parser.observe_value(&json!({
                "type": "assistant",
                "message": {
                    "content": [{
                        "type": "tool_use",
                        "id": tu_id,
                        "name": "TaskCreate",
                        "input": { "subject": subject }
                    }]
                }
            }));
            let evs = parser.observe_value(&json!({
                "type": "user",
                "message": {
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": tu_id,
                        "is_error": false,
                        "content": format!("Task #{explicit_id} created")
                    }]
                }
            }));
            assert_eq!(
                evs.iter()
                    .filter(|ev| matches!(ev, NormalizedProgressEvent::TodoList { .. }))
                    .count(),
                1
            );
        }

        let _ = parser.observe_value(&json!({
            "type": "assistant",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu-after-max",
                    "name": "TaskCreate",
                    "input": { "subject": "Follow-up without id" }
                }]
            }
        }));
        let applied = parser.observe_value(&json!({
            "type": "user",
            "message": {
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": "tu-after-max",
                    "is_error": false,
                    "content": "created"
                }]
            }
        }));
        let todo_events: Vec<_> = applied
            .iter()
            .filter(|ev| matches!(ev, NormalizedProgressEvent::TodoList { .. }))
            .collect();
        assert_eq!(todo_events.len(), 1);
        match todo_events[0] {
            NormalizedProgressEvent::TodoList { todos, .. } => {
                assert_eq!(todos.len(), 3);
                assert_eq!(todos[0].id.as_deref(), Some(max_minus_one.as_str()));
                assert_eq!(todos[1].id.as_deref(), Some(max_id.as_str()));
                assert_eq!(todos[2].id.as_deref(), Some("1"));
                assert_eq!(todos[2].text, "Follow-up without id");
            }
            NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::Subagent { .. }
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected todo list")
            }
        }
    }

    #[test]
    fn claude_seeded_todos_preserve_ids_and_update_from_one_to_two_on_next_turn() {
        let seeded = vec![
            NormalizedTodoEntry {
                id: Some("t-1".to_string()),
                text: "Step 1".to_string(),
                status: NormalizedTodoStatus::Completed,
            },
            NormalizedTodoEntry {
                id: Some("t-2".to_string()),
                text: "Step 2".to_string(),
                status: NormalizedTodoStatus::InProgress,
            },
            NormalizedTodoEntry {
                id: Some("t-3".to_string()),
                text: "Step 3".to_string(),
                status: NormalizedTodoStatus::Pending,
            },
            NormalizedTodoEntry {
                id: Some("t-4".to_string()),
                text: "Step 4".to_string(),
                status: NormalizedTodoStatus::Pending,
            },
        ];
        let mut parser =
            LiveProgressParser::new_with_initial_todos(StreamDialect::ClaudeStreamJson, seeded);
        let _ = parser.observe_value(&json!({
            "type": "assistant",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu-upd-turn2",
                    "name": "TaskUpdate",
                    "input": { "taskId": "t-2", "status": "completed" }
                }]
            }
        }));
        let evs = parser.observe_value(&json!({
            "type": "user",
            "message": {
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": "tu-upd-turn2",
                    "is_error": false,
                    "content": "updated"
                }]
            }
        }));
        let todo_events: Vec<_> = evs
            .iter()
            .filter(|ev| matches!(ev, NormalizedProgressEvent::TodoList { .. }))
            .collect();
        assert_eq!(todo_events.len(), 1);
        match todo_events[0] {
            NormalizedProgressEvent::TodoList { todos, .. } => {
                assert_eq!(todos.len(), 4);
                let ids: Vec<Option<&str>> = todos.iter().map(|t| t.id.as_deref()).collect();
                assert_eq!(
                    ids,
                    vec![Some("t-1"), Some("t-2"), Some("t-3"), Some("t-4")]
                );
                assert_eq!(
                    todos
                        .iter()
                        .filter(|t| t.status == NormalizedTodoStatus::Completed)
                        .count(),
                    2
                );
            }
            NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::Subagent { .. }
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected todo list")
            }
        }
    }

    #[test]
    fn claude_agent_request_is_staged_until_started_and_denied_never_starts_child() {
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let req_evs = parser.observe_value(&json!({
            "type": "assistant",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu-denied-agent",
                    "name": "Agent",
                    "input": { "description": "Blocked audit", "subagent_type": "research" }
                }]
            }
        }));
        assert!(req_evs.is_empty());

        let deny_evs = parser.observe_value(&json!({
            "type": "user",
            "message": {
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": "tu-denied-agent",
                    "is_error": true,
                    "content": "Permission denied"
                }]
            }
        }));
        assert_eq!(deny_evs.len(), 1);
        match &deny_evs[0] {
            NormalizedProgressEvent::Subagent {
                child_id,
                status,
                child_started,
                ..
            } => {
                assert_eq!(child_id, "tu-denied-agent");
                assert_eq!(*status, SubagentState::Declined);
                assert!(!child_started);
            }
            NormalizedProgressEvent::TodoList { .. }
            | NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent")
            }
        }
    }

    #[test]
    fn codex_wait_failure_and_declined_spawn_never_promote_child_state() {
        let mut parser = LiveProgressParser::new(StreamDialect::CodexJsonl);
        let wait_fail = parser.observe_value(&json!({
            "type": "item.completed",
            "item": {
                "id": "wait-1",
                "type": "collab_agent_tool_call",
                "tool": "wait",
                "status": "failed",
                "receiver_thread_ids": ["child-wait-1"]
            }
        }));
        assert!(wait_fail.is_empty());

        let declined_spawn = parser.observe_value(&json!({
            "type": "item.completed",
            "item": {
                "id": "spawn-declined",
                "type": "collab_agent_tool_call",
                "tool": "spawn_agent",
                "status": "declined",
                "receiver_thread_ids": ["child-declined-1"]
            }
        }));
        assert_eq!(declined_spawn.len(), 1);
        match &declined_spawn[0] {
            NormalizedProgressEvent::Subagent {
                child_id,
                status,
                child_started,
                ..
            } => {
                assert_eq!(child_id, "child-declined-1");
                assert_eq!(*status, SubagentState::Declined);
                assert!(!child_started);
            }
            NormalizedProgressEvent::TodoList { .. }
            | NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent")
            }
        }

        let denied_state = parser.observe_value(&json!({
            "type": "item.completed",
            "item": {
                "id": "spawn-denied-state",
                "type": "collab_agent_tool_call",
                "tool": "spawn_agent",
                "status": "completed",
                "receiver_thread_ids": ["child-denied-2"],
                "agents_states": {
                    "child-denied-2": { "status": "denied" }
                }
            }
        }));
        assert_eq!(denied_state.len(), 1);
        match &denied_state[0] {
            NormalizedProgressEvent::Subagent {
                status,
                child_started,
                ..
            } => {
                assert_eq!(*status, SubagentState::Declined);
                assert!(!child_started);
            }
            NormalizedProgressEvent::TodoList { .. }
            | NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent")
            }
        }
    }

    #[test]
    fn codex_exec_team_closes_at_turn_end_and_is_completed_only_with_full_proof() {
        let spawn = |child: &str| json!({"type": "item.completed", "item": {"id": child, "type": "collab_tool_call", "tool": "spawn_agent", "receiver_thread_ids": [child], "agents_states": {}, "status": "completed"}});
        let notice = |id: Value, kind: &str| json!({"type": "item.completed", "item": {"id": id, "type": "sub_agent_activity", "kind": kind}});
        let tool = |tool: &str, status: &str| json!({"type": "item.completed", "item": {"id": "call", "type": "collab_tool_call", "tool": tool, "receiver_thread_ids": [], "agents_states": {}, "status": status}});
        let completed = SubagentState::Completed;
        let unconfirmed = SubagentState::Unconfirmed;
        for (extra, turn_end, expected) in [
            (tool("wait", "completed"), "turn.completed", completed),
            (notice(json!("n2"), "completed"), "turn.failed", completed),
            (
                notice(json!("n3"), "completed"),
                "turn.completed",
                unconfirmed,
            ),
            (
                notice(json!("n3"), "interacted"),
                "turn.completed",
                unconfirmed,
            ),
            (notice(json!("n3"), "failed"), "turn.completed", unconfirmed),
            (notice(Value::Null, "completed"), "turn.failed", unconfirmed),
            (
                tool("spawn_agent", "completed"),
                "turn.completed",
                unconfirmed,
            ),
            (tool("spawn_agent", "failed"), "turn.completed", unconfirmed),
            (
                tool("close_agent", "completed"),
                "turn.completed",
                unconfirmed,
            ),
        ] {
            let mut parser = LiveProgressParser::new(StreamDialect::CodexJsonl);
            let mut statuses = |value: &Value| -> Vec<(String, SubagentState)> {
                parser
                    .observe_value(value)
                    .into_iter()
                    .filter_map(|event| match event {
                        NormalizedProgressEvent::Subagent {
                            child_id, status, ..
                        } => Some((child_id, status)),
                        NormalizedProgressEvent::TodoList { .. }
                        | NormalizedProgressEvent::TodoPlanChange(_)
                        | NormalizedProgressEvent::ToolCall(_) => None,
                    })
                    .collect()
            };
            for child in ["alpha", "beta"] {
                assert_eq!(
                    statuses(&spawn(child)),
                    [(child.to_string(), SubagentState::Working)]
                );
            }
            for running in [
                notice(json!("n1"), "completed"),
                notice(json!("n2"), "completed"),
                extra.clone(),
            ] {
                assert_eq!(statuses(&running), [], "{running}");
            }
            assert_eq!(
                statuses(&json!({"type": turn_end})),
                ["alpha", "beta"].map(|child| (child.to_string(), expected)),
                "{extra} {turn_end}"
            );
        }
    }

    #[test]
    fn claude_batched_tool_results_do_not_bleed_top_level_tool_use_result_across_children() {
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let _ = parser.observe_value(&json!({
            "type": "assistant",
            "message": {
                "content": [
                    {
                        "type": "tool_use",
                        "id": "tu-batch-a",
                        "name": "Agent",
                        "input": { "description": "Child A" }
                    },
                    {
                        "type": "tool_use",
                        "id": "tu-batch-b",
                        "name": "Agent",
                        "input": { "description": "Child B" }
                    }
                ]
            }
        }));
        let evs = parser.observe_value(&json!({
            "type": "user",
            "message": {
                "content": [
                    {
                        "type": "tool_result",
                        "tool_use_id": "tu-batch-a",
                        "is_error": false,
                        "content": "A done"
                    },
                    {
                        "type": "tool_result",
                        "tool_use_id": "tu-batch-b",
                        "is_error": false,
                        "content": "B done"
                    }
                ]
            },
            "tool_use_result": {
                "agentId": "shared-alias-should-not-bleed",
                "totalTokens": 999
            }
        }));
        assert_eq!(evs.len(), 2);
        for ev in &evs {
            match ev {
                NormalizedProgressEvent::Subagent { stats, .. } => {
                    assert!(stats.is_none());
                }
                NormalizedProgressEvent::TodoList { .. }
                | NormalizedProgressEvent::TodoPlanChange(_)
                | NormalizedProgressEvent::ToolCall(_) => {
                    panic!("expected subagent")
                }
            }
        }
        let late = parser.observe_value(&json!({
            "type": "system",
            "subtype": "task_notification",
            "task_id": "shared-alias-should-not-bleed",
            "status": "completed",
            "summary": "should not resolve"
        }));
        assert!(late.is_empty());

        let mut parser_keyed = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let _ = parser_keyed.observe_value(&json!({
            "type": "assistant",
            "message": {
                "content": [
                    { "type": "tool_use", "id": "tu-k-a", "name": "Agent", "input": { "description": "A" } },
                    { "type": "tool_use", "id": "tu-k-b", "name": "Agent", "input": { "description": "B" } }
                ]
            }
        }));
        let keyed_evs = parser_keyed.observe_value(&json!({
            "type": "user",
            "message": {
                "content": [
                    { "type": "tool_result", "tool_use_id": "tu-k-a", "is_error": false, "content": "A done" },
                    { "type": "tool_result", "tool_use_id": "tu-k-b", "is_error": false, "content": "B done" }
                ]
            },
            "tool_use_result": {
                "tu-k-a": { "totalTokens": 111 },
                "tu-k-b": { "totalTokens": 222 }
            }
        }));
        assert_eq!(keyed_evs.len(), 2);
        match (&keyed_evs[0], &keyed_evs[1]) {
            (
                NormalizedProgressEvent::Subagent {
                    child_id: id_a,
                    stats: stats_a,
                    ..
                },
                NormalizedProgressEvent::Subagent {
                    child_id: id_b,
                    stats: stats_b,
                    ..
                },
            ) => {
                assert_eq!(id_a, "tu-k-a");
                assert_eq!(stats_a.as_ref().and_then(|s| s.total_tokens), Some(111));
                assert_eq!(id_b, "tu-k-b");
                assert_eq!(stats_b.as_ref().and_then(|s| s.total_tokens), Some(222));
            }
            _ => panic!("expected two subagents"),
        }
    }

    #[test]
    fn claude_async_launched_agent_starts_on_launch_and_completes_on_task_notification() {
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let req = parser.observe_value(&json!({
            "type": "assistant",
            "message": {
                "content": [{
                    "type": "tool_use",
                    "id": "tu-bg-agent",
                    "name": "Agent",
                    "input": { "description": "Background audit", "subagent_type": "research" }
                }]
            }
        }));
        assert!(req.is_empty());

        let launched = parser.observe_value(&json!({
            "type": "user",
            "message": {
                "content": [{
                    "type": "tool_result",
                    "tool_use_id": "tu-bg-agent",
                    "is_error": false,
                    "content": "Agent launched in background"
                }]
            },
            "tool_use_result": {
                "status": "async_launched",
                "agentId": "bg-agent-77"
            }
        }));
        assert_eq!(launched.len(), 1);
        match &launched[0] {
            NormalizedProgressEvent::Subagent {
                child_id,
                status,
                child_started,
                ..
            } => {
                assert_eq!(child_id, "tu-bg-agent");
                assert_eq!(*status, SubagentState::Working);
                assert!(*child_started);
            }
            NormalizedProgressEvent::TodoList { .. }
            | NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent")
            }
        }

        let working = parser.observe_value(&json!({
            "type": "system",
            "subtype": "task_progress",
            "task_id": "bg-agent-77",
            "description": "Running Show the file and sum its numbers",
            "last_tool_name": "Bash"
        }));
        assert!(matches!(
            working.as_slice(),
            [NormalizedProgressEvent::Subagent { description, .. }]
                if description.as_deref() == Some("Background audit")
        ));

        let finished = parser.observe_value(&json!({
            "type": "system",
            "subtype": "task_notification",
            "task_id": "bg-agent-77",
            "status": "completed",
            "summary": "Background audit finished"
        }));
        assert_eq!(finished.len(), 1);
        match &finished[0] {
            NormalizedProgressEvent::Subagent {
                child_id,
                status,
                child_started,
                summary,
                ..
            } => {
                assert_eq!(child_id, "tu-bg-agent");
                assert_eq!(*status, SubagentState::Completed);
                assert!(*child_started);
                assert_eq!(summary.as_deref(), Some("Background audit finished"));
            }
            NormalizedProgressEvent::TodoList { .. }
            | NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent")
            }
        }
    }

    #[test]
    fn claude_workflow_members_appear_one_by_one_and_only_when_they_change() {
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let alpha = |state: &str| {
            json!({"type": "workflow_agent", "index": 1,
            "label": "sum:alpha.txt", "agentId": "ab46dde6120841d9f", "state": state})
        };
        let alpha_done = json!({"type": "workflow_agent", "index": 1, "label": "sum:alpha.txt",
            "agentId": "ab46dde6120841d9f", "state": "done", "tokens": 24877, "toolCalls": 3,
            "durationMs": 5057, "resultPreview": "{\"sum\":20195}"});
        let beta_queued = json!({"type": "workflow_agent", "index": 2, "label": "sum:beta.txt",
            "state": "start"});
        let beta = |state: &str| {
            json!({"type": "workflow_agent", "index": 2,
            "label": "sum:beta.txt", "agentId": "a215470abde1bc306", "state": state,
            "startedAt": 1798700000000_u64, "tokens": 22163, "toolCalls": 1})
        };
        let beta_stopped = json!({"type": "workflow_agent", "index": 2, "label": "sum:beta.txt",
            "agentId": "a215470abde1bc306", "state": "error", "tokens": 22163, "toolCalls": 1,
            "error": "Stopped because the workflow was stopped", "endedWithRun": "stopped"});
        let mut rows_after = |subtype: &str, members: serde_json::Value| {
            let record = json!({"type": "system", "subtype": subtype, "task_id": "wlqrwhhdx",
                "tool_use_id": "toolu_01PX22gTX6EE17E7wuXjp7FJ", "status": "stopped",
                "usage": {"total_tokens": 47040, "tool_uses": 4, "duration_ms": 5093},
                "workflow_progress": members});
            parser
                .observe_value(&record)
                .into_iter()
                .map(|event| {
                    let NormalizedProgressEvent::Subagent {
                        description,
                        status,
                        summary,
                        stats,
                        ..
                    } = event
                    else {
                        panic!("unexpected event: {event:?}");
                    };
                    (
                        description.unwrap_or_default().to_string(),
                        status,
                        summary.map(|text| text.to_string()),
                        stats.and_then(|stats| stats.total_tokens),
                    )
                })
                .collect::<Vec<_>>()
        };
        let row = |label: &str, status, summary: Option<&str>| {
            (label.to_string(), status, summary.map(str::to_string), None)
        };
        use SubagentState::{Cancelled, Completed, Waiting, Working};

        assert_eq!(
            rows_after("task_progress", json!([alpha("start"), beta_queued])),
            [row("sum:alpha.txt", Waiting(SubagentWait::Turn), None)]
        );
        assert_eq!(
            rows_after("task_progress", json!([alpha("start"), beta("progress")])),
            [row("sum:beta.txt", Working, None)]
        );
        assert_eq!(
            rows_after("task_progress", json!([alpha_done, beta("progress")])),
            [row("sum:alpha.txt", Completed, Some("{\"sum\":20195}"))]
        );
        assert_eq!(
            rows_after("task_notification", json!([alpha_done, beta_stopped])),
            [row(
                "sum:beta.txt",
                Cancelled,
                Some("Stopped because the workflow was stopped")
            )]
        );
        assert!(rows_after("task_progress", json!([beta("not_seen_yet")])).is_empty());

        for (team_status, unfinished) in [
            ("completed", Cancelled),
            ("failed", SubagentState::Failed),
            ("stopped", Cancelled),
        ] {
            let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
            let mut statuses_after = |record: serde_json::Value| {
                parser
                    .observe_value(&record)
                    .into_iter()
                    .map(|event| {
                        let NormalizedProgressEvent::Subagent {
                            child_id, status, ..
                        } = event
                        else {
                            panic!("unexpected event: {event:?}");
                        };
                        (child_id, status)
                    })
                    .collect::<Vec<_>>()
            };
            let progress = |team: &str, members: serde_json::Value| {
                json!({"type": "system", "subtype": "task_progress", "task_id": team,
                    "workflow_progress": members})
            };
            let member = |index: u64, agent: &str, attempt: u64, state: &str| {
                json!({"type": "workflow_agent", "index": index, "label": "sum",
                    "agentId": agent, "attempt": attempt, "state": state})
            };
            let end = json!({"type": "system", "subtype": "task_notification",
                "task_id": "team", "status": team_status});
            statuses_after(progress("other-team", json!([member(1, "d", 1, "start")])));
            statuses_after(progress(
                "team",
                json!([member(1, "a", 1, "done"), member(2, "b", 1, "progress")]),
            ));
            statuses_after(progress("team", json!([member(2, "c", 2, "start")])));
            assert_eq!(
                statuses_after(end.clone()),
                [("b".to_string(), unfinished), ("c".to_string(), unfinished)],
                "{team_status}"
            );
            assert!(statuses_after(end).is_empty());
            assert!(
                statuses_after(progress("team", json!([member(2, "b", 1, "done")]))).is_empty()
            );
        }
    }

    #[test]
    fn codex_turn_plan_updated_and_subagent_activity_normalize_cleanly() {
        let mut parser = LiveProgressParser::new(StreamDialect::CodexJsonl);
        let plan_evs = parser.observe_value(&json!({
            "method": "turn/plan/updated",
            "params": {
                "plan": [
                    { "step": "Read files", "status": "completed" },
                    { "step": "Edit parser", "status": "inProgress" },
                    { "step": "Run tests", "status": "pending" },
                    { "step": "Open PR", "status": "pending" }
                ]
            }
        }));
        let plan_todo_events: Vec<_> = plan_evs
            .iter()
            .filter(|ev| matches!(ev, NormalizedProgressEvent::TodoList { .. }))
            .collect();
        assert_eq!(plan_todo_events.len(), 1);
        assert!(plan_evs.iter().any(|ev| matches!(
            ev,
            NormalizedProgressEvent::TodoPlanChange(change)
                if change.semantics == NormalizedTodoChangeSemantics::ReplaceComplete
                    && change.complete_input
        )));
        match plan_todo_events[0] {
            NormalizedProgressEvent::TodoList { todos, status, .. } => {
                assert_eq!(*status, NormalizedItemStatus::InProgress);
                assert_eq!(todos.len(), 4);
                assert_eq!(todos[0].status, NormalizedTodoStatus::Completed);
                assert_eq!(todos[1].status, NormalizedTodoStatus::InProgress);
            }
            NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::Subagent { .. }
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected todo list")
            }
        }

        let start_evs = parser.observe_value(&json!({
            "type": "subAgentActivity.started",
            "agentThreadId": "codex-act-1",
            "description": "Search tests"
        }));
        assert_eq!(start_evs.len(), 1);
        match &start_evs[0] {
            NormalizedProgressEvent::Subagent {
                child_id,
                status,
                child_started,
                ..
            } => {
                assert_eq!(child_id, "codex-act-1");
                assert_eq!(*status, SubagentState::Working);
                assert!(*child_started);
            }
            NormalizedProgressEvent::TodoList { .. }
            | NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent")
            }
        }

        let done_evs = parser.observe_value(&json!({
            "type": "subAgentActivity.completed",
            "agentThreadId": "codex-act-1",
            "summary": "Found 3 tests"
        }));
        assert_eq!(done_evs.len(), 1);
        match &done_evs[0] {
            NormalizedProgressEvent::Subagent {
                child_id,
                status,
                child_started,
                summary,
                ..
            } => {
                assert_eq!(child_id, "codex-act-1");
                assert_eq!(*status, SubagentState::Completed);
                assert!(*child_started);
                assert_eq!(summary.as_deref(), Some("Found 3 tests"));
            }
            NormalizedProgressEvent::TodoList { .. }
            | NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent")
            }
        }
    }

    #[test]
    fn oversized_subagent_text_is_dropped_and_bounded_text_is_trimmed_and_shared() {
        let mut parser = LiveProgressParser::new(StreamDialect::CodexJsonl);
        let secret = "amber-harbor-lantern-9472";
        let big_desc = format!("{} {} {}", "d".repeat(232), secret, "x".repeat(65_536));
        let big_summary = format!("{} {} {}", "s".repeat(232), secret, "y".repeat(65_536));
        let dropped = parser.observe_value(&json!({
            "type": "item.completed",
            "item": {
                "id": "wait-big",
                "type": "collab_agent_tool_call",
                "tool": "wait",
                "status": "completed",
                "receiver_thread_ids": ["child-1", "child-2"],
                "description": big_desc,
                "summary": big_summary,
                "agents_states": {
                    "child-1": { "status": "completed" },
                    "child-2": { "status": "completed" }
                }
            }
        }));
        assert_eq!(dropped.len(), 2);
        for ev in &dropped {
            match ev {
                NormalizedProgressEvent::Subagent {
                    description,
                    summary,
                    ..
                } => {
                    assert!(description.is_none());
                    assert!(summary.is_none());
                }
                NormalizedProgressEvent::TodoList { .. }
                | NormalizedProgressEvent::TodoPlanChange(_)
                | NormalizedProgressEvent::ToolCall(_) => {
                    panic!("expected subagent")
                }
            }
        }

        let just_over_limit = "a".repeat(MAX_RAW_SUBAGENT_TEXT_CHARS + 1);
        assert!(non_empty_raw_text(&just_over_limit).is_none());

        let padded_secret = format!("{}{secret}", " ".repeat(4_089));
        let trimmed_secret = non_empty_raw_text(&padded_secret).expect("trimmed secret preserved");
        assert_eq!(trimmed_secret.as_ref(), secret);

        let shared_desc = format!(
            "{} {} {}",
            "d".repeat(232),
            secret,
            "x".repeat(MAX_RAW_SUBAGENT_TEXT_CHARS - 232 - 2 - secret.len())
        );
        let shared_summary = format!(
            "{} {} {}",
            "s".repeat(232),
            secret,
            "y".repeat(MAX_RAW_SUBAGENT_TEXT_CHARS - 232 - 2 - secret.len())
        );
        assert_eq!(shared_desc.chars().count(), MAX_RAW_SUBAGENT_TEXT_CHARS);
        assert_eq!(shared_summary.chars().count(), MAX_RAW_SUBAGENT_TEXT_CHARS);
        let events = parser.observe_value(&json!({
            "type": "item.completed",
            "item": {
                "id": "wait-bounded",
                "type": "collab_agent_tool_call",
                "tool": "wait",
                "status": "completed",
                "receiver_thread_ids": ["child-3", "child-4"],
                "description": shared_desc,
                "summary": shared_summary,
                "agents_states": {
                    "child-3": { "status": "completed" },
                    "child-4": { "status": "completed" }
                }
            }
        }));
        assert_eq!(events.len(), 2);
        let (desc_a, sum_a) = match &events[0] {
            NormalizedProgressEvent::Subagent {
                description: Some(d),
                summary: Some(s),
                ..
            } => (d, s),
            NormalizedProgressEvent::TodoList { .. }
            | NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::Subagent { .. }
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent with description and summary")
            }
        };
        let (desc_b, sum_b) = match &events[1] {
            NormalizedProgressEvent::Subagent {
                description: Some(d),
                summary: Some(s),
                ..
            } => (d, s),
            NormalizedProgressEvent::TodoList { .. }
            | NormalizedProgressEvent::TodoPlanChange(_)
            | NormalizedProgressEvent::Subagent { .. }
            | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent with description and summary")
            }
        };
        assert_eq!(desc_a.chars().count(), MAX_RAW_SUBAGENT_TEXT_CHARS);
        assert_eq!(sum_a.chars().count(), MAX_RAW_SUBAGENT_TEXT_CHARS);
        assert!(desc_a.contains(secret));
        assert!(sum_a.contains(secret));
        assert!(Arc::ptr_eq(desc_a, desc_b));
        assert!(Arc::ptr_eq(sum_a, sum_b));
    }

    fn test_envelope_ctx(op_id: &str) -> TodoEnvelopeContext<'_> {
        TodoEnvelopeContext {
            session_id: "sess-d23",
            root_thread_id: "thr-d23",
            turn_id: "turn-d23",
            attempt_id: "att-d23",
            generation: 1,
            plan_id: "plan-d23",
            source: af_protocol::session_todos::TodoPlanSource::NativeTool,
            operation_id: op_id,
            base_revision: 0,
            correlation_id: "corr-d23",
        }
    }

    #[test]
    fn v02_claude_and_codex_produce_equivalent_replace_and_clear_envelopes() {
        use af_protocol::session_todos::TodoPlanChangeSemantics;
        let items = json!([
            { "id": "a", "content": "Inspect code", "status": "completed" },
            { "id": "b", "content": "Fix parser", "status": "in_progress" },
            { "id": "c", "content": "Verify tests", "status": "pending" }
        ]);
        let codex_items = json!([
            { "id": "a", "step": "Inspect code", "status": "completed" },
            { "id": "b", "step": "Fix parser", "status": "inProgress" },
            { "id": "c", "step": "Verify tests", "status": "pending" }
        ]);

        let mut claude = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let (_, req_changes) = claude.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-eq-1",
                "name": "TodoWrite",
                "input": { "todos": items }
            }] }
        }));
        assert!(req_changes.is_empty());
        let (_, claude_changes) = claude.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-eq-1",
                "is_error": false,
                "content": "ok"
            }] },
            "tool_use_result": { "seq": 12 }
        }));

        let mut codex = LiveProgressParser::new(StreamDialect::CodexJsonl);
        let (_, codex_changes) = codex.observe_value_with_plan_changes(&json!({
            "method": "turn/plan/updated",
            "params": { "seq": 12, "plan": codex_items }
        }));

        assert_eq!(claude_changes.len(), 1);
        assert_eq!(codex_changes.len(), 1);
        let claude_env = claude_changes[0]
            .to_envelope(&test_envelope_ctx("op-eq-1"))
            .expect("claude replace envelope");
        let codex_env = codex_changes[0]
            .to_envelope(&test_envelope_ctx("op-eq-1"))
            .expect("codex replace envelope");
        assert_eq!(
            claude_env.semantics,
            TodoPlanChangeSemantics::ReplaceComplete
        );
        assert_eq!(claude_env.semantics, codex_env.semantics);
        assert!(claude_env.complete_input);
        assert!(codex_env.complete_input);
        assert_eq!(claude_env.entries, codex_env.entries);
        assert_eq!(claude_env.source_cursor.as_deref(), Some("12"));
        assert_eq!(codex_env.source_cursor.as_deref(), Some("12"));

        let (_, _) = claude.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-clear-1",
                "name": "TodoWrite",
                "input": { "todos": [] }
            }] }
        }));
        let (_, claude_clear) = claude.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-clear-1",
                "is_error": false,
                "content": "cleared"
            }] }
        }));
        let (_, codex_clear) = codex.observe_value_with_plan_changes(&json!({
            "type": "turn.plan.updated",
            "plan": []
        }));

        let c_env = claude_clear[0]
            .to_envelope(&test_envelope_ctx("op-clear-1"))
            .expect("claude clear envelope");
        let x_env = codex_clear[0]
            .to_envelope(&test_envelope_ctx("op-clear-1"))
            .expect("codex clear envelope");
        assert_eq!(c_env.semantics, TodoPlanChangeSemantics::Clear);
        assert_eq!(x_env.semantics, TodoPlanChangeSemantics::Clear);
        assert!(c_env.entries.is_empty());
        assert!(x_env.entries.is_empty());
        assert!(c_env.complete_input && x_env.complete_input);
    }

    #[test]
    fn v02_claude_task_create_update_and_delete_emit_confirmed_patch_envelopes() {
        use af_protocol::session_todos::{TodoPlanChangeSemantics, TodoStepStatus};
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-c1",
                "name": "TaskCreate",
                "input": { "subject": "Draft spec", "status": "pending" }
            }] }
        }));
        let (_, create_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-c1",
                "is_error": false,
                "content": "Task #42 created"
            }] }
        }));
        assert_eq!(create_changes.len(), 1);
        let create_env = create_changes[0]
            .to_envelope(&test_envelope_ctx("op-patch-create"))
            .expect("create patch");
        assert_eq!(create_env.semantics, TodoPlanChangeSemantics::Patch);
        assert!(!create_env.complete_input);
        assert_eq!(create_env.entries.len(), 1);
        assert_eq!(create_env.entries[0].entry_id, "42");
        assert_eq!(create_env.entries[0].status, TodoStepStatus::Pending);

        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-u1",
                "name": "TaskUpdate",
                "input": { "taskId": "42", "status": "in_progress" }
            }] }
        }));
        let (_, update_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-u1",
                "is_error": false,
                "content": "updated"
            }] }
        }));
        let update_env = update_changes[0]
            .to_envelope(&test_envelope_ctx("op-patch-update"))
            .expect("update patch");
        assert_eq!(update_env.semantics, TodoPlanChangeSemantics::Patch);
        assert_eq!(update_env.entries[0].entry_id, "42");
        assert_eq!(update_env.entries[0].status, TodoStepStatus::InProgress);

        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-d-err",
                "name": "TaskUpdate",
                "input": { "taskId": "42", "status": "deleted" }
            }] }
        }));
        let (err_evs, err_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-d-err",
                "is_error": true,
                "content": "denied"
            }] }
        }));
        assert!(err_evs.is_empty());
        assert!(err_changes.is_empty());

        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-d-ok",
                "name": "TaskUpdate",
                "input": { "taskId": "42", "status": "deleted" }
            }] }
        }));
        let (_, del_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-d-ok",
                "is_error": false,
                "content": "deleted"
            }] }
        }));
        let del_env = del_changes[0]
            .to_envelope(&test_envelope_ctx("op-patch-del"))
            .expect("delete patch");
        assert_eq!(del_env.semantics, TodoPlanChangeSemantics::Patch);
        assert!(del_env.entries.is_empty());
        assert_eq!(del_env.remove, vec!["42".to_string()]);
    }

    #[test]
    fn v09_missing_malformed_truncated_and_failed_inputs_never_clear_or_replace() {
        let mut claude = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let (_, missing_claude) = claude.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-miss",
                "name": "TodoWrite",
                "input": {}
            }] }
        }));
        assert!(missing_claude.is_empty());
        let (_, missing_res) = claude.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-miss",
                "is_error": false,
                "content": "ok"
            }] }
        }));
        assert!(missing_res.is_empty());

        let _ = claude.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-mal",
                "name": "TodoWrite",
                "input": { "todos": [123, { "status": "pending" }, { "content": "Valid", "status": 99 }] }
            }] }
        }));
        let (_, malformed_changes) = claude.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-mal",
                "is_error": false,
                "content": "ok"
            }] }
        }));
        assert_eq!(malformed_changes.len(), 1);
        assert!(!malformed_changes[0].complete_input);
        assert!(!malformed_changes[0].explicit_empty);
        assert_eq!(malformed_changes[0].malformed_count, 3);
        assert_eq!(
            malformed_changes[0].semantics,
            NormalizedTodoChangeSemantics::IncompleteSnapshot
        );
        assert_eq!(
            malformed_changes[0].to_envelope(&test_envelope_ctx("op-mal")),
            Err(TodoEnvelopeError::IncompleteSnapshot)
        );

        let oversized: Vec<Value> = (0..260)
            .map(|i| json!({ "content": format!("Step {i}"), "status": "pending" }))
            .collect();
        let mut codex = LiveProgressParser::new(StreamDialect::CodexJsonl);
        let (_, truncated_changes) = codex.observe_value_with_plan_changes(&json!({
            "method": "turn/plan/updated",
            "params": { "plan": oversized }
        }));
        assert_eq!(truncated_changes.len(), 1);
        assert_eq!(truncated_changes[0].entries.len(), MAX_TODO_ENTRIES);
        assert_eq!(truncated_changes[0].truncated_count, 4);
        assert!(!truncated_changes[0].complete_input);
        assert!(!truncated_changes[0].explicit_empty);
        assert_eq!(
            truncated_changes[0].semantics,
            NormalizedTodoChangeSemantics::IncompleteSnapshot
        );
        assert_eq!(
            truncated_changes[0].to_envelope(&test_envelope_ctx("op-trunc")),
            Err(TodoEnvelopeError::IncompleteSnapshot)
        );

        let (_, missing_codex) = codex.observe_value_with_plan_changes(&json!({
            "method": "turn/plan/updated",
            "params": {}
        }));
        assert!(missing_codex.is_empty());

        let (_, failed_codex_item) = codex.observe_value_with_plan_changes(&json!({
            "type": "item.completed",
            "item": {
                "id": "todo-fail-1",
                "type": "todo_list",
                "status": "failed",
                "items": []
            }
        }));
        assert_eq!(failed_codex_item.len(), 1);
        assert!(!failed_codex_item[0].confirmed);
        assert_eq!(
            failed_codex_item[0].to_envelope(&test_envelope_ctx("op-fail")),
            Err(TodoEnvelopeError::Unconfirmed)
        );
    }

    #[test]
    fn v09_sensitive_tokens_in_native_ids_text_and_cursor_are_redacted_and_aliased() {
        let secret_id = ["ghp", "_0123456789abcdef0123456789abcdef0123"].concat();
        let secret_text_tok = ["sk-", "ant-api03-abcdefghijklmnopqrstuvwxyz012345"].concat();
        let secret_cursor = ["ghp", "_fedcba9876543210fedcba9876543210fedc"].concat();

        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-sec-c",
                "name": "TaskCreate",
                "input": { "subject": format!("Rotate key {secret_text_tok}") }
            }] }
        }));
        let (_, create_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-sec-c",
                "is_error": false,
                "content": "created"
            }] },
            "tool_use_result": { "taskId": secret_id, "sourceCursor": secret_cursor }
        }));
        let create_env = create_changes[0]
            .to_envelope(&test_envelope_ctx("op-sec-c"))
            .expect("redacted create envelope");
        let aliased_id = create_env.entries[0].entry_id.clone();
        assert!(aliased_id.starts_with("redacted-"));
        assert!(!aliased_id.contains(&secret_id));
        assert!(!create_env.entries[0].text.contains(&secret_text_tok));
        assert!(
            create_env
                .source_cursor
                .as_deref()
                .is_some_and(|c| c.starts_with("redacted-") && !c.contains(&secret_cursor))
        );

        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-sec-d",
                "name": "TaskUpdate",
                "input": { "taskId": secret_id, "status": "deleted" }
            }] }
        }));
        let (_, del_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-sec-d",
                "is_error": false,
                "content": "deleted"
            }] }
        }));
        let del_env = del_changes[0]
            .to_envelope(&test_envelope_ctx("op-sec-d"))
            .expect("redacted delete envelope");
        assert_eq!(del_env.remove, vec![aliased_id]);
    }

    #[test]
    fn r2_claude_failed_tool_use_result_status_drops_todo_mutation() {
        for status in [
            "failed",
            "error",
            "rejected",
            "declined",
            "cancelled",
            "stopped",
            "aborted",
        ] {
            let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
            let _ = parser.observe_value_with_plan_changes(&json!({
                "type": "assistant",
                "message": { "content": [{
                    "type": "tool_use",
                    "id": "tu-fail-status",
                    "name": "TodoWrite",
                    "input": { "todos": [] }
                }] }
            }));
            let (evs, changes) = parser.observe_value_with_plan_changes(&json!({
                "type": "user",
                "message": { "content": [{
                    "type": "tool_result",
                    "tool_use_id": "tu-fail-status",
                    "is_error": false,
                    "content": "failed"
                }] },
                "tool_use_result": { "status": status }
            }));
            assert!(evs.is_empty(), "{status}");
            assert!(changes.is_empty(), "{status}");
        }
    }

    #[test]
    fn r2_claude_first_seen_task_update_with_title_persists_for_later_status_update() {
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-first-upd",
                "name": "TaskUpdate",
                "input": { "taskId": "77", "subject": "Late discovered task", "status": "in_progress" }
            }] }
        }));
        let (first_evs, first_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-first-upd",
                "is_error": false,
                "content": "updated"
            }] }
        }));
        assert!(first_evs.is_empty());
        assert_eq!(first_changes.len(), 1);
        assert_eq!(first_changes[0].entries[0].id.as_deref(), Some("77"));

        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-second-upd",
                "name": "TaskUpdate",
                "input": { "taskId": "77", "status": "completed" }
            }] }
        }));
        let (second_evs, second_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-second-upd",
                "is_error": false,
                "content": "updated"
            }] }
        }));
        assert_eq!(second_evs.len(), 1);
        assert_eq!(second_changes.len(), 1);
        assert_eq!(second_changes[0].entries[0].id.as_deref(), Some("77"));
        assert_eq!(
            second_changes[0].entries[0].status,
            NormalizedTodoStatus::Completed
        );
        assert_eq!(second_changes[0].entries[0].text, "Late discovered task");
    }

    #[test]
    fn r2_claude_incomplete_todo_write_preserves_prior_claude_todos() {
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-seed",
                "name": "TodoWrite",
                "input": { "todos": [{ "id": "keep-1", "content": "Kept step", "status": "pending" }] }
            }] }
        }));
        let (_, seed_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-seed",
                "is_error": false,
                "content": "ok"
            }] }
        }));
        assert_eq!(seed_changes[0].entries.len(), 1);

        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-bad",
                "name": "TodoWrite",
                "input": { "todos": [123, { "content": "Partial", "status": "pending" }] }
            }] }
        }));
        let (bad_evs, bad_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-bad",
                "is_error": false,
                "content": "ok"
            }] }
        }));
        assert!(bad_evs.is_empty());
        assert_eq!(bad_changes.len(), 1);
        assert_eq!(
            bad_changes[0].semantics,
            NormalizedTodoChangeSemantics::IncompleteSnapshot
        );

        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-after",
                "name": "TaskUpdate",
                "input": { "taskId": "keep-1", "status": "completed" }
            }] }
        }));
        let (after_evs, after_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-after",
                "is_error": false,
                "content": "ok"
            }] }
        }));
        assert_eq!(after_evs.len(), 1);
        assert_eq!(after_changes.len(), 1);
        assert_eq!(after_changes[0].entries[0].id.as_deref(), Some("keep-1"));
        assert_eq!(
            after_changes[0].entries[0].status,
            NormalizedTodoStatus::Completed
        );
    }

    #[test]
    fn r2_over_length_ids_and_cursors_hash_without_prefix_collisions() {
        let prefix = "x".repeat(MAX_TODO_ID_CHARS + 20);
        let id_a = format!("{prefix}-alpha");
        let id_b = format!("{prefix}-beta");
        let alias_a = sanitize_todo_native_id(&id_a).expect("alias a");
        let alias_b = sanitize_todo_native_id(&id_b).expect("alias b");
        assert!(alias_a.starts_with("alias-"));
        assert!(alias_b.starts_with("alias-"));
        assert_ne!(alias_a, alias_b);
        assert_eq!(
            sanitize_todo_native_id(&id_a).as_deref(),
            Some(alias_a.as_str())
        );
        assert!(alias_a.chars().count() <= MAX_TODO_ID_CHARS);

        let cur_prefix = "c".repeat(SESSION_TODO_MAX_CURSOR_CHARS + 20);
        let cur_a = format!("{cur_prefix}-1");
        let cur_b = format!("{cur_prefix}-2");
        let cur_alias_a = sanitize_todo_source_cursor(&cur_a).expect("cur alias a");
        let cur_alias_b = sanitize_todo_source_cursor(&cur_b).expect("cur alias b");
        assert!(cur_alias_a.starts_with("alias-"));
        assert_ne!(cur_alias_a, cur_alias_b);
        assert!(cur_alias_a.chars().count() <= SESSION_TODO_MAX_CURSOR_CHARS);
    }

    #[test]
    fn r2_to_envelope_assigns_collision_free_ids_for_mixed_and_duplicate_inputs() {
        let change = NormalizedTodoPlanChange::from_snapshot_batch(
            None,
            NormalizedItemStatus::InProgress,
            ParsedTodoBatch {
                todos: vec![
                    NormalizedTodoEntry {
                        id: Some("step-1".to_string()),
                        text: "Explicit step-1".to_string(),
                        status: NormalizedTodoStatus::Completed,
                    },
                    NormalizedTodoEntry {
                        id: None,
                        text: "Synthetic one".to_string(),
                        status: NormalizedTodoStatus::InProgress,
                    },
                    NormalizedTodoEntry {
                        id: Some("a".to_string()),
                        text: "Dup a first".to_string(),
                        status: NormalizedTodoStatus::Pending,
                    },
                    NormalizedTodoEntry {
                        id: Some("a-1".to_string()),
                        text: "Explicit a-1".to_string(),
                        status: NormalizedTodoStatus::Pending,
                    },
                    NormalizedTodoEntry {
                        id: Some("a".to_string()),
                        text: "Dup a second".to_string(),
                        status: NormalizedTodoStatus::Pending,
                    },
                    NormalizedTodoEntry {
                        id: None,
                        text: "Synthetic two".to_string(),
                        status: NormalizedTodoStatus::Pending,
                    },
                ],
                complete_input: true,
                truncated_count: 0,
                skipped_count: 0,
                malformed_count: 0,
                explicit_empty: false,
                raw_count: 6,
            },
            true,
            None,
        );
        let env = change
            .to_envelope(&test_envelope_ctx("op-unique-ids"))
            .expect("collision-free envelope");
        let ids: Vec<&str> = env.entries.iter().map(|e| e.entry_id.as_str()).collect();
        assert_eq!(ids, vec!["step-1", "step-2", "a", "a-1", "a-2", "step-5"]);
    }

    #[test]
    fn r3_single_tool_result_resolves_keyed_map_and_array_before_fallback() {
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-seed",
                "name": "TodoWrite",
                "input": { "todos": [{ "id": "keep-1", "content": "Keep", "status": "pending" }] }
            }] }
        }));
        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-seed",
                "is_error": false,
                "content": "ok"
            }] }
        }));

        for (tu_id, tool_use_result) in [
            ("tu-1", json!({ "tu-1": { "status": "failed" } })),
            (
                "tu-2",
                json!([{ "tool_use_id": "tu-2", "status": "REJECTED" }]),
            ),
        ] {
            let _ = parser.observe_value_with_plan_changes(&json!({
                "type": "assistant",
                "message": { "content": [{
                    "type": "tool_use",
                    "id": tu_id,
                    "name": "TodoWrite",
                    "input": { "todos": [] }
                }] }
            }));
            let (evs, changes) = parser.observe_value_with_plan_changes(&json!({
                "type": "user",
                "message": { "content": [{
                    "type": "tool_result",
                    "tool_use_id": tu_id,
                    "is_error": false,
                    "content": "failed"
                }] },
                "tool_use_result": tool_use_result
            }));
            assert!(evs.is_empty(), "{tu_id}");
            assert!(changes.is_empty(), "{tu_id}");
        }

        assert_eq!(parser.claude_todos.len(), 1);
        assert_eq!(parser.claude_todos[0].id.as_deref(), Some("keep-1"));
    }

    #[test]
    fn r3_single_tool_result_rejects_mismatched_tool_use_id() {
        let block = json!({ "type": "tool_result", "tool_use_id": "tu-1", "content": "ok" });
        for mismatched in [
            json!({ "tool_use_id": "tu-2", "taskId": "existing" }),
            json!({ "toolUseId": "tu-2", "taskId": "existing" }),
            json!({ "tool_use_id": 123, "taskId": "existing" }),
        ] {
            assert!(
                resolve_tool_use_result(Some(&mismatched), &block, "tu-1", 1).is_none(),
                "{mismatched}"
            );
        }
        let numeric_id_payload = json!({ "tool_use_id": 123, "taskId": "existing" });
        let numeric_req_block =
            json!({ "type": "tool_result", "tool_use_id": "123", "content": "ok" });
        assert!(
            resolve_tool_use_result(Some(&numeric_id_payload), &numeric_req_block, "123", 1)
                .is_none()
        );
        let matching = json!({ "tool_use_id": "tu-1", "taskId": "matched" });
        assert_eq!(
            resolve_tool_use_result(Some(&matching), &block, "tu-1", 1),
            Some(&matching)
        );

        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-seed-existing",
                "name": "TodoWrite",
                "input": { "todos": [{ "id": "existing", "content": "Original task", "status": "pending" }] }
            }] }
        }));
        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-seed-existing",
                "is_error": false,
                "content": "ok"
            }] }
        }));

        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-1",
                "name": "TaskCreate",
                "input": { "subject": "New task", "status": "pending" }
            }] }
        }));
        let (_, changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-1",
                "is_error": false,
                "content": "created"
            }] },
            "tool_use_result": { "tool_use_id": "tu-2", "taskId": "existing" }
        }));

        assert_eq!(changes.len(), 1);
        assert_ne!(changes[0].entries[0].id.as_deref(), Some("existing"));
        let existing = parser
            .claude_todos
            .iter()
            .find(|item| item.id.as_deref() == Some("existing"))
            .expect("existing task retained");
        assert_eq!(existing.text, "Original task");
        assert_eq!(parser.claude_todos.len(), 2);
    }

    #[test]
    fn r3_generated_aliases_are_domain_separated_and_idempotent_in_to_envelope() {
        let long_raw = format!("{}-end", "x".repeat(MAX_TODO_ID_CHARS + 16));
        let long_alias = sanitize_todo_native_id(&long_raw).expect("long alias");
        assert!(long_alias.starts_with("alias-"));

        let long_cursor_raw = format!("{}-end", "c".repeat(SESSION_TODO_MAX_CURSOR_CHARS + 16));
        let long_cursor_alias =
            sanitize_todo_source_cursor(&long_cursor_raw).expect("long cursor alias");
        assert!(long_cursor_alias.starts_with("alias-"));

        let secret_raw = ["ghp", "_0123456789abcdef0123456789abcdef0123"].concat();
        let secret_alias = sanitize_todo_native_id(&secret_raw).expect("secret alias");
        assert!(secret_alias.starts_with("redacted-"));
        let secret_cursor_alias =
            sanitize_todo_source_cursor(&secret_raw).expect("secret cursor alias");
        assert!(secret_cursor_alias.starts_with("redacted-"));

        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let mut created_ids = Vec::new();
        for (tu_id, raw_id, subject, raw_cursor) in [
            (
                "tu-long",
                long_raw.as_str(),
                "Long task",
                long_cursor_raw.as_str(),
            ),
            (
                "tu-lit-long",
                long_alias.as_str(),
                "Literal alias task",
                long_cursor_alias.as_str(),
            ),
            (
                "tu-sec",
                secret_raw.as_str(),
                "Secret task",
                secret_raw.as_str(),
            ),
            (
                "tu-lit-sec",
                secret_alias.as_str(),
                "Literal redacted task",
                secret_cursor_alias.as_str(),
            ),
        ] {
            let _ = parser.observe_value_with_plan_changes(&json!({
                "type": "assistant",
                "message": { "content": [{
                    "type": "tool_use",
                    "id": tu_id,
                    "name": "TaskCreate",
                    "input": { "subject": subject }
                }] }
            }));
            let (_, changes) = parser.observe_value_with_plan_changes(&json!({
                "type": "user",
                "message": { "content": [{
                    "type": "tool_result",
                    "tool_use_id": tu_id,
                    "is_error": false,
                    "content": "created"
                }] },
                "tool_use_result": { "taskId": raw_id, "sourceCursor": raw_cursor }
            }));
            assert_eq!(changes.len(), 1);
            let env_once = changes[0]
                .to_envelope(&test_envelope_ctx(tu_id))
                .expect("first envelope");
            let env_twice = changes[0]
                .to_envelope(&test_envelope_ctx(tu_id))
                .expect("second envelope");
            assert_eq!(env_once, env_twice);
            let id = env_once.entries[0].entry_id.clone();
            let cur = env_once.source_cursor.clone().expect("cursor");
            created_ids.push((id, cur));
        }

        assert_eq!(created_ids[0].0, long_alias);
        assert_eq!(created_ids[0].1, long_cursor_alias);
        assert!(created_ids[0].1.chars().count() <= SESSION_TODO_MAX_CURSOR_CHARS);
        assert!(created_ids[1].1.chars().count() <= SESSION_TODO_MAX_CURSOR_CHARS);
        assert_ne!(created_ids[0].0, created_ids[1].0);
        assert_ne!(created_ids[0].1, created_ids[1].1);
        assert_eq!(created_ids[2].0, secret_alias);
        assert_eq!(created_ids[2].1, secret_cursor_alias);
        assert_ne!(created_ids[2].0, created_ids[3].0);
        assert_ne!(created_ids[2].1, created_ids[3].1);
        assert_eq!(parser.claude_todos.len(), 4);

        let _ = parser.observe_value_with_plan_changes(&json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "tu-upd-lit",
                "name": "TaskUpdate",
                "input": { "taskId": long_alias, "status": "completed" }
            }] }
        }));
        let (_, upd_changes) = parser.observe_value_with_plan_changes(&json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "tu-upd-lit",
                "is_error": false,
                "content": "updated"
            }] }
        }));
        assert_eq!(upd_changes.len(), 1);
        assert_eq!(
            upd_changes[0].entries[0].id.as_deref(),
            Some(created_ids[1].0.as_str())
        );
        let long_entry = parser
            .claude_todos
            .iter()
            .find(|e| e.id.as_deref() == Some(long_alias.as_str()))
            .expect("long task untouched");
        assert_eq!(long_entry.status, NormalizedTodoStatus::Pending);
        let persisted = parse_persisted_todo_entries(&json!({
            "todos": parser.claude_todos.iter().map(NormalizedTodoEntry::to_wire_json).collect::<Vec<_>>()
        }));
        assert_eq!(persisted, parser.claude_todos);

        let mut ambient_parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let started = ambient_parser.observe_value(&json!({
            "type": "system",
            "subtype": "task_started",
            "task_id": "amb-task-1",
            "task_type": "local_agent",
            "ambient": true
        }));
        let notified = ambient_parser.observe_value(&json!({
            "type": "system",
            "subtype": "task_notification",
            "task_id": "amb-task-1",
            "task_type": "local_agent",
            "status": "completed"
        }));
        assert!(
            started.is_empty(),
            "ambient start must be ignored: {started:?}"
        );
        assert!(
            notified.is_empty(),
            "follow-up notification omitting ambient must also be ignored: {notified:?}"
        );
    }
}
