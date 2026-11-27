use std::collections::{HashMap, HashSet};

use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use url::Url;

use crate::a2ui::{A2UiActionPayload, validate_and_classify_a2ui_surface};
use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

/// AG-UI `ACTIVITY_SNAPSHOT.activityType` value for bot-authored GenUI blocks.
pub const GENUI_ACTIVITY_TYPE: &str = "genui";

/// Closed allowlist of the six GenUI component kinds a bot may emit.
pub const GENUI_ALLOWED_KINDS: [&str; 6] = [
    "form",
    "choice_list",
    "progress_group",
    "table",
    "preview_card",
    "toggle_group",
];

/// Authority-spoofing GenUI component kinds that must always degrade to plain text.
pub const GENUI_FORBIDDEN_KINDS: [&str; 5] = [
    "approval_button",
    "card_state_badge",
    "cost_metric",
    "gate_result",
    "authority_chrome",
];

const FORBIDDEN_LABEL_WORDS: [&str; 6] = ["approve", "allow", "confirm", "승인", "허용", "확인"];
const FORBIDDEN_TITLE_PHRASES: [&str; 2] = ["agentflow 검증 요약", "actiondescriptor"];
const SECRET_FIELD_KEYWORDS: [&str; 22] = [
    "password",
    "passcode",
    "passwd",
    "비밀번호",
    "비밀 번호",
    "암호",
    "패스워드",
    "card number",
    "card no",
    "카드번호",
    "카드 번호",
    "cvv",
    "cvc",
    "secret",
    "api key",
    "api_key",
    "api-key",
    "token",
    "private key",
    "private_key",
    "seed phrase",
    "주민등록",
];
const SECRET_FIELD_KO_CODES: [&str; 4] = ["인증번호", "인증 번호", "보안코드", "보안 코드"];
const SECRET_FIELD_SHORT_TOKENS: [&str; 3] = ["otp", "pin", "ssn"];
const DEFAULT_SUBMIT_LABEL: &str = "보내기";
const DEFAULT_FALLBACK_NOTICE: &str = "지원하지 않거나 제한된 GenUI 블록";

/// Error response sent to the model when a display GenUI block is called alongside other tools.
pub const GENUI_NOT_DRAWN_MESSAGE: &str = "Not drawn: you called this in the same step as other tools, before their results came back. Draw it now, from those results.";

/// Error response sent to the model when an interactive GenUI block is called alongside other tools.
pub const GENUI_NOT_ASKED_MESSAGE: &str = "Not asked: you called this in the same step as other tools, before their results came back. Ask it now, from those results.";

const WAITING_PLACEHOLDERS: [&str; 3] = [
    "Forwarded to client",
    "\"Forwarded to client\"",
    "{\"waiting\":true}",
];

fn default_true() -> bool {
    true
}

fn default_submitted_status() -> String {
    "submitted".to_string()
}

fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_optional_timestamp_ms<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    Ok(match raw {
        Some(Value::Number(num)) => num.as_i64(),
        Some(Value::String(text)) => text.trim().parse::<i64>().ok(),
        _ => None,
    })
}

/// Returns true when `kind` is on the forbidden authority-chrome denylist.
pub fn is_forbidden_genui_kind(kind: &str) -> bool {
    let normalized = kind.trim().to_ascii_lowercase();
    GENUI_FORBIDDEN_KINDS.contains(&normalized.as_str())
}

/// Returns true when a submit or field label mimics an approval button.
pub fn is_forbidden_submit_label(label: &str) -> bool {
    let normalized = label.trim().to_lowercase();
    FORBIDDEN_LABEL_WORDS
        .iter()
        .any(|word| normalized.contains(word))
}

/// Returns true when a block title imitates AgentFlow's app-owned verification summary.
pub fn is_forbidden_title(title: &str) -> bool {
    let normalized = title.trim().to_lowercase();
    FORBIDDEN_TITLE_PHRASES
        .iter()
        .any(|phrase| normalized.contains(phrase))
}

/// Returns true when a form field id, label, or placeholder asks for a credential or secret.
pub fn is_secret_field_hint(text: &str) -> bool {
    let normalized = text.trim().to_lowercase();
    if normalized.is_empty() {
        return false;
    }
    if SECRET_FIELD_KEYWORDS
        .iter()
        .any(|keyword| normalized.contains(keyword))
        || SECRET_FIELD_KO_CODES
            .iter()
            .any(|keyword| normalized.contains(keyword))
    {
        return true;
    }
    normalized
        .split(|ch: char| !ch.is_alphanumeric())
        .any(|token| SECRET_FIELD_SHORT_TOKENS.contains(&token))
}

/// Tool call entry within an assistant step used to guard premature GenUI rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiStepCall {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default)]
    pub result: Option<String>,
}

/// Returns true when a streaming value at `key` is unstable or half-formed and should be withheld until settled.
pub fn is_unsettled_value(key: &str, value: &Value) -> bool {
    if value.is_number() {
        return true;
    }
    let Some(text) = value.as_str() else {
        return false;
    };
    let lower_key = key.trim().to_ascii_lowercase();
    let key_is_link_or_color = lower_key.ends_with("url")
        || lower_key.ends_with("href")
        || lower_key.ends_with("src")
        || lower_key.ends_with("color")
        || lower_key.ends_with("colour");
    if key_is_link_or_color {
        return true;
    }
    let trimmed = text.trim_start();
    trimmed.starts_with('#') || trimmed.to_ascii_lowercase().starts_with("http")
}

