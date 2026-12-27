use crate::theme::dim;
use crate::ui_components::{
    render_fill_column_compact, render_solid_button_frame, render_wrap_row, render_wrap_row_between,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};

use desk_protocol::genui::{GenUiBreakdown, is_secret_field_hint, serialize_form_values_json};
use desk_protocol::{
    A2UiCardView, A2UiComposedCard, A2UiTextItem, CHOICE_SUBMIT_ACTION, CoreChoiceSurface,
    GenUiBlock, GenUiField, GenUiKind, GenUiOption, GenUiPreview, GenUiProgressItem, GenUiStepCall,
    GenUiTable, GenUiToggleItem, InlineGenUiBlock, OptionClaims, RoomActionKind,
    RoomActionProposalOption, RoomCardEvidenceState, RoomOwnerCard, RoomOwnerCardStatus,
    coerce_a2ui_string, evaluate_a2ui_checks, is_block_left_out_of_transcript,
    is_forbidden_submit_label, is_forbidden_title, is_refused_a2ui_source, resolve_bound_value,
    sanitize_a2ui_live_text, set_json_pointer,
};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, DispatchPhase, Div, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable, FontWeight,
    GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, InteractiveElement, IntoElement,
    KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, ShapedLine,
    SharedString, Styled, UTF16Selection, Window, div, point, prelude::*, px, relative, rgb, rgba,
    size,
};

use crate::a2ui_card_view::{
    ComposedCardSpec, render_composed_card, render_refusal_card, render_text_only_card,
};
use crate::composer::{ComposerBuffer, build_composer_text_runs};
use crate::evidence_decision_card::{
    BlockProvenance, EvidenceChipView, EvidenceNotice, GenUiDecisionEvidenceRef,
    RoomDecisionEvidenceContext, UNVERIFIED_HEADING_KO, build_genui_option_labels,
    can_trigger_manual_triangulation, genui_choice_has_evidence, genui_form_has_evidence,
    recommendation_evidence_chips, render_evidence_header, render_genui_evidence_header,
    render_option_claims_section, render_option_decision_badges, render_recommendation_badge,
    render_recommendation_chip_views, render_room_evidence_header, render_triangulation_action_row,
    render_unverified_section_probed, render_unverified_section_with_heading,
    sanitize_single_line_text, valid_recommended_option_id, valid_split_option_ids,
};

use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, border, card_surface, genui,
    is_primary_shortcut_modifier, primary_action_style, radius, space, status_pill, type_scale,
};
use crate::ui_components::{render_mono_tag_chip, render_secondary_button};

const FALLBACK_HEADING: &str = "지원하지 않거나 제한된 화면 요소";
const SUPPRESSED_EARLY_NOTICE: &str = "도구 실행 완료 후 표시됩니다";
const REVIEW_GATE_HINT: &str = "보내면 승인 카드로 올라갑니다";
const THREAD_FORM_HINT: &str = "보내면 대화 메시지로 전송됩니다";
const READONLY_FORM_NOTICE: &str = "읽기 전용 폼 · 제출할 수 없습니다";
const SUBMITTED_NOTICE: &str = "제출됨 · 승인 카드에서 확인해 주세요";
const FORM_REQUIRED_FIELD_ERROR: &str = "필수 입력 항목입니다.";
const FORM_CHECK_FALLBACK_ERROR: &str = "입력값을 확인해 주세요.";
const COMPOSED_CARD_BANNER: &str = "모델이 제안한 카드 · 답을 보내면 대화 메시지로 전송됩니다";
const THREAD_FORM_SUBMITTED_NOTICE: &str = "제출됨 · 대화 메시지로 전송되었습니다";
pub const GENUI_TABLE_CELL_MIN_WIDTH_PX: f32 = dim::legacy::D108;
pub const MAX_GENUI_TABLE_COLUMNS: usize = 16;

pub fn resolve_genui_table_column_count(table: &GenUiTable) -> usize {
    let raw = if !table.columns.is_empty() {
        table.columns.len()
    } else {
        table.rows.iter().map(Vec::len).max().unwrap_or(1)
    };
    raw.clamp(1, MAX_GENUI_TABLE_COLUMNS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineSelectionCardState {
    Receiving,
    Resolving,
    Ready,
    Submitting,
    Submitted,
    Invalid,
    Failed,
}

impl InlineSelectionCardState {
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Receiving => "선택 카드 수신 중…",
            Self::Resolving => "선택 카드 해석 중…",
            Self::Ready => "선택 카드 준비됨",
            Self::Submitting => "선택 전송 중…",
            Self::Submitted => "선택 완료",
            Self::Invalid => "선택 카드를 해석할 수 없습니다. 원문을 확인해 주세요.",
            Self::Failed => "선택 전송에 실패했습니다. 다시 시도해 주세요.",
        }
    }

    pub fn is_pending(self) -> bool {
        matches!(self, Self::Receiving | Self::Resolving | Self::Submitting)
    }
}

pub fn resolve_inline_card_fallback_state(
    is_streaming: bool,
    closed: bool,
    is_submitting: bool,
    has_submitted: bool,
    has_valid_block: bool,
    failed: bool,
) -> InlineSelectionCardState {
    if has_submitted {
        return InlineSelectionCardState::Submitted;
    }
    if is_submitting {
        return InlineSelectionCardState::Submitting;
    }
    if failed {
        return InlineSelectionCardState::Failed;
    }
    if is_streaming && !closed {
        return InlineSelectionCardState::Receiving;
    }
    if has_valid_block {
        return InlineSelectionCardState::Ready;
    }
    if is_streaming {
        return InlineSelectionCardState::Resolving;
    }
    InlineSelectionCardState::Invalid
}

/// Callback invoked when the user submits a GenUI form block `(block_id, values)`.
pub type GenUiFormSubmitHandler = Arc<dyn Fn(String, HashMap<String, String>) + Send + Sync>;

/// Callback invoked with typed JSON payload when submitting a `Form` or `Breakdown` block.
pub type GenUiTypedSubmitHandler = Arc<dyn Fn(String, serde_json::Value) + Send + Sync>;

/// Callback invoked when the user picks an option in a GenUI choice list `(block_id, option_id)`.
pub type GenUiChoiceHandler = Arc<dyn Fn(String, String) + Send + Sync>;

/// Callback invoked when the user flips a GenUI toggle `(block_id, toggle_id, enabled)`.
pub type GenUiToggleHandler = Arc<dyn Fn(String, String, bool) + Send + Sync>;

pub type GenUiTriangulateHandler = Arc<dyn Fn(String) + Send + Sync>;

pub type GenUiFormFieldChangeHandler = Arc<dyn Fn(String, String, String) + Send + Sync>;

pub use crate::evidence_decision_card::GenUiLayoutProbe;

pub type GenUiClickAction = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;

pub type GenUiClickProbe = Arc<Mutex<BTreeMap<String, GenUiClickAction>>>;

pub type GenUiValidationErrorHandler = Arc<dyn Fn(String) + Send + Sync>;

/// Callbacks wired by the host pane when rendering interactive GenUI blocks.
#[derive(Clone, Default)]
pub struct GenUiCallbacks {
    pub on_submit_form: Option<GenUiFormSubmitHandler>,
    pub on_select_choice: Option<GenUiChoiceHandler>,
    pub on_toggle: Option<GenUiToggleHandler>,
}

/// Rendering context shared across [`GenUiFrame`] and all seven GenUI component renderers.
pub struct GenUiRenderContext<'a> {
    pub bot_name: &'a str,
    pub scope_key: Option<&'a str>,
    pub palette: &'a ThemePalette,
    pub accent_hex: u32,
    pub callbacks: &'a GenUiCallbacks,
    pub form_values: Option<&'a HashMap<String, String>>,
    pub on_change_form_field: Option<GenUiFormFieldChangeHandler>,
    pub on_form_validation_error: Option<GenUiValidationErrorHandler>,
    pub breakdown_values: Option<&'a HashMap<String, f64>>,
    pub on_submit_typed: Option<GenUiTypedSubmitHandler>,
    pub on_triangulate: Option<GenUiTriangulateHandler>,
    pub triangulating: bool,
    pub selected_choice_id: Option<&'a str>,
    pub core_choice_surface: Option<&'a CoreChoiceSurface>,
    pub confirm_choice: bool,
    pub toggle_overrides: Option<&'a HashMap<String, bool>>,
    pub banner_override: Option<&'a str>,
    pub layout_probe: Option<GenUiLayoutProbe>,
    pub click_probe: Option<GenUiClickProbe>,
    pub provenance: BlockProvenance,
}

impl<'a> GenUiRenderContext<'a> {
    /// Creates a default context using the standard `--agent-2` GenUI accent color.
    pub fn new(
        bot_name: &'a str,
        palette: &'a ThemePalette,
        callbacks: &'a GenUiCallbacks,
    ) -> Self {
        Self {
            bot_name,
            scope_key: None,
            palette,
            accent_hex: palette.agents[1],
            callbacks,
            form_values: None,
            on_change_form_field: None,
            on_form_validation_error: None,
            breakdown_values: None,
            on_submit_typed: None,
            on_triangulate: None,
            triangulating: false,
            selected_choice_id: None,
            core_choice_surface: None,
            confirm_choice: false,
            toggle_overrides: None,
            banner_override: None,
            layout_probe: None,
            click_probe: None,
            provenance: BlockProvenance::default(),
        }
    }

    fn evidence_notice(&self, block_id: &str) -> EvidenceNotice {
        EvidenceNotice::probed(self.provenance, self.layout_probe.clone(), block_id)
    }
}

/// Policy-resolved GenUI view model produced before GPUI element construction.
#[derive(Debug, Clone, PartialEq)]
pub enum GenUiResolvedView {
    Form {
        title: String,
        subtitle: Option<String>,
        fields: Vec<GenUiField>,
        submit_label: String,
        submitted: bool,
    },
    ChoiceList {
        title: String,
        subtitle: Option<String>,
        options: Vec<GenUiOption>,
    },
    ProgressGroup {
        title: String,
        subtitle: Option<String>,
        items: Vec<GenUiProgressItem>,
    },
    Table {
        title: String,
        subtitle: Option<String>,
        table: GenUiTable,
    },
    PreviewCard {
        preview: GenUiPreview,
    },
    ToggleGroup {
        title: String,
        subtitle: Option<String>,
        toggles: Vec<GenUiToggleItem>,
    },
    Breakdown {
        title: String,
        subtitle: Option<String>,
        breakdown: GenUiBreakdown,
        submit_label: Option<String>,
        submitted: bool,
        submitted_values: Option<HashMap<String, f64>>,
    },
    Fallback {
        kind: String,
        reason: &'static str,
        plain_text: String,
    },
    Suppressed {
        kind: String,
        reason: &'static str,
    },
    Composed {
        card: Arc<A2UiComposedCard>,
    },
    TextOnly {
        text: String,
    },
    Refused,
}

/// Interactive state wrapper for a `breakdown` GenUI block supporting step adjustment and numeric payload export.
#[derive(Debug, Clone, PartialEq)]
pub struct GenUiBreakdownState {
    pub breakdown: GenUiBreakdown,
}

impl GenUiBreakdownState {
    /// Initializes breakdown state from a [`GenUiBreakdown`].
    pub fn from_breakdown(breakdown: GenUiBreakdown) -> Self {
        Self { breakdown }
    }

    /// Adjusts item at `index` by `delta`, clamping to non-negative values.
    pub fn adjust(&mut self, index: usize, delta: f64) -> Option<f64> {
        let item = self.breakdown.items.get_mut(index)?;
        let next = if delta.is_finite() {
            (item.safe_amount() + delta).max(0.0)
        } else {
            item.safe_amount()
        };
        item.amount = next;
        Some(next)
    }

    /// Sets item at `index` to `value`, clamping negative or non-finite values to `0.0`.
    pub fn set_amount(&mut self, index: usize, value: f64) -> Option<f64> {
        let item = self.breakdown.items.get_mut(index)?;
        let safe = if value.is_finite() && value >= 0.0 {
            value
        } else {
            0.0
        };
        item.amount = safe;
        Some(safe)
    }

    /// Returns the live computed total across all items.
    pub fn total(&self) -> f64 {
        self.breakdown.total()
    }

    /// Exports current breakdown item values and total as typed JSON numbers.
    pub fn to_numeric_payload(&self) -> serde_json::Value {
        self.breakdown.to_submit_json()
    }

    /// Exports current breakdown item values and total as string values for legacy string form handlers.
    pub fn to_submit_strings(&self) -> HashMap<String, String> {
        let mut out = HashMap::with_capacity(self.breakdown.items.len() + 1);
        for (idx, item) in self.breakdown.items.iter().enumerate() {
            let key = if item.submit_key().is_empty() {
                format!("item-{idx}")
            } else {
                item.submit_key().to_string()
            };
            out.insert(key, format_plain_number(item.safe_amount()));
        }
        out.insert("total".to_string(), format_plain_number(self.total()));
        out
    }
}

/// Selects one of the 6 `theme.rs` series accent tokens for `0..6` and `palette.idle` muted fallback beyond 6 items.
pub fn breakdown_series_color(palette: &ThemePalette, index: usize) -> u32 {
    palette.agents[..6]
        .get(index)
        .copied()
        .unwrap_or(palette.idle)
}

const MAX_BREAKDOWN_CACHE_ENTRIES: usize = 64;
const MAX_FORM_CACHE_ENTRIES: usize = 128;

struct ScopedBlockMapStore<V> {
    entries: HashMap<(String, String), HashMap<String, V>>,
    order: VecDeque<(String, String)>,
    capacity: usize,
}

impl<V: Clone> Default for ScopedBlockMapStore<V> {
    fn default() -> Self {
        Self::new(MAX_BREAKDOWN_CACHE_ENTRIES)
    }
}

impl<V: Clone> ScopedBlockMapStore<V> {
    fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    fn get(&self, scope_key: &str, block_id: &str) -> Option<HashMap<String, V>> {
        self.entries
            .get(&(scope_key.to_string(), block_id.to_string()))
            .cloned()
    }

    fn touch_key(&mut self, key: &(String, String)) {
        if let Some(pos) = self.order.iter().position(|existing| existing == key) {
            self.order.remove(pos);
        } else {
            while self.entries.len() >= self.capacity {
                if let Some(evicted) = self.order.pop_front() {
                    self.entries.remove(&evicted);
                } else {
                    break;
                }
            }
        }
        self.order.push_back(key.clone());
    }

    fn set_item(&mut self, scope_key: String, block_id: String, item_key: String, value: V) {
        let key = (scope_key, block_id);
        self.touch_key(&key);
        self.entries.entry(key).or_default().insert(item_key, value);
    }

    fn set_snapshot(&mut self, scope_key: String, block_id: String, snapshot: HashMap<String, V>) {
        let key = (scope_key, block_id);
        self.touch_key(&key);
        self.entries.insert(key, snapshot);
    }

    fn remove_block(&mut self, scope_key: &str, block_id: &str) {
        let key = (scope_key.to_string(), block_id.to_string());
        self.entries.remove(&key);
        self.order.retain(|existing| existing != &key);
    }
}

type BreakdownCacheStore = ScopedBlockMapStore<f64>;

struct BreakdownStateStore {
    drafts: BreakdownCacheStore,
    submitted_snapshots: BreakdownCacheStore,
}

impl BreakdownStateStore {
    fn new(capacity: usize) -> Self {
        Self {
            drafts: BreakdownCacheStore::new(capacity),
            submitted_snapshots: BreakdownCacheStore::new(capacity),
        }
    }

    fn get_draft(&self, scope_key: &str, block_id: &str) -> Option<HashMap<String, f64>> {
        self.drafts.get(scope_key, block_id)
    }

    fn get_submitted_snapshot(
        &self,
        scope_key: &str,
        block_id: &str,
    ) -> Option<HashMap<String, f64>> {
        self.submitted_snapshots.get(scope_key, block_id)
    }

    fn set_draft_item(
        &mut self,
        scope_key: String,
        block_id: String,
        item_key: String,
        value: f64,
    ) {
        self.drafts.set_item(scope_key, block_id, item_key, value);
    }

    fn set_submitted_snapshot(
        &mut self,
        scope_key: String,
        block_id: String,
        snapshot: HashMap<String, f64>,
    ) {
        self.submitted_snapshots
            .set_snapshot(scope_key, block_id, snapshot);
    }

    #[cfg(test)]
    fn remove_block(&mut self, scope_key: &str, block_id: &str) {
        self.drafts.remove_block(scope_key, block_id);
        self.submitted_snapshots.remove_block(scope_key, block_id);
    }
}

const MAX_GENUI_UI_FLAGS: usize = 64;

#[derive(Default)]
struct BoundedKeySet {
    keys: VecDeque<String>,
    capacity: usize,
}

impl BoundedKeySet {
    fn new(capacity: usize) -> Self {
        Self {
            keys: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    fn contains(&self, key: &str) -> bool {
        self.keys.iter().any(|existing| existing == key)
    }

    fn toggle(&mut self, key: String) {
        if let Some(pos) = self.keys.iter().position(|existing| existing == &key) {
            self.keys.remove(pos);
            return;
        }
        while self.keys.len() >= self.capacity {
            self.keys.pop_front();
        }
        self.keys.push_back(key);
    }

    fn insert(&mut self, key: String) {
        if let Some(pos) = self.keys.iter().position(|existing| existing == &key) {
            self.keys.remove(pos);
        } else {
            while self.keys.len() >= self.capacity {
                self.keys.pop_front();
            }
        }
        self.keys.push_back(key);
    }

    fn remove(&mut self, key: &str) {
        self.keys.retain(|existing| existing != key);
    }

    fn remove_prefix(&mut self, prefix: &str) {
        self.keys.retain(|existing| !existing.starts_with(prefix));
    }
}

fn fallback_diag_store() -> &'static Mutex<BoundedKeySet> {
    static STORE: OnceLock<Mutex<BoundedKeySet>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BoundedKeySet::new(MAX_GENUI_UI_FLAGS)))
}

fn expired_rerequest_store() -> &'static Mutex<BoundedKeySet> {
    static STORE: OnceLock<Mutex<BoundedKeySet>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BoundedKeySet::new(MAX_GENUI_UI_FLAGS)))
}

fn breakdown_state_store() -> &'static Mutex<BreakdownStateStore> {
    static STORE: OnceLock<Mutex<BreakdownStateStore>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BreakdownStateStore::new(MAX_BREAKDOWN_CACHE_ENTRIES)))
}

fn form_state_store() -> &'static Mutex<ScopedBlockMapStore<String>> {
    static STORE: OnceLock<Mutex<ScopedBlockMapStore<String>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(ScopedBlockMapStore::new(MAX_FORM_CACHE_ENTRIES)))
}

fn form_touched_store() -> &'static Mutex<BoundedKeySet> {
    static STORE: OnceLock<Mutex<BoundedKeySet>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BoundedKeySet::new(MAX_GENUI_UI_FLAGS * 4)))
}

fn form_submit_attempted_store() -> &'static Mutex<BoundedKeySet> {
    static STORE: OnceLock<Mutex<BoundedKeySet>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BoundedKeySet::new(MAX_GENUI_UI_FLAGS)))
}

fn form_block_key(scope_key: &str, block_id: &str) -> String {
    format!("{scope_key}\0{block_id}")
}

fn form_field_key(scope_key: &str, block_id: &str, field_id: &str) -> String {
    format!("{scope_key}\0{block_id}\0{field_id}")
}

fn is_form_field_touched(scope_key: &str, block_id: &str, field_id: &str) -> bool {
    form_touched_store()
        .lock()
        .ok()
        .is_some_and(|guard| guard.contains(&form_field_key(scope_key, block_id, field_id)))
}

fn is_form_submit_attempted(scope_key: &str, block_id: &str) -> bool {
    form_submit_attempted_store()
        .lock()
        .ok()
        .is_some_and(|guard| guard.contains(&form_block_key(scope_key, block_id)))
}

fn mark_form_submit_attempted(scope_key: &str, block_id: &str) {
    if let Ok(mut guard) = form_submit_attempted_store().lock() {
        guard.insert(form_block_key(scope_key, block_id));
    }
}

fn clear_form_submit_attempted(scope_key: &str, block_id: &str) {
    if let Ok(mut guard) = form_submit_attempted_store().lock() {
        guard.remove(&form_block_key(scope_key, block_id));
    }
}

pub fn set_form_draft_field(scope_key: &str, block_id: &str, field_id: &str, value: &str) {
    if let Ok(mut guard) = form_state_store().lock() {
        guard.set_item(
            scope_key.to_string(),
            block_id.to_string(),
            field_id.to_string(),
            value.to_string(),
        );
    }
    if let Ok(mut guard) = form_touched_store().lock() {
        guard.insert(form_field_key(scope_key, block_id, field_id));
    }
}

pub fn get_form_draft_values(scope_key: &str, block_id: &str) -> HashMap<String, String> {
    form_state_store()
        .lock()
        .ok()
        .and_then(|guard| guard.get(scope_key, block_id))
        .unwrap_or_default()
}

pub fn clear_form_draft_values(scope_key: &str, block_id: &str) {
    if let Ok(mut guard) = form_state_store().lock() {
        guard.remove_block(scope_key, block_id);
    }
    let block_key = form_block_key(scope_key, block_id);
    let field_prefix = format!("{block_key}\0");
    if let Ok(mut guard) = form_touched_store().lock() {
        guard.remove_prefix(&field_prefix);
    }
    if let Ok(mut guard) = form_submit_attempted_store().lock() {
        guard.remove(&block_key);
    }
}

pub fn build_live_form_data_model(
    base_model: Option<&serde_json::Value>,
    fields: &[GenUiField],
    values: &HashMap<String, String>,
) -> serde_json::Value {
    let mut model = base_model
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    for field in fields {
        let Some(pointer) = field.binding_path.as_deref() else {
            continue;
        };
        let next_val = values
            .get(&field.id)
            .cloned()
            .unwrap_or_else(|| field.value.clone());
        model = set_json_pointer(&model, pointer, serde_json::Value::String(next_val));
    }
    model
}

fn resolve_live_a2ui_text<F>(
    expr: Option<&serde_json::Value>,
    data_model: &serde_json::Value,
    fallback: &str,
    reject: F,
) -> String
where
    F: Fn(&str) -> bool,
{
    let Some(expr) = expr else {
        return fallback.to_string();
    };
    let Some(resolved) = resolve_bound_value(expr, data_model) else {
        return fallback.to_string();
    };
    let next = sanitize_a2ui_live_text(&coerce_a2ui_string(Some(&resolved)));
    if next.is_empty() || reject(&next) {
        fallback.to_string()
    } else {
        next
    }
}

pub fn resolve_live_form_title(
    title_expr: Option<&serde_json::Value>,
    data_model: &serde_json::Value,
    fallback: &str,
) -> String {
    resolve_live_a2ui_text(title_expr, data_model, fallback, is_forbidden_title)
}

pub fn resolve_live_a2ui_subtitle(
    subtitle_items: &[A2UiTextItem],
    data_model: &serde_json::Value,
    fallback: Option<&str>,
) -> Option<String> {
    if !subtitle_items.is_empty() {
        let lines: Vec<String> = subtitle_items
            .iter()
            .filter_map(|item| {
                let resolved = if item.expr.is_some() {
                    resolve_live_a2ui_text(
                        item.expr.as_ref(),
                        data_model,
                        &item.text,
                        is_forbidden_title,
                    )
                } else {
                    sanitize_a2ui_live_text(&item.text)
                };
                (!resolved.is_empty() && !is_forbidden_title(&resolved)).then_some(resolved)
            })
            .collect();
        return (!lines.is_empty()).then(|| lines.join("\n"));
    }
    fallback.and_then(|raw| {
        let lines: Vec<String> = raw
            .lines()
            .map(sanitize_a2ui_live_text)
            .filter(|line| !line.is_empty() && !is_forbidden_title(line))
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n"))
    })
}

