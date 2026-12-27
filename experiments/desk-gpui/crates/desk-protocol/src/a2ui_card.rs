use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use af_protocol::a2ui_express::{
    A2UI_REFUSAL_MESSAGE, A2UI_WIRE_VERSION, A2UiCardResolution, A2UiCatalogProfile,
    A2UiCompileOptions, A2UiFallbackKind, A2UiReplayMode, is_allowed_model_reply_action,
    is_forbidden_trust_field_key, resolve_a2ui_express_card, resolve_a2ui_wire_card,
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::{Map, Value, json};

use crate::a2ui::{
    A2UI_SPEC_VERSION, A2UiComponentNode, A2UiRejectionCode, A2UiSurface, A2UiValidatedBlock,
    breakdown_of, coerce_a2ui_string, evaluate_a2ui_checks, evaluate_a2ui_expression,
    is_a2ui_path_binding, resolve_bound_value, sanitize_a2ui_live_text, set_json_pointer,
    validate_and_classify_a2ui_surface,
};
use crate::genui::{
    GenUiKind, is_decision_title, is_forbidden_submit_label, is_forbidden_title,
    is_secret_field_hint,
};
use crate::mcp::redact_secrets_in_text;

pub const A2UI_REFUSAL_LINE: &str = A2UI_REFUSAL_MESSAGE;

pub(crate) const A2UI_REFUSED_CODES: [A2UiRejectionCode; 3] = [
    A2UiRejectionCode::RejectedCatalogComponent,
    A2UiRejectionCode::AuthorityMimicry,
    A2UiRejectionCode::SecretFieldForbidden,
];

const SURFACE_ID: &str = "desk-card";
const INPUTS_PER_PAGE: usize = 4;
const FOLD_LINE_CHARS: usize = 40;
const FOLD_MAX_LINES: usize = 3;
const MAX_CARD_DEPTH: usize = 16;
const WIRE_OPERATIONS: [&str; 7] = [
    "createSurface",
    "beginRendering",
    "updateComponents",
    "surfaceUpdate",
    "updateDataModel",
    "dataModelUpdate",
    "deleteSurface",
];
const SURFACE_FIELDS: [&str; 6] = [
    "surfaceId",
    "catalogId",
    "root",
    "rootId",
    "components",
    "dataModel",
];
const MULTIPLE_SELECTION: &str = "multipleSelection";
const REQUIRED_MESSAGE: &str = "필수 입력 항목입니다.";
const CHECK_FALLBACK_MESSAGE: &str = "입력값을 확인해 주세요.";
const DATE_MESSAGE: &str = "날짜를 2026-12-30처럼 적어 주세요.";
const TIME_MESSAGE: &str = "시각을 14:30처럼 적어 주세요.";
const DATE_TIME_MESSAGE: &str = "날짜와 시각을 2026-12-30 14:30처럼 적어 주세요.";
const EMPTY_CARD_TEXT: &str = "표시할 글이 없는 카드예요.";
#[derive(Debug, Clone, PartialEq)]
pub enum A2UiCardView {
    Composed(Arc<A2UiComposedCard>),
    Refused,
    TextOnly(String),
}

impl A2UiCardView {
    pub fn resolve(raw: &Value) -> Option<Self> {
        let mut resolution = resolve_surface(raw)?;
        if resolution.kind == A2UiFallbackKind::Refused {
            return Some(Self::Refused);
        }
        if resolution.kind == A2UiFallbackKind::MalformedPlainText {
            return Some(Self::from_resolution(resolution));
        }
        let legacy = validate_and_classify_a2ui_surface(raw);
        match &legacy {
            Err(err) if A2UI_REFUSED_CODES.contains(&err.code) => return Some(Self::Refused),
            Ok((surface, block)) if !legacy_would_drop(surface, block) => return None,
            _ => {}
        }
        let is_choice = legacy.is_ok_and(|(_, block)| block.kind == GenUiKind::ChoiceList);
        if let Some(surface) = resolution.surface.as_mut().filter(|_| is_choice) {
            for node in &mut surface.components {
                if node.component == "ChoicePicker" {
                    node.props.insert("required".to_string(), json!(true));
                }
            }
        }
        Some(Self::from_resolution(resolution))
    }

    pub fn from_source(raw: &str) -> Self {
        Self::from_resolution(resolve_source(raw))
    }

    pub fn words_from_source(raw: &str) -> Self {
        match Self::from_source(raw) {
            Self::Composed(card) if card.state(&HashMap::new()).is_refused() => Self::Refused,
            Self::Composed(card) => Self::text_only(card.words()),
            other => other,
        }
    }

    fn from_resolution(resolution: A2UiCardResolution) -> Self {
        match (resolution.kind, resolution.surface) {
            (A2UiFallbackKind::Refused, _) => Self::Refused,
            (A2UiFallbackKind::Rendered, Some(surface)) => {
                Self::Composed(Arc::new(A2UiComposedCard {
                    surface: A2UiSurface {
                        version: A2UI_SPEC_VERSION.to_string(),
                        surface_id: surface.surface_id,
                        root: surface.root,
                        catalog_id: Some(surface.catalog_id),
                        kind_hint: None,
                        components: surface
                            .components
                            .into_iter()
                            .map(|node| A2UiComponentNode {
                                id: node.id,
                                component: node.component,
                                child: node.child,
                                children: node.children,
                                props: node.props.into_iter().collect(),
                            })
                            .collect(),
                        data_model: surface.data_model,
                    },
                }))
            }
            _ => Self::text_only(
                resolution
                    .fallback
                    .map(|fallback| fallback.text)
                    .unwrap_or_default(),
            ),
        }
    }

    pub fn from_server_fallback(content: &Value) -> Option<Self> {
        let nested = content.get("fallback");
        let field = |key: &str| {
            content
                .get(key)
                .or_else(|| nested.and_then(|inner| inner.get(key)))
        };
        if field("allowComposerReply").and_then(Value::as_bool) == Some(false) {
            return Some(Self::Refused);
        }
        let text = field("text")
            .and_then(Value::as_str)
            .or_else(|| content.get("fallbackText").and_then(Value::as_str))?;
        Some(Self::text_only(text.to_string()))
    }

    fn text_only(text: String) -> Self {
        let clean = text
            .lines()
            .map(sanitize_a2ui_live_text)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if is_forbidden_title(&clean) {
            return Self::Refused;
        }
        Self::TextOnly(if clean.is_empty() {
            EMPTY_CARD_TEXT.to_string()
        } else {
            clean
        })
    }

    pub fn is_text_only(&self) -> bool {
        matches!(self, Self::TextOnly(_))
    }
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Composed(_) => "composed_card",
            Self::Refused => "refused_card",
            Self::TextOnly(_) => "text_only_card",
        }
    }

    pub(crate) fn title(&self) -> Option<String> {
        match self {
            Self::Composed(card) => card.state(&HashMap::new()).title(),
            Self::Refused | Self::TextOnly(_) => None,
        }
    }
    pub fn plain_text(&self) -> String {
        match self {
            Self::Composed(card) => card.words(),
            Self::Refused => A2UI_REFUSAL_LINE.to_string(),
            Self::TextOnly(text) => text.clone(),
        }
    }
}
pub fn is_refused_a2ui_source(raw: &str) -> bool {
    resolve_source(raw).kind == A2UiFallbackKind::Refused
}