/// Holds back a half-arrived trailing numeric, link, or hex color property while a GenUI call streams.
pub fn settled_args(args: &Value, complete: bool) -> Value {
    if complete {
        return args.clone();
    }
    let Some(path) = last_leaf_path(args) else {
        return args.clone();
    };
    if path.is_empty() {
        return args.clone();
    }
    let Some(leaf) = value_at_path(args, &path) else {
        return args.clone();
    };
    let key = path.last().map(PathSegment::as_key).unwrap_or("");
    if !is_unsettled_value(key, leaf) {
        return args.clone();
    }
    without_path(args, &path)
}

#[derive(Debug, Clone)]
enum PathSegment {
    Key(String),
    Index(usize),
}

impl PathSegment {
    fn as_key(&self) -> &str {
        match self {
            Self::Key(key) => key.as_str(),
            Self::Index(_) => "",
        }
    }
}

fn last_leaf_path(value: &Value) -> Option<Vec<PathSegment>> {
    match value {
        Value::Object(map) => {
            let (key, child) = map.iter().next_back()?;
            let mut rest = last_leaf_path(child)?;
            let mut path = Vec::with_capacity(rest.len() + 1);
            path.push(PathSegment::Key(key.clone()));
            path.append(&mut rest);
            Some(path)
        }
        Value::Array(items) => {
            let idx = items.len().checked_sub(1)?;
            let mut rest = last_leaf_path(&items[idx])?;
            let mut path = Vec::with_capacity(rest.len() + 1);
            path.push(PathSegment::Index(idx));
            path.append(&mut rest);
            Some(path)
        }
        _ => Some(Vec::new()),
    }
}

fn value_at_path<'a>(mut value: &'a Value, path: &[PathSegment]) -> Option<&'a Value> {
    for segment in path {
        value = match (value, segment) {
            (Value::Object(map), PathSegment::Key(key)) => map.get(key)?,
            (Value::Array(items), PathSegment::Index(idx)) => items.get(*idx)?,
            _ => return None,
        };
    }
    Some(value)
}

fn without_path(value: &Value, path: &[PathSegment]) -> Value {
    let Some((head, tail)) = path.split_first() else {
        return value.clone();
    };
    match (value, head) {
        (Value::Object(map), PathSegment::Key(key)) => {
            let mut next = map.clone();
            if tail.is_empty() {
                next.remove(key);
            } else if let Some(child) = next.get(key) {
                let updated = without_path(child, tail);
                next.insert(key.clone(), updated);
            }
            Value::Object(next)
        }
        (Value::Array(items), PathSegment::Index(idx)) => {
            let mut next = items.clone();
            if *idx < next.len() {
                if tail.is_empty() {
                    next.remove(*idx);
                } else {
                    next[*idx] = without_path(&next[*idx], tail);
                }
            }
            Value::Array(next)
        }
        _ => value.clone(),
    }
}

/// Returns true when `name` refers to a GenUI component or inline decision card tool.
pub fn is_genui_component_call(name: &str) -> bool {
    let normalized = name.trim().to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "genui"
            | "render_genui"
            | "askapproval"
            | "ask_approval"
            | "askchoice"
            | "ask_choice"
            | "askform"
            | "ask_form"
    ) || normalized.starts_with("draw_")
        || GENUI_ALLOWED_KINDS.contains(&normalized.as_str())
}

/// Returns true when `name` asks the person for a decision (`form`, `choice_list`, or approval card).
pub fn is_decision_genui_tool(name: &str) -> bool {
    let normalized = name.trim().to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "askapproval"
            | "ask_approval"
            | "askchoice"
            | "ask_choice"
            | "askform"
            | "ask_form"
            | "form"
            | "choice_list"
    )
}

/// Returns the model-facing error sentence for a component called in the same step as other tools.
pub fn drawn_too_early_answer(name: &str) -> &'static str {
    if is_decision_genui_tool(name) {
        GENUI_NOT_ASKED_MESSAGE
    } else {
        GENUI_NOT_DRAWN_MESSAGE
    }
}

/// Returns true when a tool result indicates the component was rejected as drawn/asked too early.
pub fn answered_too_early(content: &str) -> bool {
    let trimmed = content.trim();
    trimmed == GENUI_NOT_DRAWN_MESSAGE || trimmed == GENUI_NOT_ASKED_MESSAGE
}

/// Returns true when `result` carries a settled tool answer rather than empty or waiting transport placeholders.
pub fn is_settled_tool_result(result: Option<&str>) -> bool {
    let Some(trimmed) = result.map(str::trim) else {
        return false;
    };
    !trimmed.is_empty() && !WAITING_PLACEHOLDERS.contains(&trimmed)
}

/// Returns component call IDs that must not draw because the same step also includes unresolved non-component calls.
pub fn drawn_too_early<F>(calls: &[GenUiStepCall], is_component: F) -> HashSet<String>
where
    F: Fn(&str) -> bool,
{
    let has_unresolved_other = calls.iter().any(|call| {
        !is_component(&call.name) && !call.resolved && !is_settled_tool_result(call.result.as_deref())
    });
    if !has_unresolved_other {
        return HashSet::new();
    }
    calls
        .iter()
        .filter(|call| is_component(&call.name))
        .map(|call| call.id.clone())
        .collect()
}

/// Returns true when a component call must be omitted from the transcript while sibling tool calls remain unresolved.
pub fn left_out_of_transcript<F>(
    calls: &[GenUiStepCall],
    call: &GenUiStepCall,
    result: Option<&str>,
    is_component: F,
) -> bool
where
    F: Fn(&str) -> bool,
{
    if !is_component(&call.name) {
        return false;
    }
    if result.is_some_and(answered_too_early) {
        return true;
    }
    if is_settled_tool_result(result) {
        return false;
    }
    drawn_too_early(calls, is_component).contains(&call.id)
}

