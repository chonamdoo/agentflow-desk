use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::types::{ServerErrorInfo, Session};

/// Conversation thread inside a session (`GET /api/sessions/:id/snapshot`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    pub session_id: String,
    #[serde(default)]
    pub parent_thread_id: Option<String>,
    #[serde(default)]
    pub parent_item_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub agent_type: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

/// Lifecycle status of a turn (`TurnStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnStatus {
    Running,
    Queued,
    Completed,
    Failed,
    Interrupted,
    #[serde(other)]
    Unknown,
}

/// Turn projection inside a session snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub id: String,
    pub thread_id: String,
    pub session_id: String,
    pub status: TurnStatus,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub row_id: Option<u64>,
    #[serde(default)]
    pub completed_at: Option<String>,
    #[serde(default)]
    pub error: Option<ServerErrorInfo>,
    #[serde(default)]
    pub fork_point: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

/// Lifecycle status of a transcript item (`ItemStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    InProgress,
    Completed,
    Failed,
    Declined,
    Cancelled,
    #[serde(other)]
    Unknown,
}

/// User message input payload inside `UserMessageItem`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptUserInput {
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<Value>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub origin: Option<String>,
}

/// Bounded preview of a tool call's output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOutput {
    pub text: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub artifact_id: Option<String>,
}

/// Tool call variant category (`ToolKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Command,
    FileEdit,
    FileRead,
    Search,
    Web,
    Mcp,
    Browser,
    Other,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SideChatDelivery {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
}

impl SideChatDelivery {
    pub fn display_title(&self) -> String {
        if let Some(title) = self.title.as_deref().map(str::trim)
            && !title.is_empty()
        {
            return title.to_string();
        }
        self.session_id.chars().take(8).collect()
    }
}