fn build_live_choice_data_model(
    base_model: Option<&serde_json::Value>,
    options: &[GenUiOption],
    selected_id: Option<&str>,
) -> serde_json::Value {
    let mut model = base_model
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));
    if let Some(active_id) = selected_id
        && let Some(binding_path) = options
            .iter()
            .find(|opt| opt.id == active_id)
            .and_then(|opt| opt.binding_path.as_deref())
            .or_else(|| options.iter().find_map(|opt| opt.binding_path.as_deref()))
    {
        model = set_json_pointer(
            &model,
            binding_path,
            serde_json::Value::String(active_id.to_string()),
        );
    }
    model
}

pub fn resolve_live_form_field_label(field: &GenUiField, data_model: &serde_json::Value) -> String {
    resolve_live_a2ui_text(field.label_expr.as_ref(), data_model, &field.label, |s| {
        is_secret_field_hint(s) || is_forbidden_submit_label(s)
    })
}

pub fn resolve_live_form_field_placeholder(
    field: &GenUiField,
    data_model: &serde_json::Value,
) -> String {
    resolve_live_a2ui_text(
        field.placeholder_expr.as_ref(),
        data_model,
        &field.placeholder,
        is_secret_field_hint,
    )
}

pub fn evaluate_form_field_errors(
    fields: &[GenUiField],
    values: &HashMap<String, String>,
    base_model: Option<&serde_json::Value>,
) -> HashMap<String, Vec<String>> {
    let live_model = build_live_form_data_model(base_model, fields, values);
    let mut errors = HashMap::new();
    for field in fields {
        let mut msgs = Vec::new();
        let val = values
            .get(&field.id)
            .map(String::as_str)
            .unwrap_or(field.value.as_str());
        if field.required && val.trim().is_empty() {
            msgs.push(FORM_REQUIRED_FIELD_ERROR.to_string());
        }
        if field.checks.is_some() {
            match evaluate_a2ui_checks(field.checks.as_ref(), &live_model) {
                Err(err) => {
                    let clean = sanitize_a2ui_live_text(&err.message);
                    msgs.push(if clean.is_empty() {
                        FORM_CHECK_FALLBACK_ERROR.to_string()
                    } else {
                        clean
                    });
                }
                Ok(outcome) if !outcome.valid => {
                    for failure in outcome.failures {
                        let clean = sanitize_a2ui_live_text(&failure.message);
                        msgs.push(if clean.is_empty() {
                            FORM_CHECK_FALLBACK_ERROR.to_string()
                        } else {
                            clean
                        });
                    }
                }
                Ok(_) => {}
            }
        }
        if !msgs.is_empty() {
            errors.insert(field.id.clone(), msgs);
        }
    }
    errors
}

fn resolve_form_submit_values(
    scope_key: &str,
    block_id: &str,
    rendered_values: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut merged = rendered_values.clone();
    if let Ok(guard) = form_state_store().lock()
        && let Some(stored) = guard.get(scope_key, block_id)
    {
        for (k, v) in stored {
            merged.insert(k, v);
        }
    }
    merged
}

fn extract_numeric_snapshot(numeric_payload: &serde_json::Value) -> HashMap<String, f64> {
    let mut snapshot = HashMap::new();
    if let Some(obj) = numeric_payload.as_object() {
        for (key, value) in obj {
            if let Some(num) = value.as_f64().filter(|v| v.is_finite() && *v >= 0.0) {
                snapshot.insert(key.clone(), num);
            }
        }
    }
    snapshot
}

fn resolve_breakdown_scope_key<'a>(
    block: &'a GenUiBlock,
    ctx: &'a GenUiRenderContext<'a>,
) -> &'a str {
    ctx.scope_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let bid = block.bot_id.trim();
            (!bid.is_empty()).then_some(bid)
        })
        .unwrap_or_else(|| ctx.bot_name.trim())
}

fn dispatch_form_submit(
    block_id: &str,
    fields: &[GenUiField],
    values: &HashMap<String, String>,
    typed_cb: Option<&GenUiTypedSubmitHandler>,
    legacy_cb: Option<&GenUiFormSubmitHandler>,
) {
    if let Some(cb) = typed_cb {
        cb(
            block_id.to_string(),
            serialize_form_values_json(fields, values),
        );
    } else if let Some(cb) = legacy_cb {
        cb(block_id.to_string(), values.clone());
    }
}

fn format_first_form_validation_error(
    fields: &[GenUiField],
    errors: &HashMap<String, Vec<String>>,
) -> Option<String> {
    for field in fields {
        let Some(msg) = errors.get(&field.id).and_then(|msgs| msgs.first()) else {
            continue;
        };
        let trimmed = field.label.trim();
        let name = if trimmed.is_empty() {
            field.id.as_str()
        } else {
            trimmed
        };
        if msg == FORM_REQUIRED_FIELD_ERROR {
            return Some(format!("필수 입력 항목을 입력해 주세요: {name}"));
        }
        return Some(format!("{name}: {msg}"));
    }
    None
}

struct FormSubmitHandlers<'a> {
    typed: Option<&'a GenUiTypedSubmitHandler>,
    legacy: Option<&'a GenUiFormSubmitHandler>,
    validation_error: Option<&'a GenUiValidationErrorHandler>,
}

fn try_submit_form_with_validation(
    scope_key: &str,
    block_id: &str,
    fields: &[GenUiField],
    rendered_values: &HashMap<String, String>,
    a2ui_data_model: Option<&serde_json::Value>,
    handlers: FormSubmitHandlers<'_>,
) -> bool {
    let latest_values = resolve_form_submit_values(scope_key, block_id, rendered_values);
    let errors = evaluate_form_field_errors(fields, &latest_values, a2ui_data_model);
    if !errors.is_empty() {
        mark_form_submit_attempted(scope_key, block_id);
        if let (Some(cb), Some(msg)) = (
            handlers.validation_error,
            format_first_form_validation_error(fields, &errors),
        ) {
            cb(msg);
        }
        return false;
    }
    clear_form_submit_attempted(scope_key, block_id);
    dispatch_form_submit(
        block_id,
        fields,
        &latest_values,
        handlers.typed,
        handlers.legacy,
    );
    true
}

fn dispatch_breakdown_submit(
    scope_key: &str,
    block_id: &str,
    numeric_payload: &serde_json::Value,
    string_payload: &HashMap<String, String>,
    typed_cb: Option<&GenUiTypedSubmitHandler>,
    legacy_cb: Option<&GenUiFormSubmitHandler>,
) {
    let snapshot = extract_numeric_snapshot(numeric_payload);
    if !snapshot.is_empty()
        && let Ok(mut guard) = breakdown_state_store().lock()
    {
        guard.set_submitted_snapshot(scope_key.to_string(), block_id.to_string(), snapshot);
    }
    if let Some(cb) = typed_cb {
        cb(block_id.to_string(), numeric_payload.clone());
    } else if let Some(cb) = legacy_cb {
        cb(block_id.to_string(), string_payload.clone());
    }
}

fn extract_submitted_breakdown_values(
    raw: Option<&serde_json::Value>,
) -> Option<HashMap<String, f64>> {
    let serde_json::Value::Object(map) = raw? else {
        return None;
    };
    let mut parsed = HashMap::new();
    for (key, value) in map {
        if let Some(num) = value
            .as_f64()
            .or_else(|| value.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
            && num.is_finite()
            && num >= 0.0
        {
            parsed.insert(key.clone(), num);
        }
    }
    if parsed.is_empty() {
        None
    } else {
        Some(parsed)
    }
}

fn valid_breakdown_amount(map: Option<&HashMap<String, f64>>, key: &str) -> Option<f64> {
    map.and_then(|m| m.get(key))
        .copied()
        .filter(|v| v.is_finite() && *v >= 0.0)
}

fn resolve_breakdown_state(
    scope_key: &str,
    block_id: &str,
    breakdown: &GenUiBreakdown,
    submitted: bool,
    breakdown_values: Option<&HashMap<String, f64>>,
    submitted_values: Option<&HashMap<String, f64>>,
) -> GenUiBreakdownState {
    let stored_map = breakdown_state_store().lock().ok().and_then(|guard| {
        if submitted {
            guard.get_submitted_snapshot(scope_key, block_id)
        } else {
            guard.get_draft(scope_key, block_id)
        }
    });

    let mut state = GenUiBreakdownState::from_breakdown(breakdown.clone());
    for (idx, item) in breakdown.items.iter().enumerate() {
        let key = if item.submit_key().is_empty() {
            format!("item-{idx}")
        } else {
            item.submit_key().to_string()
        };
        let amount = valid_breakdown_amount(breakdown_values, &key)
            .or_else(|| {
                if submitted {
                    valid_breakdown_amount(submitted_values, &key)
                } else {
                    None
                }
            })
            .or_else(|| valid_breakdown_amount(stored_map.as_ref(), &key))
            .unwrap_or_else(|| item.safe_amount());
        state.set_amount(idx, amount);
    }
    state
}

fn format_plain_number(value: f64) -> String {
    let safe = if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    };
    if (safe - safe.round()).abs() < 1e-6 && safe <= i64::MAX as f64 {
        (safe.round() as i64).to_string()
    } else {
        let formatted = format!("{safe:.2}");
        formatted
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

/// Step-level tool execution context used to hold back premature GenUI blocks.
#[derive(Debug, Clone, Copy)]
pub struct GenUiStepContext<'a> {
    pub calls: &'a [GenUiStepCall],
    pub block_result: Option<&'a str>,
}

/// Formats the non-removable provenance banner required by `ds-genui.html`.
pub fn genui_provenance_banner(bot_name: &str) -> String {
    let trimmed = bot_name.trim();
    let display = if trimmed.is_empty() {
        "에이전트"
    } else {
        trimmed
    };
    format!("이 영역은 {display} 봇이 생성했습니다 · 승인 전 실행되지 않음")
}

/// Classifies a [`GenUiBlock`] through the policy gate into one of the six allowed views, `Suppressed`, or `Fallback`.
pub fn resolve_genui_view(block: &GenUiBlock) -> GenUiResolvedView {
    let step_calls = block.step_calls();
    let step_ctx = GenUiStepContext {
        calls: &step_calls,
        block_result: block.step_result(),
    };
    resolve_genui_view_with_step(block, Some(&step_ctx))
}

/// Resolves a [`GenUiBlock`] with step-level `drawn_too_early` / `left_out_of_transcript` guarding while keeping the closed 6-type whitelist and 5-type spoofing block intact.
pub fn resolve_genui_view_with_step(
    block: &GenUiBlock,
    step: Option<&GenUiStepContext<'_>>,
) -> GenUiResolvedView {
    if block.is_refused() {
        return GenUiResolvedView::Refused;
    }
    if let Some(A2UiCardView::TextOnly(text)) = &block.card {
        return GenUiResolvedView::TextOnly { text: text.clone() };
    }
    if !block.is_policy_allowed() {
        return GenUiResolvedView::Fallback {
            kind: block.kind.as_str().to_string(),
            reason: FALLBACK_HEADING,
            plain_text: block.fallback_text(),
        };
    }
    if let Some(step_ctx) = step
        && is_block_left_out_of_transcript(block, step_ctx.calls, step_ctx.block_result)
    {
        return GenUiResolvedView::Suppressed {
            kind: block.kind.as_str().to_string(),
            reason: SUPPRESSED_EARLY_NOTICE,
        };
    }
    if let Some(A2UiCardView::Composed(card)) = &block.card {
        return GenUiResolvedView::Composed {
            card: Arc::clone(card),
        };
    }

    let effective: Cow<'_, GenUiBlock> = if block.is_streaming() {
        Cow::Owned(block.settled(false))
    } else {
        Cow::Borrowed(block)
    };
    if effective.is_refused() {
        return GenUiResolvedView::Refused;
    }
    if !effective.is_policy_allowed() {
        return GenUiResolvedView::Fallback {
            kind: effective.kind.as_str().to_string(),
            reason: FALLBACK_HEADING,
            plain_text: effective.fallback_text(),
        };
    }

    match &effective.kind {
        GenUiKind::Form => GenUiResolvedView::Form {
            title: effective.title.clone(),
            subtitle: effective.subtitle.clone(),
            fields: effective.fields(),
            submit_label: effective.effective_submit_label(),
            submitted: effective.status.eq_ignore_ascii_case("submitted"),
        },
        GenUiKind::ChoiceList => GenUiResolvedView::ChoiceList {
            title: effective.title.clone(),
            subtitle: effective.subtitle.clone(),
            options: effective.options(),
        },
        GenUiKind::ProgressGroup => GenUiResolvedView::ProgressGroup {
            title: effective.title.clone(),
            subtitle: effective.subtitle.clone(),
            items: effective.progress_items(),
        },
        GenUiKind::Table => GenUiResolvedView::Table {
            title: effective.title.clone(),
            subtitle: effective.subtitle.clone(),
            table: effective.table(),
        },
        GenUiKind::PreviewCard => GenUiResolvedView::PreviewCard {
            preview: effective.preview(),
        },
        GenUiKind::ToggleGroup => GenUiResolvedView::ToggleGroup {
            title: effective.title.clone(),
            subtitle: effective.subtitle.clone(),
            toggles: effective.toggles(),
        },
        GenUiKind::Breakdown => {
            let submitted = effective.status.eq_ignore_ascii_case("submitted");
            let submitted_values = if submitted {
                extract_submitted_breakdown_values(effective.submitted_values.as_ref())
            } else {
                None
            };
            GenUiResolvedView::Breakdown {
                title: effective.title.clone(),
                subtitle: effective.subtitle.clone(),
                breakdown: effective.breakdown(),
                submit_label: effective
                    .submit_label
                    .as_deref()
                    .map(|_| effective.effective_submit_label()),
                submitted,
                submitted_values,
            }
        }
        GenUiKind::Unsupported(kind) => GenUiResolvedView::Fallback {
            kind: kind.clone(),
            reason: FALLBACK_HEADING,
            plain_text: effective.fallback_text(),
        },
    }
}

/// Stateless builder for the `ds-genui.html` provenance frame (left accent rail + provenance banner).
pub struct GenUiFrame<'a> {
    bot_name: &'a str,
    palette: &'a ThemePalette,
    accent_hex: u32,
    live: bool,
    banner_override: Option<&'a str>,
    collapse_outer_frame: bool,
}

impl<'a> GenUiFrame<'a> {
    /// Creates a new [`GenUiFrame`] anchored to a bot name and theme palette.
    pub fn new(bot_name: &'a str, palette: &'a ThemePalette) -> Self {
        Self {
            bot_name,
            palette,
            accent_hex: palette.agents[1],
            live: false,
            banner_override: None,
            collapse_outer_frame: false,
        }
    }

    /// Overrides the left accent stripe color while preserving the non-removable provenance frame.
    pub fn accent(mut self, accent_hex: u32) -> Self {
        self.accent_hex = accent_hex;
        self
    }

    /// Enables the `실시간` live dot badge in the provenance header (used by live preview cards).
    pub fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }

    pub fn banner_override(mut self, banner: Option<&'a str>) -> Self {
        self.banner_override = banner;
        self
    }

    /// Collapses redundant outer card border and padding when the wrapped body draws its own frame.
    pub fn collapse_outer_frame(mut self, collapse: bool) -> Self {
        self.collapse_outer_frame = collapse;
        self
    }

    /// Renders the frame wrapping `body` with the 3px left accent rail and provenance header,
    /// or collapses the outer border/padding when `collapse_outer_frame` is enabled.
    pub fn render(self, body: impl IntoElement) -> Div {
        if self.collapse_outer_frame {
            return div().w_full().min_w_0().flex().flex_col().child(body);
        }

        let palette = self.palette;
        let provenance = self
            .banner_override
            .map(str::to_string)
            .unwrap_or_else(|| genui_provenance_banner(self.bot_name));

        let mut header = div()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .mb(px(space::S3U))
            .text_size(px(type_scale::legacy::T12))
            .text_color(rgb(palette.fg4))
            .child(
                div()
                    .text_color(rgb(self.accent_hex))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("▤"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(palette.fg3))
                    .child(provenance),
            );

        if self.live {
            header = header.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.running))
                    .child(
                        div()
                            .w(px(space::S1_5U))
                            .h(px(space::S1_5U))
                            .rounded_full()
                            .bg(rgb(palette.running)),
                    )
                    .child("실시간"),
            );
        }

        div()
            .relative()
            .flex()
            .flex_row()
            .w_full()
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .child(
                div()
                    .w(px(space::legacy::PX3))
                    .flex_none()
                    .rounded_l(px(radius::LG))
                    .bg(rgb(self.accent_hex)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .px(px(space::S4U))
                    .py(px(space::S3_5U))
                    .child(header)
                    .child(body),
            )
    }
}

/// Renders any [`GenUiBlock`] inside [`GenUiFrame`], enforcing the 6-allowed / 5-forbidden gate.
pub fn render_genui_block(block: &GenUiBlock, ctx: &GenUiRenderContext<'_>) -> Div {
    let resolved = resolve_genui_view(block);
    let scope_key = resolve_breakdown_scope_key(block, ctx);
    let effective: Cow<'_, GenUiBlock> = if block.is_streaming() {
        Cow::Owned(block.settled(false))
    } else {
        Cow::Borrowed(block)
    };
    let decision_evidence = effective.decision_evidence();
    let block_claims = effective.block_claims();
    let evidence_ref = GenUiDecisionEvidenceRef {
        evidence: &decision_evidence,
        block_claims: &block_claims,
    };
    render_resolved_genui_view(&effective, scope_key, resolved, evidence_ref, ctx).when_some(
        ctx.layout_probe.clone(),
        |el, probe| {
            let block_key = format!("genui-block:{}", block.block_id);
            el.on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.iter().copied().reduce(|a, b| a.union(&b))
                    && let Ok(mut map) = probe.lock()
                {
                    map.insert(block_key.clone(), bounds);
                }
            })
        },
    )
}

pub fn is_interactive_genui_view(resolved: &GenUiResolvedView) -> bool {
    match resolved {
        GenUiResolvedView::Form { .. }
        | GenUiResolvedView::ChoiceList { .. }
        | GenUiResolvedView::ToggleGroup { .. } => true,
        GenUiResolvedView::Composed { card } => card.asks(),
        _ => false,
    }
}

/// Returns true when the resolved GenUI block already draws its own outer frame (`PreviewCard`, `Breakdown`, `Table`).
pub fn genui_view_has_own_frame(resolved: &GenUiResolvedView) -> bool {
    matches!(
        resolved,
        GenUiResolvedView::PreviewCard { .. }
            | GenUiResolvedView::Breakdown { .. }
            | GenUiResolvedView::Table { .. }
    )
}

/// Returns true when redundant outer card border and padding must be collapsed around `resolved`.
pub fn should_collapse_outer_frame(resolved: &GenUiResolvedView) -> bool {
    genui_view_has_own_frame(resolved)
}

fn render_resolved_genui_view(
    block: &GenUiBlock,
    scope_key: &str,
    resolved: GenUiResolvedView,
    evidence: GenUiDecisionEvidenceRef<'_>,
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let block_id = block.block_id.as_str();
    let is_open = is_open_choice_block(&block.status);
    let a2ui_title_expr = block.a2ui_title_expr();
    let a2ui_subtitle_items = block.a2ui_subtitle_items();
    let a2ui_data_model = block.a2ui_data_model();
    let grounding_skipped = block.grounding_skipped();
    if matches!(resolved, GenUiResolvedView::Suppressed { .. }) {
        return div();
    }
    let interactive = is_interactive_genui_view(&resolved);
    let own_frame = should_collapse_outer_frame(&resolved);
    let banner = match &resolved {
        GenUiResolvedView::Composed { .. } => ctx.banner_override.map(|_| COMPOSED_CARD_BANNER),
        _ => ctx.banner_override,
    };
    let is_live = matches!(
        &resolved,
        GenUiResolvedView::PreviewCard { preview } if preview.live
    );
    let body = match resolved {
        GenUiResolvedView::Form {
            title,
            subtitle,
            fields,
            submit_label,
            submitted,
        } => render_form_body(
            FormBodySpec {
                scope_key,
                block_id,
                title: &title,
                title_expr: a2ui_title_expr,
                a2ui_data_model,
                subtitle: subtitle.as_deref(),
                subtitle_items: &a2ui_subtitle_items,
                fields: &fields,
                submit_label: &submit_label,
                submitted,
                grounding_skipped,
            },
            evidence,
            ctx,
        ),
        GenUiResolvedView::ChoiceList {
            title,
            subtitle,
            options,
        } => match ctx.core_choice_surface {
            Some(surface) => render_core_choice_surface_body(
                CoreChoiceBodySpec {
                    block_id,
                    scope_key,
                    surface,
                    options: &options,
                    grounding_skipped,
                },
                evidence,
                ctx,
            ),
            None => render_choice_list_body(
                ChoiceListBodySpec {
                    block_id,
                    title: &title,
                    title_expr: a2ui_title_expr,
                    a2ui_data_model,
                    subtitle: subtitle.as_deref(),
                    subtitle_items: &a2ui_subtitle_items,
                    options: &options,
                    is_open,
                    grounding_skipped,
                },
                evidence,
                ctx,
            ),
        },
        GenUiResolvedView::ProgressGroup {
            title,
            subtitle,
            items,
        } => render_progress_group_body(&title, subtitle.as_deref(), &items, ctx),
        GenUiResolvedView::Table {
            title,
            subtitle,
            table,
        } => render_table_body(block_id, &title, subtitle.as_deref(), &table, ctx.palette),
        GenUiResolvedView::PreviewCard { preview } => {
            render_preview_card_body(&preview, ctx.palette, ctx.accent_hex)
        }
        GenUiResolvedView::ToggleGroup {
            title,
            subtitle,
            toggles,
        } => {
            let empty_model = serde_json::Value::Object(serde_json::Map::new());
            let live_model = a2ui_data_model.unwrap_or(&empty_model);
            let live_title = resolve_live_form_title(a2ui_title_expr, live_model, &title);
            let live_subtitle =
                resolve_live_a2ui_subtitle(&a2ui_subtitle_items, live_model, subtitle.as_deref());
            render_toggle_group_body(
                block_id,
                &live_title,
                live_subtitle.as_deref(),
                &toggles,
                ctx,
            )
        }
        GenUiResolvedView::Breakdown {
            title,
            subtitle,
            breakdown,
            submit_label,
            submitted,
            submitted_values,
        } => render_breakdown_body(
            block_id,
            scope_key,
            &title,
            subtitle.as_deref(),
            &breakdown,
            submit_label.as_deref(),
            submitted,
            submitted_values.as_ref(),
            ctx,
        ),
        GenUiResolvedView::Fallback {
            kind,
            reason,
            plain_text,
        } => render_fallback_body(block_id, &kind, reason, &plain_text, ctx.palette),
        GenUiResolvedView::Suppressed { .. } => return div(),
        GenUiResolvedView::Composed { card } => render_composed_card(
            ComposedCardSpec {
                card: &card,
                block_id,
                scope_key,
                is_open,
                is_submitted: block.status.trim().eq_ignore_ascii_case("submitted"),
            },
            ctx,
        ),
        GenUiResolvedView::TextOnly { text } => render_text_only_card(&text, ctx.palette),
        GenUiResolvedView::Refused => render_refusal_card(ctx.palette),
    };

    if interactive || own_frame {
        GenUiFrame::new(ctx.bot_name, ctx.palette)
            .accent(ctx.accent_hex)
            .live(is_live)
            .banner_override(banner)
            .collapse_outer_frame(own_frame)
            .render(body)
    } else {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .py(px(space::S1U))
            .child(body)
    }
}

