use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[path = "a2ui_expressions.rs"]
mod expressions;
pub use expressions::*;

use crate::genui::{
    GenUiBreakdown, GenUiBreakdownItem, GenUiField, GenUiKind, GenUiOption, GenUiPreview,
    GenUiProgressItem, GenUiTable, GenUiToggleItem, is_forbidden_action_name,
    is_forbidden_submit_label, is_forbidden_title, is_secret_field_hint,
};

/// Finalized A2UI specification version locked by `ds-genui.html`.
pub const A2UI_SPEC_VERSION: &str = "1.0";

/// Allowed A2UI v1.0 catalog components (16 basic catalog components + `ProgressBar`, `Breakdown`, `Code`, `Markdown`).
pub const A2UI_ALLOWED_COMPONENTS: [&str; 20] = [
    "Row",
    "Column",
    "List",
    "Card",
    "TextField",
    "CheckBox",
    "Slider",
    "ChoicePicker",
    "DateTimeInput",
    "Button",
    "Text",
    "Image",
    "Icon",
    "Video",
    "AudioPlayer",
    "Divider",
    "ProgressBar",
    "Breakdown",
    "Code",
    "Markdown",
];

/// Third-party network-leaking or unshipped catalog components rejected for privacy and scope safety.
pub const A2UI_PRIVACY_REJECTED_COMPONENTS: [&str; 4] = ["Map", "Favicon", "LinkCard", "Citation"];

/// Basic catalog components explicitly rejected by AgentFlow policy.
pub const A2UI_REJECTED_CATALOG_COMPONENTS: [&str; 6] =
    ["Tabs", "Modal", "Map", "Favicon", "LinkCard", "Citation"];

/// Returns true when `component` is an explicitly rejected catalog component.
pub fn is_rejected_catalog_component(component: &str) -> bool {
    matches!(
        component.trim().to_ascii_lowercase().as_str(),
        "tabs" | "modal" | "map" | "favicon" | "linkcard" | "link_card" | "citation"
    )
}

/// Downward A2UI v1.0 message names (agent/server -> client/renderer).
pub const A2UI_SERVER_MESSAGE_TYPES: [&str; 6] = [
    "createSurface",
    "updateComponents",
    "updateDataModel",
    "deleteSurface",
    "callRendererFunction",
    "agentFunctionResponse",
];

/// Upward A2UI v1.0 event names (client/renderer -> agent/server).
pub const A2UI_CLIENT_EVENT_TYPES: [&str; 4] = [
    "action",
    "callAgentFunction",
    "rendererFunctionResponse",
    "error",
];

const FORBIDDEN_COMPONENT_NAMES: [&str; 16] = [
    "tabs",
    "modal",
    "approval_button",
    "approvalbutton",
    "card_state_badge",
    "cardstatebadge",
    "status_badge",
    "statusbadge",
    "cost_metric",
    "costmetric",
    "cost_token_figure",
    "gate_result",
    "gateresult",
    "gate_result_badge",
    "authority_chrome",
    "authoritychrome",
];

/// Nested A2UI v1.0 action event object (`action.event.name`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiActionEvent {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Map<String, Value>>,
}

/// Upward A2UI v1.0 `action` payload supporting both `action.name` and `action.event.name`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiActionPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_component_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<A2UiActionEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<Value>,
}

impl A2UiActionPayload {
    /// Builds an A2UI v1.0 `action` payload carrying both `name` and `event.name`.
    pub fn new(
        name: impl Into<String>,
        surface_id: impl Into<String>,
        source_component_id: impl Into<String>,
        context: Map<String, Value>,
    ) -> Self {
        let action_name = name.into();
        Self {
            name: Some(action_name.clone()),
            surface_id: Some(surface_id.into()),
            source_component_id: Some(source_component_id.into()),
            context: Some(context.clone()),
            event: Some(A2UiActionEvent {
                name: action_name,
                context: Some(context),
            }),
            timestamp: None,
        }
    }

    /// Resolves the action name from either `event.name` or top-level `name`.
    pub fn resolved_name(&self) -> Option<&str> {
        self.event
            .as_ref()
            .map(|e| e.name.trim())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
    }
}

/// Normalized flat component entry inside an A2UI v1.0 surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiComponentNode {
    pub id: String,
    pub component: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<String>,
    #[serde(default)]
    pub props: Map<String, Value>,
}

impl A2UiComponentNode {
    pub(crate) fn child_ids(&self) -> Vec<&str> {
        if !self.children.is_empty() {
            self.children.iter().map(String::as_str).collect()
        } else if let Some(child) = self.child.as_deref() {
            vec![child]
        } else {
            Vec::new()
        }
    }
}

/// Reduced A2UI v1.0 surface containing flat components and separated data model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiSurface {
    pub version: String,
    pub surface_id: String,
    pub root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind_hint: Option<String>,
    pub components: Vec<A2UiComponentNode>,
    pub data_model: Value,
}

/// Reason an A2UI v1.0 surface failed policy or composition validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum A2UiRejectionCode {
    InvalidSurface,
    RejectedCatalogComponent,
    UnknownComponent,
    CycleDetected,
    MissingRoot,
    InvalidComposition,
    AuthorityMimicry,
    SecretFieldForbidden,
    InvalidExpression,
}

impl A2UiRejectionCode {
    /// Returns the wire-stable rejection identifier.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InvalidSurface => "invalid_surface",
            Self::RejectedCatalogComponent => "rejected_catalog_component",
            Self::UnknownComponent => "unknown_component",
            Self::CycleDetected => "cycle_detected",
            Self::MissingRoot => "missing_root",
            Self::InvalidComposition => "invalid_composition",
            Self::AuthorityMimicry => "authority_mimicry",
            Self::SecretFieldForbidden => "secret_field_forbidden",
            Self::InvalidExpression => "invalid_expression",
        }
    }
}

/// Error returned when an A2UI v1.0 surface must degrade to plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiValidationError {
    pub code: A2UiRejectionCode,
    pub message: String,
    pub fallback_text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct A2UiTextItem {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expr: Option<Value>,
}

/// Normalized GenUI block derived from a validated A2UI v1.0 surface.
#[derive(Debug, Clone, PartialEq)]
pub struct A2UiValidatedBlock {
    pub kind: GenUiKind,
    pub title: String,
    pub title_expr: Option<Value>,
    pub subtitle: Option<String>,
    pub subtitle_items: Vec<A2UiTextItem>,
    pub submit_label: Option<String>,
    pub action_name: Option<String>,
    pub fields: Vec<GenUiField>,
    pub options: Vec<GenUiOption>,
    pub progress: Vec<GenUiProgressItem>,
    pub table: GenUiTable,
    pub preview: Option<GenUiPreview>,
    pub toggles: Vec<GenUiToggleItem>,
    pub breakdown: Option<GenUiBreakdown>,
    pub fallback: String,
}

impl A2UiValidatedBlock {
    /// Converts this validated block into the payload shape expected by `GenUiBlock` accessors.
    pub fn to_payload_value(&self) -> Value {
        let mut payload = Map::new();
        payload.insert(
            "fields".to_string(),
            serde_json::to_value(&self.fields).unwrap_or(Value::Array(Vec::new())),
        );
        payload.insert(
            "options".to_string(),
            serde_json::to_value(&self.options).unwrap_or(Value::Array(Vec::new())),
        );
        payload.insert(
            "progressItems".to_string(),
            serde_json::to_value(&self.progress).unwrap_or(Value::Array(Vec::new())),
        );
        payload.insert(
            "tableHeaders".to_string(),
            serde_json::to_value(&self.table.columns).unwrap_or(Value::Array(Vec::new())),
        );
        payload.insert(
            "tableRows".to_string(),
            serde_json::to_value(&self.table.rows).unwrap_or(Value::Array(Vec::new())),
        );
        payload.insert(
            "toggles".to_string(),
            serde_json::to_value(&self.toggles).unwrap_or(Value::Array(Vec::new())),
        );
        if let Some(preview) = &self.preview {
            payload.insert(
                "previewTitle".to_string(),
                Value::String(preview.title.clone()),
            );
            if let Some(sub) = &preview.subtitle {
                payload.insert("previewSubtitle".to_string(), Value::String(sub.clone()));
            }
            if let Some(url) = &preview.url {
                payload.insert("previewUrl".to_string(), Value::String(url.clone()));
            }
            payload.insert("previewLive".to_string(), Value::Bool(preview.live));
            if let Some(code) = &preview.code {
                payload.insert("previewCode".to_string(), Value::String(code.clone()));
            }
            if let Some(lang) = &preview.language {
                payload.insert("previewLanguage".to_string(), Value::String(lang.clone()));
            }
            if let Some(markdown) = &preview.markdown {
                payload.insert(
                    "previewMarkdown".to_string(),
                    Value::String(markdown.clone()),
                );
            }
        }
        if let Some(breakdown) = &self.breakdown {
            payload.insert(
                "items".to_string(),
                serde_json::to_value(&breakdown.items).unwrap_or(Value::Array(Vec::new())),
            );
            if let Some(currency) = &breakdown.currency {
                payload.insert("currency".to_string(), Value::String(currency.clone()));
            }
            if let Some(unit) = &breakdown.unit {
                payload.insert("unit".to_string(), Value::String(unit.clone()));
            }
            if let Some(total_label) = &breakdown.total_label {
                payload.insert("totalLabel".to_string(), Value::String(total_label.clone()));
            }
            if let Some(max) = breakdown.max {
                payload.insert("max".to_string(), json!(max));
            }
        }
        if let Some(title_expr) = &self.title_expr {
            payload.insert("titleExpr".to_string(), title_expr.clone());
        }
        if !self.subtitle_items.is_empty() {
            payload.insert(
                "subtitleItems".to_string(),
                serde_json::to_value(&self.subtitle_items).unwrap_or(Value::Array(Vec::new())),
            );
        }
        payload.insert(
            "fallbackText".to_string(),
            Value::String(self.fallback.clone()),
        );
        Value::Object(payload)
    }
}

pub fn sanitize_a2ui_live_text(raw: &str) -> String {
    crate::mcp::redact_secrets_in_text(raw)
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_string()
}

fn dynamic_expr_of(raw: Option<&Value>) -> Option<Value> {
    let value = raw?;
    if is_a2ui_path_binding(value).is_some() || is_a2ui_call_expression(value) {
        Some(value.clone())
    } else {
        None
    }
}

fn checks_of(node: &A2UiComponentNode) -> Option<Value> {
    let raw = node
        .props
        .get("checks")
        .or_else(|| node.props.get("@checks"))?;
    raw.as_array()
        .filter(|arr| !arr.is_empty())
        .map(|_| raw.clone())
}

/// Returns the JSON Pointer string if `value` is an A2UI `{ "@path": "/..." }` binding object.
pub fn is_a2ui_path_binding(value: &Value) -> Option<&str> {
    let map = value.as_object()?;
    if map.len() != 1 {
        return None;
    }
    let pointer = map.get("@path")?.as_str()?;
    if is_valid_json_pointer(pointer) {
        Some(pointer)
    } else {
        None
    }
}