/// Evaluates whether a [`GenUiBlock`] should be suppressed while non-GenUI tool calls in the same step are unresolved.
pub fn is_block_left_out_of_transcript(
    block: &GenUiBlock,
    step_calls: &[GenUiStepCall],
    block_result: Option<&str>,
) -> bool {
    if block_result.is_some_and(answered_too_early) {
        return true;
    }
    if is_settled_tool_result(block_result) {
        return false;
    }
    if let Some(self_call) = step_calls.iter().find(|call| call.id == block.block_id) {
        return left_out_of_transcript(
            step_calls,
            self_call,
            block_result.or(self_call.result.as_deref()),
            is_genui_component_call,
        );
    }
    step_calls.iter().any(|call| {
        !is_genui_component_call(&call.name)
            && !call.resolved
            && !is_settled_tool_result(call.result.as_deref())
    })
}

/// Sanitizes a bot-requested submit label, falling back to `"보내기"` when missing or authority-like.
pub fn safe_submit_label(requested: Option<&str>) -> String {
    match requested.map(str::trim) {
        Some(label) if !label.is_empty() && !is_forbidden_submit_label(label) => label.to_string(),
        _ => DEFAULT_SUBMIT_LABEL.to_string(),
    }
}

/// Supported GenUI component kinds plus `Unsupported` for unknown or forbidden kinds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenUiKind {
    Form,
    ChoiceList,
    ProgressGroup,
    Table,
    PreviewCard,
    ToggleGroup,
    Unsupported(String),
}

impl Default for GenUiKind {
    fn default() -> Self {
        Self::Unsupported(String::new())
    }
}

impl GenUiKind {
    /// Parses a wire kind string into one of the six allowed kinds or [`Self::Unsupported`].
    pub fn from_wire(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "form" => Self::Form,
            "choice_list" => Self::ChoiceList,
            "progress_group" => Self::ProgressGroup,
            "table" => Self::Table,
            "preview_card" => Self::PreviewCard,
            "toggle_group" => Self::ToggleGroup,
            _ => Self::Unsupported(raw.trim().to_string()),
        }
    }

    /// Returns the wire kind identifier.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Form => "form",
            Self::ChoiceList => "choice_list",
            Self::ProgressGroup => "progress_group",
            Self::Table => "table",
            Self::PreviewCard => "preview_card",
            Self::ToggleGroup => "toggle_group",
            Self::Unsupported(other) => other.as_str(),
        }
    }

    /// Returns true when this kind is one of the six allowed GenUI components.
    pub fn is_allowed(&self) -> bool {
        !matches!(self, Self::Unsupported(_))
    }

    /// Returns true when this kind matches one of the five forbidden authority-chrome kinds.
    pub fn is_forbidden(&self) -> bool {
        is_forbidden_genui_kind(self.as_str())
    }
}

impl Serialize for GenUiKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for GenUiKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::from_wire(&raw))
    }
}

/// Form input field inside a `form` GenUI block.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiField {
    #[serde(default, alias = "name", deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub label: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub value: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub placeholder: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub required: bool,
}

/// Selectable option entry inside a `choice_list` GenUI block.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiOption {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, alias = "label", deserialize_with = "null_as_default")]
    pub title: String,
    #[serde(default, alias = "detail", deserialize_with = "null_as_default")]
    pub subtitle: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub selected: bool,
}

/// Progress row inside a `progress_group` GenUI block.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiProgressItem {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub label: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub detail: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub fraction: f64,
}

impl GenUiProgressItem {
    /// Converts `fraction` (0.0..=1.0) into a clamped 0..=100 percentage.
    pub fn percent(&self) -> u8 {
        if !self.fraction.is_finite() {
            return 0;
        }
        let clamped = self.fraction.clamp(0.0, 1.0);
        (clamped * 100.0).round() as u8
    }

    /// Returns true when the progress item reached 100%.
    pub fn is_done(&self) -> bool {
        self.percent() >= 100
    }
}

/// Tabular data inside a `table` GenUI block.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiTable {
    #[serde(default, deserialize_with = "null_as_default")]
    pub columns: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub rows: Vec<Vec<String>>,
}

/// Preview metadata inside a `preview_card` GenUI block.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiPreview {
    #[serde(default, deserialize_with = "null_as_default")]
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub live: bool,
}

impl GenUiPreview {
    /// Returns true when `url` is a valid `https://` or `http://` URL.
    pub fn has_safe_url(&self) -> bool {
        self.url.as_deref().is_some_and(is_safe_preview_url)
    }
}

/// Toggle entry inside a `toggle_group` GenUI block.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiToggleItem {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub label: String,
    #[serde(default, alias = "detail", deserialize_with = "null_as_default")]
    pub schedule: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub enabled: bool,
}