/// Core `genuiBlocks` entry validated once when the item is built, so rendering never re-validates it.
#[derive(Debug, Clone)]
pub struct CoreInlineBlock {
    source: InlineGenUiBlock,
    block: Option<GenUiBlock>,
    choice_surface: Option<CoreChoiceSurface>,
}

impl PartialEq for CoreInlineBlock {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for CoreInlineBlock {}

impl CoreInlineBlock {
    /// Binds `source` to the item-scoped block id; an unreadable block stays registered so its fence is never re-parsed from raw text.
    pub fn resolve(item_id: &str, source: &InlineGenUiBlock) -> Self {
        let block_id = inline_a2ui_block_id(item_id, source.fence_index);
        Self {
            block: source.to_genui_block(&block_id),
            choice_surface: source.choice_surface(&block_id),
            source: source.clone(),
        }
    }

    pub fn fence_index(&self) -> usize {
        self.source.fence_index
    }

    pub fn source(&self) -> &InlineGenUiBlock {
        &self.source
    }
}

/// Stable id of the inline decision block at `fence_index` of an item.
pub fn inline_a2ui_block_id(item_id: &str, fence_index: usize) -> String {
    format!("{item_id}:a2ui:{fence_index}")
}

/// Inline block resolved from core `genuiBlocks` (decision blocks) or legacy fence parsing (any other kind).
pub struct ResolvedInlineA2UiBlock<'a> {
    pub block: Cow<'a, GenUiBlock>,
    pub choice_surface: Option<&'a CoreChoiceSurface>,
    pub provenance: BlockProvenance,
}

fn is_decision_fence(raw_json: &str) -> bool {
    let Ok(serde_json::Value::Object(root)) =
        serde_json::from_str::<serde_json::Value>(raw_json.trim())
    else {
        return false;
    };
    let kind_of = |map: &serde_json::Map<String, serde_json::Value>| {
        ["kind", "componentType"].into_iter().find_map(|key| {
            map.get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
    };
    let nested = |key: &str| {
        root.get(key)
            .and_then(serde_json::Value::as_object)
            .and_then(kind_of)
    };
    kind_of(&root)
        .or_else(|| nested("content"))
        .or_else(|| nested("payload"))
        .is_some_and(|kind| {
            kind.eq_ignore_ascii_case("choice_list") || kind.eq_ignore_ascii_case("form")
        })
}

/// Prefers the core block whose `fenceIndex` matches; a decision fence the core did not store or could not read is never rebuilt from raw text, other kinds are parsed from the fence.
pub fn resolve_inline_a2ui_block<'a>(
    block_id: &str,
    raw_json: &str,
    core_blocks: &'a [CoreInlineBlock],
    fence_index: usize,
) -> Option<ResolvedInlineA2UiBlock<'a>> {
    match core_blocks
        .iter()
        .find(|entry| entry.fence_index() == fence_index)
    {
        Some(entry) if desk_protocol::is_inline_report_entry(entry.source()) => None,
        Some(entry) => Some(ResolvedInlineA2UiBlock {
            block: Cow::Borrowed(entry.block.as_ref()?),
            choice_surface: entry.choice_surface.as_ref(),
            provenance: BlockProvenance::HostStored,
        }),
        None if is_refused_a2ui_source(raw_json) => Some(ResolvedInlineA2UiBlock {
            block: Cow::Owned(GenUiBlock {
                block_id: block_id.to_string(),
                card: Some(A2UiCardView::Refused),
                ..GenUiBlock::default()
            }),
            choice_surface: None,
            provenance: BlockProvenance::ClientParsed,
        }),
        None if is_decision_fence(raw_json) => None,
        None => parse_inline_a2ui_block(block_id, raw_json).map(|block| ResolvedInlineA2UiBlock {
            block: Cow::Owned(block),
            choice_surface: None,
            provenance: BlockProvenance::ClientParsed,
        }),
    }
}

pub fn resolve_host_inline_a2ui_block<'a>(
    core_blocks: &'a [CoreInlineBlock],
    fence_index: usize,
) -> Option<ResolvedInlineA2UiBlock<'a>> {
    let entry = core_blocks
        .iter()
        .find(|entry| entry.fence_index() == fence_index)?;
    if desk_protocol::is_inline_report_entry(entry.source()) {
        return None;
    }
    let block = entry.block.as_ref()?;
    if matches!(block.kind, GenUiKind::Unsupported(_))
        && block.card.is_none()
        && !block.is_refused()
    {
        return None;
    }
    Some(ResolvedInlineA2UiBlock {
        block: Cow::Borrowed(block),
        choice_surface: entry.choice_surface.as_ref(),
        provenance: BlockProvenance::HostStored,
    })
}

pub fn parse_inline_a2ui_block(block_id: &str, raw_json: &str) -> Option<GenUiBlock> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let content = match &parsed {
        serde_json::Value::Object(map) => {
            let has_kind = map
                .get("kind")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty());
            let has_component_type = map
                .get("componentType")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty());
            let has_a2ui = map.contains_key("a2ui")
                || map
                    .get("components")
                    .is_some_and(serde_json::Value::is_array)
                || map.get("messages").is_some_and(serde_json::Value::is_array);
            if !has_kind && !has_component_type && !has_a2ui {
                return None;
            }
            parsed
        }
        serde_json::Value::Array(items) if !items.is_empty() => {
            serde_json::json!({ "a2ui": parsed })
        }
        _ => return None,
    };

    let mut wire = serde_json::Map::new();
    wire.insert(
        "blockId".to_string(),
        serde_json::Value::String(block_id.to_string()),
    );
    wire.insert(
        "botId".to_string(),
        serde_json::Value::String(String::new()),
    );
    wire.insert(
        "status".to_string(),
        serde_json::Value::String("open".to_string()),
    );
    wire.insert("content".to_string(), content);
    let block = serde_json::from_value::<GenUiBlock>(serde_json::Value::Object(wire)).ok()?;
    Some(block.with_agent_input_evidence_normalized())
}

/// Convenience wrapper rendering a [`GenUiBlock`] with default accent and no local overrides.
#[cfg(test)]
pub fn render_genui_block_default(
    block: &GenUiBlock,
    bot_name: &str,
    palette: &ThemePalette,
    callbacks: &GenUiCallbacks,
) -> Div {
    let ctx = GenUiRenderContext::new(bot_name, palette, callbacks);
    render_genui_block(block, &ctx)
}

fn render_block_heading(title: &str, subtitle: Option<&str>, palette: &ThemePalette) -> Div {
    let mut header = div()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .mb(px(space::S3U));
    if !title.trim().is_empty() {
        header = header.child(
            div()
                .text_size(px(type_scale::BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(title.to_string()),
        );
    }
    if let Some(sub) = subtitle {
        for line in sub.lines().map(str::trim).filter(|line| !line.is_empty()) {
            header = header.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(line.to_string()),
            );
        }
    }
    header
}

struct FormBodySpec<'a> {
    scope_key: &'a str,
    block_id: &'a str,
    title: &'a str,
    title_expr: Option<&'a serde_json::Value>,
    a2ui_data_model: Option<&'a serde_json::Value>,
    subtitle: Option<&'a str>,
    subtitle_items: &'a [A2UiTextItem],
    fields: &'a [GenUiField],
    submit_label: &'a str,
    submitted: bool,
    grounding_skipped: u32,
}

struct GenUiFormFieldModel {
    focus_handle: FocusHandle,
    buffer: ComposerBuffer,
    scope_key: String,
    block_id: String,
    field_id: String,
    on_change: Option<GenUiFormFieldChangeHandler>,
    line: Option<ShapedLine>,
    origin: Point<Pixels>,
    bounds: Bounds<Pixels>,
}

impl GenUiFormFieldModel {
    fn new(
        focus_handle: FocusHandle,
        scope_key: String,
        block_id: String,
        field_id: String,
        initial_value: &str,
        on_change: Option<GenUiFormFieldChangeHandler>,
    ) -> Self {
        let mut buffer = ComposerBuffer::new();
        if !initial_value.is_empty() {
            buffer.replace_text_in_range(None, &initial_value.replace(['\r', '\n'], " "));
        }
        Self {
            focus_handle,
            buffer,
            scope_key,
            block_id,
            field_id,
            on_change,
            line: None,
            origin: Point::default(),
            bounds: Bounds::default(),
        }
    }

    fn sync_metadata(
        &mut self,
        scope_key: &str,
        block_id: &str,
        field_id: &str,
        external_value: &str,
        on_change: Option<GenUiFormFieldChangeHandler>,
        window: &Window,
    ) {
        self.scope_key = scope_key.to_string();
        self.block_id = block_id.to_string();
        self.field_id = field_id.to_string();
        self.on_change = on_change;
        if !self.focus_handle.is_focused(window) && !self.buffer.is_composing() {
            let normalized = external_value.replace(['\r', '\n'], " ");
            if self.buffer.text() != normalized {
                self.buffer.select_all();
                self.buffer.replace_text_in_range(None, &normalized);
            }
        }
    }

    fn persist_draft(&self) {
        let current = self.buffer.text().to_string();
        set_form_draft_field(&self.scope_key, &self.block_id, &self.field_id, &current);
        if let Some(cb) = &self.on_change {
            cb(self.block_id.clone(), self.field_id.clone(), current);
        }
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.buffer.is_composing() {
            return false;
        }
        let ks = &event.keystroke;
        if is_primary_shortcut_modifier(&ks.modifiers) {
            match ks.key.as_str() {
                "a" => {
                    self.buffer.select_all();
                    cx.notify();
                    return true;
                }
                "c" => {
                    if let Some(text) = self.buffer.selected_text() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                    return true;
                }
                "x" => {
                    if let Some(text) = self.buffer.cut_selected() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        self.persist_draft();
                        cx.notify();
                    }
                    return true;
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let clean = text.replace(['\r', '\n'], " ");
                        self.replace_text_in_range(None, &clean, window, cx);
                    }
                    return true;
                }
                _ => return false,
            }
        }
        match ks.key.as_str() {
            "tab" if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform => {
                if ks.modifiers.shift {
                    window.focus_prev();
                } else {
                    window.focus_next();
                }
                true
            }
            "enter" => true,
            "escape" => {
                window.blur();
                true
            }
            "backspace" => {
                if self.buffer.backspace() {
                    self.persist_draft();
                    cx.notify();
                }
                true
            }
            "delete" => {
                if self.buffer.delete() {
                    self.persist_draft();
                    cx.notify();
                }
                true
            }
            "left" => {
                self.buffer.move_left_with_select(ks.modifiers.shift);
                cx.notify();
                true
            }
            "right" => {
                self.buffer.move_right_with_select(ks.modifiers.shift);
                cx.notify();
                true
            }
            "home" | "up" => {
                self.buffer.move_home_with_select(ks.modifiers.shift);
                cx.notify();
                true
            }
            "end" | "down" => {
                self.buffer.move_end_with_select(ks.modifiers.shift);
                cx.notify();
                true
            }
            _ => false,
        }
    }
}

impl Focusable for GenUiFormFieldModel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for GenUiFormFieldModel {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.buffer.text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.selected_text_range_utf16(),
            reversed: self.buffer.is_selection_reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.buffer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.unmark_text();
        cx.notify();
        window.refresh();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clean = text.replace(['\r', '\n'], " ");
        self.buffer.replace_text_in_range(range_utf16, &clean);
        self.persist_draft();
        cx.notify();
        window.refresh();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clean = new_text.replace(['\r', '\n'], " ");
        self.buffer
            .replace_and_mark_text_in_range(range_utf16, &clean, new_selected_range);
        self.persist_draft();
        cx.notify();
        window.refresh();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let utf8_ix = self.buffer.range_from_utf16(&range_utf16).end;
        let x = if let Some(line) = &self.line {
            self.origin.x + line.x_for_index(utf8_ix)
        } else {
            self.bounds.left() + px(space::S3U)
        };
        let y = if self.bounds.size.height > Pixels::ZERO {
            self.origin.y
        } else {
            element_bounds.top() + px(space::S2U)
        };
        Some(Bounds::new(
            point(x, y),
            size(px(space::S3U), px(type_scale::LH_BODY)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line = self.line.as_ref()?;
        let utf8_ix = line.closest_index_for_x(point.x - self.origin.x);
        Some(self.buffer.utf8_to_utf16_offset(utf8_ix))
    }
}

struct GenUiFormFieldElement {
    id: ElementId,
    scope_key: String,
    block_id: String,
    field_id: String,
    external_value: String,
    placeholder: String,
    palette: &'static ThemePalette,
    on_change: Option<GenUiFormFieldChangeHandler>,
    layout_probe: Option<GenUiLayoutProbe>,
    click_probe: Option<GenUiClickProbe>,
}

struct GenUiFormFieldPrepaint {
    model: Entity<GenUiFormFieldModel>,
    focus_handle: FocusHandle,
    hitbox: Hitbox,
    line: ShapedLine,
    origin: Point<Pixels>,
    selection: Range<usize>,
    is_focused: bool,
}

impl IntoElement for GenUiFormFieldElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for GenUiFormFieldElement {
    type RequestLayoutState = ();
    type PrepaintState = GenUiFormFieldPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = relative(1.0).into();
        style.min_size.height = px(genui::FORM_FIELD_MIN_HEIGHT_PX).into();
        style.size.height = px(genui::FORM_FIELD_MIN_HEIGHT_PX).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let global_id = id.expect("GenUiFormFieldElement requires ElementId");
        let scope_key = self.scope_key.clone();
        let block_id = self.block_id.clone();
        let field_id = self.field_id.clone();
        let external_value = self.external_value.clone();
        let on_change = self.on_change.clone();
        let model = window.with_element_state::<Entity<GenUiFormFieldModel>, _>(
            global_id,
            |existing, window| {
                let entity = match existing {
                    Some(entity) => {
                        entity.update(cx, |state, _| {
                            state.sync_metadata(
                                &scope_key,
                                &block_id,
                                &field_id,
                                &external_value,
                                on_change,
                                window,
                            );
                        });
                        entity
                    }
                    None => cx.new(|cx| {
                        GenUiFormFieldModel::new(
                            cx.focus_handle().tab_stop(true),
                            scope_key,
                            block_id,
                            field_id,
                            &external_value,
                            on_change,
                        )
                    }),
                };
                (entity.clone(), entity)
            },
        );
        let focus_handle = model.read(cx).focus_handle.clone();
        window.set_focus_handle(&focus_handle, cx);
        let is_focused = focus_handle.is_focused(window);
        let (text, selection, marked) = {
            let state = model.read(cx);
            (
                state.buffer.text().to_string(),
                state.buffer.selected_range(),
                state.buffer.marked_range(),
            )
        };
        let is_placeholder = text.is_empty();
        let display: SharedString = if is_placeholder {
            if self.placeholder.trim().is_empty() {
                "입력 대기".into()
            } else {
                self.placeholder.clone().into()
            }
        } else {
            text.into()
        };
        let runs = build_composer_text_runs(
            display.len(),
            is_placeholder,
            marked.as_ref(),
            self.palette,
            false,
        );
        let line = window
            .text_system()
            .shape_line(display, px(type_scale::BODY), &runs, None);
        let pad_x = px(space::S3U);
        let caret_x = if is_placeholder {
            Pixels::ZERO
        } else {
            line.x_for_index(selection.end)
        };
        let inner_w = (bounds.size.width - pad_x * 2.0).max(Pixels::ZERO);
        let scroll_x = if is_focused {
            (caret_x - inner_w + px(space::S2U)).max(Pixels::ZERO)
        } else {
            Pixels::ZERO
        };
        let text_origin_y = bounds.top() + (bounds.size.height - px(type_scale::LH_BODY)) * 0.5;
        let origin = point(bounds.left() + pad_x - scroll_x, text_origin_y);
        model.update(cx, |state, _| {
            state.line = Some(line.clone());
            state.origin = origin;
            state.bounds = bounds;
        });
        if let Some(probe) = &self.layout_probe
            && let Ok(mut map) = probe.lock()
        {
            map.insert(
                format!("genui-form-field:{}:{}", self.block_id, self.field_id),
                bounds,
            );
        }
        if let Some(probe) = &self.click_probe
            && let Ok(mut map) = probe.lock()
        {
            let focus_for_probe = focus_handle.clone();
            map.insert(
                format!("genui-form-field:{}:{}", self.block_id, self.field_id),
                Arc::new(move |window, _cx| {
                    focus_for_probe.focus(window);
                    window.refresh();
                }),
            );
        }
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        GenUiFormFieldPrepaint {
            model,
            focus_handle,
            hitbox,
            line,
            origin,
            selection,
            is_focused,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);
        let border_color = if prepaint.is_focused {
            self.palette.active_border()
        } else {
            rgba(self.palette.line)
        };
        window.paint_quad(gpui::quad(
            bounds,
            px(radius::legacy::R6),
            rgb(self.palette.sunk),
            px(border::HAIRLINE),
            border_color,
            gpui::BorderStyle::default(),
        ));
        if prepaint.is_focused {
            window.handle_input(
                &prepaint.focus_handle,
                ElementInputHandler::new(bounds, prepaint.model.clone()),
                cx,
            );
        }
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let text_is_empty = prepaint.model.read(cx).buffer.text().is_empty();
            let sel_start = if text_is_empty {
                prepaint.origin.x
            } else {
                prepaint.origin.x + prepaint.line.x_for_index(prepaint.selection.start)
            };
            let sel_end = if text_is_empty {
                prepaint.origin.x
            } else {
                prepaint.origin.x + prepaint.line.x_for_index(prepaint.selection.end)
            };
            if prepaint.is_focused && !prepaint.selection.is_empty() && !text_is_empty {
                window.paint_quad(gpui::fill(
                    Bounds::new(
                        point(sel_start, prepaint.origin.y),
                        size(sel_end - sel_start, px(type_scale::LH_BODY)),
                    ),
                    rgba(self.palette.ime_bg),
                ));
            }
            let _ = prepaint
                .line
                .paint(prepaint.origin, px(type_scale::LH_BODY), window, cx);
            if prepaint.is_focused && prepaint.selection.is_empty() {
                window.paint_quad(gpui::fill(
                    Bounds::new(
                        point(sel_end, prepaint.origin.y),
                        size(px(border::THICK), px(type_scale::LH_BODY)),
                    ),
                    rgb(self.palette.term_cursor),
                ));
            }
        });
        let click_hitbox = prepaint.hitbox.clone();
        let click_focus = prepaint.focus_handle.clone();
        let click_model = prepaint.model.clone();
        let click_line = prepaint.line.clone();
        let click_origin = prepaint.origin;
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && click_hitbox.is_hovered(window)
            {
                click_focus.focus(window);
                click_model.update(cx, |state, _| {
                    if !state.buffer.text().is_empty() {
                        let utf8_ix =
                            click_line.closest_index_for_x(event.position.x - click_origin.x);
                        state.buffer.set_cursor_utf8(utf8_ix);
                    }
                });
                cx.stop_propagation();
                window.refresh();
            }
        });
        let key_focus = prepaint.focus_handle.clone();
        let key_model = prepaint.model.clone();
        window.on_key_event(move |event: &KeyDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && key_focus.is_focused(window) {
                let handled =
                    key_model.update(cx, |state, cx| state.on_key_down(event, window, cx));
                if handled {
                    cx.stop_propagation();
                    window.refresh();
                }
            }
        });
    }
}

pub(crate) struct CardTextField<'a> {
    pub scope_key: &'a str,
    pub block_id: &'a str,
    pub node_id: &'a str,
    pub field_key: &'a str,
    pub value: String,
    pub placeholder: String,
}

pub(crate) fn render_card_text_field(
    field: CardTextField<'_>,
    ctx: &GenUiRenderContext<'_>,
) -> impl IntoElement {
    let CardTextField {
        scope_key,
        block_id,
        node_id,
        field_key,
        value,
        placeholder,
    } = field;
    GenUiFormFieldElement {
        id: ElementId::Name(format!("genui-card-field-{scope_key}-{block_id}-{node_id}").into()),
        scope_key: scope_key.to_string(),
        block_id: block_id.to_string(),
        field_id: field_key.to_string(),
        external_value: value,
        placeholder,
        palette: ThemePalette::for_mode(ctx.palette.mode),
        on_change: None,
        layout_probe: ctx.layout_probe.clone(),
        click_probe: ctx.click_probe.clone(),
    }
}