fn is_valid_json_pointer(pointer: &str) -> bool {
    if pointer.is_empty() {
        return true;
    }
    if !pointer.starts_with('/') {
        return false;
    }
    let bytes = pointer.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'~' {
            if i + 1 >= bytes.len() || (bytes[i + 1] != b'0' && bytes[i + 1] != b'1') {
                return false;
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    true
}

fn decode_pointer_segments(pointer: &str) -> Option<Vec<String>> {
    if !is_valid_json_pointer(pointer) {
        return None;
    }
    if pointer.is_empty() {
        return Some(Vec::new());
    }
    let mut segments = Vec::new();
    for raw in pointer[1..].split('/') {
        let decoded = raw.replace("~1", "/").replace("~0", "~");
        if matches!(decoded.as_str(), "__proto__" | "constructor" | "prototype") {
            return None;
        }
        segments.push(decoded);
    }
    Some(segments)
}

/// Resolves an RFC 6901 JSON Pointer against an A2UI data model.
pub fn resolve_json_pointer<'a>(data_model: &'a Value, pointer: &str) -> Option<&'a Value> {
    let segments = decode_pointer_segments(pointer)?;
    let mut current = data_model;
    for segment in segments {
        match current {
            Value::Object(map) => {
                current = map.get(&segment)?;
            }
            Value::Array(items) => {
                let idx = segment.parse::<usize>().ok()?;
                current = items.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(current)
}

/// Immutably writes `new_value` at RFC 6901 `pointer` inside `data_model`.
pub fn set_json_pointer(data_model: &Value, pointer: &str, new_value: Value) -> Value {
    let Some(segments) = decode_pointer_segments(pointer) else {
        return data_model.clone();
    };
    if segments.is_empty() {
        return if new_value.is_object() {
            new_value
        } else {
            data_model.clone()
        };
    }
    let mut updated = data_model.clone();
    match write_segments(&mut updated, &segments, new_value) {
        Some(()) => updated,
        None => data_model.clone(),
    }
}

fn canonical_array_index(segment: &str) -> Option<usize> {
    let canonical = segment == "0" || !segment.starts_with('0');
    (canonical && segment.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| segment.parse().ok())
        .flatten()
}

fn write_segments(current: &mut Value, segments: &[String], new_value: Value) -> Option<()> {
    let Some((head, tail)) = segments.split_first() else {
        *current = new_value;
        return Some(());
    };
    if current.is_null() {
        *current = Value::Object(Map::new());
    }
    let slot = match current {
        Value::Array(items) => items.get_mut(canonical_array_index(head)?)?,
        Value::Object(map) => map
            .entry(head.clone())
            .or_insert_with(|| Value::Object(Map::new())),
        _ => return None,
    };
    write_segments(slot, tail, new_value)
}

/// Resolves either a `{ "@path": "/..." }` binding or a literal JSON value against `data_model`.
pub fn resolve_bound_value(bound: &Value, data_model: &Value) -> Option<Value> {
    evaluate_a2ui_expression(bound, data_model).ok()
}

fn resolve_bound_string(bound: Option<&Value>, data_model: &Value) -> String {
    let Some(raw) = bound else {
        return String::new();
    };
    let Some(resolved) = resolve_bound_value(raw, data_model) else {
        return String::new();
    };
    coerce_a2ui_string(Some(&resolved)).trim().to_string()
}

fn resolve_bound_bool(bound: Option<&Value>, data_model: &Value) -> bool {
    let Some(raw) = bound else {
        return false;
    };
    let Some(resolved) = resolve_bound_value(raw, data_model) else {
        return false;
    };
    match resolved {
        Value::Bool(b) => b,
        Value::String(s) => s.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn resolve_bound_f64(bound: Option<&Value>, data_model: &Value) -> Option<f64> {
    let raw = bound?;
    let resolved = resolve_bound_value(raw, data_model)?;
    match resolved {
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

fn canonical_server_message_kind(key: &str) -> Option<&'static str> {
    match key {
        "createSurface" | "beginRendering" => Some("createSurface"),
        "updateComponents" | "surfaceUpdate" => Some("updateComponents"),
        "updateDataModel" | "dataModelUpdate" => Some("updateDataModel"),
        "deleteSurface" => Some("deleteSurface"),
        "callRendererFunction" => Some("callRendererFunction"),
        "agentFunctionResponse" => Some("agentFunctionResponse"),
        _ => None,
    }
}

fn normalize_component_node(raw: &Value) -> Option<A2UiComponentNode> {
    let obj = raw.as_object()?;
    let id = obj.get("id")?.as_str()?.trim();
    if id.is_empty() {
        return None;
    }

    let (component, mut props) =
        if let Some(comp_name) = obj.get("component").and_then(Value::as_str) {
            let mut p = obj.clone();
            p.remove("id");
            p.remove("component");
            p.remove("child");
            p.remove("children");
            (comp_name.trim().to_string(), p)
        } else if let Some(comp_map) = obj.get("component").and_then(Value::as_object) {
            if comp_map.len() != 1 {
                return None;
            }
            let (name, nested) = comp_map.iter().next()?;
            let nested_map = nested.as_object()?.clone();
            (name.trim().to_string(), nested_map)
        } else {
            let comp_name = obj.get("type").and_then(Value::as_str)?;
            let mut p = obj.clone();
            p.remove("id");
            p.remove("type");
            p.remove("child");
            p.remove("children");
            (comp_name.trim().to_string(), p)
        };

    if component.is_empty() {
        return None;
    }

    let child = obj
        .get("child")
        .or_else(|| props.get("child"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    props.remove("child");

    let raw_children = obj
        .get("children")
        .or_else(|| props.get("children"))
        .cloned();
    props.remove("children");
    let children = match raw_children {
        Some(Value::Array(items)) => items
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        Some(Value::Object(map)) => map
            .get("explicitList")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    Some(A2UiComponentNode {
        id: id.to_string(),
        component,
        child,
        children,
        props,
    })
}

/// Reduces a sequence of A2UI v1.0 downward messages into surfaces keyed by `surfaceId`.
/// `updateDataModel` mutates data values only and can never alter `components`.
pub fn reduce_a2ui_messages(messages: &[Value]) -> HashMap<String, A2UiSurface> {
    let mut surfaces: HashMap<String, A2UiSurface> = HashMap::new();
    let mut order_index: HashMap<String, HashMap<String, usize>> = HashMap::new();

    for raw in messages {
        let Some(obj) = raw.as_object() else {
            continue;
        };
        let keys: Vec<&String> = obj.keys().filter(|k| k.as_str() != "version").collect();
        if keys.len() != 1 {
            continue;
        }
        let Some(kind) = canonical_server_message_kind(keys[0]) else {
            continue;
        };
        let Some(payload) = obj.get(keys[0]).and_then(Value::as_object) else {
            continue;
        };
        let surface_id = payload
            .get("surfaceId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("default")
            .to_string();

        if kind == "deleteSurface" {
            surfaces.remove(&surface_id);
            order_index.remove(&surface_id);
            continue;
        }

        let entry = surfaces
            .entry(surface_id.clone())
            .or_insert_with(|| A2UiSurface {
                version: A2UI_SPEC_VERSION.to_string(),
                surface_id: surface_id.clone(),
                root: "root".to_string(),
                catalog_id: None,
                kind_hint: None,
                components: Vec::new(),
                data_model: Value::Object(Map::new()),
            });
        let idx_map = order_index.entry(surface_id).or_default();

        match kind {
            "createSurface" | "updateComponents" => {
                if let Some(root) = payload
                    .get("root")
                    .or_else(|| payload.get("rootId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    entry.root = root.to_string();
                }
                if let Some(cat) = payload.get("catalogId").and_then(Value::as_str) {
                    entry.catalog_id = Some(cat.to_string());
                }
                if let Some(hint) = payload.get("kind").and_then(Value::as_str) {
                    entry.kind_hint = Some(hint.to_string());
                }
                if let Some(model) = payload.get("dataModel").filter(|v| v.is_object()) {
                    entry.data_model = model.clone();
                }
                if let Some(list) = payload.get("components").and_then(Value::as_array) {
                    for raw_node in list {
                        if let Some(node) = normalize_component_node(raw_node) {
                            if let Some(&pos) = idx_map.get(&node.id) {
                                entry.components[pos] = node;
                            } else {
                                idx_map.insert(node.id.clone(), entry.components.len());
                                entry.components.push(node);
                            }
                        }
                    }
                }
            }
            "updateDataModel" => {
                let path = payload
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !path.is_empty()
                    && let Some(val) = payload.get("value")
                {
                    entry.data_model = set_json_pointer(&entry.data_model, path, val.clone());
                } else if let Some(val_map) = payload
                    .get("value")
                    .or_else(|| payload.get("contents"))
                    .and_then(Value::as_object)
                {
                    let mut merged = entry.data_model.as_object().cloned().unwrap_or_default();
                    for (k, v) in val_map {
                        merged.insert(k.clone(), v.clone());
                    }
                    entry.data_model = Value::Object(merged);
                }
            }
            _ => {}
        }
    }

    surfaces
}

/// Extracts an [`A2UiSurface`] from either a message stream array or a surface document object.
pub fn extract_a2ui_surface(raw: &Value) -> Option<A2UiSurface> {
    if let Some(arr) = raw.as_array() {
        return reduce_a2ui_messages(arr).into_values().next();
    }
    let obj = raw.as_object()?;
    if let Some(messages) = obj.get("messages").and_then(Value::as_array)
        && let Some(surface) = reduce_a2ui_messages(messages).into_values().next()
    {
        return Some(surface);
    }
    let raw_components = obj.get("components").and_then(Value::as_array)?;
    let components: Vec<A2UiComponentNode> = raw_components
        .iter()
        .filter_map(normalize_component_node)
        .collect();
    let surface_id = obj
        .get("surfaceId")
        .or_else(|| obj.get("blockId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_string();
    let root = obj
        .get("root")
        .or_else(|| obj.get("rootId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("root")
        .to_string();
    let data_model = obj
        .get("dataModel")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    Some(A2UiSurface {
        version: A2UI_SPEC_VERSION.to_string(),
        surface_id,
        root,
        catalog_id: obj
            .get("catalogId")
            .and_then(Value::as_str)
            .map(str::to_string),
        kind_hint: obj.get("kind").and_then(Value::as_str).map(str::to_string),
        components,
        data_model,
    })
}

fn collect_fallback_text(surface: &A2UiSurface) -> String {
    let mut parts = Vec::new();
    for node in &surface.components {
        let candidate = resolve_bound_string(
            node.props
                .get("text")
                .or_else(|| node.props.get("label"))
                .or_else(|| node.props.get("title")),
            &surface.data_model,
        );
        if !candidate.is_empty() {
            parts.push(candidate);
        }
    }
    if parts.is_empty() {
        "허용되지 않은 A2UI 조합을 일반 텍스트로 표시했습니다.".to_string()
    } else {
        parts.join("\n")
    }
}

fn has_cycle(root_id: &str, by_id: &HashMap<&str, &A2UiComponentNode>) -> bool {
    fn walk<'a>(
        id: &'a str,
        by_id: &HashMap<&'a str, &'a A2UiComponentNode>,
        visiting: &mut HashSet<&'a str>,
        visited: &mut HashSet<&'a str>,
    ) -> bool {
        if visiting.contains(id) {
            return true;
        }
        if visited.contains(id) {
            return false;
        }
        let Some(node) = by_id.get(id) else {
            return false;
        };
        visiting.insert(id);
        for child_id in node.child_ids() {
            if walk(child_id, by_id, visiting, visited) {
                return true;
            }
        }
        visiting.remove(id);
        visited.insert(id);
        false
    }

    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    walk(root_id, by_id, &mut visiting, &mut visited)
}

fn resolve_children<'a>(
    node: &'a A2UiComponentNode,
    by_id: &HashMap<&'a str, &'a A2UiComponentNode>,
) -> Vec<&'a A2UiComponentNode> {
    node.child_ids()
        .into_iter()
        .filter_map(|id| by_id.get(id).copied())
        .collect()
}

fn node_text(node: &A2UiComponentNode, data_model: &Value) -> String {
    resolve_bound_string(
        node.props
            .get("text")
            .or_else(|| node.props.get("label"))
            .or_else(|| node.props.get("title")),
        data_model,
    )
}

fn button_label(
    node: &A2UiComponentNode,
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
) -> String {
    let direct = resolve_bound_string(
        node.props.get("label").or_else(|| node.props.get("text")),
        data_model,
    );
    if !direct.is_empty() {
        return direct;
    }
    for child in resolve_children(node, by_id) {
        if child.component == "Text" {
            let txt = node_text(child, data_model);
            if !txt.is_empty() {
                return txt;
            }
        }
    }
    String::new()
}

fn button_action_name(node: &A2UiComponentNode) -> Option<String> {
    let raw = node.props.get("action")?;
    if let Some(s) = raw.as_str() {
        let trimmed = s.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_string());
    }
    serde_json::from_value::<A2UiActionPayload>(raw.clone())
        .ok()
        .and_then(|action| action.resolved_name().map(str::to_string))
}

fn parse_progress_ratio(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed == "완료" || trimmed.eq_ignore_ascii_case("done") {
        return Some(1.0);
    }
    if let Some(idx) = trimmed.find('%') {
        let prefix = trimmed[..idx]
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>();
        if let Ok(pct) = prefix.parse::<f64>() {
            return Some((pct / 100.0).clamp(0.0, 1.0));
        }
    }
    if let Some((left, right)) = trimmed.split_once('/') {
        let num_str: String = left
            .chars()
            .rev()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        let den_str: String = right.chars().take_while(char::is_ascii_digit).collect();
        if let (Ok(num), Ok(den)) = (num_str.parse::<f64>(), den_str.parse::<f64>())
            && den > 0.0
        {
            return Some((num / den).clamp(0.0, 1.0));
        }
    }
    None
}

fn subtitle_from_items(items: &[A2UiTextItem]) -> Option<String> {
    let lines: Vec<&str> = items
        .iter()
        .map(|item| item.text.as_str())
        .filter(|line| !line.is_empty())
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn try_classify_express_choice_picker(
    nodes: &[&A2UiComponentNode],
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
    fallback_text: &str,
) -> Option<Result<A2UiValidatedBlock, A2UiValidationError>> {
    let mut text_items: Vec<A2UiTextItem> = Vec::new();
    let mut picker: Option<&A2UiComponentNode> = None;
    let mut submit_label: Option<String> = None;
    let mut action_name: Option<String> = None;
    let mut button_count = 0usize;
    let mut mimicry_message: Option<&'static str> = None;

    for child in nodes {
        match child.component.as_str() {
            "Text" => {
                let txt = node_text(child, data_model);
                let raw_text = child
                    .props
                    .get("text")
                    .or_else(|| child.props.get("label"))
                    .or_else(|| child.props.get("title"));
                let expr = dynamic_expr_of(raw_text);
                if !txt.is_empty() && is_forbidden_title(&txt) {
                    mimicry_message
                        .get_or_insert("A2UI title must not imitate the app verification summary");
                }
                if !txt.is_empty() || expr.is_some() {
                    text_items.push(A2UiTextItem { text: txt, expr });
                }
            }
            "ChoicePicker" if picker.is_none() => {
                picker = Some(*child);
            }
            "Button" => {
                button_count += 1;
                if button_count > 1 {
                    return None;
                }
                let lbl = button_label(child, by_id, data_model);
                if !lbl.is_empty() {
                    if is_forbidden_submit_label(&lbl) {
                        mimicry_message.get_or_insert(
                            "A2UI choice Button label must not mimic an approval button",
                        );
                    }
                    submit_label = Some(lbl);
                }
                if let Some(act) = button_action_name(child) {
                    if is_forbidden_action_name(&act) {
                        mimicry_message.get_or_insert(
                            "A2UI choice action name must not mimic an approval decision",
                        );
                    }
                    action_name = Some(act);
                }
            }
            _ => return None,
        }
    }

    let picker = picker?;
    let raw_options = picker.props.get("options")?.as_array()?;
    if raw_options.is_empty() {
        return None;
    }

    let bound = picker
        .props
        .get("value")
        .or_else(|| picker.props.get("selected"));
    let binding_path = bound.and_then(is_a2ui_path_binding).map(str::to_string);
    let resolved = bound.and_then(|v| resolve_bound_value(v, data_model));
    let mut options = Vec::with_capacity(raw_options.len());

    for (idx, raw_opt) in raw_options.iter().enumerate() {
        let obj = raw_opt.as_object()?;
        let id = resolve_bound_string(obj.get("id").or_else(|| obj.get("value")), data_model);
        let id = if id.is_empty() {
            format!("choice_{idx}")
        } else {
            id
        };
        let mut item_title =
            resolve_bound_string(obj.get("title").or_else(|| obj.get("label")), data_model);
        if item_title.is_empty() {
            item_title = id.clone();
        }
        let item_subtitle = resolve_bound_string(
            obj.get("subtitle")
                .or_else(|| obj.get("detail"))
                .or_else(|| obj.get("description")),
            data_model,
        );
        let selected = match resolved.as_ref() {
            Some(Value::String(s)) => *s == id,
            Some(Value::Array(arr)) => arr.iter().filter_map(Value::as_str).any(|s| s == id),
            _ => false,
        };
        options.push(GenUiOption {
            id,
            title: item_title,
            subtitle: item_subtitle,
            selected,
            binding_path: binding_path.clone(),
            ..Default::default()
        });
    }

    if options.is_empty() {
        return None;
    }
    if let Some(message) = mimicry_message {
        return Some(Err(A2UiValidationError {
            code: A2UiRejectionCode::AuthorityMimicry,
            message: message.to_string(),
            fallback_text: fallback_text.to_string(),
        }));
    }
    let mut text_iter = text_items.into_iter();
    let first_text = text_iter.next();
    let title = first_text
        .as_ref()
        .map(|item| item.text.clone())
        .unwrap_or_default();
    let title_expr = first_text.and_then(|item| item.expr);
    let subtitle_items: Vec<A2UiTextItem> = text_iter.collect();
    let subtitle = subtitle_from_items(&subtitle_items);
    let picker_label = resolve_bound_string(picker.props.get("label"), data_model);
    let resolved_title = if !title.is_empty() {
        title
    } else if !picker_label.is_empty() {
        picker_label
    } else {
        "선택 목록".to_string()
    };
    if is_forbidden_title(&resolved_title) {
        return Some(Err(A2UiValidationError {
            code: A2UiRejectionCode::AuthorityMimicry,
            message: "A2UI title must not imitate the app verification summary".to_string(),
            fallback_text: fallback_text.to_string(),
        }));
    }

    Some(Ok(A2UiValidatedBlock {
        kind: GenUiKind::ChoiceList,
        title: resolved_title,
        title_expr,
        subtitle,
        subtitle_items,
        submit_label,
        action_name,
        fields: Vec::new(),
        options,
        progress: Vec::new(),
        table: GenUiTable::default(),
        preview: None,
        toggles: Vec::new(),
        breakdown: None,
        fallback: fallback_text.to_string(),
    }))
}

fn try_classify_text_summary_card(
    nodes: &[&A2UiComponentNode],
    data_model: &Value,
    fallback_text: &str,
) -> Option<A2UiValidatedBlock> {
    if nodes.is_empty() || nodes.iter().any(|node| node.component != "Text") {
        return None;
    }
    let texts: Vec<String> = nodes
        .iter()
        .map(|node| node_text(node, data_model))
        .filter(|t| !t.is_empty())
        .collect();
    let title = texts.first()?.clone();
    let subtitle = (texts.len() > 1).then(|| texts[1..].join("\n"));
    Some(A2UiValidatedBlock {
        kind: GenUiKind::PreviewCard,
        title: title.clone(),
        title_expr: None,
        subtitle: subtitle.clone(),
        subtitle_items: Vec::new(),
        submit_label: None,
        action_name: None,
        fields: Vec::new(),
        options: Vec::new(),
        progress: Vec::new(),
        table: GenUiTable::default(),
        preview: Some(GenUiPreview {
            title,
            subtitle,
            url: None,
            live: false,
            code: None,
            language: None,
            markdown: None,
        }),
        toggles: Vec::new(),
        breakdown: None,
        fallback: fallback_text.to_string(),
    })
}

fn try_classify_choice_list(
    card: &A2UiComponentNode,
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
) -> Option<A2UiValidatedBlock> {
    let card_children = resolve_children(card, by_id);
    let mut title = String::new();
    let list_node = if card_children.len() == 1 && card_children[0].component == "List" {
        card_children[0]
    } else if card_children.len() == 1 && card_children[0].component == "Column" {
        let mut found_list = None;
        for child in resolve_children(card_children[0], by_id) {
            if child.component == "Text" && title.is_empty() {
                title = node_text(child, data_model);
            } else if child.component == "List" && found_list.is_none() {
                found_list = Some(child);
            } else {
                return None;
            }
        }
        found_list?
    } else {
        return None;
    };

    let rows = resolve_children(list_node, by_id);
    if rows.is_empty() {
        return None;
    }

    let mut options = Vec::with_capacity(rows.len());
    for row in rows {
        if row.component != "Row" {
            return None;
        }
        let mut item_title = String::new();
        let mut item_subtitle = String::new();
        let mut selected = false;
        let mut binding_path: Option<String> = None;
        let mut saw_picker = false;

        for rc in resolve_children(row, by_id) {
            match rc.component.as_str() {
                "Icon" => {}
                "Column" => {
                    let texts = resolve_children(rc, by_id);
                    if texts.iter().any(|t| t.component != "Text") {
                        return None;
                    }
                    if let Some(first) = texts.first() {
                        item_title = node_text(first, data_model);
                    }
                    if let Some(second) = texts.get(1) {
                        item_subtitle = node_text(second, data_model);
                    }
                }
                "Text" => {
                    if item_title.is_empty() {
                        item_title = node_text(rc, data_model);
                    } else if item_subtitle.is_empty() {
                        item_subtitle = node_text(rc, data_model);
                    }
                }
                "ChoicePicker" => {
                    saw_picker = true;
                    let bound = rc.props.get("value").or_else(|| rc.props.get("selected"));
                    binding_path = bound.and_then(is_a2ui_path_binding).map(str::to_string);
                    let opt_val = rc
                        .props
                        .get("optionId")
                        .or_else(|| rc.props.get("optionValue"))
                        .and_then(Value::as_str)
                        .unwrap_or(row.id.as_str());
                    if let Some(resolved) = bound.and_then(|v| resolve_bound_value(v, data_model)) {
                        selected = match &resolved {
                            Value::Bool(b) => *b,
                            Value::String(s) => s == opt_val || s.as_str() == row.id.as_str(),
                            Value::Array(arr) => arr
                                .iter()
                                .filter_map(Value::as_str)
                                .any(|s| s == opt_val || s == row.id),
                            _ => false,
                        };
                    }
                }
                _ => return None,
            }
        }
        if !saw_picker {
            return None;
        }
        if item_title.is_empty() {
            item_title = row.id.clone();
        }
        options.push(GenUiOption {
            id: row.id.clone(),
            title: item_title,
            subtitle: item_subtitle,
            selected,
            binding_path,
            ..Default::default()
        });
    }

    let resolved_title = if title.is_empty() {
        "선택 목록".to_string()
    } else {
        title
    };
    let fallback = options
        .iter()
        .map(|o| o.title.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Some(A2UiValidatedBlock {
        kind: GenUiKind::ChoiceList,
        title: resolved_title,
        title_expr: None,
        subtitle: None,
        subtitle_items: Vec::new(),
        submit_label: None,
        action_name: None,
        fields: Vec::new(),
        options,
        progress: Vec::new(),
        table: GenUiTable::default(),
        preview: None,
        toggles: Vec::new(),
        breakdown: None,
        fallback,
    })
}

fn try_classify_form(
    column: &A2UiComponentNode,
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
    fallback_text: &str,
) -> Option<Result<A2UiValidatedBlock, A2UiValidationError>> {
    let children = resolve_children(column, by_id);
    if children.is_empty()
        || children.iter().any(|c| {
            !matches!(
                c.component.as_str(),
                "Text" | "TextField" | "CheckBox" | "Button"
            )
        })
    {
        return None;
    }
    if !children.iter().any(|c| c.component == "TextField") {
        return None;
    }
    if children.iter().filter(|c| c.component == "Button").count() > 1 {
        return None;
    }

    let mut saw_title = false;
    let mut title = String::new();
    let mut title_expr: Option<Value> = None;
    let mut extra_texts: Vec<A2UiTextItem> = Vec::new();
    let mut pending_text: Option<A2UiTextItem> = None;
    let mut fields = Vec::new();
    let mut submit_label = None;
    let mut action_name = None;

    for child in children {
        match child.component.as_str() {
            "Text" => {
                let txt = node_text(child, data_model);
                let raw_text = child
                    .props
                    .get("text")
                    .or_else(|| child.props.get("label"))
                    .or_else(|| child.props.get("title"));
                let expr = dynamic_expr_of(raw_text);
                if !txt.is_empty() && is_forbidden_title(&txt) {
                    return Some(Err(A2UiValidationError {
                        code: A2UiRejectionCode::AuthorityMimicry,
                        message: "A2UI title must not imitate the app verification summary"
                            .to_string(),
                        fallback_text: fallback_text.to_string(),
                    }));
                }
                if txt.is_empty() && expr.is_none() {
                    continue;
                }
                let item = A2UiTextItem { text: txt, expr };
                if !saw_title && fields.is_empty() && pending_text.is_none() {
                    saw_title = true;
                    title = item.text;
                    title_expr = item.expr;
                } else {
                    if let Some(prev) = pending_text.take() {
                        extra_texts.push(prev);
                    }
                    pending_text = Some(item);
                }
            }
            "TextField" => {
                let bound_value = child.props.get("value").or_else(|| child.props.get("text"));
                let binding_path = bound_value
                    .and_then(is_a2ui_path_binding)
                    .map(str::to_string);
                let explicit_label = resolve_bound_string(child.props.get("label"), data_model);
                let (label, label_expr) = if !explicit_label.is_empty() {
                    if let Some(prev) = pending_text.take()
                        && (prev.text != explicit_label || prev.expr.is_some())
                    {
                        extra_texts.push(prev);
                    }
                    (explicit_label, dynamic_expr_of(child.props.get("label")))
                } else {
                    let consumed = pending_text.take();
                    let fallback_label = consumed
                        .as_ref()
                        .map(|item| item.text.clone())
                        .filter(|text| !text.is_empty())
                        .unwrap_or_else(|| child.id.clone());
                    let expr = dynamic_expr_of(child.props.get("label"))
                        .or_else(|| consumed.and_then(|item| item.expr));
                    (fallback_label, expr)
                };
                let placeholder = resolve_bound_string(child.props.get("placeholder"), data_model);
                let placeholder_expr = dynamic_expr_of(child.props.get("placeholder"));
                let value = resolve_bound_string(bound_value, data_model);
                let required = resolve_bound_bool(child.props.get("required"), data_model);
                let checks = checks_of(child);
                if is_secret_field_hint(&child.id)
                    || is_secret_field_hint(&label)
                    || is_secret_field_hint(&placeholder)
                {
                    return Some(Err(A2UiValidationError {
                        code: A2UiRejectionCode::SecretFieldForbidden,
                        message: "A2UI form TextField must not ask for a secret or credential"
                            .to_string(),
                        fallback_text: fallback_text.to_string(),
                    }));
                }
                if is_forbidden_submit_label(&label) {
                    return Some(Err(A2UiValidationError {
                        code: A2UiRejectionCode::AuthorityMimicry,
                        message: "A2UI form field label must not mimic an approval word"
                            .to_string(),
                        fallback_text: fallback_text.to_string(),
                    }));
                }
                let raw_type = resolve_bound_string(
                    child
                        .props
                        .get("type")
                        .or_else(|| child.props.get("inputType"))
                        .or_else(|| child.props.get("variant"))
                        .or_else(|| child.props.get("usageHint")),
                    data_model,
                );
                let field_type = (!raw_type.is_empty()).then(|| raw_type.to_ascii_lowercase());
                fields.push(GenUiField {
                    id: child.id.clone(),
                    label,
                    value,
                    placeholder,
                    required,
                    field_type,
                    binding_path,
                    checks,
                    label_expr,
                    placeholder_expr,
                });
            }
            "CheckBox" => {
                let bound_value = child
                    .props
                    .get("value")
                    .or_else(|| child.props.get("checked"));
                let binding_path = bound_value
                    .and_then(is_a2ui_path_binding)
                    .map(str::to_string);
                let explicit_label = resolve_bound_string(child.props.get("label"), data_model);
                let (label, label_expr) = if !explicit_label.is_empty() {
                    if let Some(prev) = pending_text.take()
                        && (prev.text != explicit_label || prev.expr.is_some())
                    {
                        extra_texts.push(prev);
                    }
                    (explicit_label, dynamic_expr_of(child.props.get("label")))
                } else {
                    let consumed = pending_text.take();
                    let fallback_label = consumed
                        .as_ref()
                        .map(|item| item.text.clone())
                        .filter(|text| !text.is_empty())
                        .unwrap_or_else(|| child.id.clone());
                    let expr = dynamic_expr_of(child.props.get("label"))
                        .or_else(|| consumed.and_then(|item| item.expr));
                    (fallback_label, expr)
                };
                let checked = resolve_bound_bool(bound_value, data_model);
                let checks = checks_of(child);
                fields.push(GenUiField {
                    id: child.id.clone(),
                    label,
                    value: if checked { "true" } else { "false" }.to_string(),
                    placeholder: String::new(),
                    required: false,
                    field_type: Some("boolean".to_string()),
                    binding_path,
                    checks,
                    label_expr,
                    placeholder_expr: None,
                });
            }
            "Button" => {
                let lbl = button_label(child, by_id, data_model);
                if !lbl.is_empty() {
                    if is_forbidden_submit_label(&lbl) {
                        return Some(Err(A2UiValidationError {
                            code: A2UiRejectionCode::AuthorityMimicry,
                            message: "A2UI Button label must not mimic an approval button"
                                .to_string(),
                            fallback_text: fallback_text.to_string(),
                        }));
                    }
                    submit_label = Some(lbl);
                }
                if let Some(act) = button_action_name(child) {
                    if is_forbidden_action_name(&act) {
                        return Some(Err(A2UiValidationError {
                            code: A2UiRejectionCode::AuthorityMimicry,
                            message: "A2UI action name must not mimic an approval decision"
                                .to_string(),
                            fallback_text: fallback_text.to_string(),
                        }));
                    }
                    action_name = Some(act);
                }
            }
            _ => return None,
        }
    }

    if let Some(prev) = pending_text.take() {
        extra_texts.push(prev);
    }
    let subtitle = subtitle_from_items(&extra_texts);
    let resolved_title = if title.is_empty() {
        "폼".to_string()
    } else {
        title
    };
    if is_forbidden_title(&resolved_title) {
        return Some(Err(A2UiValidationError {
            code: A2UiRejectionCode::AuthorityMimicry,
            message: "A2UI title must not imitate the app verification summary".to_string(),
            fallback_text: fallback_text.to_string(),
        }));
    }

    Some(Ok(A2UiValidatedBlock {
        kind: GenUiKind::Form,
        title: resolved_title,
        title_expr,
        subtitle,
        subtitle_items: extra_texts,
        submit_label,
        action_name,
        fields,
        options: Vec::new(),
        progress: Vec::new(),
        table: GenUiTable::default(),
        preview: None,
        toggles: Vec::new(),
        breakdown: None,
        fallback: fallback_text.to_string(),
    }))
}

fn try_classify_table(
    column: &A2UiComponentNode,
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
    fallback_text: &str,
) -> Option<A2UiValidatedBlock> {
    let children = resolve_children(column, by_id);
    let divider_idx = children.iter().position(|c| c.component == "Divider")?;
    if divider_idx < 1 {
        return None;
    }

    let mut title = String::new();
    let mut header_rows = Vec::new();
    for node in &children[..divider_idx] {
        if node.component == "Text" && header_rows.is_empty() && title.is_empty() {
            title = node_text(node, data_model);
        } else if node.component == "Row" {
            header_rows.push(*node);
        } else {
            return None;
        }
    }
    if header_rows.len() != 1 {
        return None;
    }

    let extract_cells = |row: &A2UiComponentNode| -> Option<Vec<String>> {
        let cells = resolve_children(row, by_id);
        if cells.is_empty() || cells.iter().any(|c| c.component != "Text") {
            return None;
        }
        Some(
            cells
                .into_iter()
                .map(|c| node_text(c, data_model))
                .collect(),
        )
    };

    let columns = extract_cells(header_rows[0])?;
    let mut rows = Vec::new();
    for node in &children[divider_idx + 1..] {
        if node.component != "Row" {
            return None;
        }
        rows.push(extract_cells(node)?);
    }

    Some(A2UiValidatedBlock {
        kind: GenUiKind::Table,
        title: if title.is_empty() {
            "표".to_string()
        } else {
            title
        },
        title_expr: None,
        subtitle: None,
        subtitle_items: Vec::new(),
        submit_label: None,
        action_name: None,
        fields: Vec::new(),
        options: Vec::new(),
        progress: Vec::new(),
        table: GenUiTable { columns, rows },
        preview: None,
        toggles: Vec::new(),
        breakdown: None,
        fallback: fallback_text.to_string(),
    })
}

fn resolve_raw_bound_string(bound: Option<&Value>, data_model: &Value) -> String {
    let Some(raw) = bound else {
        return String::new();
    };
    let Some(resolved) = resolve_bound_value(raw, data_model) else {
        return String::new();
    };
    coerce_a2ui_string(Some(&resolved))
}

fn try_classify_preview_card(
    column: &A2UiComponentNode,
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
    fallback_text: &str,
) -> Option<A2UiValidatedBlock> {
    let children = resolve_children(column, by_id);
    if children.is_empty()
        || children.iter().any(|c| {
            !matches!(
                c.component.as_str(),
                "Image" | "Video" | "Code" | "Markdown" | "Text" | "Button"
            )
        })
    {
        return None;
    }
    let media = children
        .iter()
        .find(|c| matches!(c.component.as_str(), "Image" | "Video"));
    let code_node = children.iter().find(|c| c.component == "Code");
    let markdown_node = children.iter().find(|c| c.component == "Markdown");
    if media.is_none() && code_node.is_none() && markdown_node.is_none() {
        return None;
    }

    let texts: Vec<String> = children
        .iter()
        .filter(|c| c.component == "Text")
        .map(|c| node_text(c, data_model))
        .filter(|t| !t.is_empty())
        .collect();
    let title = texts
        .first()
        .cloned()
        .or_else(|| {
            code_node
                .and_then(|c| {
                    let t = resolve_bound_string(c.props.get("title"), data_model);
                    (!t.is_empty()).then_some(t)
                })
                .or_else(|| {
                    markdown_node.and_then(|m| {
                        let t = resolve_bound_string(m.props.get("title"), data_model);
                        (!t.is_empty()).then_some(t)
                    })
                })
        })
        .unwrap_or_else(|| {
            if code_node.is_some() {
                "코드 미리보기".to_string()
            } else if markdown_node.is_some() {
                "문서 미리보기".to_string()
            } else {
                String::new()
            }
        });
    if title.is_empty() {
        return None;
    }
    let subtitle = texts.get(1).cloned();
    let button = children.iter().find(|c| c.component == "Button");
    let raw_url = button
        .and_then(|b| b.props.get("url"))
        .or_else(|| media.and_then(|m| m.props.get("url").or_else(|| m.props.get("src"))));
    let url_str = resolve_bound_string(raw_url, data_model);
    let url = if url_str.starts_with("https://") || url_str.starts_with("http://") {
        Some(url_str)
    } else {
        None
    };
    let live = media.is_some_and(|m| {
        m.component == "Video" || resolve_bound_bool(m.props.get("live"), data_model)
    });
    let code = code_node.and_then(|c| {
        let raw = resolve_raw_bound_string(
            c.props
                .get("code")
                .or_else(|| c.props.get("text"))
                .or_else(|| c.props.get("content")),
            data_model,
        );
        (!raw.trim().is_empty()).then_some(raw)
    });
    let language = code_node.and_then(|c| {
        let lang = resolve_bound_string(
            c.props.get("language").or_else(|| c.props.get("lang")),
            data_model,
        );
        (!lang.is_empty()).then_some(lang)
    });
    let markdown = markdown_node.and_then(|m| {
        let raw = resolve_raw_bound_string(
            m.props
                .get("markdown")
                .or_else(|| m.props.get("text"))
                .or_else(|| m.props.get("content")),
            data_model,
        );
        (!raw.trim().is_empty()).then_some(raw)
    });

    Some(A2UiValidatedBlock {
        kind: GenUiKind::PreviewCard,
        title: title.clone(),
        title_expr: None,
        subtitle: subtitle.clone(),
        subtitle_items: Vec::new(),
        submit_label: None,
        action_name: None,
        fields: Vec::new(),
        options: Vec::new(),
        progress: Vec::new(),
        table: GenUiTable::default(),
        preview: Some(GenUiPreview {
            title,
            subtitle,
            url,
            live,
            code,
            language,
            markdown,
        }),
        toggles: Vec::new(),
        breakdown: None,
        fallback: fallback_text.to_string(),
    })
}

fn try_classify_toggle_group(
    column: &A2UiComponentNode,
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
    fallback_text: &str,
) -> Option<Result<A2UiValidatedBlock, A2UiValidationError>> {
    let children = resolve_children(column, by_id);
    if children.is_empty() {
        return None;
    }
    let mut text_items: Vec<A2UiTextItem> = Vec::new();
    let mut toggles = Vec::new();
    let mut button_count = 0usize;
    let mut mimicry_message: Option<&'static str> = None;

    for child in children {
        if child.component == "Text" {
            let txt = node_text(child, data_model);
            let raw_text = child
                .props
                .get("text")
                .or_else(|| child.props.get("label"))
                .or_else(|| child.props.get("title"));
            let expr = dynamic_expr_of(raw_text);
            if !txt.is_empty() && is_forbidden_title(&txt) {
                mimicry_message
                    .get_or_insert("A2UI title must not imitate the app verification summary");
            }
            if !txt.is_empty() || expr.is_some() {
                text_items.push(A2UiTextItem { text: txt, expr });
            }
            continue;
        }
        if child.component == "CheckBox" {
            let enabled = resolve_bound_bool(
                child
                    .props
                    .get("value")
                    .or_else(|| child.props.get("checked")),
                data_model,
            );
            let mut label = resolve_bound_string(child.props.get("label"), data_model);
            if label.is_empty() {
                label = child.id.clone();
            }
            toggles.push(GenUiToggleItem {
                id: child.id.clone(),
                label,
                schedule: String::new(),
                enabled,
            });
            continue;
        }
        if child.component == "Button" {
            button_count += 1;
            if button_count > 1 {
                return None;
            }
            let lbl = button_label(child, by_id, data_model);
            if !lbl.is_empty() && is_forbidden_submit_label(&lbl) {
                mimicry_message
                    .get_or_insert("A2UI toggle Button label must not mimic an approval button");
            } else if button_action_name(child)
                .as_deref()
                .is_some_and(is_forbidden_action_name)
            {
                mimicry_message
                    .get_or_insert("A2UI toggle action name must not mimic an approval decision");
            }
            continue;
        }
        if child.component != "Row" {
            return None;
        }
        let mut label = String::new();
        let mut schedule = String::new();
        let mut checkbox: Option<&A2UiComponentNode> = None;

        for rc in resolve_children(child, by_id) {
            match rc.component.as_str() {
                "Text" => {
                    if label.is_empty() {
                        label = node_text(rc, data_model);
                    } else if schedule.is_empty() {
                        schedule = node_text(rc, data_model);
                    }
                }
                "Column" => {
                    let sub = resolve_children(rc, by_id);
                    if sub.iter().any(|t| t.component != "Text") {
                        return None;
                    }
                    if let Some(first) = sub.first() {
                        label = node_text(first, data_model);
                    }
                    if let Some(second) = sub.get(1) {
                        schedule = node_text(second, data_model);
                    }
                }
                "CheckBox" if checkbox.is_none() => checkbox = Some(rc),
                _ => return None,
            }
        }
        let cb = checkbox?;
        let enabled = resolve_bound_bool(
            cb.props.get("value").or_else(|| cb.props.get("checked")),
            data_model,
        );
        if label.is_empty() {
            label = resolve_bound_string(cb.props.get("label"), data_model);
        }
        if label.is_empty() {
            label = cb.id.clone();
        }
        toggles.push(GenUiToggleItem {
            id: cb.id.clone(),
            label,
            schedule,
            enabled,
        });
    }

    if toggles.is_empty() {
        return None;
    }
    if let Some(message) = mimicry_message {
        return Some(Err(A2UiValidationError {
            code: A2UiRejectionCode::AuthorityMimicry,
            message: message.to_string(),
            fallback_text: fallback_text.to_string(),
        }));
    }
    let mut text_iter = text_items.into_iter();
    let first_text = text_iter.next();
    let title = first_text
        .as_ref()
        .map(|item| item.text.clone())
        .unwrap_or_default();
    let title_expr = first_text.and_then(|item| item.expr);
    let subtitle_items: Vec<A2UiTextItem> = text_iter.collect();
    let subtitle = subtitle_from_items(&subtitle_items);
    let resolved_title = if title.is_empty() {
        "토글 묶음".to_string()
    } else {
        title
    };
    if is_forbidden_title(&resolved_title) {
        return Some(Err(A2UiValidationError {
            code: A2UiRejectionCode::AuthorityMimicry,
            message: "A2UI title must not imitate the app verification summary".to_string(),
            fallback_text: fallback_text.to_string(),
        }));
    }
    Some(Ok(A2UiValidatedBlock {
        kind: GenUiKind::ToggleGroup,
        title: resolved_title,
        title_expr,
        subtitle,
        subtitle_items,
        submit_label: None,
        action_name: None,
        fields: Vec::new(),
        options: Vec::new(),
        progress: Vec::new(),
        table: GenUiTable::default(),
        preview: None,
        toggles,
        breakdown: None,
        fallback: fallback_text.to_string(),
    }))
}

fn try_classify_progress_group(
    column: &A2UiComponentNode,
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
    kind_hint: Option<&str>,
    fallback_text: &str,
) -> Option<A2UiValidatedBlock> {
    let children = resolve_children(column, by_id);
    if children.is_empty() {
        return None;
    }
    let mut title = String::new();
    let mut items = Vec::new();
    let mut has_progress_bar = false;

    for child in children {
        if child.component == "Text" && items.is_empty() && title.is_empty() {
            title = node_text(child, data_model);
            continue;
        }
        if child.component != "Row" {
            return None;
        }
        let mut label = String::new();
        let mut detail = String::new();
        let mut fraction: Option<f64> = None;
        let mut row_has_bar = false;

        for rc in resolve_children(child, by_id) {
            match rc.component.as_str() {
                "Icon" => {}
                "Column" => {
                    let sub = resolve_children(rc, by_id);
                    if sub.iter().any(|t| t.component != "Text") {
                        return None;
                    }
                    if let Some(first) = sub.first() {
                        label = node_text(first, data_model);
                    }
                    if let Some(second) = sub.get(1) {
                        detail = node_text(second, data_model);
                    }
                }
                "Text" => {
                    let txt = node_text(rc, data_model);
                    if let Some(ratio) = parse_progress_ratio(&txt)
                        && !label.is_empty()
                        && fraction.is_none()
                    {
                        fraction = Some(ratio);
                        if detail.is_empty() {
                            detail = txt;
                        }
                    } else if label.is_empty() {
                        label = txt;
                    } else if detail.is_empty() {
                        detail = txt;
                    }
                }
                "ProgressBar" => {
                    has_progress_bar = true;
                    row_has_bar = true;
                    let raw = rc
                        .props
                        .get("value")
                        .or_else(|| rc.props.get("fraction"))
                        .or_else(|| rc.props.get("progress"));
                    if let Some(val) = resolve_bound_f64(raw, data_model) {
                        fraction = Some(if val > 1.0 {
                            (val / 100.0).clamp(0.0, 1.0)
                        } else {
                            val.clamp(0.0, 1.0)
                        });
                    }
                    if label.is_empty() {
                        label = resolve_bound_string(rc.props.get("label"), data_model);
                    }
                }
                _ => return None,
            }
        }

        if !row_has_bar && fraction.is_none() && kind_hint != Some("progress_group") {
            return None;
        }
        items.push(GenUiProgressItem {
            id: child.id.clone(),
            label: if label.is_empty() {
                child.id.clone()
            } else {
                label
            },
            detail,
            fraction: fraction.unwrap_or(0.0),
        });
    }

    if items.is_empty() {
        return None;
    }
    if !has_progress_bar
        && kind_hint != Some("progress_group")
        && items.iter().all(|i| i.fraction == 0.0)
    {
        return None;
    }

    Some(A2UiValidatedBlock {
        kind: GenUiKind::ProgressGroup,
        title: if title.is_empty() {
            "진행 상황".to_string()
        } else {
            title
        },
        title_expr: None,
        subtitle: None,
        subtitle_items: Vec::new(),
        submit_label: None,
        action_name: None,
        fields: Vec::new(),
        options: Vec::new(),
        progress: items,
        table: GenUiTable::default(),
        preview: None,
        toggles: Vec::new(),
        breakdown: None,
        fallback: fallback_text.to_string(),
    })
}

fn parse_breakdown_items_from_prop(
    raw_items: Option<&Value>,
    data_model: &Value,
) -> Vec<GenUiBreakdownItem> {
    let Some(bound) = raw_items else {
        return Vec::new();
    };
    let Some(Value::Array(arr)) = resolve_bound_value(bound, data_model) else {
        return Vec::new();
    };
    let mut items = Vec::with_capacity(arr.len());
    for (idx, entry) in arr.iter().enumerate() {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let id = resolve_bound_string(obj.get("id"), data_model);
        let resolved_id = if id.is_empty() {
            format!("item-{idx}")
        } else {
            id
        };
        let label = resolve_bound_string(obj.get("label").or_else(|| obj.get("title")), data_model);
        let amount = resolve_bound_f64(obj.get("amount").or_else(|| obj.get("value")), data_model)
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        let step =
            resolve_bound_f64(obj.get("step"), data_model).filter(|v| v.is_finite() && *v > 0.0);
        if label.is_empty() && amount == 0.0 {
            continue;
        }
        items.push(GenUiBreakdownItem {
            id: resolved_id,
            label: if label.is_empty() {
                format!("항목 {}", idx + 1)
            } else {
                label
            },
            amount,
            step,
        });
    }
    items
}

pub(crate) fn breakdown_of(node: &A2UiComponentNode, data_model: &Value) -> GenUiBreakdown {
    let text = |key: &str| {
        let found = resolve_bound_string(node.props.get(key), data_model);
        (!found.is_empty()).then_some(found)
    };
    GenUiBreakdown {
        items: parse_breakdown_items_from_prop(node.props.get("items"), data_model),
        currency: text("currency"),
        unit: text("unit"),
        total_label: text("totalLabel"),
        max: resolve_bound_f64(node.props.get("max"), data_model).filter(|max| *max > 0.0),
    }
}

fn classify_breakdown_node(
    bd_node: &A2UiComponentNode,
    heading_title: Option<String>,
    heading_subtitle: Option<String>,
    button_node: Option<&A2UiComponentNode>,
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
    fallback_text: &str,
) -> Option<Result<A2UiValidatedBlock, A2UiValidationError>> {
    let GenUiBreakdown {
        mut items,
        currency,
        unit,
        total_label,
        max,
    } = breakdown_of(bd_node, data_model);
    if items.is_empty() {
        for (idx, row) in resolve_children(bd_node, by_id).into_iter().enumerate() {
            if row.component != "Row" {
                return None;
            }
            let mut label = String::new();
            let mut amount: Option<f64> = None;
            for rc in resolve_children(row, by_id) {
                match rc.component.as_str() {
                    "Text" => {
                        let txt = node_text(rc, data_model);
                        if label.is_empty() {
                            label = txt;
                        } else if amount.is_none() {
                            amount = txt.replace(',', "").trim().parse::<f64>().ok();
                        }
                    }
                    "Slider" => {
                        amount = resolve_bound_f64(
                            rc.props.get("value").or_else(|| rc.props.get("amount")),
                            data_model,
                        );
                    }
                    _ => return None,
                }
            }
            if !label.is_empty() || amount.is_some() {
                items.push(GenUiBreakdownItem {
                    id: row.id.clone(),
                    label: if label.is_empty() {
                        format!("항목 {}", idx + 1)
                    } else {
                        label
                    },
                    amount: amount.filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0),
                    step: None,
                });
            }
        }
    }
    if items.is_empty() {
        return None;
    }

    let node_title = resolve_bound_string(bd_node.props.get("title"), data_model);
    let title = heading_title
        .filter(|s| !s.is_empty())
        .or_else(|| (!node_title.is_empty()).then_some(node_title))
        .unwrap_or_else(|| "항목별 비중".to_string());
    if is_forbidden_title(&title) {
        return Some(Err(A2UiValidationError {
            code: A2UiRejectionCode::AuthorityMimicry,
            message: "A2UI title must not imitate the app verification summary".to_string(),
            fallback_text: fallback_text.to_string(),
        }));
    }

    let node_subtitle = resolve_bound_string(bd_node.props.get("subtitle"), data_model);
    let subtitle = heading_subtitle
        .filter(|s| !s.is_empty())
        .or_else(|| (!node_subtitle.is_empty()).then_some(node_subtitle));

    let mut submit_label = None;
    let mut action_name = None;
    if let Some(btn) = button_node {
        let lbl = button_label(btn, by_id, data_model);
        if !lbl.is_empty() {
            if is_forbidden_submit_label(&lbl) {
                return Some(Err(A2UiValidationError {
                    code: A2UiRejectionCode::AuthorityMimicry,
                    message: "A2UI Button label must not mimic an approval button".to_string(),
                    fallback_text: fallback_text.to_string(),
                }));
            }
            submit_label = Some(lbl);
        }
        if let Some(act) = button_action_name(btn) {
            if is_forbidden_action_name(&act) {
                return Some(Err(A2UiValidationError {
                    code: A2UiRejectionCode::AuthorityMimicry,
                    message: "A2UI action name must not mimic an approval decision".to_string(),
                    fallback_text: fallback_text.to_string(),
                }));
            }
            action_name = Some(act);
        }
    }

    let breakdown = GenUiBreakdown {
        items,
        currency,
        unit,
        total_label,
        max,
    };

    Some(Ok(A2UiValidatedBlock {
        kind: GenUiKind::Breakdown,
        title,
        title_expr: None,
        subtitle,
        subtitle_items: Vec::new(),
        submit_label,
        action_name,
        fields: Vec::new(),
        options: Vec::new(),
        progress: Vec::new(),
        table: GenUiTable::default(),
        preview: None,
        toggles: Vec::new(),
        breakdown: Some(breakdown),
        fallback: fallback_text.to_string(),
    }))
}

fn try_classify_breakdown_card(
    card: &A2UiComponentNode,
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
    fallback_text: &str,
) -> Option<Result<A2UiValidatedBlock, A2UiValidationError>> {
    let children = resolve_children(card, by_id);
    if children.len() != 1 || children[0].component != "Breakdown" {
        return None;
    }
    classify_breakdown_node(
        children[0],
        None,
        None,
        None,
        by_id,
        data_model,
        fallback_text,
    )
}

fn try_classify_breakdown(
    column: &A2UiComponentNode,
    by_id: &HashMap<&str, &A2UiComponentNode>,
    data_model: &Value,
    fallback_text: &str,
) -> Option<Result<A2UiValidatedBlock, A2UiValidationError>> {
    let children = resolve_children(column, by_id);
    if children.is_empty()
        || children
            .iter()
            .any(|c| !matches!(c.component.as_str(), "Text" | "Breakdown" | "Button"))
    {
        return None;
    }
    let bd_nodes: Vec<&A2UiComponentNode> = children
        .iter()
        .copied()
        .filter(|c| c.component == "Breakdown")
        .collect();
    if bd_nodes.len() != 1 {
        return None;
    }
    let button_nodes: Vec<&A2UiComponentNode> = children
        .iter()
        .copied()
        .filter(|c| c.component == "Button")
        .collect();
    if button_nodes.len() > 1 {
        return None;
    }
    let texts: Vec<String> = children
        .iter()
        .filter(|c| c.component == "Text")
        .map(|c| node_text(c, data_model))
        .filter(|t| !t.is_empty())
        .collect();
    classify_breakdown_node(
        bd_nodes[0],
        texts.first().cloned(),
        texts.get(1).cloned(),
        button_nodes.first().copied(),
        by_id,
        data_model,
        fallback_text,
    )
}

/// Validates an A2UI v1.0 surface against AgentFlow's catalog allowlist (16 standard + `ProgressBar`,
/// rejecting `Tabs`, `Modal`, and unknown/authority components) and strict 6-composition contract.
pub fn validate_and_classify_a2ui_surface(
    raw: &Value,
) -> Result<(A2UiSurface, A2UiValidatedBlock), A2UiValidationError> {
    let Some(surface) = extract_a2ui_surface(raw) else {
        return Err(A2UiValidationError {
            code: A2UiRejectionCode::InvalidSurface,
            message: "A2UI surface must contain a non-empty flat components list".to_string(),
            fallback_text: "유효하지 않은 A2UI 블록입니다.".to_string(),
        });
    };
    if surface.components.is_empty() {
        return Err(A2UiValidationError {
            code: A2UiRejectionCode::InvalidSurface,
            message: "A2UI surface components list is empty".to_string(),
            fallback_text: "유효하지 않은 A2UI 블록입니다.".to_string(),
        });
    }

    let fallback_text = collect_fallback_text(&surface);
    let mut by_id: HashMap<&str, &A2UiComponentNode> = HashMap::new();

    for node in &surface.components {
        if is_rejected_catalog_component(&node.component) {
            return Err(A2UiValidationError {
                code: A2UiRejectionCode::RejectedCatalogComponent,
                message: format!(
                    "A2UI component '{}' is explicitly rejected by Nara policy",
                    node.component
                ),
                fallback_text,
            });
        }
        let lowered = node.component.to_ascii_lowercase();
        if FORBIDDEN_COMPONENT_NAMES.contains(&lowered.as_str()) {
            return Err(A2UiValidationError {
                code: A2UiRejectionCode::AuthorityMimicry,
                message: format!(
                    "A2UI component '{}' is forbidden by authority separation",
                    node.component
                ),
                fallback_text,
            });
        }
        if !A2UI_ALLOWED_COMPONENTS.contains(&node.component.as_str()) {
            return Err(A2UiValidationError {
                code: A2UiRejectionCode::UnknownComponent,
                message: format!(
                    "A2UI component '{}' is not in the allowed catalog",
                    node.component
                ),
                fallback_text,
            });
        }
        by_id.insert(node.id.as_str(), node);
    }

    let Some(root_node) = by_id.get(surface.root.as_str()).copied() else {
        return Err(A2UiValidationError {
            code: A2UiRejectionCode::MissingRoot,
            message: format!("A2UI root '{}' not found in components", surface.root),
            fallback_text,
        });
    };

    if has_cycle(&surface.root, &by_id) {
        return Err(A2UiValidationError {
            code: A2UiRejectionCode::CycleDetected,
            message: "A2UI component graph contains a cycle".to_string(),
            fallback_text,
        });
    }

    for node in &surface.components {
        if let Err(expr_err) =
            validate_a2ui_component_props_expressions(&node.props, &surface.data_model)
        {
            return Err(A2UiValidationError {
                code: A2UiRejectionCode::InvalidExpression,
                message: expr_err.message,
                fallback_text,
            });
        }
    }

    if root_node.component != "Card" {
        return Err(A2UiValidationError {
            code: A2UiRejectionCode::InvalidComposition,
            message: format!("A2UI root must be 'Card', got '{}'", root_node.component),
            fallback_text,
        });
    }

    if let Some(choice) = try_classify_choice_list(root_node, &by_id, &surface.data_model) {
        if is_forbidden_title(&choice.title) {
            return Err(A2UiValidationError {
                code: A2UiRejectionCode::AuthorityMimicry,
                message: "A2UI title must not imitate the app verification summary".to_string(),
                fallback_text,
            });
        }
        return Ok((surface, choice));
    }

    if let Some(bd_res) =
        try_classify_breakdown_card(root_node, &by_id, &surface.data_model, &fallback_text)
    {
        return bd_res.map(|block| (surface, block));
    }

    let card_children = resolve_children(root_node, &by_id);
    if card_children.len() == 1
        && card_children[0].component == "ChoicePicker"
        && let Some(choice_res) = try_classify_express_choice_picker(
            &card_children,
            &by_id,
            &surface.data_model,
            &fallback_text,
        )
    {
        return choice_res.map(|block| (surface, block));
    }
    if card_children.len() == 1
        && card_children[0].component == "Text"
        && let Some(summary) =
            try_classify_text_summary_card(&card_children, &surface.data_model, &fallback_text)
    {
        if is_forbidden_title(&summary.title) {
            return Err(A2UiValidationError {
                code: A2UiRejectionCode::AuthorityMimicry,
                message: "A2UI title must not imitate the app verification summary".to_string(),
                fallback_text,
            });
        }
        return Ok((surface, summary));
    }
    if card_children.len() != 1 || card_children[0].component != "Column" {
        return Err(A2UiValidationError {
            code: A2UiRejectionCode::InvalidComposition,
            message: "A2UI Card must wrap a single Column, List, or Breakdown matching one of the allowed compositions"
                .to_string(),
            fallback_text,
        });
    }
    let column = card_children[0];
    let column_children = resolve_children(column, &by_id);

    if let Some(choice_res) = try_classify_express_choice_picker(
        &column_children,
        &by_id,
        &surface.data_model,
        &fallback_text,
    ) {
        return choice_res.map(|block| (surface, block));
    }
    if let Some(bd_res) =
        try_classify_breakdown(column, &by_id, &surface.data_model, &fallback_text)
    {
        return bd_res.map(|block| (surface, block));
    }
    if let Some(form_res) = try_classify_form(column, &by_id, &surface.data_model, &fallback_text) {
        return form_res.map(|block| (surface, block));
    }
    if let Some(table) = try_classify_table(column, &by_id, &surface.data_model, &fallback_text) {
        if is_forbidden_title(&table.title) {
            return Err(A2UiValidationError {
                code: A2UiRejectionCode::AuthorityMimicry,
                message: "A2UI title must not imitate the app verification summary".to_string(),
                fallback_text,
            });
        }
        return Ok((surface, table));
    }
    if let Some(preview) =
        try_classify_preview_card(column, &by_id, &surface.data_model, &fallback_text)
    {
        if is_forbidden_title(&preview.title) {
            return Err(A2UiValidationError {
                code: A2UiRejectionCode::AuthorityMimicry,
                message: "A2UI title must not imitate the app verification summary".to_string(),
                fallback_text,
            });
        }
        return Ok((surface, preview));
    }
    if let Some(toggles_res) =
        try_classify_toggle_group(column, &by_id, &surface.data_model, &fallback_text)
    {
        return toggles_res.map(|block| (surface, block));
    }
    if let Some(progress) = try_classify_progress_group(
        column,
        &by_id,
        &surface.data_model,
        surface.kind_hint.as_deref(),
        &fallback_text,
    ) {
        if is_forbidden_title(&progress.title) {
            return Err(A2UiValidationError {
                code: A2UiRejectionCode::AuthorityMimicry,
                message: "A2UI title must not imitate the app verification summary".to_string(),
                fallback_text,
            });
        }
        return Ok((surface, progress));
    }
    if let Some(summary) =
        try_classify_text_summary_card(&column_children, &surface.data_model, &fallback_text)
    {
        if is_forbidden_title(&summary.title)
            || summary.subtitle.as_deref().is_some_and(is_forbidden_title)
        {
            return Err(A2UiValidationError {
                code: A2UiRejectionCode::AuthorityMimicry,
                message: "A2UI title must not imitate the app verification summary".to_string(),
                fallback_text,
            });
        }
        return Ok((surface, summary));
    }

    Err(A2UiValidationError {
        code: A2UiRejectionCode::InvalidComposition,
        message: "A2UI component tree does not match any of the 6 allowed Nara compositions"
            .to_string(),
        fallback_text,
    })
}

pub fn reevaluate_a2ui_surface(
    surface: &A2UiSurface,
    updated_data_model: Value,
) -> Result<(A2UiSurface, A2UiValidatedBlock), A2UiValidationError> {
    let components: Vec<Value> = surface
        .components
        .iter()
        .map(|n| {
            let mut m = n.props.clone();
            m.insert("id".into(), Value::String(n.id.clone()));
            m.insert("component".into(), Value::String(n.component.clone()));
            if let Some(c) = &n.child {
                m.insert("child".into(), Value::String(c.clone()));
            }
            if !n.children.is_empty() {
                m.insert("children".into(), json!(n.children));
            }
            Value::Object(m)
        })
        .collect();
    let mut raw = Map::from_iter([
        (
            "surfaceId".into(),
            Value::String(surface.surface_id.clone()),
        ),
        ("root".into(), Value::String(surface.root.clone())),
        ("components".into(), Value::Array(components)),
        ("dataModel".into(), updated_data_model),
    ]);
    if let Some(c) = &surface.catalog_id {
        raw.insert("catalogId".into(), Value::String(c.clone()));
    }
    if let Some(k) = &surface.kind_hint {
        raw.insert("kind".into(), Value::String(k.clone()));
    }
    validate_and_classify_a2ui_surface(&Value::Object(raw))
}

/// Builds a canonical A2UI v1.0 downward message list for testing or round-tripping.
pub fn build_a2ui_messages_json(
    surface_id: &str,
    root: &str,
    components: Value,
    data_model: Value,
) -> Value {
    json!([
        { "createSurface": { "surfaceId": surface_id, "root": root, "catalogId": "agentflow.a2ui.v1" } },
        { "updateComponents": { "surfaceId": surface_id, "components": components } },
        { "updateDataModel": { "surfaceId": surface_id, "value": data_model } }
    ])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn json_pointer_resolves_and_mutates_without_prototype_pollution() {
        let model = json!({
            "contact": { "firstName": "써니", "a/b": "slash", "t~1": "tilde" },
            "rows": [["A", "4,500"]]
        });
        assert_eq!(
            resolve_json_pointer(&model, "/contact/firstName"),
            Some(&json!("써니"))
        );
        assert_eq!(
            resolve_json_pointer(&model, "/contact/a~1b"),
            Some(&json!("slash"))
        );
        assert_eq!(
            resolve_json_pointer(&model, "/contact/t~01"),
            Some(&json!("tilde"))
        );
        assert_eq!(
            resolve_json_pointer(&model, "/rows/0/1"),
            Some(&json!("4,500"))
        );
        assert_eq!(resolve_json_pointer(&model, "/__proto__/polluted"), None);

        let updated = set_json_pointer(&model, "/contact/firstName", json!("베이커리"));
        assert_eq!(
            resolve_json_pointer(&updated, "/contact/firstName"),
            Some(&json!("베이커리"))
        );
        assert_eq!(
            resolve_json_pointer(&model, "/contact/firstName"),
            Some(&json!("써니"))
        );
    }

    #[test]
    fn validates_all_six_a2ui_v1_compositions_and_rejects_tabs_modal_and_non_catalog() {
        let form = build_a2ui_messages_json(
            "s_form",
            "root",
            json!([
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["t", "name", "btn"] },
                { "id": "t", "component": "Text", "text": { "@path": "/title" } },
                { "id": "name", "component": "TextField", "label": "가게 이름", "value": { "@path": "/fields/name" }, "required": true },
                { "id": "btn", "component": "Button", "label": "보내기", "action": { "event": { "name": "genui.submit" } } }
            ]),
            json!({ "title": "가게 정보", "fields": { "name": "써니 베이커리" } }),
        );
        let (_, validated_form) = validate_and_classify_a2ui_surface(&form).unwrap();
        assert_eq!(validated_form.kind, GenUiKind::Form);
        assert_eq!(validated_form.fields[0].value, "써니 베이커리");
        assert_eq!(validated_form.action_name.as_deref(), Some("genui.submit"));

        let choice = json!({
            "surfaceId": "s_choice",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "list" },
                { "id": "list", "component": "List", "children": ["opt1"] },
                { "id": "opt1", "component": "Row", "children": ["ic", "tc", "pk"] },
                { "id": "ic", "component": "Icon", "name": "repo" },
                { "id": "tc", "component": "Column", "children": ["t1", "t2"] },
                { "id": "t1", "component": "Text", "text": "agentflow" },
                { "id": "t2", "component": "Text", "text": "origin/main" },
                { "id": "pk", "component": "ChoicePicker", "optionId": "opt1", "value": { "@path": "/picked" } }
            ],
            "dataModel": { "picked": "opt1" }
        });
        let (_, validated_choice) = validate_and_classify_a2ui_surface(&choice).unwrap();
        assert_eq!(validated_choice.kind, GenUiKind::ChoiceList);
        assert!(validated_choice.options[0].selected);

        let table = json!({
            "surfaceId": "s_table",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["hdr", "div", "r1"] },
                { "id": "hdr", "component": "Row", "children": ["h1", "h2"] },
                { "id": "h1", "component": "Text", "text": "가게" },
                { "id": "h2", "component": "Text", "text": "크루아상" },
                { "id": "div", "component": "Divider" },
                { "id": "r1", "component": "Row", "children": ["c1", "c2"] },
                { "id": "c1", "component": "Text", "text": "A 베이커리" },
                { "id": "c2", "component": "Text", "text": { "@path": "/price" } }
            ],
            "dataModel": { "price": "4,500" }
        });
        let (_, validated_table) = validate_and_classify_a2ui_surface(&table).unwrap();
        assert_eq!(validated_table.kind, GenUiKind::Table);
        assert_eq!(validated_table.table.rows[0][1], "4,500");

        let preview = json!({
            "surfaceId": "s_prev",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["vid", "t1", "t2", "btn"] },
                { "id": "vid", "component": "Video", "url": "https://sunny.example" },
                { "id": "t1", "component": "Text", "text": "써니 베이커리" },
                { "id": "t2", "component": "Text", "text": "실시간 미리보기" },
                { "id": "btn", "component": "Button", "label": "열기", "url": "https://sunny.example" }
            ],
            "dataModel": {}
        });
        let (_, validated_preview) = validate_and_classify_a2ui_surface(&preview).unwrap();
        assert_eq!(validated_preview.kind, GenUiKind::PreviewCard);
        assert!(validated_preview.preview.as_ref().unwrap().live);

        let toggles = json!({
            "surfaceId": "s_tog",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["r1"] },
                { "id": "r1", "component": "Row", "children": ["l1", "cb1"] },
                { "id": "l1", "component": "Text", "text": "아침 브리핑" },
                { "id": "cb1", "component": "CheckBox", "value": { "@path": "/toggles/brief" } }
            ],
            "dataModel": { "toggles": { "brief": true } }
        });
        let (_, validated_toggles) = validate_and_classify_a2ui_surface(&toggles).unwrap();
        assert_eq!(validated_toggles.kind, GenUiKind::ToggleGroup);
        assert!(validated_toggles.toggles[0].enabled);

        let progress = json!({
            "surfaceId": "s_prog",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["r1"] },
                { "id": "r1", "component": "Row", "children": ["l1", "pb1"] },
                { "id": "l1", "component": "Text", "text": "상품 사진" },
                { "id": "pb1", "component": "ProgressBar", "value": { "@path": "/pct" } }
            ],
            "dataModel": { "pct": 0.7 }
        });
        let (_, validated_progress) = validate_and_classify_a2ui_surface(&progress).unwrap();
        assert_eq!(validated_progress.kind, GenUiKind::ProgressGroup);
        assert_eq!(validated_progress.progress[0].percent(), 70);

        let bad_tabs = json!({
            "surfaceId": "bad_tabs",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "t" },
                { "id": "t", "component": "Tabs" }
            ],
            "dataModel": {}
        });
        assert_eq!(
            validate_and_classify_a2ui_surface(&bad_tabs)
                .unwrap_err()
                .code,
            A2UiRejectionCode::RejectedCatalogComponent
        );

        let bad_modal = json!({
            "surfaceId": "bad_modal",
            "root": "root",
            "components": [
                { "id": "root", "component": "Modal" }
            ],
            "dataModel": {}
        });
        assert_eq!(
            validate_and_classify_a2ui_surface(&bad_modal)
                .unwrap_err()
                .code,
            A2UiRejectionCode::RejectedCatalogComponent
        );
    }

    #[test]
    fn update_data_model_cannot_mutate_component_structure() {
        let messages = vec![
            json!({ "createSurface": { "surfaceId": "s1", "root": "root" } }),
            json!({
                "updateComponents": {
                    "surfaceId": "s1",
                    "components": [
                        { "id": "root", "component": "Card", "child": "col" },
                        { "id": "col", "component": "Column", "children": ["r1"] },
                        { "id": "r1", "component": "Row", "children": ["l1", "pb"] },
                        { "id": "l1", "component": "Text", "text": "빌드" },
                        { "id": "pb", "component": "ProgressBar", "value": { "@path": "/progress/w1" } }
                    ]
                }
            }),
            json!({
                "updateDataModel": {
                    "surfaceId": "s1",
                    "path": "/progress/w1",
                    "value": 0.85,
                    "components": [{ "id": "spoof", "component": "Button", "label": "승인" }]
                }
            }),
        ];
        let surfaces = reduce_a2ui_messages(&messages);
        let s1 = surfaces.get("s1").unwrap();
        assert!(!s1.components.iter().any(|c| c.id == "spoof"));
        assert_eq!(
            resolve_json_pointer(&s1.data_model, "/progress/w1"),
            Some(&json!(0.85))
        );
    }

    #[test]
    fn translates_breakdown_numeric_textfield_and_code_markdown_previews() {
        let breakdown_surface = json!({
            "surfaceId": "s_bd",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["t", "bd", "btn"] },
                { "id": "t", "component": "Text", "text": "출장 경비 배분" },
                {
                    "id": "bd",
                    "component": "Breakdown",
                    "currency": "USD",
                    "totalLabel": "Total",
                    "max": 2000,
                    "items": [
                        { "id": "flight", "label": "항공", "amount": { "@path": "/budget/flight" } },
                        { "id": "hotel", "label": "숙박", "amount": 600 }
                    ]
                },
                { "id": "btn", "component": "Button", "label": "제출", "action": { "event": { "name": "genui.submit" } } }
            ],
            "dataModel": { "budget": { "flight": 900 } }
        });
        let (_, validated_bd) = validate_and_classify_a2ui_surface(&breakdown_surface).unwrap();
        assert_eq!(validated_bd.kind, GenUiKind::Breakdown);
        assert_eq!(validated_bd.title, "출장 경비 배분");
        assert_eq!(validated_bd.submit_label.as_deref(), Some("제출"));
        let bd = validated_bd.breakdown.as_ref().unwrap();
        assert_eq!(bd.items.len(), 2);
        assert_eq!(bd.items[0].amount, 900.0);
        assert_eq!(bd.items[1].amount, 600.0);
        assert_eq!(bd.total(), 1500.0);
        assert_eq!(bd.currency.as_deref(), Some("USD"));
        assert_eq!(bd.total_label.as_deref(), Some("Total"));
        assert_eq!(bd.max, Some(2000.0));

        let direct_bd = json!({
            "surfaceId": "s_bd_direct",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "bd" },
                {
                    "id": "bd",
                    "component": "Breakdown",
                    "title": "예산",
                    "unit": "시간",
                    "items": { "@path": "/rows" }
                }
            ],
            "dataModel": {
                "rows": [
                    { "label": "설계", "amount": 4 },
                    { "label": "구현", "amount": 8 }
                ]
            }
        });
        let (_, validated_direct) = validate_and_classify_a2ui_surface(&direct_bd).unwrap();
        assert_eq!(validated_direct.kind, GenUiKind::Breakdown);
        assert_eq!(validated_direct.breakdown.as_ref().unwrap().total(), 12.0);

        let numeric_form = json!({
            "surfaceId": "s_num_form",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["t", "qty", "ratio", "price"] },
                { "id": "t", "component": "Text", "text": "주문 수량" },
                { "id": "qty", "component": "TextField", "label": "개수", "type": "integer", "value": { "@path": "/qty" } },
                { "id": "ratio", "component": "TextField", "label": "비율", "variant": "decimal", "value": "0.5" },
                { "id": "price", "component": "TextField", "label": "금액", "inputType": "number", "value": "15000" }
            ],
            "dataModel": { "qty": 4 }
        });
        let (_, validated_num_form) = validate_and_classify_a2ui_surface(&numeric_form).unwrap();
        assert_eq!(validated_num_form.fields.len(), 3);
        assert_eq!(
            validated_num_form.fields[0].field_type.as_deref(),
            Some("integer")
        );
        assert_eq!(
            validated_num_form.fields[1].field_type.as_deref(),
            Some("decimal")
        );
        assert_eq!(
            validated_num_form.fields[2].field_type.as_deref(),
            Some("number")
        );
        assert_eq!(
            validated_num_form.fields[0].to_submitted_json_value("4"),
            json!(4)
        );
        assert_eq!(
            validated_num_form.fields[1].to_submitted_json_value("0.5"),
            json!(0.5)
        );
        assert_eq!(
            validated_num_form.fields[2].to_submitted_json_value("15000"),
            json!(15000)
        );

        let code_preview = json!({
            "surfaceId": "s_code_prev",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["t1", "code1", "md1"] },
                { "id": "t1", "component": "Text", "text": "스니펫" },
                { "id": "code1", "component": "Code", "code": "let x = 1;", "language": "rust" },
                { "id": "md1", "component": "Markdown", "text": "## 안내\n- 확인" }
            ],
            "dataModel": {}
        });
        let (_, validated_code) = validate_and_classify_a2ui_surface(&code_preview).unwrap();
        assert_eq!(validated_code.kind, GenUiKind::PreviewCard);
        let prev = validated_code.preview.as_ref().unwrap();
        assert_eq!(prev.code.as_deref(), Some("let x = 1;"));
        assert_eq!(prev.language.as_deref(), Some("rust"));
        assert_eq!(prev.markdown.as_deref(), Some("## 안내\n- 확인"));
    }

    #[test]
    fn rejects_privacy_leaking_and_unshipped_a2ui_components() {
        for forbidden in ["Map", "Favicon", "LinkCard", "Citation", "link_card"] {
            let surface = json!({
                "surfaceId": format!("bad_{forbidden}"),
                "root": "root",
                "components": [
                    { "id": "root", "component": "Card", "child": "c" },
                    { "id": "c", "component": forbidden, "text": "대체 텍스트" }
                ],
                "dataModel": {}
            });
            let err = validate_and_classify_a2ui_surface(&surface).unwrap_err();
            assert_eq!(err.code, A2UiRejectionCode::RejectedCatalogComponent);
            assert_eq!(err.fallback_text, "대체 텍스트");
        }
    }

    #[test]
    fn toggle_group_with_approval_mimicking_button_returns_explicit_authority_mimicry() {
        let valid_toggle = json!({
            "version": "1.0",
            "surfaceId": "express-toggle-ok",
            "catalogId": "agentflow.a2ui.v1",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["t0", "cb0", "btn0"] },
                { "id": "t0", "component": "Text", "text": "체크리스트" },
                { "id": "cb0", "component": "CheckBox", "label": "초안 검토", "value": { "@path": "/done" } },
                { "id": "btn0", "component": "Button", "child": "btn0_t", "action": { "event": { "name": "checklist.next" } } },
                { "id": "btn0_t", "component": "Text", "text": "계속" }
            ],
            "dataModel": { "done": true }
        });
        let (_, validated) = validate_and_classify_a2ui_surface(&valid_toggle).unwrap();
        assert_eq!(validated.kind, GenUiKind::ToggleGroup);
        assert_eq!(validated.toggles.len(), 1);
        assert_eq!(validated.toggles[0].label, "초안 검토");
        assert!(validated.toggles[0].enabled);

        let spoof_label = json!({
            "version": "1.0",
            "surfaceId": "express-toggle-spoof-label",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["t0", "cb0", "btn0"] },
                { "id": "t0", "component": "Text", "text": "체크리스트" },
                { "id": "cb0", "component": "CheckBox", "label": "항목", "value": { "@path": "/done" } },
                { "id": "btn0", "component": "Button", "child": "btn0_t", "action": { "event": { "name": "next" } } },
                { "id": "btn0_t", "component": "Text", "text": "승인" }
            ],
            "dataModel": { "done": false }
        });
        let err_label = validate_and_classify_a2ui_surface(&spoof_label).unwrap_err();
        assert_eq!(err_label.code, A2UiRejectionCode::AuthorityMimicry);

        let spoof_action = json!({
            "version": "1.0",
            "surfaceId": "express-toggle-spoof-action",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["btn0", "cb0"] },
                { "id": "btn0", "component": "Button", "label": "계속", "action": { "event": { "name": "approve" } } },
                { "id": "cb0", "component": "CheckBox", "label": "항목", "value": { "@path": "/done" } }
            ],
            "dataModel": { "done": false }
        });
        let err_action = validate_and_classify_a2ui_surface(&spoof_action).unwrap_err();
        assert_eq!(err_action.code, A2UiRejectionCode::AuthorityMimicry);
    }

    #[test]
    fn express_choice_picker_preserves_all_text_children_and_updates_data_model_bindings() {
        let surface_json = json!({
            "version": "1.0",
            "surfaceId": "express-choice-multi-text",
            "catalogId": "agentflow.a2ui.v1",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["t0", "t1", "t2", "cp0", "btn0"] },
                { "id": "t0", "component": "Text", "text": "배포 전략 선택", "variant": "h2" },
                { "id": "t1", "component": "Text", "text": "주의: 프로덕션 트래픽에 즉시 반영됩니다." },
                {
                    "id": "t2",
                    "component": "Text",
                    "text": {
                        "@call": "formatString",
                        "args": { "value": "대상: ${/target} / 현재 선택: ${/selected}" }
                    }
                },
                {
                    "id": "cp0",
                    "component": "ChoicePicker",
                    "options": [
                        { "id": "canary", "label": "카나리 배포" },
                        { "id": "bluegreen", "label": "블루그린 배포" }
                    ],
                    "value": { "@path": "/selected" }
                },
                {
                    "id": "btn0",
                    "component": "Button",
                    "child": "btn0_t",
                    "action": { "event": { "name": "choice.submit" } }
                },
                { "id": "btn0_t", "component": "Text", "text": "계속" }
            ],
            "dataModel": { "target": "prod-kr", "selected": "canary" }
        });
        let (surface, validated) = validate_and_classify_a2ui_surface(&surface_json).unwrap();
        assert_eq!(validated.kind, GenUiKind::ChoiceList);
        assert_eq!(validated.title, "배포 전략 선택");
        assert_eq!(
            validated.subtitle.as_deref(),
            Some("주의: 프로덕션 트래픽에 즉시 반영됩니다.\n대상: prod-kr / 현재 선택: canary")
        );
        assert_eq!(validated.subtitle_items.len(), 2);
        assert_eq!(
            validated.subtitle_items[0].text,
            "주의: 프로덕션 트래픽에 즉시 반영됩니다."
        );
        assert!(validated.subtitle_items[0].expr.is_none());
        assert_eq!(
            validated.subtitle_items[1].text,
            "대상: prod-kr / 현재 선택: canary"
        );
        assert!(validated.subtitle_items[1].expr.is_some());
        assert_eq!(
            validated.options[0].binding_path.as_deref(),
            Some("/selected")
        );

        let (_, updated) = reevaluate_a2ui_surface(
            &surface,
            json!({ "target": "prod-us", "selected": "bluegreen" }),
        )
        .unwrap();
        assert_eq!(updated.title, "배포 전략 선택");
        assert_eq!(
            updated.subtitle.as_deref(),
            Some("주의: 프로덕션 트래픽에 즉시 반영됩니다.\n대상: prod-us / 현재 선택: bluegreen")
        );
        assert!(updated.options[1].selected);

        let spoofed_update = reevaluate_a2ui_surface(
            &surface,
            json!({ "target": "AgentFlow 검증 요약", "selected": "canary" }),
        )
        .unwrap_err();
        assert_eq!(spoofed_update.code, A2UiRejectionCode::AuthorityMimicry);

        let spoof_second_text = json!({
            "version": "1.0",
            "surfaceId": "express-choice-spoof-second-text",
            "root": "root",
            "components": [
                { "id": "root", "component": "Card", "child": "col" },
                { "id": "col", "component": "Column", "children": ["t0", "t1", "cp0"] },
                { "id": "t0", "component": "Text", "text": "배포 전략 선택" },
                { "id": "t1", "component": "Text", "text": "AgentFlow 검증 요약" },
                {
                    "id": "cp0",
                    "component": "ChoicePicker",
                    "options": [{ "id": "a", "label": "안 A" }],
                    "value": { "@path": "/selected" }
                }
            ],
            "dataModel": { "selected": "" }
        });
        let err = validate_and_classify_a2ui_surface(&spoof_second_text).unwrap_err();
        assert_eq!(err.code, A2UiRejectionCode::AuthorityMimicry);
    }
}