fn resolve_source(raw: &str) -> A2UiCardResolution {
    let trimmed = raw.trim();
    let wrapped;
    let source = if trimmed.starts_with('<') {
        trimmed
    } else {
        wrapped = format!("<a2ui-json>\n{trimmed}\n</a2ui-json>");
        wrapped.as_str()
    };
    resolve_a2ui_express_card(source, &A2UiCompileOptions::for_untrusted_model(SURFACE_ID))
}

fn card_options() -> A2UiCompileOptions {
    A2UiCompileOptions {
        catalog_profile: A2UiCatalogProfile::ExtendedV1,
        ..A2UiCompileOptions::for_untrusted_model(SURFACE_ID)
    }
}

fn surface_message(document: &Map<String, Value>) -> Value {
    let fields: Map<String, Value> = SURFACE_FIELDS
        .iter()
        .filter_map(|key| {
            let value = document.get(*key).filter(|value| !value.is_null())?;
            Some((key.to_string(), value.clone()))
        })
        .collect();
    json!({
        "version": document.get("version").cloned().unwrap_or_else(|| json!(A2UI_WIRE_VERSION)),
        "createSurface": fields,
    })
}

fn resolve_surface(raw: &Value) -> Option<A2UiCardResolution> {
    let live = |messages: &[Value]| {
        resolve_a2ui_wire_card(messages, &card_options(), A2UiReplayMode::Live)
    };
    if let Some(messages) = raw.as_array() {
        return Some(live(messages));
    }
    let document = raw.as_object()?;
    if document.keys().any(|key| is_forbidden_trust_field_key(key)) {
        return Some(refused());
    }
    if let Some(messages) = document.get("messages").and_then(Value::as_array) {
        return Some(live(messages));
    }
    if WIRE_OPERATIONS.iter().any(|op| document.contains_key(*op)) {
        return Some(live(std::slice::from_ref(raw)));
    }
    document
        .get("components")
        .is_some_and(Value::is_array)
        .then(|| live(&[surface_message(document)]))
}