fn render_form_body(
    form: FormBodySpec<'_>,
    evidence: GenUiDecisionEvidenceRef<'_>,
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let FormBodySpec {
        scope_key,
        block_id,
        title,
        title_expr,
        a2ui_data_model,
        subtitle,
        subtitle_items,
        fields,
        submit_label,
        submitted,
        grounding_skipped,
    } = form;
    let palette = ctx.palette;
    let static_palette = ThemePalette::for_mode(palette.mode);
    let stored_draft = form_state_store()
        .lock()
        .ok()
        .and_then(|guard| guard.get(scope_key, block_id));
    let mut effective_values = HashMap::with_capacity(fields.len());
    for field in fields {
        let value = stored_draft
            .as_ref()
            .and_then(|map| map.get(&field.id))
            .cloned()
            .or_else(|| ctx.form_values.and_then(|map| map.get(&field.id)).cloned())
            .unwrap_or_else(|| field.value.clone());
        effective_values.insert(field.id.clone(), value);
    }
    let live_data_model = build_live_form_data_model(a2ui_data_model, fields, &effective_values);
    let live_title = resolve_live_form_title(title_expr, &live_data_model, title);
    let live_subtitle = resolve_live_a2ui_subtitle(subtitle_items, &live_data_model, subtitle);
    let field_errors = evaluate_form_field_errors(fields, &effective_values, a2ui_data_model);
    let submit_attempted = is_form_submit_attempted(scope_key, block_id);

    let mut container = div()
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(render_block_heading(
            &live_title,
            live_subtitle.as_deref(),
            palette,
        ));

    let has_evidence = genui_form_has_evidence(evidence);
    if has_evidence {
        let empty_labels = HashMap::new();
        if let Some(header) = render_genui_evidence_header(
            evidence.evidence,
            true,
            ctx.evidence_notice(block_id),
            &empty_labels,
            palette,
        ) {
            container = container.child(header);
        }
        if let Some(claims_el) = render_option_claims_section(evidence.block_claims, palette) {
            container = container.child(claims_el);
        }
    }

    let can_submit =
        !submitted && (ctx.callbacks.on_submit_form.is_some() || ctx.on_submit_typed.is_some());

    for (idx, field) in fields.iter().enumerate() {
        let value = effective_values
            .get(&field.id)
            .cloned()
            .unwrap_or_else(|| field.value.clone());
        let live_label = resolve_live_form_field_label(field, &live_data_model);
        let live_placeholder = resolve_live_form_field_placeholder(field, &live_data_model);
        let label_text = if field.required {
            format!("{live_label} *")
        } else {
            live_label
        };
        let has_value = !value.trim().is_empty();
        let display_value = if has_value {
            value.clone()
        } else if !live_placeholder.trim().is_empty() {
            live_placeholder.clone()
        } else {
            "입력 대기".to_string()
        };

        let mut label_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg4))
                    .child(label_text),
            );
        if field.is_numeric() {
            label_row = label_row.child(
                div()
                    .px(px(space::S1_5U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::XS))
                    .bg(rgb(palette.s2))
                    .text_size(px(type_scale::XS3))
                    .font_family(MONO_FONT_FAMILY)
                    .text_color(rgb(palette.fg3))
                    .child("123"),
            );
        }

        let input_box = if submitted || !can_submit {
            div()
                .min_h(px(genui::FORM_FIELD_MIN_HEIGHT_PX))
                .px(px(space::S3U))
                .py(px(space::S1_5U))
                .flex()
                .items_center()
                .rounded(px(radius::legacy::R6))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::BODY))
                .text_color(if has_value {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg4)
                })
                .child(display_value)
                .into_any_element()
        } else {
            GenUiFormFieldElement {
                id: ElementId::Name(
                    format!("genui-form-field-{scope_key}-{block_id}-{idx}-{}", field.id).into(),
                ),
                scope_key: scope_key.to_string(),
                block_id: block_id.to_string(),
                field_id: field.id.clone(),
                external_value: value,
                placeholder: live_placeholder,
                palette: static_palette,
                on_change: ctx.on_change_form_field.clone(),
                layout_probe: ctx.layout_probe.clone(),
                click_probe: ctx.click_probe.clone(),
            }
            .into_any_element()
        };

        let mut field_col = div()
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(label_row)
            .child(input_box);
        if !submitted
            && (submit_attempted || is_form_field_touched(scope_key, block_id, &field.id))
            && let Some(msgs) = field_errors.get(&field.id)
        {
            for msg in msgs {
                field_col = field_col.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.failed))
                        .child(msg.clone()),
                );
            }
        }
        container = container.child(field_col);
    }

    let (btn_bg, btn_fg) = primary_action_style(palette, can_submit);
    let mut submit_btn = render_solid_button_frame(btn_bg, btn_fg).child(if submitted {
        "제출됨".to_string()
    } else {
        submit_label.to_string()
    });

    if can_submit {
        let scope_owned = scope_key.to_string();
        let block_id_owned = block_id.to_string();
        let values_to_send = effective_values;
        let fields_owned = fields.to_vec();
        let data_model_owned = a2ui_data_model.cloned();
        let legacy_cb = ctx.callbacks.on_submit_form.clone();
        let typed_cb = ctx.on_submit_typed.clone();
        let validation_err_cb = ctx.on_form_validation_error.clone();
        let submit_action: GenUiClickAction = Arc::new(move |window, _cx| {
            try_submit_form_with_validation(
                &scope_owned,
                &block_id_owned,
                &fields_owned,
                &values_to_send,
                data_model_owned.as_ref(),
                FormSubmitHandlers {
                    typed: typed_cb.as_ref(),
                    legacy: legacy_cb.as_ref(),
                    validation_error: validation_err_cb.as_ref(),
                },
            );
            window.refresh();
        });
        if let Some(probe) = &ctx.click_probe
            && let Ok(mut map) = probe.lock()
        {
            map.insert(
                format!("genui-form-submit:{block_id}"),
                Arc::clone(&submit_action),
            );
        }
        submit_btn = submit_btn.cursor_pointer().on_mouse_down(
            MouseButton::Left,
            move |_event, window, cx| {
                submit_action(window, cx);
            },
        );
    }

    if has_evidence || grounding_skipped > 0 {
        let empty_labels = HashMap::new();
        if let Some(unverified_el) = render_unverified_section_with_heading(
            evidence.evidence,
            &empty_labels,
            palette,
            UNVERIFIED_HEADING_KO,
            grounding_skipped,
        ) {
            container = container.child(unverified_el);
        }
    }

    let footer_hint = if submitted {
        if ctx.banner_override.is_some() {
            THREAD_FORM_SUBMITTED_NOTICE
        } else {
            SUBMITTED_NOTICE
        }
    } else if !can_submit {
        if ctx.banner_override.is_some() {
            READONLY_FORM_NOTICE
        } else {
            REVIEW_GATE_HINT
        }
    } else if ctx.banner_override.is_some() {
        THREAD_FORM_HINT
    } else {
        REVIEW_GATE_HINT
    };

    container.child(
        div()
            .flex()
            .items_center()
            .gap(px(space::S3U))
            .pt(px(space::S1U))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg4))
                    .child(footer_hint),
            )
            .child(submit_btn)
            .when_some(ctx.layout_probe.clone(), |el, probe| {
                let probe_key = format!("genui-form-submit:{block_id}");
                el.on_children_prepainted(move |children, _, _| {
                    if let Some(btn_bounds) = children.get(1).copied()
                        && let Ok(mut map) = probe.lock()
                    {
                        map.insert(probe_key.clone(), btn_bounds);
                    }
                })
            }),
    )
}

fn is_open_choice_block(status: &str) -> bool {
    status.trim().eq_ignore_ascii_case("open")
}

fn choice_list_shows_manual_triangulation(
    is_open: bool,
    evidence: &desk_protocol::CardEvidence,
    labels: &HashMap<String, String>,
    ctx: &GenUiRenderContext<'_>,
) -> bool {
    is_open
        && (ctx.triangulating
            || (ctx.on_triangulate.is_some() && can_trigger_manual_triangulation(evidence, labels)))
}

fn apply_choice_option_col_min_width(col: Div) -> Div {
    col.min_w(px(space::S9U)).max_w_full()
}

struct ChoiceListBodySpec<'a> {
    block_id: &'a str,
    title: &'a str,
    title_expr: Option<&'a serde_json::Value>,
    a2ui_data_model: Option<&'a serde_json::Value>,
    subtitle: Option<&'a str>,
    subtitle_items: &'a [A2UiTextItem],
    options: &'a [GenUiOption],
    is_open: bool,
    grounding_skipped: u32,
}

fn render_choice_list_body(
    ChoiceListBodySpec {
        block_id,
        title,
        title_expr,
        a2ui_data_model,
        subtitle,
        subtitle_items,
        options,
        is_open,
        grounding_skipped,
    }: ChoiceListBodySpec<'_>,
    evidence: GenUiDecisionEvidenceRef<'_>,
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let palette = ctx.palette;
    let two_step =
        ctx.confirm_choice && ctx.scope_key.is_some() && ctx.callbacks.on_select_choice.is_some();
    let staged = two_step
        .then(|| {
            ctx.scope_key.and_then(|scope_key| {
                form_state_store()
                    .lock()
                    .ok()
                    .and_then(|guard| guard.get(scope_key, block_id))
                    .and_then(|map| map.get(CHOICE_SELECTED_FIELD).cloned())
                    .filter(|id| !id.is_empty())
            })
        })
        .flatten();
    let active_choice_id = staged.as_deref().or(ctx.selected_choice_id);
    let live_data_model = build_live_choice_data_model(a2ui_data_model, options, active_choice_id);
    let live_title = resolve_live_form_title(title_expr, &live_data_model, title);
    let live_subtitle = resolve_live_a2ui_subtitle(subtitle_items, &live_data_model, subtitle);
    let mut container = div()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(render_block_heading(
            &live_title,
            live_subtitle.as_deref(),
            palette,
        ));

    let has_evidence = genui_choice_has_evidence(options, evidence);
    let option_labels = if has_evidence {
        build_genui_option_labels(options)
    } else {
        HashMap::new()
    };
    let recommended_option_id = if has_evidence {
        valid_recommended_option_id(evidence.evidence, &option_labels)
    } else {
        None
    };
    let split_option_ids = if has_evidence {
        valid_split_option_ids(evidence.evidence, &option_labels)
    } else {
        HashSet::new()
    };
    if has_evidence
        && let Some(header) = render_genui_evidence_header(
            evidence.evidence,
            true,
            ctx.evidence_notice(block_id),
            &option_labels,
            palette,
        )
    {
        container = container.child(header);
    }

    for option in options {
        let active = match (&staged, ctx.selected_choice_id) {
            (Some(staged_id), _) => *staged_id == option.id,
            (None, Some(selected_id)) => selected_id == option.id,
            (None, None) => option.selected,
        };
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(space::S2_5U))
            .px(px(space::S3U))
            .py(px(space::S2U))
            .rounded(px(radius::legacy::R6))
            .border_1()
            .border_color(if active {
                palette.tint_border(ctx.accent_hex)
            } else {
                rgba(palette.line)
            })
            .bg(if active {
                rgb(palette.s2)
            } else {
                rgb(palette.s1)
            })
            .child(
                div()
                    .text_size(px(type_scale::BODY))
                    .font_weight(FontWeight::BOLD)
                    .text_color(if active {
                        rgb(ctx.accent_hex)
                    } else {
                        rgb(palette.fg4)
                    })
                    .child(if active { "✓" } else { "○" }),
            )
            .child({
                let mut col = render_fill_column_compact();
                col = col.child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(option.title.clone()),
                );
                if !option.subtitle.trim().is_empty() {
                    col = col.child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg4))
                            .child(option.subtitle.clone()),
                    );
                }
                apply_choice_option_col_min_width(col)
            });

        let opt_key = sanitize_single_line_text(&option.id);
        let is_recommended = recommended_option_id.as_deref() == Some(opt_key.as_str());
        let is_split_choice = split_option_ids.contains(&opt_key);
        if is_split_choice {
            row =
                row.flex_wrap()
                    .child(render_option_decision_badges(is_recommended, true, palette));
        } else if is_recommended {
            row = row.child(render_recommendation_badge(palette));
        }

        if two_step && let Some(scope_key) = ctx.scope_key {
            row = bind_choice_pick(row, ctx, scope_key, block_id, &option.id);
        } else if let Some(cb) = ctx.callbacks.on_select_choice.clone() {
            let block_id_owned = block_id.to_string();
            let option_id = option.id.clone();
            row = row.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                move |_event, _window, _cx| {
                    cb(block_id_owned.clone(), option_id.clone());
                },
            );
        }

        let opt_claims = OptionClaims {
            impact: option.impact.clone(),
            pros: option.pros.clone(),
            cons: option.cons.clone(),
        };
        if let Some(claims_el) = render_option_claims_section(&opt_claims, palette) {
            container =
                container.child(div().w_full().flex().flex_col().child(row).child(claims_el));
        } else {
            container = container.child(row);
        }
    }

    let show_unverified = has_evidence || grounding_skipped > 0;
    if show_unverified {
        if has_evidence
            && let Some(claims_el) = render_option_claims_section(evidence.block_claims, palette)
        {
            container = container.child(claims_el);
        }
        if let Some(unverified_el) = render_unverified_section_with_heading(
            evidence.evidence,
            &option_labels,
            palette,
            UNVERIFIED_HEADING_KO,
            grounding_skipped,
        ) {
            container = container.child(unverified_el);
        }
    }
    if has_evidence
        && choice_list_shows_manual_triangulation(is_open, evidence.evidence, &option_labels, ctx)
    {
        let trigger = ctx.on_triangulate.clone().map(|cb| {
            let id_owned = block_id.to_string();
            Arc::new(move || cb(id_owned.clone())) as Arc<dyn Fn() + Send + Sync>
        });
        container = container.child(render_triangulation_action_row(
            SharedString::from(format!("genui-triangulate-{block_id}")),
            true,
            ctx.triangulating,
            palette,
            trigger,
        ));
    }
    if two_step {
        container = container.child(render_choice_confirm_button(
            ctx,
            block_id,
            CHOICE_CONFIRM_LABEL_KO.to_string(),
            staged.clone(),
            staged.is_some(),
        ));
    }

    container
}

const CHOICE_SELECTED_FIELD: &str = "selectedChoice";
const CHOICE_SURFACE_MAX_DEPTH: usize = 8;
const CHOICE_CONFIRM_LABEL_KO: &str = "선택";

struct CoreChoiceBodySpec<'a> {
    block_id: &'a str,
    scope_key: &'a str,
    surface: &'a CoreChoiceSurface,
    options: &'a [GenUiOption],
    grounding_skipped: u32,
}

#[derive(Default)]
struct CoreRecPlan {
    text: Option<String>,
    chips: Vec<EvidenceChipView>,
}

struct CoreChoiceWalk<'a> {
    spec: &'a CoreChoiceBodySpec<'a>,
    evidence: GenUiDecisionEvidenceRef<'a>,
    ctx: &'a GenUiRenderContext<'a>,
    data_model: serde_json::Value,
    selected: Option<String>,
    has_evidence: bool,
    option_labels: HashMap<String, String>,
    recommended_option_id: Option<String>,
    interactive: bool,
}

fn build_core_choice_walk<'a>(
    spec: &'a CoreChoiceBodySpec<'a>,
    evidence: GenUiDecisionEvidenceRef<'a>,
    ctx: &'a GenUiRenderContext<'a>,
) -> CoreChoiceWalk<'a> {
    let selected = form_state_store()
        .lock()
        .ok()
        .and_then(|guard| guard.get(spec.scope_key, spec.block_id))
        .and_then(|map| map.get(CHOICE_SELECTED_FIELD).cloned())
        .filter(|id| !id.is_empty())
        .or_else(|| spec.surface.initial_selection().map(str::to_string));
    let data_model = spec.surface.data_model(selected.as_deref());
    let has_evidence = genui_choice_has_evidence(spec.options, evidence);
    let option_labels = if has_evidence {
        build_genui_option_labels(spec.options)
    } else {
        HashMap::new()
    };
    let recommended_option_id = if has_evidence {
        valid_recommended_option_id(evidence.evidence, &option_labels)
    } else {
        None
    };
    CoreChoiceWalk {
        spec,
        evidence,
        ctx,
        data_model,
        selected,
        has_evidence,
        option_labels,
        recommended_option_id,
        interactive: ctx.callbacks.on_select_choice.is_some(),
    }
}

fn render_core_choice_surface_body(
    spec: CoreChoiceBodySpec<'_>,
    evidence: GenUiDecisionEvidenceRef<'_>,
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let walk = build_core_choice_walk(&spec, evidence, ctx);
    let mut container = div().flex().flex_col().gap(px(space::S1_5U));
    if let Some(root) = spec.surface.root() {
        container = walk.render_children(root, 0, container);
    }
    if walk.has_evidence
        && let Some(claims_el) = render_option_claims_section(evidence.block_claims, ctx.palette)
    {
        container = container.child(claims_el);
    }
    container
}

impl CoreChoiceWalk<'_> {
    fn render_children(
        &self,
        node: &desk_protocol::A2UiComponentNode,
        depth: usize,
        mut container: Div,
    ) -> Div {
        if depth >= CHOICE_SURFACE_MAX_DEPTH {
            return container;
        }
        for child in self.spec.surface.children(node) {
            container = self.render_node(child, depth + 1, container);
        }
        container
    }

    fn render_node(
        &self,
        node: &desk_protocol::A2UiComponentNode,
        depth: usize,
        container: Div,
    ) -> Div {
        match node.component.as_str() {
            "Card" | "Column" | "List" => self.render_children(node, depth, container),
            "Row" => self.render_option_row(node, container),
            "Text" => self.render_text(node, container),
            "Button" => container.child(self.render_confirm_button(node)),
            _ => container,
        }
    }

    fn recommendation_plan(&self, text: &str) -> CoreRecPlan {
        let trimmed = text.trim();
        if !self.has_evidence {
            return CoreRecPlan::default();
        }
        CoreRecPlan {
            text: (!trimmed.is_empty()).then(|| trimmed.to_string()),
            chips: recommendation_evidence_chips(self.evidence.evidence, &self.option_labels),
        }
    }

    fn render_text(&self, node: &desk_protocol::A2UiComponentNode, container: Div) -> Div {
        let palette = self.ctx.palette;
        let text = self.spec.surface.text(node, &self.data_model);
        match node.id.as_str() {
            "title" => container.child(render_block_heading(&text, None, palette)),
            "unv_head" => container,
            "unv_list" => {
                let heading = self
                    .spec
                    .surface
                    .node("unv_head")
                    .map(|head| self.spec.surface.text(head, &self.data_model))
                    .unwrap_or_default();
                let heading_probe = self.ctx.layout_probe.clone().map(|probe| {
                    (
                        probe,
                        format!("genui-unverified-heading:{}", self.spec.block_id),
                    )
                });
                match render_unverified_section_probed(
                    self.evidence.evidence,
                    &self.option_labels,
                    palette,
                    &heading,
                    self.spec.grounding_skipped,
                    heading_probe,
                ) {
                    Some(section) if self.has_evidence || self.spec.grounding_skipped > 0 => {
                        container.child(section)
                    }
                    _ => container,
                }
            }
            "rec" => {
                let plan = self.recommendation_plan(&text);
                let mut container = container;
                if let Some(rec_text) = plan.text {
                    container = container.child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .child(rec_text),
                    );
                }
                if let Some(chips) = render_recommendation_chip_views(&plan.chips, palette) {
                    container = container.child(chips);
                }
                if self.has_evidence
                    && let Some(header) = render_evidence_header(
                        self.evidence.evidence,
                        true,
                        false,
                        self.ctx.evidence_notice(self.spec.block_id),
                        &self.option_labels,
                        palette,
                    )
                {
                    container = container.child(header);
                }
                container
            }
            id if id.starts_with("cl_") => container,
            _ if text.trim().is_empty() => container,
            _ => container.child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(text),
            ),
        }
    }

    fn render_option_row(&self, row: &desk_protocol::A2UiComponentNode, container: Div) -> Div {
        let palette = self.ctx.palette;
        let surface = self.spec.surface;
        let parts = surface.children(row);
        let Some(option_id) = parts
            .iter()
            .find(|n| n.component == "ChoicePicker")
            .and_then(|n| surface.picker_option_id(n))
        else {
            return container;
        };
        let mut texts = Vec::new();
        for part in &parts {
            if part.component == "Column" {
                for text_node in surface.children(part) {
                    if text_node.component == "Text" && !text_node.id.starts_with("cl_") {
                        texts.push(surface.text(text_node, &self.data_model));
                    }
                }
            }
        }
        let active = self.selected.as_deref() == Some(option_id);
        let mut text_col = render_fill_column_compact();
        for (idx, text) in texts.into_iter().enumerate().filter(|(_, t)| !t.is_empty()) {
            text_col = if idx == 0 {
                text_col.child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(text),
                )
            } else {
                text_col.child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg4))
                        .child(text),
                )
            };
        }
        let mut item = div()
            .flex()
            .items_center()
            .gap(px(space::S2_5U))
            .px(px(space::S3U))
            .py(px(space::S2U))
            .rounded(px(radius::legacy::R6))
            .border_1()
            .border_color(if active {
                palette.tint_border(self.ctx.accent_hex)
            } else {
                rgba(palette.line)
            })
            .bg(if active {
                rgb(palette.s2)
            } else {
                rgb(palette.s1)
            })
            .child(
                div()
                    .text_size(px(type_scale::BODY))
                    .font_weight(FontWeight::BOLD)
                    .text_color(if active {
                        rgb(self.ctx.accent_hex)
                    } else {
                        rgb(palette.fg4)
                    })
                    .child(if active { "✓" } else { "○" }),
            )
            .child(apply_choice_option_col_min_width(text_col));
        if self.recommended_option_id.as_deref()
            == Some(sanitize_single_line_text(option_id).as_str())
        {
            item = item.child(render_recommendation_badge(palette));
        }
        if self.interactive {
            item = bind_choice_pick(
                item,
                self.ctx,
                self.spec.scope_key,
                self.spec.block_id,
                option_id,
            );
        }
        let claims = self
            .spec
            .options
            .iter()
            .find(|o| o.id == option_id)
            .filter(|_| self.has_evidence)
            .and_then(|o| {
                render_option_claims_section(
                    &OptionClaims {
                        impact: o.impact.clone(),
                        pros: o.pros.clone(),
                        cons: o.cons.clone(),
                    },
                    palette,
                )
            });
        match claims {
            Some(claims_el) => container.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(item)
                    .child(claims_el),
            ),
            None => container.child(item),
        }
    }

    fn render_confirm_button(&self, node: &desk_protocol::A2UiComponentNode) -> Div {
        let surface = self.spec.surface;
        let label = surface.text(node, &self.data_model);
        let submits = surface.button_action(node) == Some(CHOICE_SUBMIT_ACTION);
        let enabled = self.interactive && submits && surface.button_enabled(node, &self.data_model);
        render_choice_confirm_button(
            self.ctx,
            self.spec.block_id,
            label,
            enabled.then(|| self.selected.clone()).flatten(),
            enabled,
        )
    }
}

fn render_choice_confirm_button(
    ctx: &GenUiRenderContext<'_>,
    block_id: &str,
    label: String,
    selected: Option<String>,
    enabled: bool,
) -> Div {
    let (btn_bg, btn_fg) = primary_action_style(ctx.palette, enabled);
    let mut button = render_solid_button_frame(btn_bg, btn_fg).child(label);
    if let (true, Some(selected), Some(cb)) =
        (enabled, selected, ctx.callbacks.on_select_choice.clone())
    {
        let block_owned = block_id.to_string();
        let confirm: GenUiClickAction = Arc::new(move |window, _cx| {
            cb(block_owned.clone(), selected.clone());
            window.refresh();
        });
        if let Some(probe) = &ctx.click_probe
            && let Ok(mut map) = probe.lock()
        {
            map.insert(
                format!("genui-choice-confirm:{block_id}"),
                Arc::clone(&confirm),
            );
        }
        button =
            button
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_event, window, cx| {
                    confirm(window, cx);
                });
    }
    div().flex().justify_end().child(button)
}

fn bind_choice_pick(
    row: Div,
    ctx: &GenUiRenderContext<'_>,
    scope_key: &str,
    block_id: &str,
    option_id: &str,
) -> Div {
    let scope_owned = scope_key.to_string();
    let block_owned = block_id.to_string();
    let option_owned = option_id.to_string();
    let pick: GenUiClickAction = Arc::new(move |window, _cx| {
        set_form_draft_field(
            &scope_owned,
            &block_owned,
            CHOICE_SELECTED_FIELD,
            &option_owned,
        );
        window.refresh();
    });
    if let Some(probe) = &ctx.click_probe
        && let Ok(mut map) = probe.lock()
    {
        map.insert(
            format!("genui-choice-pick:{block_id}:{option_id}"),
            Arc::clone(&pick),
        );
    }
    row.cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_event, window, cx| {
            pick(window, cx);
        })
}

fn render_progress_group_body(
    title: &str,
    subtitle: Option<&str>,
    items: &[GenUiProgressItem],
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let palette = ctx.palette;
    let mut container = div()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .child(render_block_heading(title, subtitle, palette));

    for item in items {
        let pct = item.percent();
        let done = item.is_done();
        let status_label = if done {
            "완료".to_string()
        } else {
            format!("{pct}%")
        };
        let fill_color = if done {
            rgb(palette.done)
        } else {
            rgb(ctx.accent_hex)
        };

        let mut text_col = render_fill_column_compact();
        text_col = text_col.child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .child(item.label.clone()),
        );
        if !item.detail.trim().is_empty() {
            text_col = text_col.child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg4))
                    .child(item.detail.clone()),
            );
        }

        let status_row = div()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(text_col);
        container = container.child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .py(px(space::S1U))
                .child(
                    status_row.child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(if done {
                                rgb(palette.done)
                            } else {
                                rgb(palette.fg3)
                            })
                            .child(status_label),
                    ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(space::S1U))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgb(palette.s3))
                        .child(
                            div()
                                .h_full()
                                .w(relative(f32::from(pct) / 100.0))
                                .rounded_full()
                                .bg(fill_color),
                        ),
                ),
        );
    }

    container
}