/// Bot-authored GenUI block returned by `GET /api/bots/:botId/genui` or WebSocket `bot.genui_block`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "GenUiBlockWire", rename_all = "camelCase")]
pub struct GenUiBlock {
    pub block_id: String,
    pub bot_id: String,
    pub run_id: Option<String>,
    pub message_id: Option<String>,
    pub activity_type: Option<String>,
    pub kind: GenUiKind,
    pub title: String,
    pub subtitle: Option<String>,
    pub submit_label: Option<String>,
    pub status: String,
    pub fallback: Option<String>,
    pub payload: Value,
    pub content: Option<Value>,
    pub created_at: Option<i64>,
    pub updated_at: Option<i64>,
    pub approval_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenUiBlockWire {
    #[serde(default, deserialize_with = "null_as_default")]
    block_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    bot_id: String,
    #[serde(default)]
    run_id: Option<String>,
    #[serde(default)]
    message_id: Option<String>,
    #[serde(default)]
    activity_type: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    component_type: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    subtitle: Option<String>,
    #[serde(default)]
    submit_label: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    status: String,
    #[serde(default)]
    fallback: Option<String>,
    #[serde(default)]
    payload: Option<Value>,
    #[serde(default)]
    content: Option<Value>,
    #[serde(default, deserialize_with = "deserialize_optional_timestamp_ms")]
    created_at: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_optional_timestamp_ms")]
    updated_at: Option<i64>,
    #[serde(default)]
    approval_id: Option<String>,
}

impl From<GenUiBlockWire> for GenUiBlock {
    fn from(wire: GenUiBlockWire) -> Self {
        let content_ref = wire.content.as_ref();
        let nested_payload = content_ref.and_then(|c| c.get("payload"));

        let raw_kind = wire
            .kind
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                wire.component_type
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| str_field(content_ref, "kind"))
            .or_else(|| str_field(content_ref, "componentType"))
            .unwrap_or("");

        let title = wire
            .title
            .filter(|s| !s.trim().is_empty())
            .or_else(|| str_field(content_ref, "title").map(str::to_string))
            .or_else(|| str_field(nested_payload, "previewTitle").map(str::to_string))
            .or_else(|| str_field(wire.payload.as_ref(), "previewTitle").map(str::to_string))
            .unwrap_or_default();

        let subtitle = wire
            .subtitle
            .filter(|s| !s.trim().is_empty())
            .or_else(|| str_field(content_ref, "subtitle").map(str::to_string))
            .or_else(|| str_field(nested_payload, "previewSubtitle").map(str::to_string));

        let submit_label = wire
            .submit_label
            .filter(|s| !s.trim().is_empty())
            .or_else(|| str_field(content_ref, "submitLabel").map(str::to_string));

        let fallback = wire
            .fallback
            .filter(|s| !s.trim().is_empty())
            .or_else(|| str_field(content_ref, "fallback").map(str::to_string))
            .or_else(|| str_field(nested_payload, "fallbackText").map(str::to_string))
            .or_else(|| str_field(wire.payload.as_ref(), "fallbackText").map(str::to_string));

        let status = if !wire.status.trim().is_empty() {
            wire.status
        } else {
            str_field(content_ref, "status")
                .unwrap_or("open")
                .to_string()
        };

        let block_id = if !wire.block_id.trim().is_empty() {
            wire.block_id
        } else {
            str_field(content_ref, "blockId")
                .unwrap_or_default()
                .to_string()
        };

        let payload = match wire.payload {
            Some(value) if !value.is_null() => value,
            _ => nested_payload
                .cloned()
                .or_else(|| wire.content.clone())
                .unwrap_or(Value::Null),
        };

        let a2ui_candidate = content_ref
            .and_then(|c| c.get("a2ui"))
            .or_else(|| {
                content_ref.filter(|c| {
                    c.get("components").is_some_and(Value::is_array)
                        || c.get("messages").is_some_and(Value::is_array)
                })
            })
            .or_else(|| {
                Some(&payload).filter(|p| {
                    p.get("components").is_some_and(Value::is_array)
                        || p.get("messages").is_some_and(Value::is_array)
                })
            });

        if let Some(a2ui_raw) = a2ui_candidate {
            match validate_and_classify_a2ui_surface(a2ui_raw) {
                Err(err) => {
                    return Self {
                        block_id,
                        bot_id: wire.bot_id,
                        run_id: wire.run_id,
                        message_id: wire.message_id,
                        activity_type: wire.activity_type,
                        kind: GenUiKind::Unsupported(err.code.as_str().to_string()),
                        title,
                        subtitle,
                        submit_label,
                        status,
                        fallback: fallback.or(Some(err.fallback_text)),
                        payload,
                        content: wire.content,
                        created_at: wire.created_at,
                        updated_at: wire.updated_at,
                        approval_id: wire.approval_id,
                    };
                }
                Ok((_, validated)) if raw_kind.trim().is_empty() => {
                    let compiled_payload = validated.to_payload_value();
                    return Self {
                        block_id,
                        bot_id: wire.bot_id,
                        run_id: wire.run_id,
                        message_id: wire.message_id,
                        activity_type: wire.activity_type,
                        kind: validated.kind,
                        title: if title.trim().is_empty() {
                            validated.title
                        } else {
                            title
                        },
                        subtitle: subtitle.or(validated.subtitle),
                        submit_label: submit_label.or(validated.submit_label),
                        status,
                        fallback: fallback.or(Some(validated.fallback)),
                        payload: compiled_payload,
                        content: wire.content,
                        created_at: wire.created_at,
                        updated_at: wire.updated_at,
                        approval_id: wire.approval_id,
                    };
                }
                Ok(_) => {}
            }
        }

        Self {
            block_id,
            bot_id: wire.bot_id,
            run_id: wire.run_id,
            message_id: wire.message_id,
            activity_type: wire.activity_type,
            kind: GenUiKind::from_wire(raw_kind),
            title,
            subtitle,
            submit_label,
            status,
            fallback,
            payload,
            content: wire.content,
            created_at: wire.created_at,
            updated_at: wire.updated_at,
            approval_id: wire.approval_id,
        }
    }
}

