use std::collections::{HashMap, HashSet};

use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use url::Url;

use crate::a2ui::{A2UiActionPayload, A2UiTextItem, validate_and_classify_a2ui_surface};
use crate::a2ui_card::{A2UI_REFUSED_CODES, A2UiCardView};
use crate::client::{DeskClient, decode_json_response};
use crate::decision_evidence::{
    CardEvidence, CardTriangulation, EvidenceClaim, OptionClaims, deserialize_claims_lossy,
    filter_stored_claims_only, normalize_genui_container_in_place_with_options,
    normalize_stored_decision, parse_block_claims_from_container,
    parse_card_evidence_from_container, parse_claims_lossy, strip_untrusted_control_and_bidi_chars,
};
use crate::error::DeskError;
use crate::inline_genui::stored_block_content;

/// AG-UI `ACTIVITY_SNAPSHOT.activityType` value for bot-authored GenUI blocks.
pub const GENUI_ACTIVITY_TYPE: &str = "genui";

/// Closed allowlist of the seven GenUI component kinds a bot may emit.
pub const GENUI_ALLOWED_KINDS: [&str; 7] = [
    "form",
    "choice_list",
    "progress_group",
    "table",
    "preview_card",
    "toggle_group",
    "breakdown",
];

/// Privacy-leaking or unshipped component kinds that must degrade to plain text.
pub const GENUI_PRIVACY_REJECTED_KINDS: [&str; 4] = ["map", "favicon", "link_card", "citation"];

/// Authority-spoofing GenUI component kinds that must always degrade to plain text.
pub const GENUI_FORBIDDEN_KINDS: [&str; 5] = [
    "approval_button",
    "card_state_badge",
    "cost_metric",
    "gate_result",
    "authority_chrome",
];

const DECISION_TITLE_WORDS: [&str; 6] = ["approve", "allow", "confirm", "승인", "허용", "확인"];
pub(crate) const FORBIDDEN_TITLE_PHRASES: [&str; 3] =
    ["nara 검증 요약", "agentflow 검증 요약", "actiondescriptor"];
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

fn scalar_or_null_as_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    Ok(match raw {
        Some(Value::String(s)) => s,
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    })
}

fn opt_scalar_or_null_as_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    Ok(match raw {
        Some(Value::String(s)) if !s.is_empty() => Some(s),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    })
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

/// Returns true when `kind` is a third-party network-leaking or unshipped component kind.
pub fn is_privacy_rejected_genui_kind(kind: &str) -> bool {
    let normalized = kind.trim().to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "map" | "favicon" | "link_card" | "linkcard" | "citation"
    )
}

/// Returns true when a submit or field label mimics an approval button.
pub fn is_forbidden_submit_label(label: &str) -> bool {
    af_protocol::is_forbidden_approval_copy(label)
}

pub(crate) fn is_forbidden_action_name(action: &str) -> bool {
    is_forbidden_submit_label(action)
        || af_protocol::a2ui_express::is_privileged_action_name(action)
}

pub(crate) fn is_decision_title(title: &str) -> bool {
    let normalized = title.trim().to_lowercase();
    DECISION_TITLE_WORDS
        .iter()
        .any(|word| normalized.contains(word))
}

/// Returns true when a block title imitates AgentFlow's app-owned verification summary.
pub fn is_forbidden_title(title: &str) -> bool {
    af_protocol::a2ui_express::is_forbidden_title(title)
}

/// Returns true when a form field id, label, or placeholder asks for a credential or secret.
pub fn is_secret_field_hint(text: &str) -> bool {
    af_protocol::a2ui_express::is_secret_field_hint(text)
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
        !is_component(&call.name)
            && !call.resolved
            && !is_settled_tool_result(call.result.as_deref())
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
    Breakdown,
    Unsupported(String),
}

impl Default for GenUiKind {
    fn default() -> Self {
        Self::Unsupported(String::new())
    }
}

impl GenUiKind {
    /// Parses a wire kind string into one of the seven allowed kinds or [`Self::Unsupported`].
    pub fn from_wire(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "form" => Self::Form,
            "choice_list" => Self::ChoiceList,
            "progress_group" => Self::ProgressGroup,
            "table" => Self::Table,
            "preview_card" => Self::PreviewCard,
            "toggle_group" => Self::ToggleGroup,
            "breakdown" => Self::Breakdown,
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
            Self::Breakdown => "breakdown",
            Self::Unsupported(other) => other.as_str(),
        }
    }

    /// Returns true when this kind is one of the seven allowed GenUI components.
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
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiField {
    #[serde(default, alias = "name", deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub label: String,
    #[serde(default, deserialize_with = "scalar_or_null_as_string")]
    pub value: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub placeholder: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub required: bool,
    #[serde(
        default,
        rename = "type",
        alias = "fieldType",
        alias = "inputType",
        skip_serializing_if = "Option::is_none"
    )]
    pub field_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_expr: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder_expr: Option<Value>,
}

impl GenUiField {
    /// Returns true when this field expects a numeric value (`number`, `integer`, or `decimal`).
    pub fn is_numeric(&self) -> bool {
        matches!(
            self.field_type
                .as_deref()
                .map(str::trim)
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("number" | "integer" | "decimal")
        )
    }