pub fn render_genui_table_inner_observed(
    table: &GenUiTable,
    palette: &ThemePalette,
    row_bounds_out: Option<std::rc::Rc<std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>>,
    cell_bounds_out: Option<std::rc::Rc<std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>>,
) -> Div {
    let col_count = resolve_genui_table_column_count(table);
    let min_table_w = (col_count as f32) * GENUI_TABLE_CELL_MIN_WIDTH_PX;
    let mut table_box = div()
        .w_full()
        .min_w(px(min_table_w))
        .flex()
        .flex_col()
        .rounded(px(radius::MD))
        .overflow_hidden()
        .border_1()
        .border_color(rgba(palette.line))
        .bg(rgb(palette.sunk));

    if let Some(probe) = row_bounds_out {
        table_box = table_box.on_children_prepainted(move |kids, _, _| {
            *probe.borrow_mut() = kids;
        });
    }

    if !table.columns.is_empty() {
        let mut header_row = div()
            .w_full()
            .min_w(px(min_table_w))
            .flex()
            .flex_row()
            .bg(rgb(palette.s2))
            .border_b_1()
            .border_color(rgba(palette.line));
        if let Some(cell_probe) = cell_bounds_out.clone() {
            header_row = header_row.on_children_prepainted(move |kids, _, _| {
                cell_probe.borrow_mut().extend(kids);
            });
        }
        for col in table.columns.iter().take(col_count) {
            header_row = header_row.child(
                div()
                    .flex_1()
                    .min_w(px(GENUI_TABLE_CELL_MIN_WIDTH_PX))
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child(col.clone()),
            );
        }
        table_box = table_box.child(header_row);
    }

    for (row_idx, row) in table.rows.iter().enumerate() {
        let mut row_el =
            div()
                .w_full()
                .min_w(px(min_table_w))
                .flex()
                .flex_row()
                .bg(if row_idx % 2 == 1 {
                    rgb(palette.s1)
                } else {
                    rgb(palette.sunk)
                });
        if row_idx + 1 < table.rows.len() {
            row_el = row_el.border_b_1().border_color(rgba(palette.line));
        }
        if let Some(cell_probe) = cell_bounds_out.clone() {
            row_el = row_el.on_children_prepainted(move |kids, _, _| {
                cell_probe.borrow_mut().extend(kids);
            });
        }
        for cell_idx in 0..col_count {
            let cell = row.get(cell_idx).cloned().unwrap_or_default();
            row_el = row_el.child(
                div()
                    .flex_1()
                    .min_w(px(GENUI_TABLE_CELL_MIN_WIDTH_PX))
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(if cell_idx == 0 {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .child(cell),
            );
        }
        table_box = table_box.child(row_el);
    }

    table_box
}

pub fn render_genui_table_observed(
    block_id: &str,
    title: &str,
    subtitle: Option<&str>,
    table: &GenUiTable,
    palette: &ThemePalette,
    row_bounds_out: Option<std::rc::Rc<std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>>,
    cell_bounds_out: Option<std::rc::Rc<std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>>,
) -> Div {
    let table_box =
        render_genui_table_inner_observed(table, palette, row_bounds_out, cell_bounds_out);
    let scroll_id = SharedString::from(format!("genui-table-scroll-{block_id}"));
    let scroll_wrapper = div()
        .id(scroll_id)
        .w_full()
        .overflow_x_scroll()
        .child(table_box);

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(render_block_heading(title, subtitle, palette))
        .child(scroll_wrapper)
}

fn render_table_body(
    block_id: &str,
    title: &str,
    subtitle: Option<&str>,
    table: &GenUiTable,
    palette: &ThemePalette,
) -> Div {
    render_genui_table_observed(block_id, title, subtitle, table, palette, None, None)
}

fn render_markdown_preview_lines(markdown: &str, palette: &ThemePalette) -> Div {
    let mut box_el = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .px(px(space::S3U))
        .py(px(space::S2_5U))
        .bg(palette.bot_prose_bg())
        .border_t_1()
        .border_color(rgba(palette.line));

    let mut in_fence = false;
    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if in_fence {
            box_el = box_el.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::XS))
                    .bg(rgb(palette.sunk))
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::legacy::T12))
                    .line_height(px(type_scale::legacy::LH_19_5))
                    .text_color(rgb(palette.fg2))
                    .child(raw_line.to_string()),
            );
            continue;
        }
        if let Some(heading) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
            .or_else(|| trimmed.strip_prefix("# "))
        {
            box_el = box_el.child(
                div()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(heading.trim().to_string()),
            );
            continue;
        }
        if let Some(bullet) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            box_el = box_el.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(space::S2U))
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_BODY))
                    .text_color(rgb(palette.fg2))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(rgb(palette.fg4))
                            .child("•"),
                    )
                    .child(div().flex_1().min_w_0().child(bullet.trim().to_string())),
            );
            continue;
        }
        box_el = box_el.child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_BODY))
                .text_color(rgb(palette.fg2))
                .child(trimmed.to_string()),
        );
    }

    box_el
}

fn render_preview_card_body(
    preview: &GenUiPreview,
    palette: &ThemePalette,
    accent_hex: u32,
) -> Div {
    let mut header_row = div().flex().items_center().gap(px(space::S2U)).child(
        div()
            .flex_1()
            .min_w_0()
            .text_size(px(type_scale::BODY))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .child(preview.title.clone()),
    );
    if let Some(lang) = preview
        .language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        header_row = header_row.child(render_mono_tag_chip(lang.to_string(), palette));
    }
    if preview.live {
        header_row = header_row.child(status_pill(palette, "•", "공개 중", StatusTone::Done));
    }

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .p(px(space::S3U))
        .child(header_row);
    if let Some(subtitle) = preview
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        body = body.child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg3))
                .child(subtitle.to_string()),
        );
    }
    if let Some(url) = preview
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let label: SharedString = if preview.has_safe_url() {
            format!("{url} ↗").into()
        } else {
            url.to_string().into()
        };
        body = body.child(
            div()
                .pt(px(space::S1U))
                .text_size(px(type_scale::legacy::T12))
                .text_color(if preview.has_safe_url() {
                    rgb(accent_hex)
                } else {
                    rgb(palette.fg4)
                })
                .child(label),
        );
    }

    let has_code = preview
        .code
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_markdown = preview
        .markdown
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());

    let mut card = card_surface(palette)
        .flex()
        .flex_col()
        .rounded(px(radius::LG))
        .overflow_hidden();

    if !has_code && !has_markdown {
        card = card.child(
            div()
                .h(px(space::legacy::PX64))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(palette.s2))
                .border_b_1()
                .border_color(rgba(palette.line))
                .text_color(rgb(palette.fg4))
                .text_size(px(type_scale::legacy::T12))
                .child("미리보기"),
        );
    }

    card = card.child(body);

    if let Some(code) = preview.code.as_deref().filter(|s| !s.trim().is_empty()) {
        card = card.child(
            div()
                .w_full()
                .min_w_0()
                .px(px(space::S3U))
                .py(px(space::S2_5U))
                .bg(rgb(palette.sunk))
                .border_t_1()
                .border_color(rgba(palette.line))
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::legacy::T12))
                .line_height(px(type_scale::legacy::LH_19_5))
                .text_color(rgb(palette.fg2))
                .child(code.to_string()),
        );
    }

    if let Some(markdown) = preview.markdown.as_deref().filter(|s| !s.trim().is_empty()) {
        card = card.child(render_markdown_preview_lines(markdown, palette));
    }

    card
}

#[allow(clippy::too_many_arguments)]
fn render_breakdown_body(
    block_id: &str,
    scope_key: &str,
    title: &str,
    subtitle: Option<&str>,
    breakdown: &GenUiBreakdown,
    submit_label: Option<&str>,
    submitted: bool,
    submitted_values: Option<&HashMap<String, f64>>,
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let palette = ctx.palette;
    let state = resolve_breakdown_state(
        scope_key,
        block_id,
        breakdown,
        submitted,
        ctx.breakdown_values,
        submitted_values,
    );
    let total = state.total();
    let total_label = state.breakdown.effective_total_label().to_string();

    let mut bar_track = div()
        .w_full()
        .h(px(space::S2_5U))
        .rounded_full()
        .overflow_hidden()
        .flex()
        .flex_row()
        .gap(px(space::legacy::PX1))
        .bg(rgb(palette.s3));
    for (idx, item) in state.breakdown.items.iter().enumerate() {
        let share = state.breakdown.share_for(item.safe_amount());
        if share > 0.0 {
            bar_track = bar_track.child(
                div()
                    .h_full()
                    .w(relative(share as f32))
                    .bg(rgb(breakdown_series_color(palette, idx))),
            );
        }
    }

    let mut rows_col = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S2U));
    for (idx, item) in state.breakdown.items.iter().enumerate() {
        let amount = item.safe_amount();
        let share = state.breakdown.share_for(amount);
        let pct = (share * 100.0).round() as u8;
        let swatch_hex = breakdown_series_color(palette, idx);
        let formatted_amount = state.breakdown.format_amount(amount);
        let step = state.breakdown.effective_step(item);
        let item_key = if item.submit_key().is_empty() {
            format!("item-{idx}")
        } else {
            item.submit_key().to_string()
        };

        let mut row = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .py(px(space::S1U))
            .child(
                div()
                    .w(px(space::S2U))
                    .h(px(space::S2U))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb(swatch_hex)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(space::S9U))
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg))
                    .child(item.label.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg4))
                    .child(format!("{pct}%")),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child(formatted_amount),
            );

        if !submitted {
            let scope_dec = scope_key.to_string();
            let block_dec = block_id.to_string();
            let key_dec = item_key.clone();
            let mut dec_state = state.clone();
            let dec_next = dec_state.adjust(idx, -step).unwrap_or(0.0);
            let dec_btn = render_secondary_button(
                SharedString::from(format!("genui-bd-dec-{block_id}-{idx}")),
                "-",
                palette,
            )
            .px(px(space::S2U))
            .py(px(space::S0_5U))
            .rounded(px(radius::XS))
            .on_mouse_down(MouseButton::Left, move |_event, window, _cx| {
                if let Ok(mut guard) = breakdown_state_store().lock() {
                    guard.set_draft_item(
                        scope_dec.clone(),
                        block_dec.clone(),
                        key_dec.clone(),
                        dec_next,
                    );
                }
                window.refresh();
            });

            let scope_inc = scope_key.to_string();
            let block_inc = block_id.to_string();
            let key_inc = item_key;
            let mut inc_state = state.clone();
            let inc_next = inc_state.adjust(idx, step).unwrap_or(amount + step);
            let inc_btn = render_secondary_button(
                SharedString::from(format!("genui-bd-inc-{block_id}-{idx}")),
                "+",
                palette,
            )
            .px(px(space::S2U))
            .py(px(space::S0_5U))
            .rounded(px(radius::XS))
            .on_mouse_down(MouseButton::Left, move |_event, window, _cx| {
                if let Ok(mut guard) = breakdown_state_store().lock() {
                    guard.set_draft_item(
                        scope_inc.clone(),
                        block_inc.clone(),
                        key_inc.clone(),
                        inc_next,
                    );
                }
                window.refresh();
            });

            row = row.child(dec_btn).child(inc_btn);
        }

        rows_col = rows_col.child(row);
    }

    let total_display = state.breakdown.format_amount(total);
    let max_suffix = state
        .breakdown
        .max
        .filter(|m| m.is_finite() && *m > 0.0)
        .map(|m| format!(" / {}", state.breakdown.format_amount(m)));

    let mut total_row = div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .pt(px(space::S2_5U))
        .border_t_1()
        .border_color(rgba(palette.line))
        .child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(total_label),
        )
        .child({
            let mut right = div().flex().items_center().gap(px(space::S1U)).child(
                div()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(total_display),
            );
            if let Some(suffix) = max_suffix {
                right = right.child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg4))
                        .child(suffix),
                );
            }
            right
        });

    let has_submit_handler =
        ctx.callbacks.on_submit_form.is_some() || ctx.on_submit_typed.is_some();
    let mut card = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .px(px(space::S4U))
        .py(px(space::S3_5U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .child(render_block_heading(title, subtitle, palette))
        .child(bar_track)
        .child(rows_col)
        .child(total_row);

    if has_submit_handler || submit_label.is_some() || submitted {
        let can_submit = !submitted && has_submit_handler;
        let (btn_bg, btn_fg) = primary_action_style(palette, can_submit);
        let btn_text = if submitted {
            "제출됨".to_string()
        } else {
            submit_label.unwrap_or("보내기").to_string()
        };
        let mut submit_btn = render_solid_button_frame(btn_bg, btn_fg).child(btn_text);

        if can_submit {
            let scope_owned = scope_key.to_string();
            let block_id_owned = block_id.to_string();
            let numeric_payload = state.to_numeric_payload();
            let string_payload = state.to_submit_strings();
            let typed_cb = ctx.on_submit_typed.clone();
            let legacy_cb = ctx.callbacks.on_submit_form.clone();
            submit_btn = submit_btn.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                move |_event, _window, _cx| {
                    dispatch_breakdown_submit(
                        &scope_owned,
                        &block_id_owned,
                        &numeric_payload,
                        &string_payload,
                        typed_cb.as_ref(),
                        legacy_cb.as_ref(),
                    );
                },
            );
        }

        let footer_hint = if submitted {
            SUBMITTED_NOTICE
        } else {
            REVIEW_GATE_HINT
        };
        total_row = div()
            .flex()
            .items_center()
            .gap(px(space::S3U))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg4))
                    .child(footer_hint),
            )
            .child(submit_btn);
        card = card.child(total_row);
    }

    card
}

fn render_toggle_group_body(
    block_id: &str,
    title: &str,
    subtitle: Option<&str>,
    toggles: &[GenUiToggleItem],
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let palette = ctx.palette;
    let enabled_count = toggles
        .iter()
        .filter(|item| {
            ctx.toggle_overrides
                .and_then(|map| map.get(&item.id).copied())
                .unwrap_or(item.enabled)
        })
        .count();

    let mut header = div()
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .mb(px(space::S2U));
    if !title.trim().is_empty() {
        header = header.child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_scale::BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(title.to_string()),
        );
    }
    header = header.child(
        div()
            .text_size(px(type_scale::legacy::T12))
            .text_color(rgb(palette.fg4))
            .child(format!("{enabled_count}개 켜짐")),
    );

    let mut container = div().flex().flex_col().child(header);
    if let Some(sub) = subtitle {
        let lines: Vec<&str> = sub
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if !lines.is_empty() {
            let mut sub_col = div()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .mb(px(space::S2U));
            for line in lines {
                sub_col = sub_col.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(line.to_string()),
                );
            }
            container = container.child(sub_col);
        }
    }

    for (idx, item) in toggles.iter().enumerate() {
        let enabled = ctx
            .toggle_overrides
            .and_then(|map| map.get(&item.id).copied())
            .unwrap_or(item.enabled);

        let mut switch = div()
            .w(px(space::legacy::PX40))
            .h(px(space::legacy::PX23))
            .rounded_full()
            .flex()
            .items_center()
            .px(px(space::legacy::PX3))
            .bg(if enabled {
                rgb(ctx.accent_hex)
            } else {
                rgb(palette.s3)
            })
            .border_1()
            .border_color(if enabled {
                rgb(ctx.accent_hex)
            } else {
                rgba(palette.line2)
            });

        if enabled {
            switch = switch.justify_end();
        } else {
            switch = switch.justify_start();
        }
        switch = switch.child(
            div()
                .w(px(space::legacy::PX15))
                .h(px(space::legacy::PX15))
                .rounded_full()
                .bg(if enabled {
                    rgb(palette.action_fg)
                } else {
                    rgb(palette.fg)
                }),
        );

        if let Some(cb) = ctx.callbacks.on_toggle.clone() {
            let block_id_owned = block_id.to_string();
            let toggle_id = item.id.clone();
            let next_state = !enabled;
            let toggle_action: GenUiClickAction = Arc::new(move |_window, _cx| {
                cb(block_id_owned.clone(), toggle_id.clone(), next_state);
            });
            if let Some(probe) = &ctx.click_probe
                && let Ok(mut map) = probe.lock()
            {
                map.insert(
                    format!("genui-toggle:{block_id}:{}", item.id),
                    Arc::clone(&toggle_action),
                );
            }
            switch = switch.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                move |_event, window, cx| {
                    toggle_action(window, cx);
                },
            );
        }

        let mut label_col = render_fill_column_compact();
        label_col = label_col.child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .child(item.label.clone()),
        );
        if !item.schedule.trim().is_empty() {
            label_col = label_col.child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg4))
                    .child(item.schedule.clone()),
            );
        }

        let mut row = div()
            .flex()
            .items_center()
            .gap(px(space::S3U))
            .py(px(space::S2_5U))
            .child(label_col)
            .child(switch);
        if let Some(probe) = ctx.layout_probe.clone() {
            let probe_key = format!("genui-toggle:{block_id}:{}", item.id);
            row = row.on_children_prepainted(move |children, _, _| {
                if let Some(switch_bounds) = children.get(1).copied()
                    && let Ok(mut map) = probe.lock()
                {
                    map.insert(probe_key.clone(), switch_bounds);
                }
            });
        }
        if idx + 1 < toggles.len() {
            row = row.border_b_1().border_color(rgba(palette.line));
        }

        container = container.child(row);
    }

    container
}

pub fn format_fallback_heading_ko(reason: &str, kind: &str) -> String {
    let category = match kind.trim().to_ascii_lowercase().as_str() {
        "" => None,
        "approval" | "approval_card" | "permission" | "confirm" | "confirmation" => {
            Some("승인 요청 영역")
        }
        "settings" | "config" | "secret" | "secrets" | "credential" => Some("설정·보안 영역"),
        "map" | "location" | "camera" | "microphone" | "audio" | "video" => {
            Some("외부 장치·위치 영역")
        }
        "modal" | "dialog" | "popup" | "overlay" => Some("팝업 화면"),
        "form" => Some("입력 양식"),
        _ => None,
    };
    match category {
        Some(label) => format!("{reason} · {label}"),
        None => reason.to_string(),
    }
}

fn render_fallback_body(
    block_id: &str,
    kind: &str,
    reason: &str,
    plain_text: &str,
    palette: &ThemePalette,
) -> Div {
    let heading = format_fallback_heading_ko(reason, kind);
    let raw_kind = kind.trim();
    let diag_key = format!("{block_id}:{raw_kind}");
    let diag_open = !raw_kind.is_empty()
        && fallback_diag_store()
            .lock()
            .ok()
            .is_some_and(|guard| guard.contains(&diag_key));

    let mut header = render_wrap_row_between().child(
        div()
            .flex_1()
            .min_w(px(dim::legacy::D120))
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg3))
            .child(heading),
    );

    if !raw_kind.is_empty() {
        let key_for_toggle = diag_key;
        let toggle_label = if diag_open { "진단 접기" } else { "진단" };
        header = header.child(
            render_secondary_button(
                SharedString::from(format!("genui-fallback-diag-{block_id}")),
                toggle_label,
                palette,
            )
            .px(px(space::S2U))
            .py(px(space::S0_5U))
            .rounded(px(radius::SM))
            .on_click(move |_, window, _| {
                if let Ok(mut guard) = fallback_diag_store().lock() {
                    guard.toggle(key_for_toggle.clone());
                }
                window.refresh();
            }),
        );
    }

    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .child(header)
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(plain_text.to_string()),
        );

    if diag_open {
        card = card.child(
            div()
                .w_full()
                .px(px(space::S2U))
                .py(px(space::S1_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS3))
                .text_color(rgb(palette.fg3))
                .child(format!("kind: {raw_kind}")),
        );
    }

    card
}

/// Formats the bot-attributed provenance banner for a room `action_proposal` card.
pub fn room_action_proposal_banner(bot_name: &str) -> String {
    let trimmed = bot_name.trim();
    if trimmed.is_empty() {
        return "이 영역은 에이전트 봇이 제안했습니다 · 직접 눌러야 실행됩니다".to_string();
    }
    if trimmed.ends_with("봇") {
        format!("이 영역은 {trimmed}이 제안했습니다 · 직접 눌러야 실행됩니다")
    } else {
        format!("이 영역은 {trimmed} 봇이 제안했습니다 · 직접 눌러야 실행됩니다")
    }
}

/// Formats a plain-Korean settled summary for a committed `action_proposal` card without leaking raw protocol refs.
pub fn format_room_action_settled_summary(
    action_kind: Option<&str>,
    target_ref: Option<&str>,
) -> String {
    let clean_file_name = target_ref
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !s.starts_with("bot:")
                && !s.starts_with("session_start:")
                && !s.starts_with("project_create:")
        })
        .and_then(|s| std::path::Path::new(s).file_name())
        .and_then(|n| n.to_str())
        .filter(|n| !n.trim().is_empty());

    match action_kind.and_then(RoomActionKind::from_wire) {
        Some(RoomActionKind::SaveResearchArtifact) => match clean_file_name {
            Some(file) => format!("문서 저장 완료 · {file}"),
            None => "문서 저장 완료".to_string(),
        },
        Some(RoomActionKind::GenerateWireframePreview) => match clean_file_name {
            Some(file) => format!("프리뷰 생성 완료 · {file}"),
            None => "프리뷰 생성 완료".to_string(),
        },
        Some(RoomActionKind::StartCodingNewBranch) => "새 브랜치 작업 준비됨".to_string(),
        Some(RoomActionKind::CreateNewProject) => "새 프로젝트 준비됨".to_string(),
        Some(RoomActionKind::ContinueWithBot) => "1:1 대화로 이어감".to_string(),
        Some(RoomActionKind::Dismiss) => "취소됨".to_string(),
        None => "다음 단계 실행 완료".to_string(),
    }
}

/// Explicit click payload emitted when the user selects an option on a room `action_proposal` card.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomActionProposalClick {
    pub room_id: String,
    pub card_id: String,
    pub action_kind: RoomActionKind,
    pub option_id: Option<String>,
    pub params: Option<serde_json::Value>,
    pub bot_id: Option<String>,
}

/// Callback invoked only on explicit user click of an actionable room `action_proposal` option.
pub type RoomActionProposalClickHandler = Arc<dyn Fn(RoomActionProposalClick) + Send + Sync>;

/// Deterministic UI lifecycle state of a host-owned room `action_proposal` card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomActionProposalState {
    Pending,
    Submitting,
    Committed {
        action_label: String,
        target_ref: Option<String>,
    },
    Dismissed,
    Expired,
}

impl RoomActionProposalState {
    /// Returns `true` only when the user may click an option on this card.
    pub fn is_actionable(&self) -> bool {
        matches!(self, Self::Pending)
    }
}

/// Resolves the deterministic state of a room `action_proposal` card from wire status, expiry, and local in-flight flag.
pub fn resolve_room_action_proposal_state(
    card: &RoomOwnerCard,
    now_ms: i64,
    in_flight: bool,
) -> RoomActionProposalState {
    match card.effective_status() {
        RoomOwnerCardStatus::Committed => {
            let action_label = card
                .committed_action
                .as_deref()
                .and_then(RoomActionKind::from_wire)
                .map(|kind| kind.display_label())
                .unwrap_or("다음 단계 실행")
                .to_string();
            let target_ref = card
                .committed_ref
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            RoomActionProposalState::Committed {
                action_label,
                target_ref,
            }
        }
        RoomOwnerCardStatus::Dismissed => RoomActionProposalState::Dismissed,
        RoomOwnerCardStatus::Expired => RoomActionProposalState::Expired,
        RoomOwnerCardStatus::Pending => {
            if card.is_expired_at(now_ms) {
                RoomActionProposalState::Expired
            } else if in_flight {
                RoomActionProposalState::Submitting
            } else {
                RoomActionProposalState::Pending
            }
        }
    }
}