impl GenUiBlock {
    /// Returns true when the block is actively streaming partial arguments.
    pub fn is_streaming(&self) -> bool {
        matches!(
            self.status.trim().to_ascii_lowercase().as_str(),
            "streaming" | "in_progress" | "partial"
        )
    }

    /// Returns a copy with unsettled trailing streaming args removed when `complete` is false.
    pub fn settled(&self, complete: bool) -> Self {
        if complete {
            return self.clone();
        }
        let mut next = self.clone();
        next.payload = settled_args(&self.payload, false);
        next.content = self.content.as_ref().map(|c| settled_args(c, false));
        next
    }

    /// Extracts step-level sibling tool calls when attached to `content.stepCalls` or `payload.stepCalls`.
    pub fn step_calls(&self) -> Vec<GenUiStepCall> {
        extract_vec_field(self.content.as_ref(), "stepCalls")
            .or_else(|| extract_vec_field(Some(&self.payload), "stepCalls"))
            .unwrap_or_default()
    }

    /// Extracts an optional step result status string when attached to `content.stepResult` or `payload.stepResult`.
    pub fn step_result(&self) -> Option<&str> {
        str_field(self.content.as_ref(), "stepResult")
            .or_else(|| str_field(Some(&self.payload), "stepResult"))
            .or_else(|| str_field(self.content.as_ref(), "blockResult"))
            .or_else(|| str_field(Some(&self.payload), "blockResult"))
    }

    /// Returns true when the block passes client-side GenUI policy checks and may be rendered natively.
    pub fn is_policy_allowed(&self) -> bool {
        if !self.kind.is_allowed() || is_forbidden_genui_kind(self.kind.as_str()) {
            return false;
        }
        if is_forbidden_title(&self.title) {
            return false;
        }
        if self.kind == GenUiKind::ChoiceList {
            if is_forbidden_submit_label(&self.title) {
                return false;
            }
            let options = self.options();
            if options.is_empty() {
                return false;
            }
            for opt in &options {
                if is_forbidden_submit_label(&opt.id)
                    || is_forbidden_submit_label(&opt.title)
                    || is_forbidden_title(&opt.title)
                {
                    return false;
                }
            }
        }
        if self.kind == GenUiKind::Form {
            let fields = self.fields();
            if fields.is_empty() {
                return false;
            }
            for field in &fields {
                if is_secret_field_hint(&field.id)
                    || is_secret_field_hint(&field.label)
                    || is_secret_field_hint(&field.placeholder)
                {
                    return false;
                }
            }
        }
        true
    }

    /// Returns a policy-safe submit button label for `form` blocks.
    pub fn effective_submit_label(&self) -> String {
        safe_submit_label(self.submit_label.as_deref())
    }

    /// Returns the plain-text fallback string when a block is forbidden or unsupported.
    pub fn fallback_text(&self) -> String {
        if let Some(text) = self.fallback.as_deref().map(str::trim)
            && !text.is_empty()
        {
            return text.to_string();
        }
        if let Some(text) = str_field(Some(&self.payload), "fallbackText")
            .or_else(|| str_field(Some(&self.payload), "text"))
            .or_else(|| str_field(self.content.as_ref(), "fallback"))
        {
            return text.to_string();
        }
        if !self.title.trim().is_empty() {
            return self.title.trim().to_string();
        }
        DEFAULT_FALLBACK_NOTICE.to_string()
    }

    /// Extracts form fields from either the AG-UI top-level content or nested payload.
    pub fn fields(&self) -> Vec<GenUiField> {
        extract_vec_field(self.content.as_ref(), "fields")
            .or_else(|| extract_vec_field(Some(&self.payload), "fields"))
            .unwrap_or_default()
    }

    /// Extracts choice list options, preferring `content.options` (which includes `selected`).
    pub fn options(&self) -> Vec<GenUiOption> {
        extract_vec_field(self.content.as_ref(), "options")
            .or_else(|| extract_vec_field(Some(&self.payload), "options"))
            .or_else(|| extract_vec_field(Some(&self.payload), "items"))
            .unwrap_or_default()
    }

    /// Extracts progress items, merging `content.progress` ids with `payload.progressItems` details.
    pub fn progress_items(&self) -> Vec<GenUiProgressItem> {
        let content_items = extract_progress_array(self.content.as_ref(), "progress");
        let payload_items = extract_progress_array(Some(&self.payload), "progressItems")
            .or_else(|| extract_progress_array(Some(&self.payload), "progress"))
            .or_else(|| extract_progress_array(Some(&self.payload), "items"));

        match (content_items, payload_items) {
            (Some(mut base), Some(details)) if !base.is_empty() => {
                for (index, item) in base.iter_mut().enumerate() {
                    if let Some(detail_row) = details.get(index)
                        && item.detail.is_empty()
                        && !detail_row.detail.is_empty()
                    {
                        item.detail = detail_row.detail.clone();
                    }
                }
                base
            }
            (_, Some(items)) if !items.is_empty() => items,
            (Some(items), _) => items,
            (None, _) => Vec::new(),
        }
    }

    /// Extracts table columns and rows from server AG-UI content or nested payload.
    pub fn table(&self) -> GenUiTable {
        let columns = extract_vec_field(self.content.as_ref(), "columns")
            .filter(|cols: &Vec<String>| !cols.is_empty())
            .or_else(|| extract_vec_field(Some(&self.payload), "tableHeaders"))
            .or_else(|| extract_vec_field(Some(&self.payload), "columns"))
            .unwrap_or_default();
        let rows = extract_vec_field(self.content.as_ref(), "rows")
            .filter(|r: &Vec<Vec<String>>| !r.is_empty())
            .or_else(|| extract_vec_field(Some(&self.payload), "tableRows"))
            .or_else(|| extract_vec_field(Some(&self.payload), "rows"))
            .unwrap_or_default();
        GenUiTable { columns, rows }
    }

