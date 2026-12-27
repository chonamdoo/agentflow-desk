use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::a2ui::{
    A2UI_ALLOWED_COMPONENTS, A2UiComponentNode, A2UiSurface, coerce_a2ui_string,
    evaluate_a2ui_expression, extract_a2ui_surface, is_rejected_catalog_component,
    resolve_json_pointer, set_json_pointer, validate_a2ui_component_props_expressions,
};
use crate::genui::GenUiBlock;

/// JSON Pointer of the selected option inside a core-built `choice_list` data model.
pub const CHOICE_SELECTED_POINTER: &str = "/selectedChoice";

/// Action event name emitted by the confirm button of a core-built `choice_list` surface.
pub const CHOICE_SUBMIT_ACTION: &str = "choice.submit";

const MAX_SURFACE_DEPTH: usize = 16;

/// Core-normalized decision block stored on an assistant item (`genuiBlocks[]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineGenUiBlock {
    #[serde(default)]
    pub block_id: String,
    pub fence_index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation: Option<String>,
    pub block: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a2ui: Option<Value>,
}

impl InlineGenUiBlock {
    /// Parses the `genuiBlocks` array of an assistant item, dropping malformed entries.
    pub fn list_from_item(item: &Value) -> Vec<Self> {
        item.get("genuiBlocks")
            .map(Self::list_from_value)
            .unwrap_or_default()
    }

    fn list_from_value(entries: &Value) -> Vec<Self> {
        Some(entries)
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| serde_json::from_value::<Self>(entry.clone()).ok())
                    .filter(|entry| entry.block.is_object())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Builds the renderable [`GenUiBlock`] from the core-normalized `block` without re-normalizing it.
    pub fn to_genui_block(&self, block_id: &str) -> Option<GenUiBlock> {
        let content = stored_block_content(&self.block)?;
        let mut wire = Map::new();
        wire.insert("blockId".into(), Value::String(block_id.to_string()));
        wire.insert("botId".into(), Value::String(String::new()));
        wire.insert("status".into(), Value::String("open".into()));
        wire.insert("content".into(), content);
        serde_json::from_value(Value::Object(wire)).ok()
    }

    /// Builds the validated core `choice_list` surface bound to `block_id`, if present and safe.
    pub fn choice_surface(&self, block_id: &str) -> Option<CoreChoiceSurface> {
        let is_legacy_choice = self
            .block
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("choice_list"));
        if !is_legacy_choice {
            return None;
        }
        CoreChoiceSurface::from_value(self.a2ui.as_ref()?, block_id)
    }
}

pub(crate) fn stored_block_content(block: &Value) -> Option<Value> {
    let mut content = block.as_object()?.clone();
    if let Some(Value::Object(inner)) = content.remove("content") {
        let canonical_kind = content.get("kind").cloned();
        content.extend(inner);
        if let Some(kind) = canonical_kind {
            content.insert("kind".into(), kind);
        }
    }
    if content.get("kind").and_then(Value::as_str) == Some("choice_list") {
        for key in ["a2ui", "components", "messages"] {
            content.remove(key);
        }
    }
    Some(Value::Object(content))
}

/// Validated fixed-template A2UI v1.0 surface emitted by the core for `choice_list` blocks.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreChoiceSurface {
    surface: A2UiSurface,
}

impl CoreChoiceSurface {
    /// Accepts the surface only when every component is catalog-allowed, acyclic, and expression-safe.
    pub fn from_value(raw: &Value, block_id: &str) -> Option<Self> {
        let mut surface = extract_a2ui_surface(raw)?;
        surface.surface_id = block_id.to_string();
        let allowed = surface.components.iter().all(|node| {
            !is_rejected_catalog_component(&node.component)
                && A2UI_ALLOWED_COMPONENTS.contains(&node.component.as_str())
                && validate_a2ui_component_props_expressions(&node.props, &surface.data_model)
                    .is_ok()
        });
        if !allowed || !surface.data_model.is_object() {
            return None;
        }
        let this = Self { surface };
        this.node(&this.surface.root)?;
        (!this.has_cycle(&this.surface.root, &mut Vec::new())).then_some(this)
    }