fn proposed_room_options(card: &RoomOwnerCard) -> Vec<(RoomActionKind, RoomActionProposalOption)> {
    card.parsed_action_options()
        .into_iter()
        .filter_map(|mut opt| {
            let kind = RoomActionKind::from_wire(&opt.action_kind)?;
            let canonical_label = kind.display_label();
            let raw_label = opt.label.trim().to_string();
            if is_forbidden_title(&raw_label) || is_forbidden_submit_label(&raw_label) {
                return None;
            }
            opt.label = canonical_label.to_string();
            Some((kind, opt))
        })
        .collect()
}

fn room_action_rows(
    options: &[(RoomActionKind, RoomActionProposalOption)],
) -> impl Iterator<Item = (RoomActionKind, Option<&RoomActionProposalOption>)> {
    let needs_dismiss = !options
        .iter()
        .any(|(kind, _)| *kind == RoomActionKind::Dismiss);
    options
        .iter()
        .map(|(kind, opt)| (*kind, Some(opt)))
        .chain(needs_dismiss.then_some((RoomActionKind::Dismiss, None)))
}

fn room_action_kind_glyph(kind: RoomActionKind) -> &'static str {
    match kind {
        RoomActionKind::SaveResearchArtifact => "▤",
        RoomActionKind::GenerateWireframePreview => "◫",
        RoomActionKind::StartCodingNewBranch => "⌥",
        RoomActionKind::CreateNewProject => "+",
        RoomActionKind::ContinueWithBot => "→",
        RoomActionKind::Dismiss => "×",
    }
}

/// Parameters for rendering a host-owned room `action_proposal` decision card.
pub struct RoomActionProposalRenderCtx<'a> {
    pub card_ix: usize,
    pub bot_name: &'a str,
    pub now_ms: i64,
    pub in_flight: bool,
    pub enabled: bool,
    pub palette: &'static ThemePalette,
    pub on_select: Option<RoomActionProposalClickHandler>,
}

pub type RoomActionProposalRerequestHandler = Arc<dyn Fn(String, String) + Send + Sync>;

pub type RoomActionProposalTriangulateHandler = Arc<dyn Fn(String, String) + Send + Sync>;

#[derive(Default)]
struct RoomProposalExtras {
    on_rerequest: Option<RoomActionProposalRerequestHandler>,
    on_triangulate: Option<RoomActionProposalTriangulateHandler>,
    triangulating: bool,
    options_bounds_out: Option<std::rc::Rc<std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>>,
}

pub fn format_expired_proposal_rerequest_prompt(bot_name: &str, title: &str) -> String {
    let trimmed_bot = bot_name.trim();
    let trimmed_title = title.trim();
    let base = if trimmed_title.is_empty() {
        "이전 제안의 유효 시간이 지났습니다. 같은 작업을 다시 제안해 주세요.".to_string()
    } else {
        format!(
            "이전 제안({trimmed_title})의 유효 시간이 지났습니다. 같은 작업을 다시 제안해 주세요."
        )
    };
    if trimmed_bot.is_empty() {
        base
    } else {
        format!("@{trimmed_bot} {base}")
    }
}

pub fn render_room_action_proposal_card(
    card: &RoomOwnerCard,
    ctx: &RoomActionProposalRenderCtx<'_>,
) -> Div {
    render_room_action_proposal_card_with_rerequest(card, ctx, None)
}

pub fn render_room_action_proposal_card_with_rerequest(
    card: &RoomOwnerCard,
    ctx: &RoomActionProposalRenderCtx<'_>,
    on_rerequest: Option<RoomActionProposalRerequestHandler>,
) -> Div {
    if on_rerequest.is_none() {
        return render_room_action_proposal_card_with_triangulate(card, ctx, None, false);
    }
    render_room_action_proposal_card_inner(
        card,
        ctx,
        RoomProposalExtras {
            on_rerequest,
            ..Default::default()
        },
    )
}

pub fn render_room_action_proposal_card_with_triangulate(
    card: &RoomOwnerCard,
    ctx: &RoomActionProposalRenderCtx<'_>,
    on_triangulate: Option<RoomActionProposalTriangulateHandler>,
    triangulating: bool,
) -> Div {
    render_room_action_proposal_card_inner(
        card,
        ctx,
        RoomProposalExtras {
            on_triangulate,
            triangulating,
            ..Default::default()
        },
    )
}

#[cfg(feature = "test-support")]
pub fn render_room_action_proposal_card_observed(
    card: &RoomOwnerCard,
    ctx: &RoomActionProposalRenderCtx<'_>,
    options_bounds_out: Option<std::rc::Rc<std::cell::RefCell<Vec<gpui::Bounds<gpui::Pixels>>>>>,
) -> Div {
    render_room_action_proposal_card_inner(
        card,
        ctx,
        RoomProposalExtras {
            options_bounds_out,
            ..Default::default()
        },
    )
}

fn render_room_action_proposal_card_inner(
    card: &RoomOwnerCard,
    ctx: &RoomActionProposalRenderCtx<'_>,
    extras: RoomProposalExtras,
) -> Div {
    let RoomProposalExtras {
        on_rerequest,
        on_triangulate,
        triangulating,
        options_bounds_out,
    } = extras;
    let palette = ctx.palette;
    let state = resolve_room_action_proposal_state(card, ctx.now_ms, ctx.in_flight);
    let title = card
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !is_forbidden_title(s))
        .unwrap_or("다음으로 진행할 작업을 선택해 주세요");

    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .child(
            render_wrap_row().child(
                div()
                    .flex_1()
                    .min_w(px(genui::PROPOSAL_TITLE_MIN_WIDTH_PX))
                    .max_w_full()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(title.to_string()),
            ),
        );

    match &state {
        RoomActionProposalState::Committed { target_ref, .. } => {
            let settled_summary = format_room_action_settled_summary(
                card.committed_action.as_deref(),
                target_ref.as_deref(),
            );
            let settled_row = div()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(space::S2U))
                .child(status_pill(palette, "✓", "실행됨", StatusTone::Done))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(dim::legacy::D120))
                        .max_w_full()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(settled_summary),
                );
            body = body.child(settled_row);
        }
        RoomActionProposalState::Dismissed => {
            body = body.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .child(status_pill(palette, "–", "취소됨", StatusTone::Idle))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(dim::legacy::D120))
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(palette.fg3))
                            .child("이 제안은 닫혔습니다."),
                    ),
            );
        }
        RoomActionProposalState::Expired => {
            let rerequest_prompt = format_expired_proposal_rerequest_prompt(ctx.bot_name, title);
            let card_key = format!("{}:{}", card.room_id, card.card_id);
            let requested = expired_rerequest_store()
                .lock()
                .ok()
                .is_some_and(|guard| guard.contains(&card_key));
            let has_direct_handler = on_rerequest.is_some();
            let cta_label = if requested {
                if has_direct_handler {
                    "다시 요청함"
                } else {
                    "재요청 문구 복사됨"
                }
            } else if has_direct_handler {
                "다시 요청하기"
            } else {
                "재요청 문구 복사"
            };
            let guidance = if requested && !has_direct_handler {
                "문구를 복사했습니다. 대화 입력란에 붙여넣어 보내면 새 제안 카드를 받을 수 있습니다."
            } else {
                "유효 시간이 지나 실행할 수 없습니다. 다시 요청하면 최신 상태로 새 제안 카드가 열립니다."
            };
            let room_id_for_cb = card.room_id.clone();
            let prompt_for_cb = rerequest_prompt;
            let key_for_cb = card_key;
            let cta_btn =
                render_secondary_button(("room-action-rerequest", ctx.card_ix), cta_label, palette)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .on_click(move |_, window, cx| {
                        if let Some(handler) = on_rerequest.as_ref() {
                            handler(room_id_for_cb.clone(), prompt_for_cb.clone());
                        } else {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                prompt_for_cb.clone(),
                            ));
                        }
                        if let Ok(mut guard) = expired_rerequest_store().lock() {
                            guard.insert(key_for_cb.clone());
                        }
                        window.refresh();
                    });
            body = body.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(dim::legacy::D140))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(status_pill(palette, "!", "만료됨", StatusTone::Needs))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(dim::legacy::D140))
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.fg2))
                                    .child(guidance),
                            ),
                    )
                    .child(cta_btn),
            );
        }
        RoomActionProposalState::Pending | RoomActionProposalState::Submitting => {
            let options = proposed_room_options(card);
            let is_submitting = state == RoomActionProposalState::Submitting;
            if is_submitting {
                body = body.child(div().flex().items_center().gap(px(space::S2U)).child(
                    status_pill(palette, "●", "실행 요청 중…", StatusTone::Running),
                ));
            }
            let ev_ctx = RoomDecisionEvidenceContext::from_card(card, &options);
            let recommended_option_id = ev_ctx.recommended_option_id();
            let split_option_ids = ev_ctx.split_option_ids();
            if let Some(header_el) =
                render_room_evidence_header(ev_ctx.state, &ev_ctx.evidence, &ev_ctx.labels, palette)
            {
                body = body.child(header_el);
            }
            let can_click = ctx.enabled && state.is_actionable() && ctx.on_select.is_some();
            let mut options_col = div().w_full().flex().flex_col().gap(px(space::S1_5U));
            if let Some(probe) = options_bounds_out {
                options_col = options_col.on_children_prepainted(move |kids, _, _| {
                    *probe.borrow_mut() = kids;
                });
            }
            for (opt_ix, (kind, option)) in room_action_rows(&options).enumerate() {
                let is_dismiss = kind == RoomActionKind::Dismiss;
                let mut label_col = div()
                    .flex_1()
                    .min_w(px(dim::legacy::D140))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_dismiss {
                                rgb(palette.fg3)
                            } else if can_click {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg4)
                            })
                            .child(kind.display_label()),
                    );
                if let Some(desc) = option
                    .and_then(|opt| opt.description.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    label_col = label_col.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(desc.to_string()),
                    );
                }

                let mut row = div()
                    .id(("room-action-opt", ctx.card_ix * 32 + opt_ix))
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(if is_dismiss {
                        rgb(palette.sunk)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if is_dismiss {
                        rgba(palette.line)
                    } else {
                        rgba(palette.line2)
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::BOLD)
                            .text_color(if is_dismiss {
                                rgb(palette.fg4)
                            } else {
                                rgb(palette.agents[1])
                            })
                            .child(room_action_kind_glyph(kind)),
                    )
                    .child(label_col);

                let opt_key = option.map(|opt| sanitize_single_line_text(&opt.option_id));
                let is_recommended = opt_key.is_some() && recommended_option_id == opt_key;
                let is_split_choice = opt_key
                    .as_ref()
                    .is_some_and(|key| split_option_ids.contains(key));
                if is_split_choice {
                    row = row.flex_wrap().child(render_option_decision_badges(
                        is_recommended,
                        true,
                        palette,
                    ));
                } else if is_recommended {
                    row = row.child(render_recommendation_badge(palette));
                }

                if can_click && let Some(handler) = ctx.on_select.clone() {
                    let click_payload = RoomActionProposalClick {
                        room_id: card.room_id.clone(),
                        card_id: card.card_id.clone(),
                        action_kind: kind,
                        option_id: option.map(|opt| opt.option_id.clone()),
                        params: option.and_then(|opt| opt.params.clone()),
                        bot_id: card.bot_id.clone(),
                    };
                    row = row
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .cursor_pointer()
                        .on_click(move |_, _, _| {
                            handler(click_payload.clone());
                        });
                }

                if let Some(opt_claims) = opt_key
                    .as_ref()
                    .and_then(|key| ev_ctx.option_claims.get(key))
                    && let Some(claims_el) = render_option_claims_section(opt_claims, palette)
                {
                    options_col = options_col
                        .child(div().w_full().flex().flex_col().child(row).child(claims_el));
                } else {
                    options_col = options_col.child(row);
                }
            }
            body = body.child(options_col);
            if (ev_ctx.state == RoomCardEvidenceState::Present
                || ev_ctx.evidence.grounding_skipped > 0)
                && let Some(unverified_el) = render_unverified_section_with_heading(
                    &ev_ctx.evidence,
                    &ev_ctx.labels,
                    palette,
                    UNVERIFIED_HEADING_KO,
                    ev_ctx.evidence.grounding_skipped,
                )
            {
                body = body.child(unverified_el);
            }
            if ev_ctx.state == RoomCardEvidenceState::Present
                && (triangulating
                    || (on_triangulate.is_some() && ev_ctx.can_trigger_manual_triangulation()))
            {
                let can_triangulate = ctx.enabled && state.is_actionable();
                let trigger = on_triangulate.clone().map(|cb| {
                    let room_id = card.room_id.clone();
                    let card_id = card.card_id.clone();
                    Arc::new(move || cb(room_id.clone(), card_id.clone()))
                        as Arc<dyn Fn() + Send + Sync>
                });
                body = body.child(render_triangulation_action_row(
                    ("room-action-triangulate", ctx.card_ix),
                    can_triangulate,
                    triangulating,
                    palette,
                    trigger,
                ));
            }
        }
    }

    let banner = room_action_proposal_banner(ctx.bot_name);
    GenUiFrame::new(ctx.bot_name, palette)
        .accent(palette.agents[1])
        .banner_override(Some(&banner))
        .render(body)
}

#[cfg(test)]
mod tests {
    use desk_protocol::{GENUI_FORBIDDEN_KINDS, GenUiBlock};
    use serde_json::json;

    use super::*;
    use crate::theme::ThemeMode;

    #[test]
    fn policy_gate_refuses_all_five_forbidden_kinds() {
        for kind in GENUI_FORBIDDEN_KINDS {
            let block: GenUiBlock = serde_json::from_value(json!({
                "blockId": format!("gen_{kind}"),
                "botId": "bot-1",
                "kind": kind,
                "title": "지금 바로 승인",
                "status": "open",
                "payload": { "fallbackText": "안전 텍스트 대체" }
            }))
            .unwrap();

            assert!(
                matches!(resolve_genui_view(&block), GenUiResolvedView::Refused),
                "{kind}"
            );
        }
    }