    /// Extracts preview card fields from `payload.preview*`, `payload.preview`, or block header.
    pub fn preview(&self) -> GenUiPreview {
        let nested_preview = self
            .payload
            .get("preview")
            .or_else(|| self.content.as_ref().and_then(|c| c.get("preview")));
        let title = str_field(Some(&self.payload), "previewTitle")
            .or_else(|| str_field(nested_preview, "title"))
            .or_else(|| str_field(Some(&self.payload), "title"))
            .map(str::to_string)
            .unwrap_or_else(|| self.title.clone());
        let subtitle = str_field(Some(&self.payload), "previewSubtitle")
            .or_else(|| str_field(nested_preview, "subtitle"))
            .or_else(|| str_field(Some(&self.payload), "description"))
            .map(str::to_string)
            .or_else(|| self.subtitle.clone());
        let url = str_field(Some(&self.payload), "previewUrl")
            .or_else(|| str_field(nested_preview, "url"))
            .or_else(|| str_field(Some(&self.payload), "url"))
            .map(str::to_string);
        let live = bool_field(Some(&self.payload), "previewLive")
            .or_else(|| bool_field(nested_preview, "live"))
            .or_else(|| bool_field(Some(&self.payload), "live"))
            .unwrap_or(false);
        GenUiPreview {
            title,
            subtitle,
            url,
            live,
        }
    }

    /// Extracts toggle items from `payload.toggles`, `content.toggles`, or `payload.items`.
    pub fn toggles(&self) -> Vec<GenUiToggleItem> {
        extract_vec_field(Some(&self.payload), "toggles")
            .filter(|items: &Vec<GenUiToggleItem>| !items.is_empty())
            .or_else(|| extract_vec_field(self.content.as_ref(), "toggles"))
            .or_else(|| extract_vec_field(Some(&self.payload), "items"))
            .unwrap_or_default()
    }

    /// Builds default field values map for a `form` block.
    pub fn default_form_values(&self) -> HashMap<String, String> {
        self.fields()
            .into_iter()
            .map(|field| (field.id, field.value))
            .collect()
    }
}

/// Response returned by `POST /api/bots/:botId/genui/:blockId/submit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiSubmitResponse {
    #[serde(default = "default_true")]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub block_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub approval_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub card_id: String,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(
        default = "default_submitted_status",
        deserialize_with = "null_as_default"
    )]
    pub status: String,
    #[serde(default)]
    pub action_class: Option<String>,
    #[serde(default)]
    pub payload_sha256: Option<String>,
    #[serde(default)]
    pub policy_epoch: Option<u64>,
    #[serde(default)]
    pub expires_at: Option<String>,
}

/// Parsed payload for a `/ws` `bot_event` frame carrying `type == "bot.genui_block"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotGenUiWsEvent {
    pub block_id: String,
    pub bot_id: String,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub status: String,
    #[serde(default)]
    pub content: Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: String,
}

impl BotGenUiWsEvent {
    /// Converts this realtime event into a [`GenUiBlock`] hydrated from its AG-UI `content`.
    pub fn to_block(&self) -> GenUiBlock {
        let wire = serde_json::json!({
            "blockId": self.block_id,
            "botId": self.bot_id,
            "runId": self.run_id,
            "status": self.status,
            "content": self.content,
            "activityType": GENUI_ACTIVITY_TYPE,
            "messageId": format!("genui:{}", self.block_id),
        });
        serde_json::from_value(wire).unwrap_or_else(|_| GenUiBlock {
            block_id: self.block_id.clone(),
            bot_id: self.bot_id.clone(),
            run_id: self.run_id.clone(),
            status: self.status.clone(),
            content: Some(self.content.clone()),
            ..Default::default()
        })
    }
}

/// Parses a `WsServerMessage::BotEvent { event }` payload when `event.type == "bot.genui_block"`.
pub fn parse_bot_genui_ws_event(event: &Value) -> Option<BotGenUiWsEvent> {
    if event.get("type").and_then(Value::as_str) != Some("bot.genui_block") {
        return None;
    }
    let source = event.get("payload").unwrap_or(event);
    let parsed: BotGenUiWsEvent = serde_json::from_value(source.clone()).ok()?;
    if parsed.bot_id.trim().is_empty() || parsed.block_id.trim().is_empty() {
        return None;
    }
    Some(parsed)
}

#[derive(Deserialize)]
struct GenUiBlocksEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    blocks: Vec<GenUiBlock>,
}

#[derive(Serialize)]
struct GenUiSubmitBody {
    values: Value,
}

#[derive(Serialize)]
struct GenUiActionSubmitBody {
    action: A2UiActionPayload,
    #[serde(skip_serializing_if = "Option::is_none")]
    values: Option<Value>,
}

impl DeskClient {
    /// Calls `GET /api/bots/:botId/genui` to list open GenUI blocks for a bot.
    pub async fn list_bot_genui(&self, bot_id: &str) -> Result<Vec<GenUiBlock>, DeskError> {
        let encoded_bot = encode_validated_segment(bot_id, "bot_id")?;
        let url = self.genui_url(&format!("api/bots/{encoded_bot}/genui"))?;
        let envelope: GenUiBlocksEnvelope = self
            .genui_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        let mut blocks = envelope.blocks;
        for block in &mut blocks {
            if block.bot_id.trim().is_empty() {
                block.bot_id = bot_id.to_string();
            }
        }
        Ok(blocks)
    }