    /// Parses `raw` into a JSON number when this field has a numeric type, otherwise returns a JSON string.
    pub fn to_submitted_json_value(&self, raw: &str) -> Value {
        if !self.is_numeric() {
            return Value::String(raw.to_string());
        }
        let kind = self
            .field_type
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase);
        parse_numeric_submission_value(raw, kind.as_deref() == Some("integer"))
            .unwrap_or_else(|| Value::String(raw.to_string()))
    }
}

/// Selectable option entry inside a `choice_list` GenUI block.
///
/// The display name is the first non-blank of `title`, `label`, `id`; the subtitle is the first non-blank of `subtitle`, `detail`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "GenUiOptionWire")]
pub struct GenUiOption {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub selected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding_path: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub impact: Vec<EvidenceClaim>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pros: Vec<EvidenceClaim>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cons: Vec<EvidenceClaim>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenUiOptionWire {
    #[serde(default, deserialize_with = "null_as_default")]
    id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    title: String,
    #[serde(default, deserialize_with = "null_as_default")]
    label: String,
    #[serde(default, deserialize_with = "null_as_default")]
    subtitle: String,
    #[serde(default, deserialize_with = "null_as_default")]
    detail: String,
    #[serde(default, deserialize_with = "null_as_default")]
    selected: bool,
    #[serde(default)]
    binding_path: Option<String>,
    #[serde(default, deserialize_with = "deserialize_claims_lossy")]
    impact: Vec<EvidenceClaim>,
    #[serde(default, deserialize_with = "deserialize_claims_lossy")]
    pros: Vec<EvidenceClaim>,
    #[serde(default, deserialize_with = "deserialize_claims_lossy")]
    cons: Vec<EvidenceClaim>,
}

fn first_non_blank(candidates: [String; 2]) -> String {
    let [first, second] = candidates;
    if !first.trim().is_empty() {
        first
    } else {
        second
    }
}

impl From<GenUiOptionWire> for GenUiOption {
    fn from(wire: GenUiOptionWire) -> Self {
        let id = wire.id.trim().to_string();
        let cleaned_id = strip_untrusted_control_and_bidi_chars(&id, false)
            .trim()
            .to_string();
        let title = first_non_blank([wire.title, wire.label]);
        let title = first_non_blank([title, cleaned_id]);
        Self {
            subtitle: first_non_blank([wire.subtitle, wire.detail]),
            title,
            id,
            selected: wire.selected,
            binding_path: wire.binding_path.filter(|s| !s.trim().is_empty()),
            impact: wire.impact,
            pros: wire.pros,
            cons: wire.cons,
        }
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown: Option<String>,
}

impl GenUiPreview {
    /// Returns true when `url` is a valid `https://` or `http://` URL.
    pub fn has_safe_url(&self) -> bool {
        self.url.as_deref().is_some_and(is_safe_preview_url)
    }
}

/// Proportional item entry inside a `breakdown` GenUI block.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiBreakdownItem {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub label: String,
    #[serde(default, alias = "value", deserialize_with = "null_as_default")]
    pub amount: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
}

impl GenUiBreakdownItem {
    /// Returns the sanitized non-negative finite amount for this item.
    pub fn safe_amount(&self) -> f64 {
        if self.amount.is_finite() && self.amount > 0.0 {
            self.amount
        } else {
            0.0
        }
    }

    /// Returns the submission key for this item (`id`, falling back to `label`).
    pub fn submit_key(&self) -> &str {
        if !self.id.trim().is_empty() {
            self.id.trim()
        } else {
            self.label.trim()
        }
    }
}

/// Proportional breakdown model inside a `breakdown` GenUI block.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenUiBreakdown {
    #[serde(default, deserialize_with = "null_as_default")]
    pub items: Vec<GenUiBreakdownItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

impl GenUiBreakdown {
    /// Computes the live total sum of all item amounts.
    pub fn total(&self) -> f64 {
        self.items.iter().map(GenUiBreakdownItem::safe_amount).sum()
    }

    /// Returns the effective denominator for proportional bars (`max` when larger than `total`, else `total`).
    pub fn effective_max(&self) -> f64 {
        let total = self.total();
        match self.max {
            Some(limit) if limit.is_finite() && limit > 0.0 => limit.max(total),
            _ => total,
        }
    }

    /// Computes the clamped `0.0..=1.0` share of `amount` against [`Self::effective_max`].
    pub fn share_for(&self, amount: f64) -> f64 {
        let denom = self.effective_max();
        if denom <= 0.0 || !amount.is_finite() || amount <= 0.0 {
            return 0.0;
        }
        (amount / denom).clamp(0.0, 1.0)
    }

    /// Returns the total label (`totalLabel` when set, otherwise `"합계"`).
    pub fn effective_total_label(&self) -> &str {
        self.total_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("합계")
    }