    #[test]
    fn resolves_all_six_allowed_kinds_from_server_payloads_and_sanitizes_submit_label() {
        let form: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_form_1",
            "status": "open",
            "content": {
                "kind": "form",
                "title": "가게 정보 입력",
                "submitLabel": "즉시 승인",
                "fields": [
                    { "id": "shop", "label": "가게 이름", "value": "써니 베이커리", "required": true }
                ]
            }
        }))
        .unwrap();
        match resolve_genui_view(&form) {
            GenUiResolvedView::Form {
                title,
                fields,
                submit_label,
                submitted,
                ..
            } => {
                assert_eq!(title, "가게 정보 입력");
                assert_eq!(fields.len(), 1);
                assert_eq!(submit_label, "보내기");
                assert!(!submitted);
            }
            other => panic!("expected Form, got {other:?}"),
        }

        let secret_form: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_secret_1",
            "status": "open",
            "content": {
                "kind": "form",
                "title": "계정 입력",
                "fields": [
                    { "id": "pw", "label": "비밀번호", "required": true }
                ]
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&secret_form),
            GenUiResolvedView::Refused
        ));

        let choice: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_choice_1",
            "status": "open",
            "content": {
                "kind": "choice_list",
                "title": "저장소 선택",
                "options": [{ "id": "o1", "title": "agentflow", "subtitle": "main", "selected": true }]
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&choice),
            GenUiResolvedView::ChoiceList { .. }
        ));

        let progress: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_prog_1",
            "status": "open",
            "content": {
                "kind": "progress_group",
                "title": "진행률",
                "progress": [{ "id": "p1", "label": "초안", "fraction": 0.5 }],
                "payload": { "progressItems": [{ "label": "초안", "detail": "작성 중", "fraction": 0.5 }] }
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&progress),
            GenUiResolvedView::ProgressGroup { .. }
        ));

        let table: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_tbl_1",
            "status": "open",
            "content": {
                "kind": "table",
                "title": "비교표",
                "columns": ["항목", "값"],
                "rows": [["A", "1"]]
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&table),
            GenUiResolvedView::Table { .. }
        ));

        let preview: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_prev_1",
            "status": "open",
            "content": {
                "kind": "preview_card",
                "title": "써니 베이커리",
                "payload": {
                    "previewTitle": "써니 베이커리",
                    "previewSubtitle": "매일 아침 굽는 빵",
                    "previewUrl": "https://sunnybakery.example",
                    "previewLive": true
                }
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&preview),
            GenUiResolvedView::PreviewCard { .. }
        ));

        let toggles: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_tog_1",
            "status": "open",
            "content": {
                "kind": "toggle_group",
                "title": "루틴",
                "payload": {
                    "toggles": [
                        { "id": "t1", "label": "아침 브리핑", "schedule": "평일 08:30", "enabled": true }
                    ]
                }
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&toggles),
            GenUiResolvedView::ToggleGroup { .. }
        ));

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks = GenUiCallbacks::default();
        let _ = render_genui_block_default(&form, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&choice, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&progress, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&table, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&preview, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&toggles, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&secret_form, "콘텐츠 스튜디오", palette, &callbacks);
    }

    #[test]
    fn streaming_block_suppresses_unsettled_trailing_url_and_restores_on_open() {
        let streaming_preview: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_prev_stream",
            "status": "streaming",
            "content": {
                "kind": "preview_card",
                "title": "써니 베이커리",
                "payload": {
                    "previewTitle": "써니 베이커리",
                    "previewUrl": "https://sunny"
                }
            }
        }))
        .unwrap();

        match resolve_genui_view(&streaming_preview) {
            GenUiResolvedView::PreviewCard { preview } => {
                assert_eq!(preview.title, "써니 베이커리");
                assert_eq!(preview.url, None);
            }
            other => panic!("expected PreviewCard, got {other:?}"),
        }

        let settled_preview: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_prev_stream",
            "status": "open",
            "content": {
                "kind": "preview_card",
                "title": "써니 베이커리",
                "payload": {
                    "previewTitle": "써니 베이커리",
                    "previewUrl": "https://sunnybakery.example"
                }
            }
        }))
        .unwrap();

        match resolve_genui_view(&settled_preview) {
            GenUiResolvedView::PreviewCard { preview } => {
                assert_eq!(preview.url.as_deref(), Some("https://sunnybakery.example"));
                assert!(preview.has_safe_url());
            }
            other => panic!("expected PreviewCard, got {other:?}"),
        }
    }

    #[test]
    fn step_guard_suppresses_premature_genui_while_preserving_whitelist_and_spoofing_block() {
        let table: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_tbl_early",
            "status": "open",
            "content": {
                "kind": "table",
                "title": "비교표",
                "columns": ["항목", "값"],
                "rows": [["A", "1"]]
            }
        }))
        .unwrap();

        let unresolved_calls = [
            GenUiStepCall {
                id: "call_1".to_string(),
                name: "web_search".to_string(),
                resolved: false,
                result: None,
            },
            GenUiStepCall {
                id: "gen_tbl_early".to_string(),
                name: "table".to_string(),
                resolved: false,
                result: None,
            },
        ];
        let step_unresolved = GenUiStepContext {
            calls: &unresolved_calls,
            block_result: None,
        };

        assert!(matches!(
            resolve_genui_view_with_step(&table, Some(&step_unresolved)),
            GenUiResolvedView::Suppressed { .. }
        ));

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks = GenUiCallbacks::default();
        let _ = render_genui_block_default(&table, "리서치 봇", palette, &callbacks);

        let embedded_early: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_tbl_early",
            "status": "open",
            "content": {
                "kind": "table",
                "title": "비교표",
                "columns": ["항목", "값"],
                "rows": [["A", "1"]],
                "stepCalls": [
                    { "id": "call_1", "name": "web_search", "resolved": false },
                    { "id": "gen_tbl_early", "name": "table", "resolved": false }
                ]
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&embedded_early),
            GenUiResolvedView::Suppressed { .. }
        ));

        let resolved_calls = [GenUiStepCall {
            id: "call_1".to_string(),
            name: "web_search".to_string(),
            resolved: true,
            result: Some("done".to_string()),
        }];
        let step_resolved = GenUiStepContext {
            calls: &resolved_calls,
            block_result: None,
        };
        assert!(matches!(
            resolve_genui_view_with_step(&table, Some(&step_resolved)),
            GenUiResolvedView::Table { .. }
        ));

        for forbidden in GENUI_FORBIDDEN_KINDS {
            let spoof: GenUiBlock = serde_json::from_value(json!({
                "blockId": format!("gen_spoof_{forbidden}"),
                "kind": forbidden,
                "status": "open",
                "payload": { "fallbackText": "권한 스푸핑 차단" }
            }))
            .unwrap();
            assert!(matches!(
                resolve_genui_view_with_step(&spoof, Some(&step_unresolved)),
                GenUiResolvedView::Refused
            ));
        }

        let custom_js: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_custom_js",
            "kind": "js_widget",
            "status": "open",
            "payload": { "jsFunctions": "alert(1)", "fallbackText": "차단됨" }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view_with_step(&custom_js, Some(&step_resolved)),
            GenUiResolvedView::Fallback { .. }
        ));
    }

    #[test]
    fn resolves_a2ui_v1_surfaces_and_refuses_rejected_catalog_components() {
        let a2ui_form: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_a2ui_form",
            "status": "open",
            "content": {
                "surfaceId": "gen_a2ui_form",
                "root": "root",
                "components": [
                    { "id": "root", "component": "Card", "child": "col" },
                    { "id": "col", "component": "Column", "children": ["t", "shop", "btn"] },
                    { "id": "t", "component": "Text", "text": { "@path": "/title" } },
                    { "id": "shop", "component": "TextField", "label": "가게 이름", "value": { "@path": "/fields/shop" }, "required": true },
                    { "id": "btn", "component": "Button", "label": "보내기", "action": { "event": { "name": "form.submit" } } }
                ],
                "dataModel": { "title": "가게 정보", "fields": { "shop": "써니 베이커리" } }
            }
        }))
        .unwrap();

        match resolve_genui_view(&a2ui_form) {
            GenUiResolvedView::Form {
                title,
                fields,
                submit_label,
                ..
            } => {
                assert_eq!(title, "가게 정보");
                assert_eq!(fields.len(), 1);
                assert_eq!(fields[0].value, "써니 베이커리");
                assert_eq!(submit_label, "보내기");
            }
            other => panic!("expected A2UI v1.0 Form, got {other:?}"),
        }

        let a2ui_modal: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_a2ui_modal",
            "status": "open",
            "content": {
                "surfaceId": "gen_a2ui_modal",
                "root": "root",
                "components": [
                    { "id": "root", "component": "Modal", "child": "txt" },
                    { "id": "txt", "component": "Text", "text": "위조 모달 텍스트" }
                ],
                "dataModel": {}
            }
        }))
        .unwrap();

        assert!(matches!(
            resolve_genui_view(&a2ui_modal),
            GenUiResolvedView::Refused
        ));

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks = GenUiCallbacks::default();
        let _ = render_genui_block_default(&a2ui_form, "Research & Watch", palette, &callbacks);
        let _ = render_genui_block_default(&a2ui_modal, "Research & Watch", palette, &callbacks);
    }

    #[test]
    fn interactive_gate_matches_only_form_choice_list_and_toggle_group() {
        let form = GenUiResolvedView::Form {
            title: "입력".to_string(),
            subtitle: None,
            fields: Vec::new(),
            submit_label: "보내기".to_string(),
            submitted: false,
        };
        let choice_list = GenUiResolvedView::ChoiceList {
            title: "선택".to_string(),
            subtitle: None,
            options: Vec::new(),
        };
        let toggle_group = GenUiResolvedView::ToggleGroup {
            title: "설정".to_string(),
            subtitle: None,
            toggles: Vec::new(),
        };
        let progress_group = GenUiResolvedView::ProgressGroup {
            title: "진행".to_string(),
            subtitle: None,
            items: Vec::new(),
        };
        let table = GenUiResolvedView::Table {
            title: "표".to_string(),
            subtitle: None,
            table: GenUiTable {
                columns: Vec::new(),
                rows: Vec::new(),
            },
        };
        let preview_card = GenUiResolvedView::PreviewCard {
            preview: GenUiPreview {
                title: "미리보기".to_string(),
                subtitle: None,
                url: None,
                live: false,
                code: None,
                language: None,
                markdown: None,
            },
        };
        let fallback = GenUiResolvedView::Fallback {
            kind: "unknown".to_string(),
            reason: FALLBACK_HEADING,
            plain_text: "대체".to_string(),
        };

        assert!(is_interactive_genui_view(&form));
        assert!(is_interactive_genui_view(&choice_list));
        assert!(is_interactive_genui_view(&toggle_group));
        assert!(!is_interactive_genui_view(&progress_group));
        assert!(!is_interactive_genui_view(&table));
        assert!(!is_interactive_genui_view(&preview_card));
        assert!(!is_interactive_genui_view(&fallback));
    }

    #[test]
    fn breakdown_state_colors_and_single_frame_rendering_work_in_dark_and_light() {
        let bd_block: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_bd_view_1",
            "status": "open",
            "kind": "breakdown",
            "title": "예산 분배",
            "content": {
                "currency": "₩",
                "totalLabel": "합계",
                "max": 100000,
                "items": [
                    { "id": "a", "label": "항목 1", "amount": 20000 },
                    { "id": "b", "label": "항목 2", "amount": 15000 },
                    { "id": "c", "label": "항목 3", "amount": 10000 },
                    { "id": "d", "label": "항목 4", "amount": 8000 },
                    { "id": "e", "label": "항목 5", "amount": 5000 },
                    { "id": "f", "label": "항목 6", "amount": 2000 },
                    { "id": "g", "label": "항목 7", "amount": 1000 }
                ]
            }
        }))
        .unwrap();

        let resolved = resolve_genui_view(&bd_block);
        assert!(matches!(resolved, GenUiResolvedView::Breakdown { .. }));
        assert!(genui_view_has_own_frame(&resolved));
        assert!(should_collapse_outer_frame(&resolved));

        let GenUiResolvedView::Breakdown { breakdown, .. } = resolved else {
            panic!("expected Breakdown");
        };
        let mut state = GenUiBreakdownState::from_breakdown(breakdown);
        assert_eq!(state.total(), 61000.0);
        state.adjust(0, 5000.0);
        assert_eq!(state.total(), 66000.0);
        state.adjust(0, -100000.0);
        assert_eq!(state.breakdown.items[0].amount, 0.0);
        let payload = state.to_numeric_payload();
        assert_eq!(payload["a"], json!(0));
        assert_eq!(payload["total"], json!(41000));

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let series: Vec<u32> = (0..6).map(|i| breakdown_series_color(palette, i)).collect();
            let unique: std::collections::HashSet<u32> = series.iter().copied().collect();
            assert_eq!(unique.len(), 6);
            assert_eq!(breakdown_series_color(palette, 6), palette.idle);
            assert_eq!(breakdown_series_color(palette, 7), palette.idle);

            let callbacks = GenUiCallbacks::default();
            let mut rendered_bd =
                render_genui_block_default(&bd_block, "예산 봇", palette, &callbacks);
            let outer_style = rendered_bd.style();
            assert!(outer_style.border_widths.top.is_none());
            assert!(outer_style.padding.top.is_none());

            let collapsed_frame = GenUiFrame::new("예산 봇", palette)
                .collapse_outer_frame(true)
                .render(div());
            let mut collapsed_div = collapsed_frame;
            let collapsed_style = collapsed_div.style();
            assert!(collapsed_style.border_widths.top.is_none());
            assert!(collapsed_style.padding.top.is_none());
        }
    }

    #[test]
    fn preview_card_table_and_privacy_fallback_render_cleanly_in_both_themes() {
        let preview_block: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_prev_code_view",
            "status": "open",
            "kind": "preview_card",
            "title": "설정 코드",
            "payload": {
                "previewTitle": "config.toml",
                "previewCode": "port = 8080\nhost = \"127.0.0.1\"",
                "previewLanguage": "toml",
                "previewMarkdown": "# 제목\n- 항목 1\n본문 텍스트"
            }
        }))
        .unwrap();
        let table_block: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_tbl_single_frame",
            "status": "open",
            "kind": "table",
            "title": "비교",
            "content": {
                "columns": ["이름", "값"],
                "rows": [["A", "1"]]
            }
        }))
        .unwrap();

        assert!(genui_view_has_own_frame(&resolve_genui_view(
            &preview_block
        )));
        assert!(genui_view_has_own_frame(&resolve_genui_view(&table_block)));

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let callbacks = GenUiCallbacks::default();
            let mut prev_div =
                render_genui_block_default(&preview_block, "코드 봇", palette, &callbacks);
            assert!(prev_div.style().border_widths.top.is_none());
            assert!(prev_div.style().padding.top.is_none());

            let mut tbl_div =
                render_genui_block_default(&table_block, "표 봇", palette, &callbacks);
            assert!(tbl_div.style().border_widths.top.is_none());
            assert!(tbl_div.style().padding.top.is_none());
        }

        let map_block: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_a2ui_map",
            "status": "open",
            "content": {
                "surfaceId": "gen_a2ui_map",
                "root": "root",
                "components": [
                    { "id": "root", "component": "Card", "child": "map1" },
                    { "id": "map1", "component": "Map", "text": "지도 미지원 대체 텍스트" }
                ],
                "dataModel": {}
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&map_block),
            GenUiResolvedView::Refused
        ));

        let form_block: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_num_submit",
            "status": "open",
            "kind": "form",
            "title": "수치 입력",
            "content": {
                "fields": [
                    { "id": "count", "label": "수량", "type": "integer", "value": "5" },
                    { "id": "ratio", "label": "비율", "type": "decimal", "value": "1.25" }
                ]
            }
        }))
        .unwrap();
        let mut vals = form_block.default_form_values();
        vals.insert("count".to_string(), "12".to_string());
        let typed = form_block.serialize_submit_values(&vals);
        assert_eq!(typed, json!({ "count": 12, "ratio": 1.25 }));
    }

    #[test]
    fn form_and_breakdown_submit_dispatch_never_invokes_both_callbacks() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let typed_calls = Arc::new(AtomicUsize::new(0));
        let legacy_calls = Arc::new(AtomicUsize::new(0));
        let typed_cb: GenUiTypedSubmitHandler = {
            let counter = typed_calls.clone();
            Arc::new(move |_, _| {
                counter.fetch_add(1, Ordering::Relaxed);
            })
        };
        let legacy_cb: GenUiFormSubmitHandler = {
            let counter = legacy_calls.clone();
            Arc::new(move |_, _| {
                counter.fetch_add(1, Ordering::Relaxed);
            })
        };

        let fields = vec![GenUiField {
            id: "count".to_string(),
            label: "수량".to_string(),
            value: "5".to_string(),
            placeholder: String::new(),
            required: false,
            field_type: Some("integer".to_string()),
            ..Default::default()
        }];
        let mut values = HashMap::new();
        values.insert("count".to_string(), "5".to_string());

        dispatch_form_submit("b1", &fields, &values, Some(&typed_cb), Some(&legacy_cb));
        assert_eq!(typed_calls.load(Ordering::Relaxed), 1);
        assert_eq!(legacy_calls.load(Ordering::Relaxed), 0);

        dispatch_form_submit("b1", &fields, &values, None, Some(&legacy_cb));
        assert_eq!(typed_calls.load(Ordering::Relaxed), 1);
        assert_eq!(legacy_calls.load(Ordering::Relaxed), 1);

        let numeric_payload = json!({ "a": 100, "total": 100 });
        let mut string_payload = HashMap::new();
        string_payload.insert("a".to_string(), "100".to_string());

        dispatch_breakdown_submit(
            "bot-1",
            "b2",
            &numeric_payload,
            &string_payload,
            Some(&typed_cb),
            Some(&legacy_cb),
        );
        assert_eq!(typed_calls.load(Ordering::Relaxed), 2);
        assert_eq!(legacy_calls.load(Ordering::Relaxed), 1);

        dispatch_breakdown_submit(
            "bot-1",
            "b2",
            &numeric_payload,
            &string_payload,
            None,
            Some(&legacy_cb),
        );
        assert_eq!(typed_calls.load(Ordering::Relaxed), 2);
        assert_eq!(legacy_calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn breakdown_cache_scopes_by_bot_evicts_bounded_and_preserves_on_submit() {
        let mut store = BreakdownCacheStore::new(2);
        store.set_item(
            "bot-a".to_string(),
            "blk-1".to_string(),
            "x".to_string(),
            10.0,
        );
        store.set_item(
            "bot-b".to_string(),
            "blk-1".to_string(),
            "x".to_string(),
            25.0,
        );
        assert_eq!(
            store
                .get("bot-a", "blk-1")
                .and_then(|m| m.get("x").copied()),
            Some(10.0)
        );
        assert_eq!(
            store
                .get("bot-b", "blk-1")
                .and_then(|m| m.get("x").copied()),
            Some(25.0)
        );

        store.set_item(
            "bot-c".to_string(),
            "blk-1".to_string(),
            "x".to_string(),
            30.0,
        );
        assert!(store.get("bot-a", "blk-1").is_none());
        assert!(store.get("bot-b", "blk-1").is_some());
        assert!(store.get("bot-c", "blk-1").is_some());

        if let Ok(mut global) = breakdown_state_store().lock() {
            global.remove_block("bot-1", "b2");
            global.set_draft_item(
                "bot-submit".to_string(),
                "blk-sub".to_string(),
                "a".to_string(),
                42.0,
            );
        }
        let payload = json!({ "a": 42 });
        let strings = HashMap::new();
        dispatch_breakdown_submit("bot-submit", "blk-sub", &payload, &strings, None, None);
        if let Ok(mut global) = breakdown_state_store().lock() {
            global.set_draft_item(
                "bot-submit".to_string(),
                "blk-sub".to_string(),
                "a".to_string(),
                43.0,
            );
        }
        let after_submit_snapshot = breakdown_state_store()
            .lock()
            .ok()
            .and_then(|g| g.get_submitted_snapshot("bot-submit", "blk-sub"));
        assert_eq!(
            after_submit_snapshot.and_then(|m| m.get("a").copied()),
            Some(42.0)
        );
        let after_submit_draft = breakdown_state_store()
            .lock()
            .ok()
            .and_then(|g| g.get_draft("bot-submit", "blk-sub"));
        assert_eq!(
            after_submit_draft.and_then(|m| m.get("a").copied()),
            Some(43.0)
        );

        let submitted_block: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-sub",
            "botId": "bot-submit",
            "status": "submitted",
            "kind": "breakdown",
            "title": "예산 분배",
            "content": {
                "currency": "₩",
                "totalLabel": "합계",
                "items": [
                    { "id": "a", "label": "항목 A", "amount": 10 },
                    { "id": "b", "label": "항목 B", "amount": 20 }
                ]
            }
        }))
        .unwrap();
        let GenUiResolvedView::Breakdown {
            breakdown,
            submitted,
            ..
        } = resolve_genui_view(&submitted_block)
        else {
            panic!("expected Breakdown");
        };
        assert!(submitted);
        let draft_state =
            resolve_breakdown_state("bot-submit", "blk-sub", &breakdown, false, None, None);
        assert_eq!(draft_state.breakdown.items[0].amount, 43.0);
        assert_eq!(draft_state.total(), 63.0);

        let resolved_state =
            resolve_breakdown_state("bot-submit", "blk-sub", &breakdown, true, None, None);
        assert_eq!(resolved_state.breakdown.items[0].amount, 42.0);
        assert_eq!(resolved_state.breakdown.items[1].amount, 20.0);
        assert_eq!(resolved_state.total(), 62.0);

        let mut override_vals = HashMap::new();
        override_vals.insert("a".to_string(), 99.0);
        let overridden_state = resolve_breakdown_state(
            "bot-submit",
            "blk-sub",
            &breakdown,
            true,
            Some(&override_vals),
            None,
        );
        assert_eq!(overridden_state.total(), 119.0);

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks = GenUiCallbacks::default();
        let mut ctx = GenUiRenderContext::new("예산 봇", palette, &callbacks);
        ctx.scope_key = Some("bot-submit");
        let _rendered = render_genui_block(&submitted_block, &ctx);

        if let Ok(mut global) = breakdown_state_store().lock() {
            global.remove_block("bot-submit", "blk-sub");
        }
    }

    #[test]
    fn submitted_breakdown_renders_server_persisted_submitted_values_when_store_is_empty() {
        let block: GenUiBlock = serde_json::from_value(json!({
            "blockId": "blk-persisted-empty-store",
            "botId": "bot-persisted",
            "status": "submitted",
            "kind": "breakdown",
            "title": "월간 지출",
            "submittedValues": { "rent": 42, "invalid_neg": -5 },
            "content": {
                "currency": "₩",
                "totalLabel": "합계",
                "items": [
                    { "id": "rent", "label": "주거비", "amount": 10 },
                    { "id": "invalid_neg", "label": "기타", "amount": 15 }
                ]
            }
        }))
        .unwrap();

        if let Ok(mut global) = breakdown_state_store().lock() {
            global.remove_block("bot-persisted", "blk-persisted-empty-store");
        }

        let GenUiResolvedView::Breakdown {
            breakdown,
            submitted,
            submitted_values,
            ..
        } = resolve_genui_view(&block)
        else {
            panic!("expected Breakdown");
        };
        assert!(submitted);
        assert_eq!(
            submitted_values
                .as_ref()
                .and_then(|m| m.get("rent").copied()),
            Some(42.0)
        );
        assert_eq!(
            submitted_values
                .as_ref()
                .and_then(|m| m.get("invalid_neg").copied()),
            None
        );

        let resolved_state = resolve_breakdown_state(
            "bot-persisted",
            "blk-persisted-empty-store",
            &breakdown,
            submitted,
            None,
            submitted_values.as_ref(),
        );
        assert_eq!(resolved_state.breakdown.items[0].amount, 42.0);
        assert_eq!(resolved_state.breakdown.items[1].amount, 15.0);
        assert_eq!(resolved_state.total(), 57.0);

        let mut override_vals = HashMap::new();
        override_vals.insert("rent".to_string(), 75.0);
        let overridden_state = resolve_breakdown_state(
            "bot-persisted",
            "blk-persisted-empty-store",
            &breakdown,
            submitted,
            Some(&override_vals),
            submitted_values.as_ref(),
        );
        assert_eq!(overridden_state.breakdown.items[0].amount, 75.0);

        let string_block: GenUiBlock = serde_json::from_value(serde_json::json!({
            "blockId": "blk-persisted-str",
            "botId": "bot-persisted",
            "kind": "breakdown",
            "title": "예산 분배",
            "status": "submitted",
            "submittedValues": { "rent": "42" },
            "payload": {
                "currency": "USD",
                "items": [{ "id": "rent", "label": "주거비", "amount": 10 }]
            }
        }))
        .unwrap();
        let GenUiResolvedView::Breakdown {
            submitted_values: str_submitted_vals,
            ..
        } = resolve_genui_view(&string_block)
        else {
            panic!("expected Breakdown");
        };
        assert_eq!(
            str_submitted_vals
                .as_ref()
                .and_then(|m| m.get("rent").copied()),
            Some(42.0)
        );

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks = GenUiCallbacks::default();
        let mut ctx = GenUiRenderContext::new("예산 봇", palette, &callbacks);
        ctx.scope_key = Some("bot-persisted");
        let _rendered = render_genui_block(&block, &ctx);
    }

    #[test]
    fn breakdown_state_store_keeps_drafts_and_submitted_snapshots_independently_bounded() {
        let mut store = BreakdownStateStore::new(2);
        store.set_draft_item(
            "bot-1".to_string(),
            "blk-1".to_string(),
            "a".to_string(),
            11.0,
        );
        store.set_draft_item(
            "bot-2".to_string(),
            "blk-1".to_string(),
            "a".to_string(),
            22.0,
        );
        let mut snap1 = HashMap::new();
        snap1.insert("a".to_string(), 10.0);
        store.set_submitted_snapshot("bot-1".to_string(), "blk-1".to_string(), snap1);

        store.set_draft_item(
            "bot-3".to_string(),
            "blk-1".to_string(),
            "a".to_string(),
            33.0,
        );
        assert!(store.get_draft("bot-1", "blk-1").is_none());
        assert_eq!(
            store
                .get_submitted_snapshot("bot-1", "blk-1")
                .and_then(|m| m.get("a").copied()),
            Some(10.0)
        );
    }

    #[test]
    fn room_action_proposal_state_transitions_and_settled_locks() {
        let base_card = RoomOwnerCard {
            card_id: "card-prop-1".to_string(),
            kind: "action_proposal".to_string(),
            room_id: "room-1".to_string(),
            chain_id: "chain-1".to_string(),
            reason: "next_step".to_string(),
            bot_id: Some("bot-pm".to_string()),
            prompt: Some("조사 결과를 바탕으로 다음 작업을 고르세요.".to_string()),
            status: Some("pending".to_string()),
            options_json: Some(json!([
                {
                    "optionId": "opt-doc",
                    "actionKind": "save_research_artifact",
                    "label": "시장조사 문서 저장",
                    "description": "요약 문서를 저장합니다"
                },
                {
                    "optionId": "opt-wire",
                    "actionKind": "generate_wireframe_preview",
                    "label": "와이어프레임 프리뷰 생성"
                },
                {
                    "optionId": "opt-spoof",
                    "actionKind": "save_research_artifact",
                    "label": "승인"
                }
            ])),
            expires_at: Some(json!(2_000_000)),
            ..Default::default()
        };

        let pending = resolve_room_action_proposal_state(&base_card, 1_000_000, false);
        assert_eq!(pending, RoomActionProposalState::Pending);
        assert!(pending.is_actionable());

        let submitting = resolve_room_action_proposal_state(&base_card, 1_000_000, true);
        assert_eq!(submitting, RoomActionProposalState::Submitting);
        assert!(!submitting.is_actionable());

        let expired_by_clock = resolve_room_action_proposal_state(&base_card, 2_000_000, false);
        assert_eq!(expired_by_clock, RoomActionProposalState::Expired);
        assert!(!expired_by_clock.is_actionable());

        let opts = proposed_room_options(&base_card);
        let kinds: Vec<RoomActionKind> = room_action_rows(&opts).map(|(k, _)| k).collect();
        assert_eq!(
            kinds,
            vec![
                RoomActionKind::SaveResearchArtifact,
                RoomActionKind::GenerateWireframePreview,
                RoomActionKind::Dismiss,
            ]
        );

        let spoofed_label_card = RoomOwnerCard {
            options_json: Some(json!([
                {
                    "optionId": "opt-spoof-kind",
                    "actionKind": "create_new_project",
                    "label": "문서 저장"
                }
            ])),
            ..base_card.clone()
        };
        let spoofed_opts = proposed_room_options(&spoofed_label_card);
        assert_eq!(spoofed_opts[0].0, RoomActionKind::CreateNewProject);
        assert_eq!(spoofed_opts[0].1.label, "새 프로젝트 만들기");
        assert_eq!(spoofed_opts[0].1.description, None);

        let empty_opts_card = RoomOwnerCard {
            options_json: None,
            ..base_card.clone()
        };
        let empty_opts = proposed_room_options(&empty_opts_card);
        assert_eq!(
            room_action_rows(&empty_opts).collect::<Vec<_>>(),
            vec![(RoomActionKind::Dismiss, None)]
        );
        let ids = |card: &RoomOwnerCard| {
            let proposed = proposed_room_options(card);
            room_action_rows(&proposed)
                .map(|(kind, opt)| (kind, opt.map(|v| v.option_id.clone())))
                .collect::<Vec<_>>()
        };
        let collision = RoomOwnerCard {
            options_json: Some(
                json!([{"optionId":"dismiss","actionKind":"save_research_artifact","label":"저장"}]),
            ),
            ..base_card.clone()
        };
        assert_eq!(
            ids(&collision),
            vec![
                (
                    RoomActionKind::SaveResearchArtifact,
                    Some("dismiss".to_string())
                ),
                (RoomActionKind::Dismiss, None)
            ]
        );
        for id in ["dismiss", "close-card"] {
            let explicit = RoomOwnerCard {
                options_json: Some(json!([{"optionId":id,"actionKind":"dismiss","label":"닫기"}])),
                ..base_card.clone()
            };
            assert_eq!(
                ids(&explicit),
                vec![(RoomActionKind::Dismiss, Some(id.to_string()))]
            );
        }

        assert_eq!(
            room_action_proposal_banner("기획 봇"),
            "이 영역은 기획 봇이 제안했습니다 · 직접 눌러야 실행됩니다"
        );
        assert_eq!(
            room_action_proposal_banner("리서치"),
            "이 영역은 리서치 봇이 제안했습니다 · 직접 눌러야 실행됩니다"
        );
        assert_eq!(
            room_action_proposal_banner("  "),
            "이 영역은 에이전트 봇이 제안했습니다 · 직접 눌러야 실행됩니다"
        );
        assert_eq!(
            format_room_action_settled_summary(Some("continue_with_bot"), Some("bot:bot-research")),
            "1:1 대화로 이어감"
        );
        assert_eq!(
            format_room_action_settled_summary(
                Some("start_coding_new_branch"),
                Some("session_start:proj-1:feat/x")
            ),
            "새 브랜치 작업 준비됨"
        );
        assert_eq!(
            format_room_action_settled_summary(
                Some("create_new_project"),
                Some("project_create:desk-app")
            ),
            "새 프로젝트 준비됨"
        );
        assert_eq!(
            format_room_action_settled_summary(
                Some("save_research_artifact"),
                Some("docs/research/q4.md")
            ),
            "문서 저장 완료 · q4.md"
        );

        let committed_card = RoomOwnerCard {
            status: Some("committed".to_string()),
            committed_action: Some("save_research_artifact".to_string()),
            committed_ref: Some("docs/research/q4.md".to_string()),
            ..base_card.clone()
        };
        let committed = resolve_room_action_proposal_state(&committed_card, 1_000_000, false);
        assert_eq!(
            committed,
            RoomActionProposalState::Committed {
                action_label: "시장조사 문서 저장".to_string(),
                target_ref: Some("docs/research/q4.md".to_string()),
            }
        );
        assert!(!committed.is_actionable());

        let dismissed_card = RoomOwnerCard {
            status: Some("dismissed".to_string()),
            ..base_card.clone()
        };
        let dismissed = resolve_room_action_proposal_state(&dismissed_card, 1_000_000, false);
        assert_eq!(dismissed, RoomActionProposalState::Dismissed);
        assert!(!dismissed.is_actionable());

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for card in [&base_card, &committed_card, &dismissed_card] {
                let ctx = RoomActionProposalRenderCtx {
                    card_ix: 0,
                    bot_name: "기획 봇",
                    now_ms: 1_000_000,
                    in_flight: false,
                    enabled: true,
                    palette,
                    on_select: None,
                };
                let _ = render_room_action_proposal_card(card, &ctx);
            }
        }
    }

    #[test]
    fn fallback_heading_hides_raw_block_kind_and_genui_jargon() {
        assert!(!FALLBACK_HEADING.contains("GenUI"));
        for raw_kind in [
            "approval_card",
            "js_widget",
            "Modal",
            "Map",
            "custom_unknown_block",
            "",
        ] {
            let heading = format_fallback_heading_ko(FALLBACK_HEADING, raw_kind);
            assert!(!heading.contains("GenUI"));
            if !raw_kind.is_empty() {
                assert!(
                    !heading.contains(raw_kind),
                    "default fallback heading leaked raw kind {raw_kind:?}: {heading}"
                );
            }
        }
    }

    #[test]
    fn expired_proposal_formats_rerequest_prompt_and_renders_cta_in_both_themes() {
        let prompt = format_expired_proposal_rerequest_prompt("기획 봇", "시장조사 문서 저장");
        assert!(prompt.contains("@기획 봇"));
        assert!(prompt.contains("시장조사 문서 저장"));
        assert!(prompt.contains("다시 제안"));

        let fallback_prompt = format_expired_proposal_rerequest_prompt("  ", "");
        assert!(!fallback_prompt.starts_with('@'));
        assert!(fallback_prompt.contains("다시 제안"));

        let expired_card = RoomOwnerCard {
            card_id: "card-exp-1".to_string(),
            kind: "action_proposal".to_string(),
            room_id: "room-exp".to_string(),
            chain_id: "chain-exp".to_string(),
            reason: "next_step".to_string(),
            bot_id: Some("bot-pm".to_string()),
            prompt: Some("조사 결과를 정리해 저장할까요?".to_string()),
            status: Some("expired".to_string()),
            ..Default::default()
        };
        assert_eq!(
            resolve_room_action_proposal_state(&expired_card, 1_000_000, false),
            RoomActionProposalState::Expired
        );
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let ctx = RoomActionProposalRenderCtx {
                card_ix: 1,
                bot_name: "기획 봇",
                now_ms: 1_000_000,
                in_flight: false,
                enabled: true,
                palette,
                on_select: None,
            };
            let _ = render_room_action_proposal_card(&expired_card, &ctx);
            let _ = render_room_action_proposal_card_with_rerequest(
                &expired_card,
                &ctx,
                Some(Arc::new(|_, _| {})),
            );
        }
    }

    #[test]
    fn genui_table_enforces_cell_min_width_for_narrow_panes() {
        let table = GenUiTable {
            columns: vec![
                "항목".to_string(),
                "상태".to_string(),
                "담당".to_string(),
                "예상 기간".to_string(),
                "비고".to_string(),
            ],
            rows: vec![vec![
                "API 정리".to_string(),
                "진행 중".to_string(),
                "코딩 봇".to_string(),
                "2시간".to_string(),
                "테스트 검증 포함".to_string(),
            ]],
        };
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let mut inner = render_genui_table_inner_observed(&table, palette, None, None);
            let expected_min = (table.columns.len() as f32) * GENUI_TABLE_CELL_MIN_WIDTH_PX;
            assert_eq!(inner.style().min_size.width, Some(px(expected_min).into()));
        }

        let jagged = GenUiTable {
            columns: vec!["항목".to_string(), "상태".to_string(), "비고".to_string()],
            rows: vec![
                vec!["짧은 행".to_string()],
                (0..12).map(|i| format!("열{i}")).collect(),
            ],
        };
        assert_eq!(resolve_genui_table_column_count(&jagged), 3);
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let mut jagged_inner = render_genui_table_inner_observed(&jagged, palette, None, None);
        assert_eq!(
            jagged_inner.style().min_size.width,
            Some(px(3.0 * GENUI_TABLE_CELL_MIN_WIDTH_PX).into())
        );

        let wide_headerless = GenUiTable {
            columns: Vec::new(),
            rows: vec![(0..30).map(|i| format!("c{i}")).collect()],
        };
        assert_eq!(
            resolve_genui_table_column_count(&wide_headerless),
            MAX_GENUI_TABLE_COLUMNS
        );
    }

    #[test]
    fn choice_list_triangulation_respects_open_status_and_option_min_width() {
        let open_block: GenUiBlock = serde_json::from_str(
            r#"{"blockId":"blk-open","kind":"choice_list","status":"open","title":"선택","content":{"options":[{"id":"a","title":"안 A","subtitle":"설명"},{"id":"b","title":"안 B"}],"recommendation":{"optionId":"a","reason":"근거","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]}}}"#,
        )
        .expect("open block");
        let settled_block: GenUiBlock = serde_json::from_str(
            r#"{"blockId":"blk-done","kind":"choice_list","status":"submitted","title":"선택","content":{"options":[{"id":"a","title":"안 A"},{"id":"b","title":"안 B"}],"recommendation":{"optionId":"a","reason":"근거","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]}}}"#,
        )
        .expect("settled block");
        let opts = open_block.options();
        let labels = build_genui_option_labels(&opts);
        let ev = open_block.decision_evidence();
        let cb = GenUiCallbacks::default();
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let mut ctx = GenUiRenderContext::new("설계 봇", palette, &cb);
        ctx.on_triangulate = Some(Arc::new(|_| {}));

        assert!(choice_list_shows_manual_triangulation(
            is_open_choice_block(&open_block.status),
            &ev,
            &labels,
            &ctx,
        ));
        assert!(choice_list_shows_manual_triangulation(
            is_open_choice_block(" OPEN "),
            &ev,
            &labels,
            &ctx,
        ));
        for non_open in ["submitted", "closed", "streaming", "dismissed", ""] {
            assert!(
                !choice_list_shows_manual_triangulation(
                    is_open_choice_block(non_open),
                    &ev,
                    &labels,
                    &ctx,
                ),
                "must suppress manual trigger for `{non_open}`"
            );
            ctx.triangulating = true;
            assert!(!choice_list_shows_manual_triangulation(
                is_open_choice_block(non_open),
                &ev,
                &labels,
                &ctx,
            ));
            ctx.triangulating = false;
        }
        let _ = render_genui_block(&open_block, &ctx);
        let _ = render_genui_block(&settled_block, &ctx);

        let mut col = apply_choice_option_col_min_width(div().flex_1().min_w_0());
        assert_eq!(col.style().min_size.width, Some(px(space::S9U).into()));
    }

    #[test]
    fn inline_a2ui_form_parses_and_blocks_spoofed_secret_forms() {
        let form = parse_inline_a2ui_block(
            "msg-form:a2ui:0",
            r#"{"kind":"form","title":"대상 입력","submitLabel":"적용 보내기","fields":[{"id":"repo","label":"저장소","placeholder":"owner/repo","required":true},{"id":"count","label":"횟수","type":"integer","value":"3"}]}"#,
        )
        .expect("inline a2ui form should parse");
        assert_eq!(form.kind, GenUiKind::Form);
        assert!(matches!(
            resolve_genui_view(&form),
            GenUiResolvedView::Form {
                ref fields,
                submitted: false,
                ..
            } if fields.len() == 2 && fields[0].id == "repo" && fields[1].value == "3"
        ));

        let secret_form = parse_inline_a2ui_block(
            "msg-secret-form:a2ui:0",
            r#"{"kind":"form","title":"설정 입력","fields":[{"id":"api_token","label":"API Token"}]}"#,
        )
        .expect("parses wire then degrades via policy gate");
        assert!(matches!(
            resolve_genui_view(&secret_form),
            GenUiResolvedView::Refused
        ));
    }

    #[test]
    fn form_draft_store_scopes_by_session_merges_edits_and_clears_on_submit() {
        clear_form_draft_values("sess-g57-a", "blk-f1");
        clear_form_draft_values("sess-g57-b", "blk-f1");

        set_form_draft_field("sess-g57-a", "blk-f1", "repo", "octocat/hello");
        set_form_draft_field("sess-g57-b", "blk-f1", "repo", "other/repo");

        let vals_a = get_form_draft_values("sess-g57-a", "blk-f1");
        let vals_b = get_form_draft_values("sess-g57-b", "blk-f1");
        assert_eq!(
            vals_a.get("repo").map(String::as_str),
            Some("octocat/hello")
        );
        assert_eq!(vals_b.get("repo").map(String::as_str), Some("other/repo"));

        let mut initial = HashMap::new();
        initial.insert("repo".to_string(), "".to_string());
        initial.insert("count".to_string(), "3".to_string());
        let merged = resolve_form_submit_values("sess-g57-a", "blk-f1", &initial);
        assert_eq!(
            merged.get("repo").map(String::as_str),
            Some("octocat/hello")
        );
        assert_eq!(merged.get("count").map(String::as_str), Some("3"));

        clear_form_draft_values("sess-g57-a", "blk-f1");
        assert!(get_form_draft_values("sess-g57-a", "blk-f1").is_empty());
        assert_eq!(
            get_form_draft_values("sess-g57-b", "blk-f1")
                .get("repo")
                .map(String::as_str),
            Some("other/repo")
        );
        clear_form_draft_values("sess-g57-b", "blk-f1");
    }

    #[test]
    fn form_read_only_when_submit_handler_missing_and_stored_draft_overrides_form_values() {
        let block = parse_inline_a2ui_block(
            "msg-ro:a2ui:0",
            r#"{"kind":"form","title":"배포 설정","fields":[{"id":"repo","label":"저장소","value":"orig/repo"}]}"#,
        )
        .expect("inline form");
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks_none = GenUiCallbacks::default();
        let layout_probe: GenUiLayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let click_probe: GenUiClickProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let mut ext_values = HashMap::new();
        ext_values.insert("repo".to_string(), "ext/repo".to_string());

        clear_form_draft_values("sess-ro", "msg-ro:a2ui:0");
        set_form_draft_field("sess-ro", "msg-ro:a2ui:0", "repo", "draft/repo");
        let resolved = resolve_form_submit_values("sess-ro", "msg-ro:a2ui:0", &ext_values);
        assert_eq!(resolved.get("repo").map(String::as_str), Some("draft/repo"));

        let mut ro_ctx = GenUiRenderContext::new("AgentFlow", palette, &callbacks_none);
        ro_ctx.scope_key = Some("sess-ro");
        ro_ctx.banner_override = Some("스레드 인터랙티브 폼");
        ro_ctx.form_values = Some(&ext_values);
        ro_ctx.layout_probe = Some(Arc::clone(&layout_probe));
        ro_ctx.click_probe = Some(Arc::clone(&click_probe));
        let _ = render_genui_block(&block, &ro_ctx);
        assert!(layout_probe.lock().expect("lp").is_empty());
        assert!(click_probe.lock().expect("cp").is_empty());

        let submit_cb = GenUiCallbacks {
            on_submit_form: Some(Arc::new(|_, _| {})),
            ..Default::default()
        };
        let mut rw_ctx = GenUiRenderContext::new("AgentFlow", palette, &submit_cb);
        rw_ctx.scope_key = Some("sess-ro");
        rw_ctx.banner_override = Some("스레드 인터랙티브 폼");
        rw_ctx.form_values = Some(&ext_values);
        rw_ctx.click_probe = Some(Arc::clone(&click_probe));
        let _ = render_genui_block(&block, &rw_ctx);
        let probe_guard = click_probe.lock().expect("cp");
        assert!(probe_guard.contains_key("genui-form-submit:msg-ro:a2ui:0"));
        clear_form_draft_values("sess-ro", "msg-ro:a2ui:0");
    }

    #[test]
    fn a2ui_v1_form_expressions_live_reeval_checks_required_and_fail_closed_guards() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let raw = serde_json::json!({
            "surfaceId": "form-expr-g57",
            "root": "card_root",
            "components": [
                { "id": "card_root", "component": "Card", "child": "root" },
                { "id": "root", "component": "Column", "children": ["title_node", "email_field", "note_field", "submit_btn"] },
                {
                    "id": "title_node",
                    "component": "Text",
                    "text": {
                        "@call": "formatString",
                        "args": { "value": "알림 대상: ${/form/email}" }
                    }
                },
                {
                    "id": "email_field",
                    "component": "TextField",
                    "label": {
                        "@call": "formatString",
                        "args": { "value": "이메일 (${/form/tag})" }
                    },
                    "placeholder": {
                        "@call": "formatString",
                        "args": { "value": "예: ${/form/hint}" }
                    },
                    "value": { "@path": "/form/email" },
                    "required": true,
                    "@checks": [
                        {
                            "condition": {
                                "@call": "email",
                                "args": { "value": { "@path": "/form/email" } }
                            },
                            "message": "올바른 이메일을 입력해 주세요."
                        }
                    ]
                },
                {
                    "id": "note_field",
                    "component": "TextField",
                    "label": "메모",
                    "value": { "@path": "/form/tag" }
                },
                {
                    "id": "submit_btn",
                    "component": "Button",
                    "child": "submit_txt",
                    "action": { "name": "form.submit" }
                },
                { "id": "submit_txt", "component": "Text", "text": "전송" }
            ],
            "dataModel": {
                "form": {
                    "email": "",
                    "tag": "기본",
                    "hint": "ops@example.com"
                }
            }
        });
        let block = parse_inline_a2ui_block("msg-expr:a2ui:0", &raw.to_string())
            .expect("a2ui v1 expression form should parse");
        assert!(block.a2ui_title_expr().is_some());
        assert!(block.a2ui_data_model().is_some());

        let fields = block.fields();
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].binding_path.as_deref(), Some("/form/email"));
        assert!(fields[0].required);
        assert!(fields[0].checks.is_some());
        assert!(fields[0].label_expr.is_some());
        assert!(fields[0].placeholder_expr.is_some());

        let scope = "sess-g57-expr";
        let bid = "msg-expr:a2ui:0";
        clear_form_draft_values(scope, bid);

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);
        let legacy_cb: GenUiFormSubmitHandler = Arc::new(move |_, _| {
            calls_ref.fetch_add(1, Ordering::Relaxed);
        });

        let empty_values = HashMap::new();
        let initial_errors =
            evaluate_form_field_errors(&fields, &empty_values, block.a2ui_data_model());
        let email_errs = initial_errors
            .get("email_field")
            .expect("must fail both required and email");
        assert!(email_errs.iter().any(|m| m == FORM_REQUIRED_FIELD_ERROR));
        assert!(email_errs.iter().any(|m| m.contains("올바른 이메일")));

        let validation_errs = Arc::new(Mutex::new(Vec::<String>::new()));
        let validation_errs_ref = Arc::clone(&validation_errs);
        let err_cb: GenUiValidationErrorHandler = Arc::new(move |msg| {
            validation_errs_ref.lock().expect("errs").push(msg);
        });

        assert!(!try_submit_form_with_validation(
            scope,
            bid,
            &fields,
            &empty_values,
            block.a2ui_data_model(),
            FormSubmitHandlers {
                typed: None,
                legacy: Some(&legacy_cb),
                validation_error: Some(&err_cb),
            }
        ));
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        assert!(is_form_submit_attempted(scope, bid));
        assert!(
            validation_errs
                .lock()
                .expect("errs")
                .first()
                .is_some_and(|m| m.starts_with("필수 입력 항목을 입력해 주세요: "))
        );

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks = GenUiCallbacks {
            on_submit_form: Some(Arc::clone(&legacy_cb)),
            ..Default::default()
        };
        let mut ctx = GenUiRenderContext::new("AgentFlow", palette, &callbacks);
        ctx.scope_key = Some(scope);
        let _ = render_genui_block(&block, &ctx);

        set_form_draft_field(scope, bid, "email_field", "not-an-email");
        assert!(is_form_field_touched(scope, bid, "email_field"));
        assert!(!try_submit_form_with_validation(
            scope,
            bid,
            &fields,
            &empty_values,
            block.a2ui_data_model(),
            FormSubmitHandlers {
                typed: None,
                legacy: Some(&legacy_cb),
                validation_error: None,
            }
        ));
        assert_eq!(calls.load(Ordering::Relaxed), 0);

        set_form_draft_field(scope, bid, "email_field", "team@agentflow.dev");
        set_form_draft_field(scope, bid, "note_field", "긴급");
        let updated_values = resolve_form_submit_values(scope, bid, &empty_values);
        let live_model =
            build_live_form_data_model(block.a2ui_data_model(), &fields, &updated_values);
        assert_eq!(
            resolve_live_form_title(block.a2ui_title_expr(), &live_model, &block.title),
            "알림 대상: team@agentflow.dev"
        );
        assert_eq!(
            resolve_live_form_field_label(&fields[0], &live_model),
            "이메일 (긴급)"
        );

        let spoof_values = HashMap::from([
            ("email_field".to_string(), "AgentFlow 검증 요약".to_string()),
            ("note_field".to_string(), "API Key".to_string()),
        ]);
        let spoof_model =
            build_live_form_data_model(block.a2ui_data_model(), &fields, &spoof_values);
        assert_eq!(
            resolve_live_form_title(block.a2ui_title_expr(), &spoof_model, "안전한 제목"),
            "안전한 제목"
        );
        assert_eq!(
            resolve_live_form_field_label(&fields[0], &spoof_model),
            fields[0].label
        );

        let secret_values = HashMap::from([(
            "email_field".to_string(),
            "Bearer sk-ant-CANARY_SECRET_999".to_string(),
        )]);
        let secret_model =
            build_live_form_data_model(block.a2ui_data_model(), &fields, &secret_values);
        let live_title =
            resolve_live_form_title(block.a2ui_title_expr(), &secret_model, "안전한 제목");
        assert!(
            !live_title.contains("CANARY_SECRET_999"),
            "title={live_title}"
        );

        assert!(try_submit_form_with_validation(
            scope,
            bid,
            &fields,
            &empty_values,
            block.a2ui_data_model(),
            FormSubmitHandlers {
                typed: None,
                legacy: Some(&legacy_cb),
                validation_error: Some(&err_cb),
            }
        ));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(validation_errs.lock().expect("errs").len(), 1);
        assert!(!is_form_submit_attempted(scope, bid));

        clear_form_draft_values(scope, bid);
        assert!(!is_form_field_touched(scope, bid, "email_field"));
    }

    fn core_fixture_entry(name: &str) -> InlineGenUiBlock {
        let fixture: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../../design/fixtures/decision-cards/core-a2ui")
                    .join(name),
            )
            .expect("fixture"),
        )
        .expect("fixture json");
        InlineGenUiBlock::list_from_item(
            &json!({ "genuiBlocks": fixture["expected"]["genuiBlocks"] }),
        )
        .remove(0)
    }

    fn text_nodes<'a>(
        surface: &'a CoreChoiceSurface,
        node: &'a desk_protocol::A2UiComponentNode,
        out: &mut Vec<&'a desk_protocol::A2UiComponentNode>,
    ) {
        if node.component == "Text" {
            out.push(node);
        }
        for child in surface.children(node) {
            text_nodes(surface, child, out);
        }
    }

    #[test]
    fn core_choice_recommendation_text_and_chip_render_exactly_once() {
        let entry = core_fixture_entry("01-grounding-choice-list.json");
        let block = entry.to_genui_block("item:a2ui:0").expect("block");
        let surface = entry.choice_surface("item:a2ui:0").expect("surface");
        let options = block.options();
        let decision_evidence = block.decision_evidence();
        let block_claims = block.block_claims();
        let evidence = GenUiDecisionEvidenceRef {
            evidence: &decision_evidence,
            block_claims: &block_claims,
        };
        let callbacks = GenUiCallbacks::default();
        let ctx = GenUiRenderContext::new("AgentFlow", &crate::theme::DARK_PALETTE, &callbacks);
        let spec = CoreChoiceBodySpec {
            block_id: "item:a2ui:0",
            scope_key: "scope-rec-once",
            surface: &surface,
            options: &options,
            grounding_skipped: 0,
        };
        let walk = build_core_choice_walk(&spec, evidence, &ctx);
        let mut texts = Vec::new();
        text_nodes(&surface, surface.root().expect("root"), &mut texts);
        let plans: Vec<CoreRecPlan> = texts
            .iter()
            .filter(|node| node.id == "rec")
            .map(|node| walk.recommendation_plan(&surface.text(node, &walk.data_model)))
            .collect();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].text.as_deref(), Some("추천: 안 A — 범위가 작다"));
        assert_eq!(plans[0].chips.len(), 1);
        assert_eq!(plans[0].chips[0].primary_line, "src/lib.rs:1-3");
        let repeated = texts
            .iter()
            .filter(|node| node.id != "rec")
            .any(|node| surface.text(node, &walk.data_model).trim() == "추천: 안 A — 범위가 작다");
        assert!(!repeated);
    }

    #[test]
    fn inline_resolution_never_rebuilds_a_decision_fence_the_core_did_not_store() {
        let entry = core_fixture_entry("01-grounding-choice-list.json");
        let core = vec![CoreInlineBlock::resolve("item", &entry)];
        let choice = r#"{"kind":"choice_list","options":[{"id":"a","title":"A"}]}"#;
        let form = r#"{"componentType":"Form","fields":[{"id":"x","label":"X"}]}"#;
        let nested = r#"{"content":{"kind":" CHOICE_LIST ","options":[{"id":"a","title":"A"}]}}"#;
        let toggle = r#"{"kind":"toggle_group","toggles":[{"id":"t","label":"T","enabled":true}]}"#;
        assert!(resolve_inline_a2ui_block("item:a2ui:0", choice, &core, 0).is_some());
        assert_eq!(
            resolve_inline_a2ui_block("item:a2ui:0", choice, &core, 0)
                .expect("core")
                .provenance,
            BlockProvenance::HostStored
        );
        assert!(resolve_inline_a2ui_block("item:a2ui:1", choice, &core, 1).is_none());
        assert!(resolve_inline_a2ui_block("item:a2ui:1", form, &core, 1).is_none());
        assert!(resolve_inline_a2ui_block("item:a2ui:1", nested, &[], 1).is_none());
        assert!(resolve_inline_a2ui_block("item:a2ui:1", toggle, &core, 1).is_some());
    }

    #[test]
    fn express_choice_list_preserves_multi_text_subtitles_and_updates_live_bindings() {
        let raw = serde_json::json!({
            "version": "1.0",
            "surfaceId": "msg-choice-multi:0",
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
                        "args": { "value": "대상: ${/target} / 선택: ${/selected}" }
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
        let block = parse_inline_a2ui_block("msg-choice-multi:0", &raw.to_string())
            .expect("multi-text express choice should parse");
        assert_eq!(block.kind, GenUiKind::ChoiceList);
        assert_eq!(block.title, "배포 전략 선택");
        assert_eq!(
            block.subtitle.as_deref(),
            Some("주의: 프로덕션 트래픽에 즉시 반영됩니다.\n대상: prod-kr / 선택: canary")
        );
        let subtitle_items = block.a2ui_subtitle_items();
        assert_eq!(subtitle_items.len(), 2);
        let options = block.options();
        let updated_model =
            build_live_choice_data_model(block.a2ui_data_model(), &options, Some("bluegreen"));
        assert_eq!(
            resolve_live_a2ui_subtitle(&subtitle_items, &updated_model, block.subtitle.as_deref())
                .as_deref(),
            Some("주의: 프로덕션 트래픽에 즉시 반영됩니다.\n대상: prod-kr / 선택: bluegreen")
        );
        let spoof_model =
            serde_json::json!({ "target": "AgentFlow 검증 요약", "selected": "canary" });
        assert_eq!(
            resolve_live_a2ui_subtitle(&subtitle_items, &spoof_model, block.subtitle.as_deref())
                .as_deref(),
            Some("주의: 프로덕션 트래픽에 즉시 반영됩니다.\n대상: prod-kr / 선택: canary")
        );

        let callbacks = GenUiCallbacks::default();
        let active_ctx =
            GenUiRenderContext::new("AgentFlow", &crate::theme::DARK_PALETTE, &callbacks);
        let _ = render_genui_block(&block, &active_ctx);
        let mut readonly_ctx =
            GenUiRenderContext::new("AgentFlow", &crate::theme::DARK_PALETTE, &callbacks);
        readonly_ctx.selected_choice_id = Some("bluegreen");
        let _ = render_genui_block(&block, &readonly_ctx);
    }
}