    /// Calls `POST /api/bots/:botId/genui/:blockId/submit` to submit a GenUI form for approval.
    pub async fn submit_bot_genui(
        &self,
        bot_id: &str,
        block_id: &str,
        values: Value,
    ) -> Result<GenUiSubmitResponse, DeskError> {
        if !values.is_object() {
            return Err(DeskError::InvalidConfig(
                "GenUI submit values must be a JSON object".to_string(),
            ));
        }
        let encoded_bot = encode_validated_segment(bot_id, "bot_id")?;
        let encoded_block = encode_validated_segment(block_id, "block_id")?;
        let url = self.genui_url(&format!(
            "api/bots/{encoded_bot}/genui/{encoded_block}/submit"
        ))?;
        let body = GenUiSubmitBody { values };
        self.genui_send_json(Method::POST, url, Some(&body)).await
    }

    /// Calls `POST /api/bots/:botId/genui/:blockId/submit` using the finalized A2UI v1.0 `action` envelope.
    pub async fn submit_bot_genui_action(
        &self,
        bot_id: &str,
        block_id: &str,
        action: A2UiActionPayload,
        values: Option<Value>,
    ) -> Result<GenUiSubmitResponse, DeskError> {
        let Some(action_name) = action.resolved_name() else {
            return Err(DeskError::InvalidConfig(
                "A2UI action requires name or event.name".to_string(),
            ));
        };
        if is_forbidden_submit_label(action_name) {
            return Err(DeskError::InvalidConfig(
                "A2UI action name must not mimic an approval decision".to_string(),
            ));
        }
        if let Some(ref vals) = values
            && !vals.is_object()
        {
            return Err(DeskError::InvalidConfig(
                "GenUI submit values must be a JSON object".to_string(),
            ));
        }
        let encoded_bot = encode_validated_segment(bot_id, "bot_id")?;
        let encoded_block = encode_validated_segment(block_id, "block_id")?;
        let url = self.genui_url(&format!(
            "api/bots/{encoded_bot}/genui/{encoded_block}/submit"
        ))?;
        let body = GenUiActionSubmitBody { action, values };
        self.genui_send_json(Method::POST, url, Some(&body)).await
    }

    fn genui_url(&self, relative_path: &str) -> Result<Url, DeskError> {
        let url = self.config().http_url(relative_path)?;
        if !url.path().contains("/api/bots/") {
            return Err(DeskError::InvalidConfig(
                "resolved GenUI URL escaped /api/bots/ scope".to_string(),
            ));
        }
        Ok(url)
    }

    async fn genui_send_json<B, T>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
    ) -> Result<T, DeskError>
    where
        B: Serialize + ?Sized,
        T: DeserializeOwned,
    {
        let mut request = self.authorized_request(method, url)?;
        if let Some(payload) = body {
            request = request.json(payload);
        }
        let response = request
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }
}

fn is_safe_preview_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw.trim()) else {
        return false;
    };
    matches!(parsed.scheme(), "https" | "http")
}