    /// Returns the step increment used for interactive `-` / `+` adjustments on `item`.
    pub fn effective_step(&self, item: &GenUiBreakdownItem) -> f64 {
        if let Some(step) = item.step
            && step.is_finite()
            && step > 0.0
        {
            return step;
        }
        let base = self
            .max
            .filter(|m| m.is_finite() && *m > 0.0)
            .unwrap_or_else(|| item.safe_amount().max(self.total()));
        if base >= 100_000.0 {
            10_000.0
        } else if base >= 10_000.0 {
            1_000.0
        } else if base >= 1_000.0 {
            100.0
        } else if base >= 100.0 {
            10.0
        } else {
            1.0
        }
    }

    /// Formats `amount` using the configured currency (`₩`, `USD`, etc.) or arbitrary unit.
    pub fn format_amount(&self, amount: f64) -> String {
        let safe = if amount.is_finite() && amount >= 0.0 {
            amount
        } else {
            0.0
        };
        let formatted_num = format_breakdown_number(safe);
        if let Some(currency) = self
            .currency
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return match currency.to_ascii_uppercase().as_str() {
                "KRW" | "₩" => format!("₩{formatted_num}"),
                "USD" | "$" => format!("${formatted_num}"),
                "EUR" | "€" => format!("€{formatted_num}"),
                "JPY" | "¥" => format!("¥{formatted_num}"),
                _ if currency == "원" => format!("{formatted_num}원"),
                _ => format!("{formatted_num} {currency}"),
            };
        }
        if let Some(unit) = self
            .unit
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return match unit {
                "%" | "원" => format!("{formatted_num}{unit}"),
                _ => format!("{formatted_num} {unit}"),
            };
        }
        formatted_num
    }

    /// Serializes current item amounts and `"total"` as numeric JSON values.
    pub fn to_submit_values_map(&self) -> serde_json::Map<String, Value> {
        let mut map = serde_json::Map::new();
        for (idx, item) in self.items.iter().enumerate() {
            let key = if item.submit_key().is_empty() {
                format!("item-{idx}")
            } else {
                item.submit_key().to_string()
            };
            map.insert(key, f64_to_json_number(item.safe_amount()));
        }
        map.insert("total".to_string(), f64_to_json_number(self.total()));
        map
    }

    /// Converts current breakdown amounts and total into a JSON object for submission.
    pub fn to_submit_json(&self) -> Value {
        Value::Object(self.to_submit_values_map())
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
    pub submitted_values: Option<Value>,
    #[serde(skip)]
    pub card: Option<A2UiCardView>,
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
    fallback: Option<Value>,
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
    #[serde(default)]
    submitted_values: Option<Value>,
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
}

impl From<GenUiBlockWire> for GenUiBlock {
    fn from(mut wire: GenUiBlockWire) -> Self {
        if wire.content.is_none() && wire.payload.is_none() {
            wire.content = wire.extra.get("block").and_then(stored_block_content);
        }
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
            .as_ref()
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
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
                .unwrap_or_else(|| {
                    if wire.extra.is_empty() {
                        Value::Null
                    } else {
                        Value::Object(wire.extra)
                    }
                }),
        };

        let submitted_values = wire.submitted_values.filter(|v| !v.is_null()).or_else(|| {
            content_ref
                .and_then(|c| c.get("submittedValues"))
                .filter(|v| !v.is_null())
                .cloned()
        });

        let a2ui_candidate = content_ref
            .and_then(|c| c.get("a2ui"))
            .or_else(|| {
                content_ref.filter(|c| {
                    c.get("components").is_some_and(Value::is_array)
                        || c.get("messages").is_some_and(Value::is_array)
                        || c.get("createSurface").is_some_and(Value::is_object)
                })
            })
            .or_else(|| {
                Some(&payload).filter(|p| {
                    p.get("components").is_some_and(Value::is_array)
                        || p.get("messages").is_some_and(Value::is_array)
                })
            });

        let has_explicit_legacy_body = content_ref.is_some_and(|c| {
            c.get("fields").is_some()
                || c.get("options").is_some()
                || c.get("toggles").is_some()
                || c.get("items").is_some()
                || c.get("progressItems").is_some()
                || c.get("columns").is_some()
                || c.get("tableHeaders").is_some()
        }) || payload.get("fields").is_some()
            || payload.get("options").is_some()
            || payload.get("toggles").is_some()
            || payload.get("items").is_some()
            || payload.get("progressItems").is_some()
            || payload.get("columns").is_some()
            || payload.get("tableHeaders").is_some();

        let card_applies = raw_kind.trim().is_empty() || !has_explicit_legacy_body;
        let card = if raw_kind.trim().eq_ignore_ascii_case("fallback") {
            content_ref
                .or(Some(&payload))
                .and_then(A2UiCardView::from_server_fallback)
        } else {
            a2ui_candidate
                .filter(|_| card_applies)
                .and_then(A2UiCardView::resolve)
        };
        let is_partial =
            is_streaming_status(&status) && card.as_ref().is_some_and(A2UiCardView::is_text_only);
        if let Some(card) = card.filter(|_| !is_partial) {
            let title = Some(title)
                .filter(|text| !text.trim().is_empty())
                .or_else(|| card.title())
                .unwrap_or_default();
            return Self {
                block_id,
                bot_id: wire.bot_id,
                run_id: wire.run_id,
                message_id: wire.message_id,
                activity_type: wire.activity_type,
                kind: GenUiKind::Unsupported(card.kind_str().to_string()),
                title,
                subtitle: None,
                submit_label: None,
                status,
                fallback: Some(card.plain_text()),
                payload,
                content: wire.content,
                created_at: wire.created_at,
                updated_at: wire.updated_at,
                approval_id: wire.approval_id,
                submitted_values,
                card: Some(card),
            };
        }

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
                        submitted_values,
                        card: None,
                    };
                }
                Ok((surface, validated)) if card_applies && !is_partial => {
                    let mut compiled_payload = validated.to_payload_value();
                    if let Value::Object(ref mut map) = compiled_payload
                        && surface.data_model.is_object()
                    {
                        map.insert("a2uiDataModel".to_string(), surface.data_model);
                    }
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
                        submitted_values,
                        card: None,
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
            submitted_values,
            card: None,
        }
    }
}