fn refused() -> A2UiCardResolution {
    A2UiCardResolution {
        kind: A2UiFallbackKind::Refused,
        surface: None,
        fallback: None,
        unknown_components: Vec::new(),
        legacy_kind: None,
        auto_dispatch_actions: false,
    }
}

fn legacy_would_drop(surface: &A2UiSurface, block: &A2UiValidatedBlock) -> bool {
    let count = |wanted: fn(&str) -> bool| {
        surface
            .components
            .iter()
            .filter(|node| wanted(&node.component))
            .count()
    };
    let buttons = count(|name| name == "Button");
    match block.kind {
        GenUiKind::ChoiceList => {
            is_decision_title(&block.title)
                || (buttons > 0
                    && surface
                        .components
                        .iter()
                        .any(|node| outgrows_choice_list(node, &surface.data_model)))
        }
        GenUiKind::ToggleGroup => buttons > 0,
        GenUiKind::PreviewCard => {
            buttons > 0
                || count(|name| name == "Text") > 2
                || count(|name| name == "Code") > 1
                || count(|name| name == "Markdown") > 1
                || count(|name| A2UiMediaKind::from_component(name).is_some()) > 1
        }
        GenUiKind::Breakdown => count(|name| name == "Text") > 2 + buttons,
        _ => false,
    }
}

fn outgrows_choice_list(node: &A2UiComponentNode, model: &Value) -> bool {
    let resolve = |raw: Option<&Value>| raw.and_then(|raw| resolve_bound_value(raw, model));
    let has_checks = ["checks", "@checks"]
        .iter()
        .any(|key| node.props.contains_key(*key));
    match node.component.as_str() {
        "Button" => has_checks,
        "ChoicePicker" => {
            has_checks
                || resolve(node.props.get("variant")) == Some(json!(MULTIPLE_SELECTION))
                || resolve(bound_value(node)).is_some_and(|value| value.is_array())
        }
        _ => false,
    }
}