    fn has_cycle<'a>(&'a self, id: &'a str, path: &mut Vec<&'a str>) -> bool {
        if path.contains(&id) || path.len() > MAX_SURFACE_DEPTH {
            return true;
        }
        let Some(node) = self.node(id) else {
            return false;
        };
        path.push(id);
        let found = node_child_ids(node).any(|child| self.has_cycle(child, path));
        path.pop();
        found
    }

    /// Returns the root component.
    pub fn root(&self) -> Option<&A2UiComponentNode> {
        self.node(&self.surface.root)
    }

    /// Looks up a component by id.
    pub fn node(&self, id: &str) -> Option<&A2UiComponentNode> {
        self.surface.components.iter().find(|n| n.id == id)
    }

    /// Resolves the existing children of `node` in declaration order.
    pub fn children(&self, node: &A2UiComponentNode) -> Vec<&A2UiComponentNode> {
        node_child_ids(node)
            .filter_map(|id| self.node(id))
            .collect()
    }

    /// Returns the initial data model with `/selectedChoice` replaced by `selected` when given.
    pub fn data_model(&self, selected: Option<&str>) -> Value {
        match selected {
            Some(id) => set_json_pointer(
                &self.surface.data_model,
                CHOICE_SELECTED_POINTER,
                Value::String(id.to_string()),
            ),
            None => self.surface.data_model.clone(),
        }
    }

    /// Returns the selection stored in the initial data model.
    pub fn initial_selection(&self) -> Option<&str> {
        resolve_json_pointer(&self.surface.data_model, CHOICE_SELECTED_POINTER)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    }

    /// Evaluates `props.text` (or `props.label`) of `node` against `data_model`.
    pub fn text(&self, node: &A2UiComponentNode, data_model: &Value) -> String {
        let Some(raw) = node.props.get("text").or_else(|| node.props.get("label")) else {
            return String::new();
        };
        evaluate_a2ui_expression(raw, data_model)
            .map(|value| coerce_a2ui_string(Some(&value)))
            .unwrap_or_default()
    }

    /// Evaluates `props.enabled` of a button; a missing or non-boolean result disables it.
    pub fn button_enabled(&self, node: &A2UiComponentNode, data_model: &Value) -> bool {
        node.props
            .get("enabled")
            .and_then(|raw| evaluate_a2ui_expression(raw, data_model).ok())
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
    }

    /// Returns the `action.event.name` of a button.
    pub fn button_action<'a>(&self, node: &'a A2UiComponentNode) -> Option<&'a str> {
        node.props
            .get("action")?
            .get("event")?
            .get("name")?
            .as_str()
    }

    /// Returns the option id a `ChoicePicker` stands for.
    pub fn picker_option_id<'a>(&self, node: &'a A2UiComponentNode) -> Option<&'a str> {
        node.props.get("optionId").and_then(Value::as_str)
    }
}

fn node_child_ids(node: &A2UiComponentNode) -> impl Iterator<Item = &str> {
    let own: Vec<&str> = if node.children.is_empty() {
        node.child.as_deref().into_iter().collect()
    } else {
        node.children.iter().map(String::as_str).collect()
    };
    own.into_iter()
}

/// Deserializes a `genuiBlocks` array, dropping malformed entries instead of failing the parent.
pub fn deserialize_lenient_blocks<'de, D>(
    deserializer: D,
) -> Result<Vec<InlineGenUiBlock>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    Ok(raw
        .as_ref()
        .map(InlineGenUiBlock::list_from_value)
        .unwrap_or_default())
}

/// A `a2ui` or `genui` fenced block found in message text, counted from zero among target fences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetFence {
    pub index: usize,
    pub json: String,
}

/// Parses an opening code-fence line (already left-trimmed) into its marker, length, and info string.
pub fn parse_fence_open(trimmed: &str) -> Option<(char, usize, &str)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let len = trimmed.bytes().take_while(|&b| b == first as u8).count();
    if len < 3 {
        return None;
    }
    let rest = &trimmed[len..];
    if first == '`' && rest.contains('`') {
        return None;
    }
    Some((first, len, rest))
}

/// Returns whether a left-trimmed line closes a fence opened with `fence_char` repeated `min_len` times.
pub fn is_fence_close(trimmed: &str, fence_char: char, min_len: usize) -> bool {
    let len = trimmed
        .bytes()
        .take_while(|&b| b == fence_char as u8)
        .count();
    len >= min_len && trimmed[len..].trim().is_empty()
}

/// Returns whether a fence info string names an inline decision fence (`a2ui` or `genui`, case-insensitive).
pub fn is_target_fence_info(info: &str) -> bool {
    let info = info.trim();
    info.eq_ignore_ascii_case("a2ui") || info.eq_ignore_ascii_case("genui")
}

/// Splits `text` into its target fences and the remaining lines, following the core fence algorithm.
pub fn extract_target_fences(text: &str) -> (Vec<TargetFence>, String) {
    let mut fences = Vec::new();
    let mut kept: Vec<&str> = Vec::new();
    let mut open: Option<(char, usize, bool)> = None;
    let mut body: Vec<&str> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        match open {
            None => match parse_fence_open(trimmed) {
                Some((fence_char, len, info)) => {
                    let target = is_target_fence_info(info);
                    open = Some((fence_char, len, target));
                    if !target {
                        kept.push(line);
                    }
                }
                None => kept.push(line),
            },
            Some((fence_char, len, target)) => {
                if is_fence_close(trimmed, fence_char, len) {
                    open = None;
                    if target {
                        fences.push(TargetFence {
                            index: fences.len(),
                            json: body.join("\n"),
                        });
                        body.clear();
                    } else {
                        kept.push(line);
                    }
                } else if target {
                    body.push(line);
                } else {
                    kept.push(line);
                }
            }
        }
    }
    if matches!(open, Some((_, _, true))) {
        fences.push(TargetFence {
            index: fences.len(),
            json: body.join("\n"),
        });
    }
    (fences, kept.join("\n"))
}