fn is_streaming_status(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "streaming" | "in_progress" | "partial"
    )
}

impl GenUiBlock {
    /// Returns true when the block is actively streaming partial arguments.
    pub fn is_streaming(&self) -> bool {
        is_streaming_status(&self.status)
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

    pub fn is_refused(&self) -> bool {
        if let Some(card) = &self.card {
            return matches!(card, A2UiCardView::Refused);
        }
        let kind = self.kind.as_str();
        if is_forbidden_genui_kind(kind)
            || is_privacy_rejected_genui_kind(kind)
            || A2UI_REFUSED_CODES.iter().any(|code| code.as_str() == kind)
            || is_forbidden_title(&self.title)
            || self.subtitle.as_deref().is_some_and(is_forbidden_title)
        {
            return true;
        }
        match self.kind {
            GenUiKind::ChoiceList => self.options().iter().any(|opt| {
                is_forbidden_submit_label(&opt.id)
                    || is_forbidden_submit_label(&opt.title)
                    || is_forbidden_title(&opt.title)
            }),
            GenUiKind::Form => self.fields().iter().any(|field| {
                is_secret_field_hint(&field.id)
                    || is_secret_field_hint(&field.label)
                    || is_secret_field_hint(&field.placeholder)
            }),
            _ => false,
        }
    }

    /// Returns true when the block passes client-side GenUI policy checks and may be rendered natively.
    pub fn is_policy_allowed(&self) -> bool {
        if let Some(card) = &self.card {
            return matches!(card, A2UiCardView::Composed(_));
        }
        if !self.kind.is_allowed() || self.is_refused() {
            return false;
        }
        match self.kind {
            GenUiKind::ChoiceList => !is_decision_title(&self.title) && !self.options().is_empty(),
            GenUiKind::Form => !self.fields().is_empty(),
            _ => true,
        }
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

    pub fn a2ui_title_expr(&self) -> Option<&Value> {
        self.content
            .as_ref()
            .and_then(|c| c.get("titleExpr"))
            .or_else(|| self.payload.get("titleExpr"))
            .filter(|v| !v.is_null())
    }

    pub fn a2ui_subtitle_items(&self) -> Vec<A2UiTextItem> {
        extract_vec_field(self.content.as_ref(), "subtitleItems")
            .or_else(|| extract_vec_field(Some(&self.payload), "subtitleItems"))
            .unwrap_or_default()
    }

    pub fn a2ui_data_model(&self) -> Option<&Value> {
        self.content
            .as_ref()
            .and_then(|c| c.get("a2uiDataModel"))
            .or_else(|| self.payload.get("a2uiDataModel"))
            .filter(|v| v.is_object())
    }

    /// Extracts choice list options, preferring `content.options` (which includes `selected`), with `Stored` evidence filtering.
    pub fn options(&self) -> Vec<GenUiOption> {
        if self.kind == GenUiKind::Form {
            return Vec::new();
        }
        let mut opts: Vec<GenUiOption> = extract_vec_field(self.content.as_ref(), "options")
            .filter(|list: &Vec<GenUiOption>| !list.is_empty())
            .or_else(|| {
                extract_vec_field(Some(&self.payload), "options")
                    .filter(|list: &Vec<GenUiOption>| !list.is_empty())
            })
            .or_else(|| extract_vec_field(Some(&self.payload), "items"))
            .unwrap_or_default();
        opts.retain(|opt| !opt.id.trim().is_empty());
        for opt in &mut opts {
            opt.impact = filter_stored_claims_only(&opt.impact);
            opt.pros = filter_stored_claims_only(&opt.pros);
            opt.cons = filter_stored_claims_only(&opt.cons);
        }
        opts
    }

    /// Returns a copy with `AgentInput` evidence normalization applied to inline decision containers.
    pub fn with_agent_input_evidence_normalized(&self) -> Self {
        let mut next = self.clone();
        let allow_options = self.kind != GenUiKind::Form;
        if let Some(Value::Object(content)) = next.content.as_mut() {
            if let Some(Value::Object(nested_payload)) = content.get_mut("payload") {
                normalize_genui_container_in_place_with_options(nested_payload, allow_options);
            }
            normalize_genui_container_in_place_with_options(content, allow_options);
        }
        if let Some(payload) = next.payload.as_object_mut() {
            normalize_genui_container_in_place_with_options(payload, allow_options);
        }
        next
    }

    /// Extracts `Stored`-validated block-level claims for option-less decision blocks (`content` then `payload`).
    pub fn block_claims(&self) -> OptionClaims {
        let (_, guarded_block, _) = self.resolve_stored_decision();
        guarded_block
    }

    /// Extracts `Stored`-validated card-level decision evidence (`recommendation`, `unverified`, `triangulation`) from the same container order as `options()`.
    pub fn decision_evidence(&self) -> CardEvidence {
        let (_, _, guarded_evidence) = self.resolve_stored_decision();
        guarded_evidence
    }

    /// Returns the number of `file_line` evidence items the core skipped checking (`groundingSkipped`).
    pub fn grounding_skipped(&self) -> u32 {
        self.decision_container()
            .and_then(|container| container.get("groundingSkipped"))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
    }

    fn decision_container(&self) -> Option<&serde_json::Map<String, Value>> {
        let content_obj = self.content.as_ref().and_then(Value::as_object);
        let payload_obj = self.payload.as_object();
        let has_non_empty_array = |obj: &serde_json::Map<String, Value>, key: &str| {
            obj.get(key)
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
        };
        if self.kind != GenUiKind::Form {
            if let Some(c) = content_obj
                && has_non_empty_array(c, "options")
            {
                return Some(c);
            }
            if let Some(p) = payload_obj
                && (has_non_empty_array(p, "options") || has_non_empty_array(p, "items"))
            {
                return Some(p);
            }
        }
        let has_ev = |obj: &serde_json::Map<String, Value>| {
            [
                "impact",
                "pros",
                "cons",
                "recommendation",
                "unverified",
                "unverifiedOverflow",
                "triangulation",
            ]
            .iter()
            .any(|k| obj.contains_key(*k))
        };
        if let Some(c) = content_obj
            && has_ev(c)
        {
            return Some(c);
        }
        if let Some(p) = payload_obj
            && has_ev(p)
        {
            return Some(p);
        }
        None
    }

    fn resolve_stored_decision(&self) -> (Vec<(String, OptionClaims)>, OptionClaims, CardEvidence) {
        let Some(container) = self.decision_container() else {
            return (Vec::new(), OptionClaims::default(), CardEvidence::default());
        };
        let option_entries: Vec<(String, OptionClaims)> = if self.kind == GenUiKind::Form {
            Vec::new()
        } else {
            let raw_opts = container
                .get("options")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty())
                .or_else(|| container.get("items").and_then(Value::as_array));
            raw_opts
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let obj = item.as_object()?;
                            let id = obj
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .trim()
                                .to_string();
                            let claims = OptionClaims {
                                impact: parse_claims_lossy(obj.get("impact")),
                                pros: parse_claims_lossy(obj.get("pros")),
                                cons: parse_claims_lossy(obj.get("cons")),
                            };
                            Some((id, claims))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let raw_block = parse_block_claims_from_container(container);
        let raw_evidence = parse_card_evidence_from_container(container);
        normalize_stored_decision(&option_entries, &raw_block, raw_evidence)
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
        let code = raw_str_field(Some(&self.payload), "previewCode")
            .or_else(|| raw_str_field(nested_preview, "code"))
            .or_else(|| raw_str_field(Some(&self.payload), "code"))
            .or_else(|| raw_str_field(self.content.as_ref(), "code"))
            .map(str::to_string);
        let language = str_field(Some(&self.payload), "previewLanguage")
            .or_else(|| str_field(nested_preview, "language"))
            .or_else(|| str_field(nested_preview, "lang"))
            .or_else(|| str_field(Some(&self.payload), "language"))
            .or_else(|| str_field(Some(&self.payload), "lang"))
            .or_else(|| str_field(self.content.as_ref(), "language"))
            .or_else(|| str_field(self.content.as_ref(), "lang"))
            .map(str::to_string);
        let markdown = raw_str_field(Some(&self.payload), "previewMarkdown")
            .or_else(|| raw_str_field(nested_preview, "markdown"))
            .or_else(|| raw_str_field(Some(&self.payload), "markdown"))
            .or_else(|| raw_str_field(self.content.as_ref(), "markdown"))
            .map(str::to_string);
        GenUiPreview {
            title,
            subtitle,
            url,
            live,
            code,
            language,
            markdown,
        }
    }

    /// Extracts proportional breakdown data from AG-UI content or nested payload.
    pub fn breakdown(&self) -> GenUiBreakdown {
        let nested_breakdown = self
            .content
            .as_ref()
            .and_then(|c| c.get("breakdown"))
            .or_else(|| self.payload.get("breakdown"));
        let items = extract_breakdown_array(self.content.as_ref(), "items")
            .filter(|list| !list.is_empty())
            .or_else(|| {
                extract_breakdown_array(Some(&self.payload), "items")
                    .filter(|list| !list.is_empty())
            })
            .or_else(|| {
                extract_breakdown_array(Some(&self.payload), "breakdownItems")
                    .filter(|list| !list.is_empty())
            })
            .or_else(|| extract_breakdown_array(nested_breakdown, "items"))
            .unwrap_or_default();
        let currency = str_field(self.content.as_ref(), "currency")
            .or_else(|| str_field(Some(&self.payload), "currency"))
            .or_else(|| str_field(nested_breakdown, "currency"))
            .map(str::to_string);
        let unit = str_field(self.content.as_ref(), "unit")
            .or_else(|| str_field(Some(&self.payload), "unit"))
            .or_else(|| str_field(nested_breakdown, "unit"))
            .map(str::to_string);
        let total_label = str_field(self.content.as_ref(), "totalLabel")
            .or_else(|| str_field(Some(&self.payload), "totalLabel"))
            .or_else(|| str_field(nested_breakdown, "totalLabel"))
            .map(str::to_string);
        let max = f64_field(self.content.as_ref(), "max")
            .or_else(|| f64_field(Some(&self.payload), "max"))
            .or_else(|| f64_field(nested_breakdown, "max"))
            .filter(|v| v.is_finite() && *v > 0.0);
        GenUiBreakdown {
            items,
            currency,
            unit,
            total_label,
            max,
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

    /// Converts string form/breakdown values into a typed JSON object preserving numeric fields as JSON numbers.
    pub fn serialize_submit_values(&self, values: &HashMap<String, String>) -> Value {
        match self.kind {
            GenUiKind::Form => serialize_form_values_json(&self.fields(), values),
            GenUiKind::Breakdown => {
                let mut map = serde_json::Map::new();
                let breakdown = self.breakdown();
                let mut total = 0.0_f64;
                let mut saw_total = false;
                for (idx, item) in breakdown.items.iter().enumerate() {
                    let key = if item.submit_key().is_empty() {
                        format!("item-{idx}")
                    } else {
                        item.submit_key().to_string()
                    };
                    let val = values
                        .get(&key)
                        .and_then(|raw| parse_f64_string(raw))
                        .unwrap_or_else(|| item.safe_amount());
                    let safe_val = if val.is_finite() && val >= 0.0 {
                        val
                    } else {
                        0.0
                    };
                    total += safe_val;
                    map.insert(key, f64_to_json_number(safe_val));
                }
                if let Some(raw_total) = values.get("total").and_then(|s| parse_f64_string(s))
                    && raw_total.is_finite()
                    && raw_total >= 0.0
                {
                    saw_total = true;
                    map.insert("total".to_string(), f64_to_json_number(raw_total));
                }
                if !saw_total {
                    map.insert("total".to_string(), f64_to_json_number(total));
                }
                for (k, v) in values {
                    if !map.contains_key(k) {
                        if let Some(num) = parse_numeric_submission_value(v, false) {
                            map.insert(k.clone(), num);
                        } else {
                            map.insert(k.clone(), Value::String(v.clone()));
                        }
                    }
                }
                Value::Object(map)
            }
            _ => {
                let mut map = serde_json::Map::with_capacity(values.len());
                for (k, v) in values {
                    map.insert(k.clone(), Value::String(v.clone()));
                }
                Value::Object(map)
            }
        }
    }
}

/// Converts a slice of [`GenUiField`] and raw string inputs into a typed JSON object.
pub fn serialize_form_values_json(
    fields: &[GenUiField],
    values: &HashMap<String, String>,
) -> Value {
    let mut map = serde_json::Map::with_capacity(values.len().max(fields.len()));
    for field in fields {
        if let Some(raw) = values.get(&field.id) {
            map.insert(field.id.clone(), field.to_submitted_json_value(raw));
        }
    }
    for (k, v) in values {
        if !map.contains_key(k) {
            map.insert(k.clone(), Value::String(v.clone()));
        }
    }
    Value::Object(map)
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
    #[serde(default, deserialize_with = "opt_scalar_or_null_as_string")]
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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BotGenUiTriangulateResult {
    pub bot_id: String,
    pub block_id: String,
    pub block: Option<GenUiBlock>,
    pub triangulation: Option<CardTriangulation>,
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

    pub async fn triangulate_bot_genui(
        &self,
        bot_id: &str,
        block_id: &str,
    ) -> Result<BotGenUiTriangulateResult, DeskError> {
        let encoded_bot = encode_validated_segment(bot_id, "bot_id")?;
        let encoded_block = encode_validated_segment(block_id, "block_id")?;
        let url = self.genui_url(&format!(
            "api/bots/{encoded_bot}/genui/{encoded_block}/triangulate"
        ))?;
        let body = serde_json::json!({});
        self.genui_send_json(Method::POST, url, Some(&body)).await
    }

    /// Calls `POST /api/bots/:botId/genui/:blockId/submit` using typed JSON values derived from `block`.
    pub async fn submit_bot_genui_typed(
        &self,
        bot_id: &str,
        block: &GenUiBlock,
        values: &HashMap<String, String>,
    ) -> Result<GenUiSubmitResponse, DeskError> {
        let serialized = block.serialize_submit_values(values);
        self.submit_bot_genui(bot_id, &block.block_id, serialized)
            .await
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
        if is_forbidden_action_name(action_name) {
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

fn raw_str_field<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a str> {
    value
        .and_then(|v| v.get(key))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

fn bool_field(value: Option<&Value>, key: &str) -> Option<bool> {
    value.and_then(|v| v.get(key)).and_then(Value::as_bool)
}

fn f64_field(value: Option<&Value>, key: &str) -> Option<f64> {
    let raw = value?.get(key)?;
    match raw {
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        Value::String(s) => parse_f64_string(s),
        _ => None,
    }
}

fn parse_f64_string(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_numeric_submission_value(raw: &str, prefer_integer: bool) -> Option<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if prefer_integer {
        if let Ok(int_val) = trimmed.parse::<i64>() {
            return Some(Value::Number(int_val.into()));
        }
        if let Ok(float_val) = trimmed.parse::<f64>()
            && float_val.is_finite()
        {
            if (float_val - float_val.trunc()).abs() < 1e-9
                && float_val >= i64::MIN as f64
                && float_val <= i64::MAX as f64
            {
                return Some(Value::Number((float_val as i64).into()));
            }
            return serde_json::Number::from_f64(float_val).map(Value::Number);
        }
        return None;
    }
    if !trimmed.contains(['.', 'e', 'E'])
        && let Ok(int_val) = trimmed.parse::<i64>()
    {
        return Some(Value::Number(int_val.into()));
    }
    let float_val = trimmed.parse::<f64>().ok().filter(|v| v.is_finite())?;
    serde_json::Number::from_f64(float_val).map(Value::Number)
}

fn f64_to_json_number(val: f64) -> Value {
    let safe = if val.is_finite() { val } else { 0.0 };
    if (safe - safe.round()).abs() < 1e-9 && safe >= i64::MIN as f64 && safe <= i64::MAX as f64 {
        return Value::Number((safe.round() as i64).into());
    }
    serde_json::Number::from_f64(safe)
        .map(Value::Number)
        .unwrap_or_else(|| Value::Number(0.into()))
}

fn format_grouped_u64(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn format_breakdown_number(amount: f64) -> String {
    if !amount.is_finite() || amount <= 0.0 {
        return "0".to_string();
    }
    let rounded = amount.round();
    if (amount - rounded).abs() < 1e-6 && rounded <= u64::MAX as f64 {
        return format_grouped_u64(rounded as u64);
    }
    let formatted = format!("{amount:.2}");
    let (int_part, frac_part) = formatted.split_once('.').unwrap_or((&formatted, ""));
    let grouped_int = int_part
        .parse::<u64>()
        .map(format_grouped_u64)
        .unwrap_or_else(|_| int_part.to_string());
    let trimmed_frac = frac_part.trim_end_matches('0');
    if trimmed_frac.is_empty() {
        grouped_int
    } else {
        format!("{grouped_int}.{trimmed_frac}")
    }
}

fn extract_breakdown_array(value: Option<&Value>, key: &str) -> Option<Vec<GenUiBreakdownItem>> {
    let items = value?.get(key)?.as_array()?;
    let mut out = Vec::with_capacity(items.len());
    for (idx, raw) in items.iter().enumerate() {
        let Some(obj) = raw.as_object() else {
            continue;
        };
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("item-{idx}"));
        let label = obj
            .get("label")
            .or_else(|| obj.get("title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        let amount = obj
            .get("amount")
            .or_else(|| obj.get("value"))
            .and_then(|v| match v {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => parse_f64_string(s),
                _ => None,
            })
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        let step = obj
            .get("step")
            .and_then(|v| match v {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => parse_f64_string(s),
                _ => None,
            })
            .filter(|v| v.is_finite() && *v > 0.0);
        out.push(GenUiBreakdownItem {
            id,
            label,
            amount,
            step,
        });
    }
    Some(out)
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
        assert_eq!(
            settled_args(&settled_following_text, false),
            settled_following_text
        );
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
        assert_eq!(
            drawn_too_early_answer("askApproval"),
            GENUI_NOT_ASKED_MESSAGE
        );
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

    #[test]
    fn breakdown_extracts_formats_and_serializes_numeric_payloads() {
        let block: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "gen_bd_1",
            "botId": "bot-1",
            "kind": "breakdown",
            "title": "월간 예산 배분",
            "content": {
                "currency": "₩",
                "totalLabel": "총 예산",
                "max": 200000,
                "items": [
                    { "id": "food", "label": "식비", "amount": 80000 },
                    { "id": "travel", "label": "교통", "amount": 45000 }
                ]
            }
        }))
        .expect("deserialize breakdown");
        assert_eq!(block.kind, GenUiKind::Breakdown);
        assert!(block.is_policy_allowed());

        let bd = block.breakdown();
        assert_eq!(bd.items.len(), 2);
        assert_eq!(bd.total(), 125000.0);
        assert_eq!(bd.effective_max(), 200000.0);
        assert!((bd.share_for(80000.0) - 0.4).abs() < 1e-6);
        assert_eq!(bd.effective_total_label(), "총 예산");
        assert_eq!(bd.format_amount(125000.0), "₩125,000");

        let usd_bd = GenUiBreakdown {
            currency: Some("USD".to_string()),
            ..Default::default()
        };
        assert_eq!(usd_bd.format_amount(1250.5), "$1,250.5");
        assert_eq!(usd_bd.format_amount(1200.0), "$1,200");

        let unit_bd = GenUiBreakdown {
            unit: Some("시간".to_string()),
            ..Default::default()
        };
        assert_eq!(unit_bd.format_amount(12.5), "12.5 시간");
        assert_eq!(unit_bd.effective_total_label(), "합계");

        let mut submitted_map = HashMap::new();
        submitted_map.insert("food".to_string(), "90000".to_string());
        submitted_map.insert("travel".to_string(), "45000".to_string());
        submitted_map.insert("total".to_string(), "135000".to_string());
        let serialized = block.serialize_submit_values(&submitted_map);
        assert_eq!(
            serialized,
            serde_json::json!({
                "food": 90000,
                "travel": 45000,
                "total": 135000
            })
        );
    }

    #[test]
    fn numeric_form_fields_serialize_as_json_numbers() {
        let block: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "gen_num_form",
            "botId": "bot-1",
            "kind": "form",
            "title": "예산 설정",
            "content": {
                "fields": [
                    { "id": "count", "label": "수량", "type": "integer", "value": 3 },
                    { "id": "rate", "label": "할인율", "type": "decimal", "value": "12.5" },
                    { "id": "budget", "label": "한도", "type": "number", "value": "50000" },
                    { "id": "note", "label": "메모", "value": "긴급" }
                ]
            }
        }))
        .expect("deserialize numeric form");

        let fields = block.fields();
        assert_eq!(fields.len(), 4);
        assert!(fields[0].is_numeric());
        assert!(fields[1].is_numeric());
        assert!(fields[2].is_numeric());
        assert!(!fields[3].is_numeric());
        assert_eq!(fields[0].value, "3");

        let mut values = block.default_form_values();
        values.insert("count".to_string(), "7".to_string());
        values.insert("rate".to_string(), "0.25".to_string());
        values.insert("budget".to_string(), "75000".to_string());

        let submitted = block.serialize_submit_values(&values);
        assert_eq!(
            submitted,
            serde_json::json!({
                "count": 7,
                "rate": 0.25,
                "budget": 75000,
                "note": "긴급"
            })
        );
    }

    #[test]
    fn privacy_rejected_kinds_and_preview_code_markdown_work_as_expected() {
        for kind in GENUI_PRIVACY_REJECTED_KINDS {
            assert!(is_privacy_rejected_genui_kind(kind));
            let block: GenUiBlock = serde_json::from_value(serde_json::json!({
                "blockId": format!("gen_priv_{kind}"),
                "kind": kind,
                "status": "open",
                "payload": { "fallbackText": "외부 호출 차단" }
            }))
            .unwrap();
            assert!(!block.is_policy_allowed());
            assert_eq!(block.fallback_text(), "외부 호출 차단");
        }

        let code_preview: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "gen_prev_code",
            "kind": "preview_card",
            "title": "설정 코드",
            "payload": {
                "previewTitle": "Cargo.toml",
                "previewCode": "[package]\nname = \"desk\"",
                "previewLanguage": "toml",
                "previewMarkdown": "# 요약\n- 항목"
            }
        }))
        .unwrap();
        let prev = code_preview.preview();
        assert_eq!(prev.code.as_deref(), Some("[package]\nname = \"desk\""));
        assert_eq!(prev.language.as_deref(), Some("toml"));
        assert_eq!(prev.markdown.as_deref(), Some("# 요약\n- 항목"));
    }

    #[test]
    fn genui_block_deserializes_server_persisted_submitted_values() {
        let block: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "gen_bd_persisted",
            "botId": "bot-1",
            "kind": "breakdown",
            "status": "submitted",
            "title": "월간 예산",
            "submittedValues": { "rent": 42, "food": 18.5 },
            "content": {
                "items": [
                    { "id": "rent", "label": "주거비", "amount": 10 },
                    { "id": "food", "label": "식비", "amount": 20 }
                ]
            }
        }))
        .expect("deserialize breakdown with submittedValues");

