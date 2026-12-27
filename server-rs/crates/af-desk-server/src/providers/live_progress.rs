use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use af_desk_db::truncate_utf8_chars;
use af_redact::{redact_sensitive_text_untruncated, strip_untrusted_control_and_bidi_chars};
use serde_json::{Map, Value, json};

use crate::providers::StreamDialect;

use super::stream_tool_calls::StreamToolCalls;
use super::tool_calls::NormalizedToolCall;

const MAX_ID_CHARS: usize = 200;
const MAX_TODO_ID_CHARS: usize = 128;
const MAX_TODO_TEXT_CHARS: usize = 280;
const MAX_AGENT_TYPE_CHARS: usize = 96;
const MAX_RAW_SUBAGENT_TEXT_CHARS: usize = 4_096;
const MAX_TODO_ENTRIES: usize = 256;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NormalizedProgressEvent {
    TodoList {
        provider_item_id: Option<String>,
        status: NormalizedItemStatus,
        todos: Vec<NormalizedTodoEntry>,
    },
    Subagent {
        child_id: String,
        parent_child_id: Option<String>,
        status: NormalizedItemStatus,
        child_started: bool,
        agent_type: Option<String>,
        description: Option<Arc<str>>,
        summary: Option<Arc<str>>,
        stats: Option<NormalizedSubagentStats>,
        claude_stop_task_id: Option<String>,
    },
    ToolCall(Box<NormalizedToolCall>),
}