fn bound_value(node: &A2UiComponentNode) -> Option<&Value> {
    let selected = || {
        node.props
            .get("selected")
            .filter(|_| node.component == "ChoicePicker")
    };
    node.props.get("value").or_else(selected)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum A2UiMediaKind {
    Image,
    Video,
    Audio,
}

impl A2UiMediaKind {
    pub const ALL: [Self; 3] = [Self::Image, Self::Video, Self::Audio];

    pub fn from_component(component: &str) -> Option<Self> {
        match component {
            "Image" => Some(Self::Image),
            "Video" => Some(Self::Video),
            "AudioPlayer" => Some(Self::Audio),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Image => "그림",
            Self::Video => "영상",
            Self::Audio => "음성",
        }
    }
}

fn is_input(component: &str) -> bool {
    matches!(
        component,
        "TextField" | "CheckBox" | "Slider" | "ChoicePicker" | "DateTimeInput"
    )
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiFold {
    pub head: usize,
    pub end: usize,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct A2UiBreakdownRow {
    pub label: String,
    pub amount: String,
    pub share: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiButtonState {
    pub label: String,
    pub messages: Vec<String>,
    pub enabled: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2UiCardReply {
    pub values: BTreeMap<String, String>,
    pub text: String,
}
#[derive(Debug, Clone, PartialEq)]
pub struct A2UiComposedCard {
    surface: A2UiSurface,
}

impl A2UiComposedCard {
    pub fn surface(&self) -> &A2UiSurface {
        &self.surface
    }

    pub fn node(&self, id: &str) -> Option<&A2UiComponentNode> {
        self.surface.components.iter().find(|node| node.id == id)
    }

    pub fn children(&self, node: &A2UiComponentNode) -> Vec<&A2UiComponentNode> {
        node.child_ids()
            .into_iter()
            .filter_map(|id| self.node(id))
            .collect()
    }
    pub fn reachable(&self) -> Vec<&A2UiComponentNode> {
        self.node(&self.surface.root)
            .map(|root| self.descendants(root))
            .unwrap_or_default()
    }

    fn words(&self) -> String {
        let drafts = HashMap::new();
        let state = self.state(&drafts);
        self.reachable()
            .into_iter()
            .map(|node| state.words(node))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn asks(&self) -> bool {
        self.reachable()
            .iter()
            .any(|node| is_input(&node.component) || node.component == "Button")
    }

    fn opens(&self, node: &A2UiComponentNode, free_buttons: bool) -> bool {
        match node.component.as_str() {
            "Card" | "Column" => true,
            "Row" | "List" => {
                let inputs = self.count_inside(node, is_input);
                inputs > INPUTS_PER_PAGE
                    || self.count_inside(node, |name| name == "ChoicePicker") > 1
                    || (free_buttons
                        && inputs > 0
                        && self.count_inside(node, |name| name == "Button") > 0)
            }
            _ => false,
        }
    }

    fn flatten<'a>(
        &'a self,
        node: &'a A2UiComponentNode,
        free_buttons: bool,
        seen: &mut HashSet<&'a str>,
        out: &mut Vec<&'a A2UiComponentNode>,
    ) {
        if !seen.insert(&node.id) {
            return;
        }
        if !self.opens(node, free_buttons) {
            out.push(node);
            return;
        }
        for child in self.children(node) {
            self.flatten(child, free_buttons, seen, out);
        }
    }

    fn blocks(&self, free_buttons: bool) -> Vec<&A2UiComponentNode> {
        let mut out = Vec::new();
        if let Some(root) = self.node(&self.surface.root) {
            self.flatten(root, free_buttons, &mut HashSet::new(), &mut out);
        }
        out
    }

    fn descendants<'a>(&'a self, node: &'a A2UiComponentNode) -> Vec<&'a A2UiComponentNode> {
        let mut seen = HashSet::new();
        let mut stack = vec![node];
        let mut out = Vec::new();
        while let Some(next) = stack.pop() {
            if !seen.insert(next.id.as_str()) {
                continue;
            }
            out.push(next);
            stack.extend(self.children(next).into_iter().rev());
        }
        out
    }

    fn count_inside(&self, node: &A2UiComponentNode, wanted: fn(&str) -> bool) -> usize {
        self.descendants(node)
            .iter()
            .filter(|inner| wanted(&inner.component))
            .count()
    }
    pub fn pages(&self) -> Vec<Vec<&A2UiComponentNode>> {
        let pages = self.paginate(self.blocks(false));
        if pages.len() > 1 {
            self.paginate(self.blocks(true))
        } else {
            pages
        }
    }

    fn paginate<'a>(&self, blocks: Vec<&'a A2UiComponentNode>) -> Vec<Vec<&'a A2UiComponentNode>> {
        let (buttons, content): (Vec<_>, Vec<_>) = blocks.into_iter().partition(|block| {
            self.count_inside(block, |name| name == "Button") > 0
                && self.count_inside(block, is_input) == 0
        });
        let mut pages = vec![Vec::new()];
        let (mut inputs, mut pickers) = (0, 0);
        for block in content {
            let more_inputs = self.count_inside(block, is_input);
            let more_pickers = self.count_inside(block, |name| name == "ChoicePicker");
            let full = inputs + more_inputs > INPUTS_PER_PAGE || (more_pickers > 0 && pickers > 0);
            if more_inputs > 0 && inputs > 0 && full {
                pages.push(Vec::new());
                (inputs, pickers) = (0, 0);
            }
            if let Some(page) = pages.last_mut() {
                page.push(block);
            }
            inputs += more_inputs;
            pickers += more_pickers;
        }
        if let Some(page) = pages.last_mut() {
            page.extend(buttons);
        }
        pages
    }
    pub fn draft_key(node: &A2UiComponentNode) -> &str {
        bound_value(node)
            .and_then(is_a2ui_path_binding)
            .filter(|pointer| !pointer.is_empty())
            .unwrap_or(&node.id)
    }
    pub fn state<'a>(&'a self, drafts: &'a HashMap<String, String>) -> A2UiCardState<'a> {
        let mut model = self.surface.data_model.clone();
        for node in self.reachable() {
            let key = Self::draft_key(node);
            if is_input(&node.component)
                && key != node.id
                && let Some(raw) = drafts.get(key)
            {
                model = set_json_pointer(&model, key, decode_draft(node, raw));
            }
        }
        A2UiCardState {
            card: self,
            drafts,
            model,
        }
    }
}

fn decode_draft(node: &A2UiComponentNode, raw: &str) -> Value {
    match node.component.as_str() {
        "CheckBox" => Value::Bool(raw == "true"),
        "Slider" => serde_json::from_str::<Value>(raw)
            .ok()
            .filter(Value::is_number)
            .unwrap_or_else(|| Value::String(raw.to_string())),
        "ChoicePicker" => serde_json::from_str::<Value>(raw)
            .ok()
            .filter(Value::is_array)
            .unwrap_or_else(|| Value::String(raw.to_string())),
        _ => Value::String(raw.to_string()),
    }
}

fn display(value: &Value) -> String {
    match value {
        Value::Array(items) => items
            .iter()
            .map(display)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        other => coerce_a2ui_string(Some(other)),
    }
}

fn is_true(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::String(text) => text.trim().eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .filter(|number: &f64| number.is_finite())
}
#[derive(Debug, Clone)]
pub struct A2UiCardState<'a> {
    card: &'a A2UiComposedCard,
    drafts: &'a HashMap<String, String>,
    model: Value,
}

impl<'a> A2UiCardState<'a> {
    fn resolve(&self, raw: Option<&Value>) -> Value {
        raw.and_then(|bound| evaluate_a2ui_expression(bound, &self.model).ok())
            .unwrap_or(Value::Null)
    }
    pub fn prop_text(&self, node: &A2UiComponentNode, key: &str) -> String {
        display(&self.resolve(node.props.get(key)))
            .lines()
            .map(sanitize_a2ui_live_text)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string()
    }

    pub fn source_text(&self, node: &A2UiComponentNode) -> String {
        let own = if node.component == "Code" {
            "code"
        } else {
            "markdown"
        };
        [own, "text", "content"]
            .into_iter()
            .map(|key| display(&self.resolve(node.props.get(key))))
            .find(|text| !text.trim().is_empty())
            .unwrap_or_default()
            .lines()
            .map(source_line)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn breakdown(
        &self,
        node: &A2UiComponentNode,
    ) -> (Vec<A2UiBreakdownRow>, Option<(String, String)>) {
        let model = breakdown_of(node, &self.model);
        let items = self.resolve(node.props.get("items"));
        let rows: Vec<A2UiBreakdownRow> = items
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| {
                let pick = |keys: [&str; 2]| {
                    let found = keys.iter().find_map(|key| item.get(key));
                    self.resolve(found)
                };
                let raw = pick(["amount", "value"]);
                let number = as_number(&raw).filter(|number| *number >= 0.0);
                let label = if item.is_object() {
                    display(&pick(["label", "title"]))
                } else {
                    display(item)
                };
                A2UiBreakdownRow {
                    label: sanitize_a2ui_live_text(&label),
                    amount: number.map_or_else(
                        || sanitize_a2ui_live_text(&display(&raw)),
                        |number| model.format_amount(number),
                    ),
                    share: model.share_for(number.unwrap_or_default()),
                }
            })
            .filter(|row| !row.label.is_empty() || !row.amount.is_empty())
            .collect();
        let total = (model.total() > 0.0).then(|| {
            (
                sanitize_a2ui_live_text(model.effective_total_label()),
                model.format_amount(model.total()),
            )
        });
        (rows, total)
    }

    fn words(&self, node: &A2UiComponentNode) -> String {
        match node.component.as_str() {
            "Text" => self.prop_text(node, "text"),
            "Button" => self.button_label(node),
            "Code" | "Markdown" => self.source_text(node),
            "Breakdown" => {
                let (rows, total) = self.breakdown(node);
                rows.into_iter()
                    .map(|row| (row.label, row.amount))
                    .chain(total)
                    .map(|(label, amount)| format!("{label} {amount}").trim().to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            "ChoicePicker" => std::iter::once(self.prop_text(node, "label"))
                .chain(self.options(node).into_iter().map(|(_, label)| label))
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            name => match A2UiMediaKind::from_component(name) {
                Some(kind) => self.media(node, kind).0,
                None => self.prop_text(node, "label"),
            },
        }
    }

    pub fn prop_number(&self, node: &A2UiComponentNode, key: &str) -> Option<f64> {
        as_number(&self.resolve(node.props.get(key)))
    }

    pub fn prop_bool(&self, node: &A2UiComponentNode, key: &str) -> Option<bool> {
        node.props
            .get(key)
            .map(|raw| is_true(&self.resolve(Some(raw))))
    }

    pub fn value(&self, node: &A2UiComponentNode) -> Value {
        match self.drafts.get(&node.id) {
            Some(raw) if A2UiComposedCard::draft_key(node) == node.id => decode_draft(node, raw),
            _ => self.resolve(bound_value(node)),
        }
    }

    pub fn value_text(&self, node: &A2UiComponentNode) -> String {
        display(&self.value(node))
    }

    pub fn is_checked(&self, node: &A2UiComponentNode) -> bool {
        is_true(&self.value(node))
    }
    pub fn options(&self, node: &A2UiComponentNode) -> Vec<(String, String)> {
        let resolved = self.resolve(node.props.get("options"));
        let raw = node.props.get("options").filter(|value| value.is_array());
        let Some(items) = raw.unwrap_or(&resolved).as_array() else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|item| {
                let pick = |keys: [&str; 2]| {
                    let found = keys.iter().find_map(|key| item.get(key));
                    display(&self.resolve(found))
                };
                let id = pick(["id", "value"]);
                let label = sanitize_a2ui_live_text(&pick(["label", "title"]));
                (!id.trim().is_empty()).then(|| {
                    let shown = if label.is_empty() {
                        sanitize_a2ui_live_text(&id)
                    } else {
                        label
                    };
                    (id, shown)
                })
            })
            .collect()
    }

    pub fn is_multiple(&self, node: &A2UiComponentNode) -> bool {
        self.prop_text(node, "variant") == MULTIPLE_SELECTION || self.value(node).is_array()
    }

    pub fn picked(&self, node: &A2UiComponentNode) -> Vec<String> {
        match self.value(node) {
            Value::Array(items) => items.iter().map(display).collect(),
            other => vec![display(&other)],
        }
        .into_iter()
        .filter(|id| !id.is_empty())
        .collect()
    }
    pub fn pick(&self, node: &A2UiComponentNode, option_id: &str) -> String {
        if !self.is_multiple(node) {
            return option_id.to_string();
        }
        let mut picked = self.picked(node);
        match picked.iter().position(|id| id == option_id) {
            Some(at) => {
                picked.remove(at);
            }
            None => picked.push(option_id.to_string()),
        }
        json!(picked).to_string()
    }
    pub fn slider(&self, node: &A2UiComponentNode) -> (f64, f64, f64, f64) {
        let min = self.prop_number(node, "min").unwrap_or(0.0);
        let max = self
            .prop_number(node, "max")
            .filter(|max| *max > min)
            .unwrap_or(min.max(0.0) + 100.0);
        let step = self
            .prop_number(node, "step")
            .filter(|step| *step > 0.0)
            .unwrap_or(1.0);
        let value = as_number(&self.value(node)).unwrap_or(min).clamp(min, max);
        (value, min, max, step)
    }
    pub fn slide(&self, node: &A2UiComponentNode, steps: f64) -> String {
        let (value, min, max, step) = self.slider(node);
        let index = ((value - min) / step).round() + steps;
        let moved = (min + index * step).clamp(min, max);
        coerce_a2ui_string(Some(&json!((moved * 1e6).round() / 1e6)))
    }
    pub fn percent(&self, node: &A2UiComponentNode) -> u8 {
        let max = self
            .prop_number(node, "max")
            .filter(|max| *max > 0.0)
            .unwrap_or(1.0);
        let value = self.prop_number(node, "value").unwrap_or(0.0);
        ((value / max).clamp(0.0, 1.0) * 100.0).round() as u8
    }
    pub fn media(&self, node: &A2UiComponentNode, kind: A2UiMediaKind) -> (String, Option<String>) {
        let name = ["alt", "title", "description"]
            .into_iter()
            .map(|key| self.prop_text(node, key))
            .find(|text| !text.is_empty())
            .unwrap_or_else(|| kind.word().to_string());
        let url = display(&self.resolve(node.props.get("url")));
        let safe = url::Url::parse(url.trim())
            .ok()
            .filter(|parsed| {
                parsed.scheme() == "https"
                    && parsed.username().is_empty()
                    && parsed.password().is_none()
            })
            .map(|parsed| parsed.to_string());
        (name, safe)
    }

    pub fn button_label(&self, node: &A2UiComponentNode) -> String {
        for key in ["label", "text"] {
            let direct = self.prop_text(node, key);
            if !direct.is_empty() {
                return direct;
            }
        }
        self.card
            .descendants(node)
            .into_iter()
            .filter(|inner| inner.component == "Text")
            .map(|inner| self.prop_text(inner, "text"))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn check_messages(&self, node: &A2UiComponentNode) -> Vec<String> {
        let merged;
        let checks = match (node.props.get("checks"), node.props.get("@checks")) {
            (Some(Value::Array(own)), Some(Value::Array(at))) => {
                merged = Value::Array(own.iter().chain(at).cloned().collect());
                Some(&merged)
            }
            (own, at) => own.or(at),
        };
        match evaluate_a2ui_checks(checks, &self.model) {
            Ok(outcome) => outcome
                .failures
                .into_iter()
                .map(|failure| failure.message)
                .collect(),
            Err(_) => vec![CHECK_FALLBACK_MESSAGE.to_string()],
        }
    }

    fn date_message(&self, node: &A2UiComponentNode) -> Option<&'static str> {
        let raw = self.drafts.get(A2UiComposedCard::draft_key(node))?.trim();
        if raw.is_empty() {
            return None;
        }
        let (date, time) = self.date_parts(node);
        let (ok, message) = match (date, time) {
            (true, true) => (
                ["%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M"]
                    .iter()
                    .any(|format| NaiveDateTime::parse_from_str(raw, format).is_ok()),
                DATE_TIME_MESSAGE,
            ),
            (false, true) => (
                NaiveTime::parse_from_str(raw, "%H:%M").is_ok(),
                TIME_MESSAGE,
            ),
            _ => (
                NaiveDate::parse_from_str(raw, "%Y-%m-%d").is_ok(),
                DATE_MESSAGE,
            ),
        };
        (!ok).then_some(message)
    }
    pub fn date_parts(&self, node: &A2UiComponentNode) -> (bool, bool) {
        let time = self.prop_bool(node, "enableTime").unwrap_or(false);
        let date = self.prop_bool(node, "enableDate").unwrap_or(true) || !time;
        (date, time)
    }
    pub fn input_errors(&self, node: &A2UiComponentNode) -> Vec<String> {
        if !is_input(&node.component) {
            return Vec::new();
        }
        let mut messages = Vec::new();
        if self.prop_bool(node, "required").unwrap_or(false) {
            let missing = match node.component.as_str() {
                "CheckBox" => !self.is_checked(node),
                "ChoicePicker" => {
                    let picked = self.picked(node);
                    !self.options(node).iter().any(|(id, _)| picked.contains(id))
                }
                _ => self.value_text(node).trim().is_empty(),
            };
            if missing {
                messages.push(REQUIRED_MESSAGE.to_string());
            }
        }
        if node.component == "DateTimeInput"
            && let Some(message) = self.date_message(node)
        {
            messages.push(message.to_string());
        }
        for message in self.check_messages(node) {
            if !messages.contains(&message) {
                messages.push(message);
            }
        }
        messages
    }
    pub fn is_refused(&self) -> bool {
        self.card
            .surface
            .components
            .iter()
            .any(|node| match node.component.as_str() {
                "Button" => is_forbidden_submit_label(&self.button_label(node)),
                "Text" => is_forbidden_title(&self.prop_text(node, "text")),
                name if is_input(name) => ["label", "name", "placeholder", "hint"]
                    .iter()
                    .any(|key| is_secret_field_hint(&self.prop_text(node, key))),
                _ => false,
            })
    }

    pub fn unanswered(&self) -> Vec<&'a A2UiComponentNode> {
        self.card
            .reachable()
            .into_iter()
            .filter(|node| !self.input_errors(node).is_empty())
            .collect()
    }

    pub fn button(&self, node: &A2UiComponentNode) -> A2UiButtonState {
        let messages = self.check_messages(node);
        let enabled = self.prop_bool(node, "enabled").unwrap_or(true)
            && messages.is_empty()
            && action_name(node).is_some_and(is_allowed_model_reply_action)
            && self.unanswered().is_empty()
            && !self.is_refused();
        A2UiButtonState {
            label: self.button_label(node),
            messages,
            enabled,
        }
    }

    pub fn title(&self) -> Option<String> {
        self.card
            .blocks(false)
            .into_iter()
            .find(|node| node.component == "Text")
            .map(|node| self.prop_text(node, "text"))
            .filter(|text| !text.is_empty())
    }

    fn answer(&self, node: &A2UiComponentNode) -> String {
        match node.component.as_str() {
            "CheckBox" if self.is_checked(node) => "예".to_string(),
            "CheckBox" => "아니요".to_string(),
            "ChoicePicker" => {
                let options = self.options(node);
                self.picked(node)
                    .into_iter()
                    .map(|id| {
                        options
                            .iter()
                            .find(|(known, _)| *known == id)
                            .map_or(id.clone(), |(_, label)| label.clone())
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            }
            _ => self.value_text(node).trim().to_string(),
        }
    }
    fn answer_key(&self, node: &A2UiComponentNode) -> String {
        let name = self.prop_text(node, "name");
        match A2UiComposedCard::draft_key(node) {
            pointer if pointer != node.id => pointer.trim_start_matches('/').to_string(),
            _ if !name.is_empty() => name,
            _ => node.id.clone(),
        }
    }

    pub fn submitted_drafts(&self, values: &Value) -> HashMap<String, String> {
        let reachable = self.card.reachable();
        let sent_as = |node: &A2UiComponentNode| {
            let pointer = A2UiComposedCard::draft_key(node);
            let renamed = reachable
                .iter()
                .filter_map(|button| action_context(button))
                .flatten()
                .find(|(_, bound)| is_a2ui_path_binding(bound) == Some(pointer))
                .and_then(|(key, _)| values.get(key));
            renamed.or_else(|| values.get(self.answer_key(node)))
        };
        reachable
            .iter()
            .filter(|node| is_input(&node.component))
            .filter_map(|node| {
                let sent = sent_as(node)?;
                let raw = match node.component.as_str() {
                    "ChoicePicker" if self.is_multiple(node) => self.sent_options(node, sent),
                    _ => display(sent),
                };
                Some((A2UiComposedCard::draft_key(node).to_string(), raw))
            })
            .collect()
    }

    fn sent_options(&self, node: &A2UiComponentNode, sent: &Value) -> String {
        if sent.is_array() {
            return sent.to_string();
        }
        let sent = format!(", {}, ", display(sent));
        let picked: Vec<String> = self
            .options(node)
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| sent.contains(&format!(", {id}, ")))
            .collect();
        json!(picked).to_string()
    }

    pub fn reply(&self, button: &A2UiComponentNode) -> Option<A2UiCardReply> {
        let state = self.button(button);
        if !state.enabled {
            return None;
        }
        let mut inputs = BTreeMap::new();
        let mut lines: Vec<String> = Vec::new();
        let reachable = self.card.reachable();
        for node in reachable.iter().filter(|node| is_input(&node.component)) {
            let name = self.prop_text(node, "name");
            let raw = self.value_text(node);
            if !raw.is_empty() {
                inputs.insert(self.answer_key(node), raw);
            }
            let label = Some(self.prop_text(node, "label"))
                .filter(|text| !text.is_empty())
                .unwrap_or(name);
            let answer = self.answer(node);
            match (answer.is_empty(), label.is_empty()) {
                (true, _) => {}
                (false, true) => lines.push(answer),
                (false, false) => lines.push(format!("{label}: {answer}")),
            }
        }
        let context: BTreeMap<String, String> = action_context(button)
            .into_iter()
            .flatten()
            .map(|(key, bound)| (key.clone(), display(&self.resolve(Some(bound)))))
            .collect();
        let values = if context.is_empty() {
            if !state.label.is_empty() {
                inputs
                    .entry("reply".to_string())
                    .or_insert_with(|| state.label.clone());
            }
            inputs
        } else {
            context
        };
        let text = if lines.is_empty() {
            state.label
        } else {
            let buttons = reachable
                .iter()
                .filter(|node| node.component == "Button")
                .count();
            self.title()
                .into_iter()
                .chain(lines)
                .chain((buttons >= 2).then_some(state.label))
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        };
        Some(A2UiCardReply { values, text })
    }
    pub fn fold(&self, page: &[&A2UiComponentNode]) -> Option<A2UiFold> {
        if !self.card.asks() {
            return None;
        }
        let end = page
            .iter()
            .position(|block| {
                self.card
                    .count_inside(block, |name| is_input(name) || name == "Button")
                    > 0
            })
            .unwrap_or(page.len());
        let lines_in = |blocks: &[&A2UiComponentNode]| -> usize {
            blocks
                .iter()
                .flat_map(|block| self.card.descendants(block))
                .map(|node| match node.component.as_str() {
                    "Text" | "Code" | "Markdown" | "Breakdown" => self
                        .words(node)
                        .lines()
                        .map(|line| line.chars().count().div_ceil(FOLD_LINE_CHARS).max(1))
                        .sum::<usize>()
                        .max(1),
                    "Image" | "Video" | "AudioPlayer" | "ProgressBar" => 1,
                    _ => 0,
                })
                .sum()
        };
        let head = usize::from(page[..end].first().is_some_and(|block| {
            lines_in(&page[..1]) == 1
                && self.card.count_inside(block, |name| {
                    !matches!(name, "Row" | "Text" | "Icon" | "Divider")
                }) == 0
        }));
        let lines = lines_in(&page[..end]);
        if lines <= FOLD_MAX_LINES || end <= head {
            return None;
        }
        let hidden: Vec<&A2UiComponentNode> = page[head..end]
            .iter()
            .flat_map(|block| self.card.descendants(block))
            .collect();
        let counts: Vec<String> = A2UiMediaKind::ALL
            .into_iter()
            .filter_map(|kind| {
                let count = hidden
                    .iter()
                    .filter(|node| A2UiMediaKind::from_component(&node.component) == Some(kind))
                    .count();
                (count > 0).then(|| format!("{} {count}개", kind.word()))
            })
            .collect();
        Some(A2UiFold {
            head,
            end,
            summary: if counts.is_empty() {
                "설명 보기".to_string()
            } else {
                format!("{}와 설명 보기", counts.join(", "))
            },
        })
    }
    pub fn visible_children(
        &self,
        node: &A2UiComponentNode,
        depth: usize,
    ) -> Vec<&A2UiComponentNode> {
        if depth >= MAX_CARD_DEPTH {
            return Vec::new();
        }
        self.card.children(node)
    }
}

fn source_line(line: &str) -> String {
    let redacted = redact_secrets_in_text(line);
    let unchanged = line.split_whitespace().eq(redacted.split_whitespace());
    let kept = if unchanged {
        line.trim_end().to_string()
    } else {
        let indent = line.len() - line.trim_start().len();
        format!("{}{redacted}", &line[..indent])
    };
    kept.replace('\t', "    ").replace(char::is_control, " ")
}

fn action_name(node: &A2UiComponentNode) -> Option<&str> {
    let action = node.props.get("action")?;
    action
        .get("event")
        .and_then(|event| event.get("name"))
        .or_else(|| action.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
}

fn action_context(node: &A2UiComponentNode) -> Option<&Map<String, Value>> {
    let action = node.props.get("action")?;
    action
        .get("event")
        .and_then(|event| event.get("context"))
        .or_else(|| action.get("context"))
        .and_then(Value::as_object)
}

#[cfg(test)]
#[path = "a2ui_card_tests.rs"]
mod tests;