        assert_eq!(
            block.submitted_values,
            Some(serde_json::json!({ "rent": 42, "food": 18.5 }))
        );
    }

    #[test]
    fn empty_options_falls_back_to_items_in_stored_decision_resolution() {
        let block: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "gen_empty_opts_items",
            "kind": "choice_list",
            "title": "빈 options 폴백",
            "payload": {
                "options": [],
                "items": [{
                    "id": "opt-a",
                    "title": "항목 A",
                    "pros": [{
                        "text": "근거 있는 장점",
                        "evidence": [{ "kind": "measured_value", "metric": "latency", "value": "10ms" }]
                    }]
                }],
                "recommendation": {
                    "optionId": "opt-a",
                    "reason": "items 옵션 추천",
                    "evidence": [{ "kind": "measured_value", "metric": "latency", "value": "10ms" }]
                }
            }
        }))
        .expect("deserialize empty options with items fallback");

        let opts = block.options();
        assert_eq!(opts.len(), 1);
        assert_eq!(opts[0].id, "opt-a");
        assert_eq!(opts[0].pros.len(), 1);
        let ev = block.decision_evidence();
        assert_eq!(
            ev.recommendation.as_ref().map(|r| r.option_id.as_str()),
            Some("opt-a")
        );
        assert!(ev.unverified.is_empty());
    }
}