enum PendingClaudeTodoOp {
    Replace(Vec<NormalizedTodoEntry>),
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

#[derive(Debug, Clone, Default)]
struct TrackedClaudeSubagent {
    parent_child_id: Option<String>,
    agent_type: Option<String>,
    description: Option<Arc<str>>,
    started: bool,
}

pub struct LiveProgressParser {
    dialect: StreamDialect,
    pending_claude_todos: HashMap<String, PendingClaudeTodoOp>,
    claude_todos: Vec<NormalizedTodoEntry>,
    next_claude_task_seq: u64,
    claude_subagents: HashMap<String, TrackedClaudeSubagent>,
    claude_subagent_aliases: HashMap<String, String>,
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
            pending_claude_todos: HashMap::new(),
            claude_todos: initial_todos,
            next_claude_task_seq: 1,
            claude_subagents: HashMap::new(),
            claude_subagent_aliases: HashMap::new(),
            tool_calls: StreamToolCalls::default(),
        };
        parser.bump_task_seq_past_existing();
        parser
    }

    pub fn observe_value(&mut self, val: &Value) -> Vec<NormalizedProgressEvent> {
        let mut out = Vec::new();
        self.observe_value_into(val, &mut out);
        out
    }

    fn observe_value_into(&mut self, val: &Value, out: &mut Vec<NormalizedProgressEvent>) {
        match val {
            Value::Array(items) => {
                for item in items {
                    if item.is_object() {
                        self.observe_object(item, out);
                    }
                }
            }
            Value::Object(_) => self.observe_object(val, out),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    fn observe_object(&mut self, val: &Value, out: &mut Vec<NormalizedProgressEvent>) {
        match self.dialect {
            StreamDialect::CodexJsonl => self.observe_codex(val, out),
            StreamDialect::ClaudeStreamJson => self.observe_claude(val, out),
        }
    }

    fn observe_codex(&mut self, val: &Value, out: &mut Vec<NormalizedProgressEvent>) {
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
                    .and_then(value_to_id);
                out.push(NormalizedProgressEvent::TodoList {
                    provider_item_id,
                    status: NormalizedItemStatus::InProgress,
                    todos: parse_todo_entries(arr),
                });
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
                status,
                child_started: status != NormalizedItemStatus::Declined,
                agent_type,
                description,
                summary,
                stats,
                claude_stop_task_id: None,
            });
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
                    let provider_item_id = item.get("id").and_then(value_to_id);
                    out.push(NormalizedProgressEvent::TodoList {
                        provider_item_id,
                        status,
                        todos: parse_todo_entries(arr),
                    });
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
                    let provider_item_id = item.get("id").and_then(value_to_id);
                    out.push(NormalizedProgressEvent::TodoList {
                        provider_item_id,
                        status,
                        todos: parse_todo_entries(arr),
                    });
                }
            }
            Some("collab_agent_tool_call" | "collabAgentToolCall") => {
                self.observe_codex_collab_item(item, out);
            }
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
                    status,
                    child_started: status != NormalizedItemStatus::Declined,
                    agent_type,
                    description,
                    summary,
                    stats,
                    claude_stop_task_id: None,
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
                status,
                child_started,
                agent_type,
                description,
                summary,
                stats,
                claude_stop_task_id: None,
            });
        }
    }

    fn observe_claude(&mut self, val: &Value, out: &mut Vec<NormalizedProgressEvent>) {
        match val.get("type").and_then(Value::as_str) {
            Some("assistant") => self.observe_claude_assistant(val, out),
            Some("user") => self.observe_claude_user(val, out),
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
            status: NormalizedItemStatus::InProgress,
            child_started: true,
            agent_type: tracked.agent_type.clone(),
            description: tracked.description.clone(),
            summary: None,
            stats: None,
            claude_stop_task_id: None,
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
                            PendingClaudeTodoOp::Replace(parse_todo_entries(arr)),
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
                            .and_then(value_to_id)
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
                            started: false,
                        },
                    );
                }
                _ => {
                    let parent_child_id =
                        self.resolve_claude_subagent_key(parent_tool_use_id.as_deref(), None);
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

    fn observe_claude_user(&mut self, val: &Value, out: &mut Vec<NormalizedProgressEvent>) {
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
                if !is_error {
                    self.apply_claude_todo_op(op, tool_use_result, block.get("content"), out);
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
                if let Some(agent_id) = tool_use_result.and_then(|r| {
                    r.get("agentId")
                        .or_else(|| r.get("agent_id"))
                        .or_else(|| r.get("taskId"))
                        .or_else(|| r.get("task_id"))
                        .and_then(value_to_id)
                }) {
                    self.claude_subagent_aliases
                        .insert(agent_id, child_id.clone());
                }

                let result_status = tool_use_result
                    .and_then(|r| r.get("status"))
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase());
                if !is_error && result_status.as_deref() == Some("async_launched") {
                    if let Some(tracked) = self.claude_subagents.get_mut(&child_id)
                        && !tracked.started
                    {
                        tracked.started = true;
                        out.push(NormalizedProgressEvent::Subagent {
                            child_id,
                            parent_child_id: tracked.parent_child_id.clone(),
                            status: NormalizedItemStatus::InProgress,
                            child_started: true,
                            agent_type: tracked.agent_type.clone(),
                            description: tracked.description.clone(),
                            summary: None,
                            stats: None,
                            claude_stop_task_id: None,
                        });
                    }
                    continue;
                }

                let content_text = extract_tool_result_text(block.get("content"));
                let status =
                    if is_error || matches!(result_status.as_deref(), Some("failed" | "error")) {
                        if content_text
                            .as_deref()
                            .is_some_and(looks_like_permission_denial)
                        {
                            NormalizedItemStatus::Declined
                        } else {
                            NormalizedItemStatus::Failed
                        }
                    } else if matches!(
                        result_status.as_deref(),
                        Some("stopped" | "cancelled" | "canceled" | "interrupted")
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

                let summary = tool_use_result
                    .and_then(|r| first_raw_text(r, &["summary", "message"]))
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
                    status,
                    child_started,
                    agent_type: tracked.agent_type,
                    description: tracked.description,
                    summary,
                    stats,
                    claude_stop_task_id: None,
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
        out: &mut Vec<NormalizedProgressEvent>,
    ) {
        match op {
            PendingClaudeTodoOp::Replace(todos) => {
                self.claude_todos = todos;
                self.bump_task_seq_past_existing();
            }
            PendingClaudeTodoOp::Create { text, status } => {
                let task_id = match extract_created_task_id(tool_use_result, content) {
                    Some(explicit_id) => {
                        self.bump_task_seq_past_id(&explicit_id);
                        explicit_id
                    }
                    None => self.allocate_unique_task_id(),
                };
                if let Some(existing) = self
                    .claude_todos
                    .iter_mut()
                    .find(|entry| entry.id.as_deref() == Some(task_id.as_str()))
                {
                    existing.text = text;
                    existing.status = status;
                } else if self.claude_todos.len() < MAX_TODO_ENTRIES {
                    self.claude_todos.push(NormalizedTodoEntry {
                        id: Some(task_id),
                        text,
                        status,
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
                } else if let Some(existing) = self
                    .claude_todos
                    .iter_mut()
                    .find(|entry| entry.id.as_deref() == Some(task_id.as_str()))
                {
                    if let Some(next_status) = status {
                        existing.status = next_status;
                    }
                    if let Some(next_text) = text {
                        existing.text = next_text;
                    }
                } else {
                    return;
                }
            }
        }
        out.push(NormalizedProgressEvent::TodoList {
            provider_item_id: None,
            status: NormalizedItemStatus::InProgress,
            todos: self.claude_todos.clone(),
        });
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
                        status: NormalizedItemStatus::InProgress,
                        child_started: true,
                        agent_type: tracked.agent_type.clone(),
                        description: tracked.description.clone(),
                        summary: None,
                        stats: None,
                        claude_stop_task_id,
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
                            started: true,
                        },
                    );
                    out.push(NormalizedProgressEvent::Subagent {
                        child_id,
                        parent_child_id: None,
                        status: NormalizedItemStatus::InProgress,
                        child_started: true,
                        agent_type,
                        description,
                        summary: None,
                        stats: None,
                        claude_stop_task_id,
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
                if let Some(desc) = description {
                    tracked.description = Some(desc);
                }
                let stats = val.get("usage").and_then(extract_subagent_stats);
                out.push(NormalizedProgressEvent::Subagent {
                    child_id,
                    parent_child_id: tracked.parent_child_id.clone(),
                    status: NormalizedItemStatus::InProgress,
                    child_started: true,
                    agent_type: tracked.agent_type.clone(),
                    description: tracked.description.clone(),
                    summary: None,
                    stats,
                    claude_stop_task_id: None,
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
                let summary = first_raw_text(val, &["summary", "message"]);
                let stats = val.get("usage").and_then(extract_subagent_stats);
                out.push(NormalizedProgressEvent::Subagent {
                    child_id,
                    parent_child_id: tracked.parent_child_id,
                    status,
                    child_started: true,
                    agent_type: tracked.agent_type,
                    description: tracked.description,
                    summary,
                    stats,
                    claude_stop_task_id: None,
                });
            }
            _ => {}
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
        .map(parse_todo_entries)
        .unwrap_or_default()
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
    if tool_result_count <= 1 {
        return Some(top);
    }
    match top {
        Value::Object(map) => {
            let matches_self = map
                .get("tool_use_id")
                .or_else(|| map.get("toolUseId"))
                .and_then(value_to_id)
                .is_some_and(|id| id == tool_use_id);
            if matches_self {
                return Some(top);
            }
            map.get(tool_use_id).filter(|v| v.is_object())
        }
        Value::Array(items) => items.iter().find(|entry| {
            entry
                .get("tool_use_id")
                .or_else(|| entry.get("toolUseId"))
                .and_then(value_to_id)
                .is_some_and(|id| id == tool_use_id)
        }),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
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

fn sanitize_display_text(raw: &str, max_chars: usize) -> Option<String> {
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

pub(super) fn parse_todo_entries<'a>(
    entries: impl IntoIterator<Item = &'a Value>,
) -> Vec<NormalizedTodoEntry> {
    let mut todos = Vec::new();
    for entry in entries.into_iter().take(MAX_TODO_ENTRIES) {
        let Some(text) = first_display_text(
            entry,
            &["text", "step", "content", "title", "subject"],
            MAX_TODO_TEXT_CHARS,
        ) else {
            continue;
        };
        let id = entry
            .get("id")
            .and_then(value_to_id)
            .map(|id| truncate_utf8_chars(&id, MAX_TODO_ID_CHARS).to_string());
        let status = if let Some(raw_status) = entry.get("status").and_then(Value::as_str) {
            normalize_todo_status(raw_status)
        } else if let Some(completed) = entry.get("completed").and_then(Value::as_bool) {
            if completed {
                NormalizedTodoStatus::Completed
            } else {
                NormalizedTodoStatus::Pending
            }
        } else {
            NormalizedTodoStatus::Pending
        };
        todos.push(NormalizedTodoEntry { id, text, status });
    }
    todos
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

fn map_claude_task_notification_status(raw: &str) -> Option<NormalizedItemStatus> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "completed" | "done" => Some(NormalizedItemStatus::Completed),
        "failed" | "error" => Some(NormalizedItemStatus::Failed),
        "stopped" | "cancelled" | "canceled" | "interrupted" => {
            Some(NormalizedItemStatus::Cancelled)
        }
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
            .and_then(value_to_id)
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
                .and_then(value_to_id)
        {
            return Some(id);
        }
        if let Some(idx) = text.find("Task #") {
            let digits: String = text[idx + 6..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty() {
                return Some(digits);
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
        assert_eq!(applied.len(), 1);
        match &applied[0] {
            NormalizedProgressEvent::TodoList { todos, .. } => {
                assert_eq!(todos.len(), 2);
                assert_eq!(todos[0].id.as_deref(), Some("1"));
                assert_eq!(todos[0].text, "Explicit task one");
                assert_eq!(todos[1].id.as_deref(), Some("2"));
                assert_eq!(todos[1].text, "Second task without id");
            }
            NormalizedProgressEvent::Subagent { .. } | NormalizedProgressEvent::ToolCall(_) => {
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
            assert_eq!(evs.len(), 1);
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
        assert_eq!(applied.len(), 1);
        match &applied[0] {
            NormalizedProgressEvent::TodoList { todos, .. } => {
                assert_eq!(todos.len(), 3);
                assert_eq!(todos[0].id.as_deref(), Some(max_minus_one.as_str()));
                assert_eq!(todos[1].id.as_deref(), Some(max_id.as_str()));
                assert_eq!(todos[2].id.as_deref(), Some("1"));
                assert_eq!(todos[2].text, "Follow-up without id");
            }
            NormalizedProgressEvent::Subagent { .. } | NormalizedProgressEvent::ToolCall(_) => {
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
        assert_eq!(evs.len(), 1);
        match &evs[0] {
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
            NormalizedProgressEvent::Subagent { .. } | NormalizedProgressEvent::ToolCall(_) => {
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
                assert_eq!(*status, NormalizedItemStatus::Declined);
                assert!(!child_started);
            }
            NormalizedProgressEvent::TodoList { .. } | NormalizedProgressEvent::ToolCall(_) => {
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
                assert_eq!(*status, NormalizedItemStatus::Declined);
                assert!(!child_started);
            }
            NormalizedProgressEvent::TodoList { .. } | NormalizedProgressEvent::ToolCall(_) => {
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
                assert_eq!(*status, NormalizedItemStatus::Declined);
                assert!(!child_started);
            }
            NormalizedProgressEvent::TodoList { .. } | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent")
            }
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
                NormalizedProgressEvent::TodoList { .. } | NormalizedProgressEvent::ToolCall(_) => {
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
                assert_eq!(*status, NormalizedItemStatus::InProgress);
                assert!(*child_started);
            }
            NormalizedProgressEvent::TodoList { .. } | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent")
            }
        }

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
                assert_eq!(*status, NormalizedItemStatus::Completed);
                assert!(*child_started);
                assert_eq!(summary.as_deref(), Some("Background audit finished"));
            }
            NormalizedProgressEvent::TodoList { .. } | NormalizedProgressEvent::ToolCall(_) => {
                panic!("expected subagent")
            }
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
        assert_eq!(plan_evs.len(), 1);
        match &plan_evs[0] {
            NormalizedProgressEvent::TodoList { todos, status, .. } => {
                assert_eq!(*status, NormalizedItemStatus::InProgress);
                assert_eq!(todos.len(), 4);
                assert_eq!(todos[0].status, NormalizedTodoStatus::Completed);
                assert_eq!(todos[1].status, NormalizedTodoStatus::InProgress);
            }
            NormalizedProgressEvent::Subagent { .. } | NormalizedProgressEvent::ToolCall(_) => {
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
                assert_eq!(*status, NormalizedItemStatus::InProgress);
                assert!(*child_started);
            }
            NormalizedProgressEvent::TodoList { .. } | NormalizedProgressEvent::ToolCall(_) => {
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
                assert_eq!(*status, NormalizedItemStatus::Completed);
                assert!(*child_started);
                assert_eq!(summary.as_deref(), Some("Found 3 tests"));
            }
            NormalizedProgressEvent::TodoList { .. } | NormalizedProgressEvent::ToolCall(_) => {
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
                NormalizedProgressEvent::TodoList { .. } | NormalizedProgressEvent::ToolCall(_) => {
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
            _ => panic!("expected subagent with description and summary"),
        };
        let (desc_b, sum_b) = match &events[1] {
            NormalizedProgressEvent::Subagent {
                description: Some(d),
                summary: Some(s),
                ..
            } => (d, s),
            _ => panic!("expected subagent with description and summary"),
        };
        assert_eq!(desc_a.chars().count(), MAX_RAW_SUBAGENT_TEXT_CHARS);
        assert_eq!(sum_a.chars().count(), MAX_RAW_SUBAGENT_TEXT_CHARS);
        assert!(desc_a.contains(secret));
        assert!(sum_a.contains(secret));
        assert!(Arc::ptr_eq(desc_a, desc_b));
        assert!(Arc::ptr_eq(sum_a, sum_b));
    }
}