pub fn strip_side_chat_header(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("[From side chat ") else {
        return text;
    };
    let Some(end) = rest.find(']') else {
        return text;
    };
    if rest[..end].contains('\n') {
        return text;
    }
    let after = &rest[end + 1..];
    for sep in ["\r\n\r\n", "\r\n\n", "\n\r\n", "\n\n"] {
        if let Some(stripped) = after.strip_prefix(sep) {
            return stripped;
        }
    }
    text
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserMessageFields {
    pub id: String,
    pub status: ItemStatus,
    pub input: TranscriptUserInput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_chat_delivery: Option<SideChatDelivery>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextItemFields {
    pub id: String,
    pub status: ItemStatus,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantMessageFields {
    pub id: String,
    pub status: ItemStatus,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_evidence: Option<std::sync::Arc<crate::file_evidence::FileEvidence>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub genui_blocks: Vec<crate::inline_genui::InlineGenUiBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasoningItemFields {
    pub id: String,
    pub status: ItemStatus,
    pub text: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub redacted: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallItemFields {
    pub id: String,
    pub status: ItemStatus,
    pub tool_name: String,
    pub tool_kind: ToolKind,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub input: Option<Value>,
    #[serde(default)]
    pub output: Option<ToolOutput>,
    #[serde(default)]
    pub error: Option<ServerErrorInfo>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub server: Option<String>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub changes: Option<Vec<Value>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorItemFields {
    pub id: String,
    pub status: ItemStatus,
    pub error: ServerErrorInfo,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub file_evidence: Option<std::sync::Arc<crate::file_evidence::FileEvidence>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentStats {
    #[serde(default)]
    pub total_tokens: Option<u64>,
    #[serde(default, alias = "toolCalls")]
    pub tool_uses: Option<u64>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentItemFields {
    pub id: String,
    pub status: ItemStatus,
    pub child_thread_id: String,
    #[serde(default)]
    pub agent_type: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub stats: Option<SubagentStats>,
    #[serde(default, skip_serializing)]
    pub controllable: Option<bool>,
    #[serde(default, skip_serializing)]
    pub control_id: Option<String>,
    #[serde(default)]
    pub unconfirmed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoticeItemFields {
    pub id: String,
    pub status: ItemStatus,
    pub level: String,
    #[serde(default)]
    pub code: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

pub const MAX_FOLLOWUP_SUGGESTIONS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowupSuggestion {
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFollowups {
    pub item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    pub suggestions: Vec<FollowupSuggestion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserQuestionItemFields {
    pub id: String,
    pub status: ItemStatus,
    pub request_id: String,
    #[serde(default)]
    pub questions: Vec<crate::session_question::UserQuestionPrompt>,
    #[serde(default)]
    pub answers: Option<std::collections::BTreeMap<String, Vec<String>>>,
    #[serde(default)]
    pub decided_by: Option<String>,
    #[serde(default)]
    pub deferred: Option<bool>,
    #[serde(default)]
    pub mcp_server: Option<String>,
}

/// Resilient transcript item representation with `Other(Value)` fallback for unknown item kinds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Item {
    UserMessage(UserMessageFields),
    AssistantMessage(AssistantMessageFields),
    Reasoning(ReasoningItemFields),
    ToolCall(Box<ToolCallItemFields>),
    Plan(TextItemFields),
    Error(ErrorItemFields),
    Notice(NoticeItemFields),
    Other(#[serde(serialize_with = "serialize_other_item")] Value),
}

fn serialize_other_item<S: serde::Serializer>(
    value: &Value,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if let Some(record) = value.as_object()
        && record
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("subagent"))
    {
        let mut filtered = record.clone();
        for name in [
            "controlId",
            "control_id",
            "controllable",
            "controlSessionId",
            "control_session_id",
        ] {
            filtered.remove(name);
        }
        filtered.serialize(serializer)
    } else {
        value.serialize(serializer)
    }
}

impl Item {
    /// Returns the item id if present.
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::UserMessage(v) => Some(&v.id),
            Self::AssistantMessage(v) => Some(&v.id),
            Self::Plan(v) => Some(&v.id),
            Self::Reasoning(v) => Some(&v.id),
            Self::ToolCall(v) => Some(&v.id),
            Self::Error(v) => Some(&v.id),
            Self::Notice(v) => Some(&v.id),
            Self::Other(val) => val.get("id").and_then(Value::as_str),
        }
    }

    /// Returns the item lifecycle status if known.
    pub fn status(&self) -> Option<ItemStatus> {
        match self {
            Self::UserMessage(v) => Some(v.status),
            Self::AssistantMessage(v) => Some(v.status),
            Self::Plan(v) => Some(v.status),
            Self::Reasoning(v) => Some(v.status),
            Self::ToolCall(v) => Some(v.status),
            Self::Error(v) => Some(v.status),
            Self::Notice(v) => Some(v.status),
            Self::Other(val) => val
                .get("status")
                .cloned()
                .and_then(|s| serde_json::from_value(s).ok()),
        }
    }

    pub fn kind_name(&self) -> &str {
        match self {
            Self::UserMessage(_) => "user_message",
            Self::AssistantMessage(_) => "assistant_message",
            Self::Reasoning(_) => "reasoning",
            Self::ToolCall(_) => "tool_call",
            Self::Plan(_) => "plan",
            Self::Error(_) => "error",
            Self::Notice(_) => "notice",
            Self::Other(val) => val.get("kind").and_then(Value::as_str).unwrap_or("unknown"),
        }
    }

    pub fn as_subagent(&self) -> Option<SubagentItemFields> {
        let Self::Other(val) = self else {
            return None;
        };
        if !val
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| k.eq_ignore_ascii_case("subagent"))
        {
            return None;
        }
        let parsed: SubagentItemFields = serde_json::from_value(val.clone()).ok()?;
        if parsed.id.trim().is_empty() || parsed.child_thread_id.trim().is_empty() {
            return None;
        }
        Some(parsed)
    }

    pub fn as_user_question(&self) -> Option<UserQuestionItemFields> {
        let Self::Other(val) = self else {
            return None;
        };
        if !val
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| k.eq_ignore_ascii_case("user_question"))
        {
            return None;
        }
        let parsed: UserQuestionItemFields = serde_json::from_value(val.clone()).ok()?;
        if parsed.id.trim().is_empty() || parsed.request_id.trim().is_empty() {
            return None;
        }
        Some(parsed)
    }

    pub fn as_followups(&self) -> Option<Vec<FollowupSuggestion>> {
        let Self::Other(val) = self else {
            return None;
        };
        if !val
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| k.eq_ignore_ascii_case("followups"))
        {
            return None;
        }
        let raw = val.get("suggestions")?.as_array()?;
        let mut out = Vec::new();
        for entry in raw {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let Some(prompt) = obj
                .get("prompt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let label = obj
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            out.push(FollowupSuggestion {
                prompt: prompt.to_owned(),
                label,
            });
            if out.len() >= MAX_FOLLOWUP_SUGGESTIONS {
                break;
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

impl<'de> Deserialize<'de> for Item {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let kind = value.get("kind").and_then(Value::as_str).unwrap_or("");
        let parsed = match kind {
            "user_message" => serde_json::from_value::<UserMessageFields>(value.clone())
                .ok()
                .map(Self::UserMessage),
            "assistant_message" => TextItemFields::deserialize(&value).ok().map(|fields| {
                Self::AssistantMessage(AssistantMessageFields {
                    id: fields.id,
                    status: fields.status,
                    text: fields.text,
                    file_evidence: crate::file_evidence::FileEvidence::from_item(&value),
                    genui_blocks: crate::inline_genui::InlineGenUiBlock::list_from_item(&value),
                })
            }),
            "reasoning" => serde_json::from_value::<ReasoningItemFields>(value.clone())
                .ok()
                .map(Self::Reasoning),
            "tool_call" => serde_json::from_value::<ToolCallItemFields>(value.clone())
                .ok()
                .map(|fields| Self::ToolCall(Box::new(fields))),
            "plan" => serde_json::from_value::<TextItemFields>(value.clone())
                .ok()
                .map(Self::Plan),
            "error" => ErrorItemFields::deserialize(&value).ok().map(|mut error| {
                error.file_evidence = crate::file_evidence::FileEvidence::from_item(&value);
                Self::Error(error)
            }),
            "notice" => serde_json::from_value::<NoticeItemFields>(value.clone())
                .ok()
                .map(Self::Notice),
            _ => None,
        };
        Ok(parsed.unwrap_or(Self::Other(value)))
    }
}

/// Ordered item record inside a session snapshot (`ItemRecord`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRecord {
    pub session_id: String,
    pub thread_id: String,
    pub turn_id: String,
    pub position: u64,
    pub item: Item,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

fn default_work_item_revision() -> i64 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItemDoneReport {
    pub evidence: String,
    pub reported_at: String,
}

/// Persistent work-item ledger entry attached to a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItem {
    pub id: String,
    pub session_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    pub origin_turn_seq: i64,
    pub title: String,
    #[serde(default)]
    pub verbatim_constraint: Option<String>,
    pub status: String,
    #[serde(default)]
    pub evidence_ref: Option<String>,
    #[serde(default)]
    pub done_report: Option<SessionWorkItemDoneReport>,
    #[serde(default = "default_work_item_revision")]
    pub revision: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItemHistoryEntry {
    pub id: i64,
    pub session_id: String,
    pub work_item_id: String,
    pub revision: i64,
    pub action: String,
    pub actor: String,
    #[serde(default)]
    pub from_status: Option<String>,
    pub to_status: String,
    pub title: String,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub verbatim_constraint: Option<String>,
    #[serde(default)]
    pub evidence_ref: Option<String>,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItemHistoryResponse {
    pub history: Vec<SessionWorkItemHistoryEntry>,
}

impl SessionWorkItem {
    /// Returns true while the work item remains unfinished (`open`, `in_progress`, or `blocked`).
    pub fn is_open(&self) -> bool {
        matches!(self.status.as_str(), "open" | "in_progress" | "blocked")
    }
}

/// Response payload from `GET /api/sessions/:id/work-items` or `PATCH /api/sessions/:id/work-items/:item_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItemsResponse {
    pub work_items: Vec<SessionWorkItem>,
    #[serde(default)]
    pub seq: Option<u64>,
}

/// Response payload from `GET /api/sessions/:id/snapshot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub seq: u64,
    pub session: Session,
    #[serde(default)]
    pub project_archived: bool,
    #[serde(default)]
    pub threads: Vec<Thread>,
    #[serde(default)]
    pub turns: Vec<Turn>,
    #[serde(default)]
    pub items: Vec<ItemRecord>,
    #[serde(default)]
    pub work_items: Vec<SessionWorkItem>,
    #[serde(default)]
    pub earlier_turns: u64,
    #[serde(default)]
    pub has_more_turns: Option<bool>,
    #[serde(default)]
    pub focused: Option<Value>,
}

/// How `POST /api/sessions/:id/messages` handles an active turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhenBusy {
    Queue,
    Steer,
    Reject,
}

/// Delivery outcome returned by `POST /api/sessions/:id/messages`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendMessageStatus {
    #[serde(alias = "running")]
    Sent,
    Queued,
    Steered,
    #[serde(other)]
    Unknown,
}

/// Response from `POST /api/sessions/:id/messages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageResponse {
    pub status: SendMessageStatus,
    #[serde(default)]
    pub queued_message_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub duplicate: bool,
}

impl SendMessageResponse {
    pub fn is_accepted_delivery(&self) -> bool {
        self.duplicate
            || matches!(
                self.status,
                SendMessageStatus::Sent | SendMessageStatus::Steered | SendMessageStatus::Queued
            )
    }
}

pub fn new_review_client_message_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();

    let mut h1 = RandomState::new().build_hasher();
    h1.write_u128(nanos);
    h1.write_u32(pid);
    h1.write_u64(seq);
    let hi = h1.finish();

    let mut h2 = RandomState::new().build_hasher();
    h2.write_u64(hi);
    h2.write_u64(seq.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let lo = h2.finish();

    let a = (hi >> 32) as u32;
    let b = (hi >> 16) as u16;
    let c = ((hi as u16) & 0x0fff) | 0x4000;
    let d = (((lo >> 48) as u16) & 0x3fff) | 0x8000;
    let e = lo & 0x0000_ffff_ffff_ffff;
    format!("review-{a:08x}-{b:04x}-{c:04x}-{d:04x}-{e:012x}")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedMessageRecord {
    pub id: String,
    pub session_id: String,
    #[serde(default)]
    pub input: Value,
    #[serde(default)]
    pub sender: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

impl QueuedMessageRecord {
    pub fn text(&self) -> &str {
        self.input.get("text").and_then(Value::as_str).unwrap_or("")
    }

    pub fn is_editable(&self) -> bool {
        self.editable.unwrap_or(true)
    }

    pub fn is_held(&self) -> bool {
        self.state
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("held"))
    }

    pub fn has_attachments(&self) -> bool {
        self.input
            .get("attachments")
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
    }

    pub fn attachment_names(&self) -> Vec<String> {
        self.input
            .get("attachments")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        item.get("name")
                            .or_else(|| item.get("filename"))
                            .and_then(Value::as_str)
                            .or_else(|| {
                                item.get("path")
                                    .and_then(Value::as_str)
                                    .and_then(|p| p.rsplit(['/', '\\']).next())
                            })
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn client_message_id(&self) -> Option<&str> {
        self.input
            .get("clientMessageId")
            .or_else(|| self.input.get("client_message_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedMessagesResponse {
    #[serde(default)]
    pub messages: Vec<QueuedMessageRecord>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditQueuedMessageResponse {
    #[serde(default)]
    pub messages: Vec<QueuedMessageRecord>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteQueuedMessageResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub messages: Vec<QueuedMessageRecord>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendNowQueuedMessageResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub sent: Option<QueuedMessageRecord>,
    #[serde(default)]
    pub messages: Vec<QueuedMessageRecord>,
}

pub fn latest_followups_from_snapshot(snap: &SessionSnapshot) -> Option<SessionFollowups> {
    let root_thread_id = snap
        .session
        .root_thread_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .or_else(|| {
            snap.threads
                .iter()
                .find(|t| t.session_id == snap.session.id && t.parent_thread_id.is_none())
                .map(|t| t.id.as_str())
        })?;
    let last_turn = snap
        .turns
        .iter()
        .rev()
        .find(|t| t.session_id == snap.session.id && t.thread_id == root_thread_id)?;
    if last_turn.status != TurnStatus::Completed {
        return None;
    }
    let mut records: Vec<&ItemRecord> = snap
        .items
        .iter()
        .filter(|rec| {
            rec.session_id == snap.session.id
                && rec.thread_id == root_thread_id
                && rec.turn_id == last_turn.id
        })
        .collect();
    records.sort_by_key(|rec| rec.position);
    let mut latest: Option<SessionFollowups> = None;
    for rec in records {
        let kind = rec.item.kind_name();
        if kind.eq_ignore_ascii_case("user_message") {
            latest = None;
            continue;
        }
        if let Some(suggestions) = rec.item.as_followups() {
            let item_id = rec
                .item
                .id()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{}-followups-{}", last_turn.id, rec.position));
            latest = Some(SessionFollowups {
                item_id,
                turn_id: Some(last_turn.id.clone()),
                suggestions,
            });
        }
    }
    latest
}

#[cfg(test)]
mod tests {
    use super::{
        FollowupSuggestion, ItemRecord, SessionSnapshot, Thread, Turn, TurnStatus,
        latest_followups_from_snapshot,
    };
    use serde_json::json;

    #[test]
    fn session_snapshot_deserializes_project_archived_with_false_default() {
        let legacy: SessionSnapshot = serde_json::from_value(json!({
            "seq": 1,
            "session": {
                "id": "s-legacy",
                "provider": "claude",
                "status": "idle"
            }
        }))
        .expect("deserialize legacy snapshot without projectArchived");
        assert!(!legacy.project_archived);

        let archived: SessionSnapshot = serde_json::from_value(json!({
            "seq": 2,
            "projectArchived": true,
            "session": {
                "id": "s-proj-archived",
                "provider": "claude",
                "status": "idle"
            }
        }))
        .expect("deserialize snapshot with projectArchived=true");
        assert!(archived.project_archived);
    }

    fn make_followup_snapshot(turn_status: TurnStatus, items: Vec<ItemRecord>) -> SessionSnapshot {
        let session = serde_json::from_value(json!({
            "id": "s-1",
            "provider": "claude",
            "status": "idle",
            "rootThreadId": "th-root"
        }))
        .expect("session");
        SessionSnapshot {
            seq: 10,
            session,
            project_archived: false,
            threads: vec![Thread {
                id: "th-root".into(),
                session_id: "s-1".into(),
                parent_thread_id: None,
                parent_item_id: None,
                title: None,
                agent_type: None,
                created_at: String::new(),
            }],
            turns: vec![Turn {
                id: "turn-1".into(),
                thread_id: "th-root".into(),
                session_id: "s-1".into(),
                status: turn_status,
                started_at: String::new(),
                row_id: None,
                completed_at: None,
                error: None,
                fork_point: None,
                kind: None,
            }],
            items,
            work_items: Vec::new(),
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        }
    }

    fn make_item(turn_id: &str, thread_id: &str, pos: u64, value: serde_json::Value) -> ItemRecord {
        ItemRecord {
            session_id: "s-1".into(),
            thread_id: thread_id.into(),
            turn_id: turn_id.into(),
            position: pos,
            item: serde_json::from_value(value).expect("item"),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn latest_followups_caps_at_four_trims_and_preserves_order() {
        let snap = make_followup_snapshot(
            TurnStatus::Completed,
            vec![make_item(
                "turn-1",
                "th-root",
                2,
                json!({
                    "id": "fu-1",
                    "kind": "followups",
                    "status": "completed",
                    "suggestions": [
                        { "prompt": "   " },
                        { "prompt": "첫 추천", "label": " 1번 " },
                        { "prompt": "둘째 추천", "label": "   " },
                        { "prompt": "셋째 추천" },
                        { "prompt": "넷째 추천" },
                        { "prompt": "다섯째 제외" }
                    ]
                }),
            )],
        );
        let parsed = latest_followups_from_snapshot(&snap).expect("followups");
        assert_eq!(parsed.item_id, "fu-1");
        assert_eq!(parsed.turn_id.as_deref(), Some("turn-1"));
        assert_eq!(
            parsed.suggestions,
            vec![
                FollowupSuggestion {
                    prompt: "첫 추천".into(),
                    label: Some("1번".into()),
                },
                FollowupSuggestion {
                    prompt: "둘째 추천".into(),
                    label: None,
                },
                FollowupSuggestion {
                    prompt: "셋째 추천".into(),
                    label: None,
                },
                FollowupSuggestion {
                    prompt: "넷째 추천".into(),
                    label: None,
                },
            ]
        );
    }

    #[test]
    fn latest_followups_hides_for_running_turn_subthread_and_following_message() {
        let running = make_followup_snapshot(
            TurnStatus::Running,
            vec![make_item(
                "turn-1",
                "th-root",
                1,
                json!({
                    "id": "fu-run",
                    "kind": "followups",
                    "suggestions": [{ "prompt": "실행 중 숨김" }]
                }),
            )],
        );
        assert!(latest_followups_from_snapshot(&running).is_none());

        let child_only = make_followup_snapshot(
            TurnStatus::Completed,
            vec![make_item(
                "turn-1",
                "th-child",
                1,
                json!({
                    "id": "fu-child",
                    "kind": "followups",
                    "suggestions": [{ "prompt": "서브스레드 숨김" }]
                }),
            )],
        );
        assert!(latest_followups_from_snapshot(&child_only).is_none());

        let kept_after_assistant = make_followup_snapshot(
            TurnStatus::Completed,
            vec![
                make_item(
                    "turn-1",
                    "th-root",
                    1,
                    json!({
                        "id": "fu-keep",
                        "kind": "followups",
                        "suggestions": [{ "prompt": "유지될 추천" }]
                    }),
                ),
                make_item(
                    "turn-1",
                    "th-root",
                    2,
                    json!({
                        "id": "m-assistant",
                        "kind": "assistant_message",
                        "status": "completed",
                        "text": "닫는 답변"
                    }),
                ),
                make_item(
                    "turn-1",
                    "th-root",
                    3,
                    json!({
                        "id": "m-agent",
                        "kind": "agent_message",
                        "status": "completed",
                        "text": "보조 답변"
                    }),
                ),
            ],
        );
        assert_eq!(
            latest_followups_from_snapshot(&kept_after_assistant).map(|f| f.item_id),
            Some("fu-keep".into())
        );

        let superseded_by_user = make_followup_snapshot(
            TurnStatus::Completed,
            vec![
                make_item(
                    "turn-1",
                    "th-root",
                    1,
                    json!({
                        "id": "fu-old",
                        "kind": "followups",
                        "suggestions": [{ "prompt": "이전 추천" }]
                    }),
                ),
                make_item(
                    "turn-1",
                    "th-root",
                    2,
                    json!({
                        "id": "m-user-after",
                        "kind": "user_message",
                        "status": "completed",
                        "input": { "text": "후속 질문" }
                    }),
                ),
            ],
        );
        assert!(latest_followups_from_snapshot(&superseded_by_user).is_none());

        let mut superseded_by_new_turn = make_followup_snapshot(
            TurnStatus::Completed,
            vec![make_item(
                "turn-1",
                "th-root",
                1,
                json!({
                    "id": "fu-turn-1",
                    "kind": "followups",
                    "suggestions": [{ "prompt": "옛 턴 추천" }]
                }),
            )],
        );
        superseded_by_new_turn.turns.push(Turn {
            id: "turn-2".into(),
            thread_id: "th-root".into(),
            session_id: "s-1".into(),
            status: TurnStatus::Completed,
            started_at: String::new(),
            row_id: None,
            completed_at: None,
            error: None,
            fork_point: None,
            kind: None,
        });
        assert!(latest_followups_from_snapshot(&superseded_by_new_turn).is_none());
    }

    #[test]
    fn queued_message_record_parses_held_state_attachments_and_client_message_id() {
        let held: super::QueuedMessageRecord = serde_json::from_value(json!({
            "id": "q-held",
            "sessionId": "s-1",
            "state": "held",
            "input": {
                "text": "",
                "clientMessageId": "cid-held-1",
                "attachments": [
                    { "name": "spec.pdf" },
                    { "path": "/tmp/diagram.png" }
                ]
            }
        }))
        .expect("parse held queued message");
        assert!(held.is_held());
        assert!(held.has_attachments());
        assert_eq!(held.attachment_names(), vec!["spec.pdf", "diagram.png"]);
        assert_eq!(held.client_message_id(), Some("cid-held-1"));

        let normal: super::QueuedMessageRecord = serde_json::from_value(json!({
            "id": "q-normal",
            "sessionId": "s-1",
            "input": { "text": "hello" }
        }))
        .expect("parse normal queued message");
        assert!(!normal.is_held());
        assert!(!normal.has_attachments());
        assert!(normal.attachment_names().is_empty());
        assert_eq!(normal.client_message_id(), None);
    }

    #[test]
    fn side_chat_delivery_round_trips_and_strips_header_prefix() {
        let parsed: super::UserMessageFields = serde_json::from_value(json!({
            "id": "u-sc-1",
            "status": "completed",
            "input": { "text": "[From side chat 1a2b3c4d]\n\n핵심 결론만 전달합니다." },
            "sideChatDelivery": {
                "sessionId": "1a2b3c4d-side-9999",
                "title": "Plan talk",
                "turnId": "turn-42"
            }
        }))
        .expect("parse side chat delivery user message");
        let delivery = parsed.side_chat_delivery.as_ref().expect("delivery meta");
        assert_eq!(delivery.session_id, "1a2b3c4d-side-9999");
        assert_eq!(delivery.turn_id.as_deref(), Some("turn-42"));
        assert_eq!(delivery.display_title(), "Plan talk");
        assert_eq!(
            super::strip_side_chat_header(&parsed.input.text),
            "핵심 결론만 전달합니다."
        );
        assert_eq!(
            super::strip_side_chat_header("[From side chat 12345678]\r\n\r\nCRLF body"),
            "CRLF body"
        );
        assert_eq!(
            super::strip_side_chat_header("[From side chat 12345678]\r\n\nMixed A"),
            "Mixed A"
        );
        assert_eq!(
            super::strip_side_chat_header("[From side chat 12345678]\n\r\nMixed B"),
            "Mixed B"
        );
        assert_eq!(super::strip_side_chat_header("plain text"), "plain text");
        let fallback = super::SideChatDelivery {
            session_id: "abcdef1234567890".to_string(),
            title: Some("   ".to_string()),
            turn_id: None,
        };
        assert_eq!(fallback.display_title(), "abcdef12");
    }
}