fn str_field<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a str> {
    value
        .and_then(|v| v.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn bool_field(value: Option<&Value>, key: &str) -> Option<bool> {
    value.and_then(|v| v.get(key)).and_then(Value::as_bool)
}

fn extract_vec_field<T: DeserializeOwned>(value: Option<&Value>, key: &str) -> Option<Vec<T>> {
    let raw = value?.get(key)?;
    if !raw.is_array() {
        return None;
    }
    serde_json::from_value(raw.clone()).ok()
}

fn extract_progress_array(value: Option<&Value>, key: &str) -> Option<Vec<GenUiProgressItem>> {
    let items = value?.get(key)?.as_array()?;
    let mut out = Vec::with_capacity(items.len());
    for (idx, raw) in items.iter().enumerate() {
        let Some(obj) = raw.as_object() else {
            continue;
        };
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("progress-{idx}"));
        let label = obj
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let detail = obj
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let fraction = obj
            .get("fraction")
            .and_then(Value::as_f64)
            .or_else(|| {
                obj.get("percent")
                    .and_then(Value::as_f64)
                    .map(|p| p / 100.0)
            })
            .unwrap_or(0.0);
        out.push(GenUiProgressItem {
            id,
            label,
            detail,
            fraction,
        });
    }
    Some(out)
}

fn encode_validated_segment(segment: &str, name: &str) -> Result<String, DeskError> {
    let trimmed = segment.trim();
    if trimmed.is_empty() {
        return Err(DeskError::InvalidConfig(format!(
            "{name} must not be empty"
        )));
    }
    if segment == "." || segment == ".." || trimmed == "." || trimmed == ".." {
        return Err(DeskError::InvalidConfig(format!(
            "{name} must not be a relative path segment"
        )));
    }
    Ok(percent_encode_segment(segment))
}

fn percent_encode_segment(segment: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(segment.len());
    for byte in segment.as_bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if is_unreserved {
            encoded.push(*byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    encoded
}
#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn is_unsettled_value_flags_numbers_links_and_hex_colors() {
        assert!(is_unsettled_value("count", &json!(12)));
        assert!(is_unsettled_value("fraction", &json!(0.45)));
        assert!(is_unsettled_value("previewUrl", &json!("example.com")));
        assert!(is_unsettled_value("linkHref", &json!("/docs")));
        assert!(is_unsettled_value("imageSrc", &json!("asset")));
        assert!(is_unsettled_value("accentColor", &json!("red")));
        assert!(is_unsettled_value("bgColour", &json!("blue")));
        assert!(is_unsettled_value("badge", &json!("#ff0")));
        assert!(is_unsettled_value("link", &json!("https://half")));
        assert!(is_unsettled_value("link", &json!("HTTP://PART")));

        assert!(!is_unsettled_value("title", &json!("써니 베이커리")));
        assert!(!is_unsettled_value("label", &json!("진행 중")));
        assert!(!is_unsettled_value("live", &json!(true)));
        assert!(!is_unsettled_value("empty", &json!(null)));
    }

    #[test]
    fn settled_args_suppresses_trailing_unsettled_leaf_only_while_incomplete() {
        let streaming_url = json!({
            "previewTitle": "써니 베이커리",
            "previewUrl": "https://sun"
        });
        assert_eq!(
            settled_args(&streaming_url, false),
            json!({ "previewTitle": "써니 베이커리" })
        );
        assert_eq!(settled_args(&streaming_url, true), streaming_url);

        let streaming_number = json!({
            "label": "배포",
            "progress": 12
        });
        assert_eq!(
            settled_args(&streaming_number, false),
            json!({ "label": "배포" })
        );

        let streaming_nested_hex = json!({
            "items": [
                { "label": "done", "zcolor": "#112233" },
                { "label": "next", "zcolor": "#ab" }
            ]
        });
        assert_eq!(
            settled_args(&streaming_nested_hex, false),
            json!({
                "items": [
                    { "label": "done", "zcolor": "#112233" },
                    { "label": "next" }
                ]
            })
        );

        let settled_following_text = json!({
            "color": "#112233",
            "title": "완성된 제목"
        });
        assert_eq!(settled_args(&settled_following_text, false), settled_following_text);
    }

    #[test]
    fn drawn_too_early_and_left_out_of_transcript_guard_mixed_steps() {
        let search = GenUiStepCall {
            id: "call_search".to_string(),
            name: "web_search".to_string(),
            resolved: false,
            result: None,
        };
        let table = GenUiStepCall {
            id: "call_table".to_string(),
            name: "table".to_string(),
            resolved: false,
            result: None,
        };
        let form = GenUiStepCall {
            id: "call_form".to_string(),
            name: "askForm".to_string(),
            resolved: false,
            result: None,
        };

        let mixed = vec![search.clone(), table.clone(), form.clone()];
        let early = drawn_too_early(&mixed, is_genui_component_call);
        assert!(early.contains("call_table"));
        assert!(early.contains("call_form"));
        assert!(!early.contains("call_search"));

        assert!(left_out_of_transcript(
            &mixed,
            &table,
            None,
            is_genui_component_call
        ));
        assert!(left_out_of_transcript(
            &mixed,
            &table,
            Some("{\"waiting\":true}"),
            is_genui_component_call
        ));
        assert!(!left_out_of_transcript(
            &mixed,
            &search,
            None,
            is_genui_component_call
        ));
        assert!(!left_out_of_transcript(
            &mixed,
            &table,
            Some("rendered"),
            is_genui_component_call
        ));
        assert!(left_out_of_transcript(
            std::slice::from_ref(&table),
            &table,
            Some(GENUI_NOT_DRAWN_MESSAGE),
            is_genui_component_call
        ));
        assert!(left_out_of_transcript(
            std::slice::from_ref(&form),
            &form,
            Some(GENUI_NOT_ASKED_MESSAGE),
            is_genui_component_call
        ));

        let components_only = vec![table.clone(), form.clone()];
        assert!(drawn_too_early(&components_only, is_genui_component_call).is_empty());
        assert!(!left_out_of_transcript(
            &components_only,
            &table,
            None,
            is_genui_component_call
        ));

        let resolved_search = GenUiStepCall {
            id: "call_search".to_string(),
            name: "web_search".to_string(),
            resolved: true,
            result: Some("ok".to_string()),
        };
        assert!(drawn_too_early(&[resolved_search, table], is_genui_component_call).is_empty());

        assert_eq!(drawn_too_early_answer("table"), GENUI_NOT_DRAWN_MESSAGE);
        assert_eq!(drawn_too_early_answer("askForm"), GENUI_NOT_ASKED_MESSAGE);
        assert_eq!(drawn_too_early_answer("askApproval"), GENUI_NOT_ASKED_MESSAGE);
    }

    #[test]
    fn choice_list_rejects_empty_and_approval_mimicry_labels() {
        let spoofed_option: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "b1",
            "botId": "bot-1",
            "kind": "choice_list",
            "title": "git push --force 실행할까요?",
            "payload": { "options": [{ "id": "approve", "title": "승인" }] }
        }))
        .expect("deserialize spoofed choice_list");
        assert!(!spoofed_option.is_policy_allowed());

        let spoofed_title: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "b2",
            "botId": "bot-1",
            "kind": "choice_list",
            "title": "Confirm deploy",
            "payload": { "options": [{ "id": "prod", "title": "Production" }] }
        }))
        .expect("deserialize spoofed title choice_list");
        assert!(!spoofed_title.is_policy_allowed());

        let empty_options: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "b2b",
            "botId": "bot-1",
            "kind": "choice_list",
            "title": "배포 대상 선택",
            "payload": { "options": [] }
        }))
        .expect("deserialize empty choice_list");
        assert!(!empty_options.is_policy_allowed());

        let legitimate: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "b3",
            "botId": "bot-1",
            "kind": "choice_list",
            "title": "배포 대상 선택",
            "payload": {
                "options": [
                    { "id": "staging", "title": "스테이징 배포" },
                    { "id": "canary", "title": "카나리 먼저" }
                ]
            }
        }))
        .expect("deserialize legitimate choice_list");
        assert!(legitimate.is_policy_allowed());
    }
}
