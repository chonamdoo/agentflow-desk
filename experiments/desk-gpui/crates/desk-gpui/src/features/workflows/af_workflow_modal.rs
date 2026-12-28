use crate::theme::dim;
use crate::ui_components::{
    render_body_title_bold, render_fill_column_dense, render_fill_row, render_fixed_column_md,
    render_fixed_row_between, render_wrap_row_between_clamped, render_wrap_row_tight,
    render_wrap_row_tight_clamped,
};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    AfCheckCompositionResponse, AfCompositionFinding, AfCompositionItem, AfCompositionKitStatus,
    AfCompositionListResponse, AfCompositionSource, AfSaveCompositionRequest, Capabilities,
    CapabilityId, ProviderRegistry, filter_af_efforts, is_capability_available,
    validate_composition_id,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink, floor_char_boundary};
use crate::model_picker::{PickerModelOption, PickerProvider, effort_label_ko};
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, border, danger_pill_colors, primary_action_style, radius,
    space, status_pill, type_scale,
};

use super::af_workflow_codec::{
    ACTIVE_RUN_IMMUTABILITY_NOTICE_KO, AfStageKind, AfStepModelOverride, AfV2GraphDraft,
    AfWorkflowModelDefault, BUILTIN_APPROVAL_LOCK_NOTICE_KO, DEFAULT_REVIEW_MIN_APPROVALS,
    EffectiveStepModel, MODEL_PRIORITY_SUMMARY_KO, RoundsMaxValue, YAML_INVALID_FORM_LOCK_KO,
    af_provider_display_name, af_provider_scope_hint_ko, available_af_efforts_for_model,
    builtin_flow_label_ko, clamp_af_effort_for_model, clone_template_yaml_with_id,
    fallback_builtin_template_yaml, finding_blocks_custom_start, format_finding_diagnostic_line,
    format_finding_summary_ko, format_route_key_ko, format_route_target_ko,
    lookup_workflow_default, normalize_af_provider_id, normalize_workflow_default_key,
    parse_v2_composition_yaml, resolve_af_models_for_provider,
    resolve_effective_step_model_with_registry, serialize_v2_composition_yaml,
    stage1_has_reserved_core_kind,
};
use super::review_slots_panel::{ReviewPanelCallbacks, ReviewSlotsState, render_review_panel};

const YAML_GUTTER_WIDTH_PX: f32 = space::legacy::PX40;
const YAML_TEXT_PAD_X_PX: f32 = space::S2_5U;
const YAML_TOP_PAD_PX: f32 = space::S2_5U;
const YAML_LINE_HEIGHT_PX: f32 = space::legacy::PX18;

pub fn review_min_approvals_display_value(min_approvals: Option<u32>) -> u32 {
    min_approvals.unwrap_or(DEFAULT_REVIEW_MIN_APPROVALS)
}

pub fn format_review_min_approvals_label_ko(min_approvals: Option<u32>) -> String {
    format!(
        "최소 승인 수: {}명 (고정)",
        review_min_approvals_display_value(min_approvals)
    )
}

pub type ReviewApprovalsProbe =
    std::sync::Arc<std::sync::Mutex<Option<(Vec<Bounds<Pixels>>, Option<usize>, String)>>>;

fn hitbox_id_seq(id: gpui::HitboxId) -> Option<u64> {
    let repr = format!("{id:?}");
    repr.strip_prefix("HitboxId(")?
        .strip_suffix(')')?
        .parse::<u64>()
        .ok()
}

struct ReviewApprovalsProbeElement {
    child: gpui::AnyElement,
    child_bounds: std::rc::Rc<std::cell::RefCell<Vec<Bounds<Pixels>>>>,
    label: String,
    probe: ReviewApprovalsProbe,
}

impl IntoElement for ReviewApprovalsProbeElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for ReviewApprovalsProbeElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let before = window.insert_hitbox(Bounds::default(), gpui::HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        let after = window.insert_hitbox(Bounds::default(), gpui::HitboxBehavior::Normal);
        let interactive_hitbox_count = match (hitbox_id_seq(before.id), hitbox_id_seq(after.id)) {
            (Some(b), Some(a)) if a > b => Some((a - b - 1) as usize),
            _ => None,
        };
        if let Ok(mut slot) = self.probe.lock() {
            *slot = Some((
                self.child_bounds.borrow().clone(),
                interactive_hitbox_count,
                self.label.clone(),
            ));
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

actions!(desk_af_workflow_modal, [AfWorkflowModalPaste]);

fn sanitize_workflow_save_error_ko(raw: &str) -> String {
    let trimmed = raw.trim();
    let has_hangul = trimmed
        .chars()
        .any(|ch| ('\u{AC00}'..='\u{D7A3}').contains(&ch));
    let looks_raw = trimmed.is_empty()
        || !has_hangul
        || trimmed.contains("HTTP ")
        || trimmed.contains('{')
        || trimmed.contains('}');
    if looks_raw {
        "기본 모델을 저장하지 못했습니다. 잠시 후 다시 시도해 주세요.".to_string()
    } else {
        format!("기본 모델을 저장하지 못했습니다: {trimmed}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AfWorkflowTab {
    #[default]
    Stages,
    YamlRaw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AfWorkflowInputField {
    #[default]
    CustomId,
    PromptRef,
    YamlRaw,
}

#[derive(Debug)]
pub struct AfWorkflowSave {
    pub connection: u64,
    sequence: u64,
    pub id: String,
    pub model_default: Option<AfWorkflowModelDefault>,
}

type ApplyModelDefaultsHandler =
    Arc<dyn Fn(u64, Vec<String>, Option<AfWorkflowModelDefault>) + Send + Sync>;

#[derive(Clone)]
pub struct AfWorkflowModalCallbacks {
    pub on_refresh: Arc<dyn Fn(u64, String) + Send + Sync>,
    pub on_refresh_models: Arc<dyn Fn(String) + Send + Sync>,
    pub on_check: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_save: Arc<dyn Fn(AfWorkflowSave, AfSaveCompositionRequest) + Send + Sync>,
    pub on_delete: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_install_kit: Arc<dyn Fn(String) + Send + Sync>,
    pub on_save_model_default:
        Arc<dyn Fn(u64, String, Option<AfWorkflowModelDefault>) + Send + Sync>,
    pub on_apply_all_model_defaults: ApplyModelDefaultsHandler,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Debug, Clone, Default)]
pub struct AfWorkflowModalState {
    pub project_id: String,
    pub project_name: String,
    pub kit: AfCompositionKitStatus,
    pub has_live_runs: bool,
    pub active_run_count: u32,
    pub builtins: Vec<AfCompositionItem>,
    pub customs: Vec<AfCompositionItem>,
    pub selected_id: Option<String>,
    pub selected_rel_path: Option<String>,
    pub selected_is_builtin: bool,
    pub selected_is_new_draft: bool,
    pub default_provider: Option<String>,
    pub default_model: Option<String>,
    pub registry: ProviderRegistry,
    pub picker_providers: Vec<PickerProvider>,
    pub workflow_defaults: HashMap<String, AfWorkflowModelDefault>,
    pub model_default_provider: Option<String>,
    pub model_default_model: Option<String>,
    pub model_default_effort: Option<String>,
    pub model_default_steps: HashMap<String, AfStepModelOverride>,
    pub model_default_dirty: bool,
    pub model_default_in_flight: usize,
    pub expected_sha256: Option<String>,
    pub active_tab: AfWorkflowTab,
    pub active_field: AfWorkflowInputField,
    pub custom_id_composer: ComposerBuffer,
    pub prompt_ref_composer: ComposerBuffer,
    pub yaml_composer: ComposerBuffer,
    pub parsed_graph: Option<AfV2GraphDraft>,
    pub selected_stage_idx: usize,
    pub yaml_parse_error: Option<String>,
    pub yaml_edited_raw: bool,
    pub form_edited: bool,
    editor_modified: bool,
    pub loading: bool,
    pub busy: bool,
    pub connection: u64,
    save_sequence: u64,
    pending_save: Option<u64>,
    pub check_result: Option<AfCheckCompositionResponse>,
    pub status_notice_ko: Option<String>,
    pub error_notice_ko: Option<String>,
    pub conflict_notice_ko: Option<String>,
    pub conflict_remote_sha256: Option<String>,
    pub raw_diagnostic_detail: Option<String>,
    pub diagnostics_open: bool,
    pub review: ReviewSlotsState,
    pub capabilities: Option<Capabilities>,
}

impl AfWorkflowModalState {
    pub fn reset_for_project(&mut self, connection: u64, project_id: String, project_name: String) {
        let registry = self.registry.clone();
        let capabilities = self.capabilities.clone();
        *self = Self {
            connection,
            project_id,
            project_name,
            registry,
            capabilities,
            loading: true,
            save_sequence: self.save_sequence,
            ..Self::default()
        };
    }

    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        self.registry = registry;
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>) {
        self.capabilities = capabilities;
    }

    pub fn stage_models_available(&self) -> bool {
        is_capability_available(self.capabilities.as_ref(), CapabilityId::AfStageModels)
    }

    pub fn parallel_review_available(&self) -> bool {
        is_capability_available(self.capabilities.as_ref(), CapabilityId::AfParallelReview)
    }

    pub fn effort_max_available(&self) -> bool {
        is_capability_available(self.capabilities.as_ref(), CapabilityId::AfEffortMax)
    }

    fn leave_save_target(&mut self) {
        if self.pending_save.take().is_some() {
            self.busy = false;
        }
    }

    pub fn set_picker_providers(&mut self, providers: Vec<PickerProvider>) {
        if self.picker_providers == providers {
            return;
        }
        self.picker_providers = providers;
        let effective = self.effective_default_provider_id();
        self.model_default_effort = clamp_af_effort_for_model(
            &self.registry,
            &self.picker_providers,
            &effective,
            self.model_default_model.as_deref(),
            self.model_default_effort.as_deref(),
            self.effort_max_available(),
        );
        let default_prov = effective;
        let allow_effort_max = self.effort_max_available();
        for ov in self.model_default_steps.values_mut() {
            if ov.model.is_some() && ov.effort.is_some() {
                let step_prov = ov.provider.as_deref().unwrap_or(&default_prov);
                ov.effort = clamp_af_effort_for_model(
                    &self.registry,
                    &self.picker_providers,
                    step_prov,
                    ov.model.as_deref(),
                    ov.effort.as_deref(),
                    allow_effort_max,
                );
            }
        }
    }

    pub fn sync_workflow_defaults(&mut self, defaults: HashMap<String, AfWorkflowModelDefault>) {
        if self.model_default_in_flight > 0 {
            return;
        }
        self.workflow_defaults = defaults;
        if !self.model_default_dirty {
            self.sync_model_default_draft_from_saved();
        }
    }

    pub fn apply_model_default_save_confirmed(
        &mut self,
        defaults: HashMap<String, AfWorkflowModelDefault>,
        notice: String,
    ) {
        self.model_default_in_flight = self.model_default_in_flight.saturating_sub(1);
        if self.model_default_in_flight > 0 {
            return;
        }
        self.workflow_defaults = defaults;
        if !self.model_default_dirty {
            self.sync_model_default_draft_from_saved();
        }
        self.status_notice_ko = Some(notice);
        self.error_notice_ko = None;
    }

    pub fn apply_model_default_save_error(
        &mut self,
        defaults: HashMap<String, AfWorkflowModelDefault>,
        err: String,
    ) {
        self.model_default_in_flight = self.model_default_in_flight.saturating_sub(1);
        self.error_notice_ko = Some(sanitize_workflow_save_error_ko(&err));
        if self.model_default_in_flight > 0 {
            return;
        }
        self.workflow_defaults = defaults;
        self.model_default_dirty = true;
        self.status_notice_ko = None;
    }

    pub fn selected_flow_default_key(&self) -> Option<String> {
        let raw = if self.selected_is_new_draft {
            self.custom_id_composer.text().trim().to_string()
        } else {
            self.selected_rel_path
                .clone()
                .or_else(|| self.selected_id.clone())
                .unwrap_or_default()
        };
        let key = normalize_workflow_default_key(&raw);
        (!key.is_empty()).then_some(key)
    }

    pub fn sync_model_default_draft_from_saved(&mut self) {
        let saved = self
            .selected_flow_default_key()
            .and_then(|k| lookup_workflow_default(&self.workflow_defaults, &k).cloned());
        if let Some(def) = saved {
            self.model_default_provider = def.provider;
            self.model_default_model = def.model;
            self.model_default_steps = def.steps;
            let eff_provider = self.effective_default_provider_id();
            self.model_default_effort = clamp_af_effort_for_model(
                &self.registry,
                &self.picker_providers,
                &eff_provider,
                self.model_default_model.as_deref(),
                def.effort.as_deref(),
                self.effort_max_available(),
            );
        } else {
            self.model_default_provider = None;
            self.model_default_model = None;
            self.model_default_effort = None;
            self.model_default_steps.clear();
        }
        self.model_default_dirty = false;
    }

    pub fn effective_default_provider_id(&self) -> String {
        self.model_default_provider
            .as_deref()
            .or(self.default_provider.as_deref())
            .and_then(|p| normalize_af_provider_id(&self.registry, p))
            .or_else(|| self.registry.ids().first().map(|s| (*s).to_string()))
            .or_else(|| self.picker_providers.first().map(|p| p.id.clone()))
            .unwrap_or_default()
    }

    pub fn available_default_models(&self) -> Vec<PickerModelOption> {
        let eff = self.effective_default_provider_id();
        resolve_af_models_for_provider(&self.registry, &self.picker_providers, &eff)
    }

    pub fn available_default_efforts(&self) -> Vec<String> {
        let eff = self.effective_default_provider_id();
        filter_af_efforts(
            available_af_efforts_for_model(
                &self.registry,
                &self.picker_providers,
                &eff,
                self.model_default_model.as_deref(),
            ),
            self.effort_max_available(),
        )
    }

    pub fn select_default_provider(&mut self, provider: Option<&str>) {
        let prev_effective = self.effective_default_provider_id();
        self.model_default_provider =
            provider.and_then(|p| normalize_af_provider_id(&self.registry, p));
        let next_effective = self.effective_default_provider_id();
        if prev_effective != next_effective {
            self.model_default_model = None;
            self.model_default_effort = None;
        }
        self.mark_model_default_edited();
    }

    pub fn step_override(&self, step_id: &str) -> Option<&AfStepModelOverride> {
        self.model_default_steps.get(step_id.trim())
    }

    pub fn effective_step_model(&self, step_id: &str) -> EffectiveStepModel {
        let draft = AfWorkflowModelDefault {
            provider: self.model_default_provider.clone(),
            model: self.model_default_model.clone(),
            effort: self.model_default_effort.clone(),
            steps: self.model_default_steps.clone(),
        };
        resolve_effective_step_model_with_registry(&self.registry, Some(&draft), step_id)
    }

    pub fn saved_effective_step_model(&self, step_id: &str) -> EffectiveStepModel {
        let saved = self
            .selected_flow_default_key()
            .and_then(|k| lookup_workflow_default(&self.workflow_defaults, &k));
        resolve_effective_step_model_with_registry(&self.registry, saved, step_id)
    }

    pub fn effective_step_provider_id(&self, step_id: &str) -> String {
        self.effective_step_model(step_id)
            .provider
            .unwrap_or_else(|| self.effective_default_provider_id())
    }

    pub fn available_step_models(&self, step_id: &str) -> Vec<PickerModelOption> {
        let prov = self.effective_step_provider_id(step_id);
        resolve_af_models_for_provider(&self.registry, &self.picker_providers, &prov)
    }

    pub fn available_step_efforts(&self, step_id: &str) -> Vec<String> {
        let eff = self.effective_step_model(step_id);
        let prov = eff
            .provider
            .unwrap_or_else(|| self.effective_default_provider_id());
        filter_af_efforts(
            available_af_efforts_for_model(
                &self.registry,
                &self.picker_providers,
                &prov,
                eff.model.as_deref(),
            ),
            self.effort_max_available(),
        )
    }

    pub fn clear_step_override(&mut self, step_id: &str) {
        self.model_default_steps.remove(step_id.trim());
        self.mark_model_default_edited();
    }

    pub fn select_step_provider(&mut self, step_id: &str, provider: Option<&str>) {
        let clean_step = step_id.trim().to_string();
        if clean_step.is_empty() {
            return;
        }
        let Some(norm_provider) =
            provider.and_then(|p| normalize_af_provider_id(&self.registry, p))
        else {
            self.clear_step_override(&clean_step);
            return;
        };
        let prev_prov = self.effective_step_provider_id(&clean_step);
        let entry = self.model_default_steps.entry(clean_step).or_default();
        entry.provider = Some(norm_provider.clone());
        if prev_prov != norm_provider {
            entry.model = None;
            entry.effort = None;
        }
        self.mark_model_default_edited();
    }

    pub fn select_step_model(&mut self, step_id: &str, model: Option<String>) {
        let clean_step = step_id.trim().to_string();
        if clean_step.is_empty() {
            return;
        }
        let cleaned = model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
            .map(str::to_string);
        let eff_provider = self.effective_step_provider_id(&clean_step);
        if cleaned.is_none() {
            if let Some(entry) = self.model_default_steps.get_mut(&clean_step) {
                entry.model = None;
                entry.effort = None;
                if entry.provider.is_none() {
                    self.model_default_steps.remove(&clean_step);
                }
            }
            self.mark_model_default_edited();
            return;
        }
        let allow_effort_max = self.effort_max_available();
        let entry = self.model_default_steps.entry(clean_step).or_default();
        if entry.provider.is_none() {
            entry.provider = Some(eff_provider.clone());
        }
        entry.model = cleaned;
        entry.effort = clamp_af_effort_for_model(
            &self.registry,
            &self.picker_providers,
            entry.provider.as_deref().unwrap_or(&eff_provider),
            entry.model.as_deref(),
            entry.effort.as_deref(),
            allow_effort_max,
        );
        self.mark_model_default_edited();
    }

    pub fn select_step_effort(&mut self, step_id: &str, effort: Option<String>) {
        if !self.effort_max_available() && effort.as_deref().map(str::trim) == Some("max") {
            return;
        }
        let clean_step = step_id.trim().to_string();
        if clean_step.is_empty() {
            return;
        }
        let eff = self.effective_step_model(&clean_step);
        let Some(model_id) = eff.model.clone() else {
            return;
        };
        let eff_provider = eff
            .provider
            .unwrap_or_else(|| self.effective_default_provider_id());
        let clamped = clamp_af_effort_for_model(
            &self.registry,
            &self.picker_providers,
            &eff_provider,
            Some(&model_id),
            effort.as_deref(),
            self.effort_max_available(),
        );
        let entry = self.model_default_steps.entry(clean_step).or_default();
        if entry.provider.is_none() {
            entry.provider = Some(eff_provider);
        }
        if entry.model.is_none() {
            entry.model = Some(model_id);
        }
        entry.effort = clamped;
        self.mark_model_default_edited();
    }

    pub fn selected_flow_display_label(&self) -> String {
        if self.selected_is_new_draft {
            let draft = self.custom_id_composer.text().trim();
            if !draft.is_empty() {
                return draft.to_string();
            }
        }
        let Some(id) = self
            .selected_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return "이 흐름".to_string();
        };
        if self.selected_is_builtin {
            return self
                .builtins
                .iter()
                .find(|b| b.id == id)
                .map(|b| b.label.clone())
                .filter(|l| !l.trim().is_empty())
                .unwrap_or_else(|| builtin_flow_label_ko(id));
        }
        id.to_string()
    }

    pub fn all_flow_default_overview(&self) -> Vec<(String, String, Option<String>)> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for item in self.builtins.iter().chain(self.customs.iter()) {
            let raw_key = if item.selector.trim().is_empty() {
                item.id.as_str()
            } else {
                item.selector.as_str()
            };
            let key = normalize_workflow_default_key(raw_key);
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            let display_label = if item.source == AfCompositionSource::Builtin {
                if item.label.trim().is_empty() {
                    builtin_flow_label_ko(&item.id)
                } else {
                    item.label.clone()
                }
            } else {
                item.id.clone()
            };
            let summary = lookup_workflow_default(&self.workflow_defaults, raw_key).and_then(|d| {
                d.summary_label_with_providers_ko(&self.registry, &self.picker_providers)
            });
            out.push((key, display_label, summary));
        }
        out
    }

    pub fn select_flow_by_key(&mut self, key: &str) -> bool {
        let norm = normalize_workflow_default_key(key);
        if let Some(item) = self
            .builtins
            .iter()
            .chain(self.customs.iter())
            .find(|item| {
                let item_key = if item.selector.trim().is_empty() {
                    normalize_workflow_default_key(&item.id)
                } else {
                    normalize_workflow_default_key(&item.selector)
                };
                item_key == norm || item.id == norm
            })
            .cloned()
        {
            self.load_composition_item(&item);
            true
        } else {
            false
        }
    }

    pub fn select_default_model(&mut self, model: Option<String>) {
        let cleaned = model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
            .map(str::to_string);
        self.model_default_model = cleaned;
        if self.model_default_model.is_none() {
            self.model_default_effort = None;
        } else {
            let eff_provider = self.effective_default_provider_id();
            self.model_default_effort = clamp_af_effort_for_model(
                &self.registry,
                &self.picker_providers,
                &eff_provider,
                self.model_default_model.as_deref(),
                self.model_default_effort.as_deref(),
                self.effort_max_available(),
            );
        }
        self.mark_model_default_edited();
    }

    pub fn select_default_effort(&mut self, effort: Option<String>) {
        if !self.effort_max_available() && effort.as_deref().map(str::trim) == Some("max") {
            return;
        }
        if self.model_default_model.is_none() {
            self.model_default_effort = None;
        } else {
            let eff_provider = self.effective_default_provider_id();
            self.model_default_effort = clamp_af_effort_for_model(
                &self.registry,
                &self.picker_providers,
                &eff_provider,
                self.model_default_model.as_deref(),
                effort.as_deref(),
                self.effort_max_available(),
            );
        }
        self.mark_model_default_edited();
    }

    fn mark_model_default_edited(&mut self) {
        self.loading = false;
        self.model_default_dirty = true;
    }

    pub fn build_model_default_save_payload(
        &self,
    ) -> Result<(String, Option<AfWorkflowModelDefault>), String> {
        let key = self
            .selected_flow_default_key()
            .ok_or_else(|| "먼저 작업 흐름 이름을 입력해 주세요.".to_string())?;
        if self.selected_is_new_draft && validate_composition_id(&key).is_err() {
            return Err(
                "흐름 이름은 영문 소문자·숫자·하이픈만 사용할 수 있습니다 (예: two-phase)."
                    .to_string(),
            );
        }
        let norm = self
            .draft_model_default()
            .normalized_with_registry(&self.registry);
        if norm.is_empty() {
            Ok((key, None))
        } else {
            Ok((key, Some(norm)))
        }
    }

    fn draft_model_default(&self) -> AfWorkflowModelDefault {
        AfWorkflowModelDefault {
            provider: self.model_default_provider.clone(),
            model: self.model_default_model.clone(),
            effort: self.model_default_effort.clone(),
            steps: self.model_default_steps.clone(),
        }
    }

    pub fn build_apply_all_model_defaults_payload(
        &self,
    ) -> (Vec<String>, Option<AfWorkflowModelDefault>) {
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        for item in self.builtins.iter().chain(self.customs.iter()) {
            let raw_key = if item.selector.trim().is_empty() {
                item.id.as_str()
            } else {
                item.selector.as_str()
            };
            let key = normalize_workflow_default_key(raw_key);
            if !key.is_empty() && seen.insert(key.clone()) {
                keys.push(key);
            }
        }
        if self.builtins.is_empty() {
            for builtin_id in [
                "core-stage1",
                "bugfix",
                "refactor",
                "figure-out",
                "doc-stage1",
                "parallel",
                "orchestrate",
            ] {
                let key = builtin_id.to_string();
                if seen.insert(key.clone()) {
                    keys.push(key);
                }
            }
        }
        if let Some(selected_key) = self.selected_flow_default_key() {
            let can_include =
                !self.selected_is_new_draft || validate_composition_id(&selected_key).is_ok();
            if can_include && seen.insert(selected_key.clone()) {
                keys.push(selected_key);
            }
        }
        let norm = AfWorkflowModelDefault {
            provider: self.model_default_provider.clone(),
            model: self.model_default_model.clone(),
            effort: self.model_default_effort.clone(),
            steps: HashMap::new(),
        }
        .normalized_with_registry(&self.registry);
        let value = (!norm.is_empty()).then_some(norm);
        (keys, value)
    }

    pub fn apply_model_default_saved_locally(
        &mut self,
        key: &str,
        value: Option<AfWorkflowModelDefault>,
    ) {
        let norm_key = normalize_workflow_default_key(key);
        if let Some(val) = value
            .map(|d| d.normalized_with_registry(&self.registry))
            .filter(|v| !v.is_empty())
        {
            self.model_default_provider = val.provider.clone();
            self.model_default_model = val.model.clone();
            self.model_default_effort = val.effort.clone();
            self.model_default_steps = val.steps.clone();
            self.workflow_defaults.insert(norm_key, val);
            self.status_notice_ko = Some("저장 중...".to_string());
        } else {
            self.workflow_defaults.remove(&norm_key);
            self.model_default_provider = None;
            self.model_default_model = None;
            self.model_default_effort = None;
            self.model_default_steps.clear();
            self.status_notice_ko = Some("초기화 중...".to_string());
        }
        self.error_notice_ko = None;
        self.model_default_dirty = false;
    }

    pub fn apply_model_defaults_saved_all_locally(
        &mut self,
        keys: &[String],
        value: Option<AfWorkflowModelDefault>,
    ) {
        let cleaned = value
            .map(|d| d.normalized_with_registry(&self.registry))
            .filter(|v| !v.is_empty());
        if let Some(val) = cleaned {
            self.model_default_provider = val.provider.clone();
            self.model_default_model = val.model.clone();
            self.model_default_effort = val.effort.clone();
            self.model_default_steps.clear();
            for raw_key in keys {
                let norm_key = normalize_workflow_default_key(raw_key);
                if !norm_key.is_empty() {
                    self.workflow_defaults.insert(norm_key, val.clone());
                }
            }
            self.status_notice_ko = Some("저장 중...".to_string());
        } else {
            for raw_key in keys {
                let norm_key = normalize_workflow_default_key(raw_key);
                if !norm_key.is_empty() {
                    self.workflow_defaults.remove(&norm_key);
                }
            }
            self.model_default_provider = None;
            self.model_default_model = None;
            self.model_default_effort = None;
            self.model_default_steps.clear();
            self.status_notice_ko = Some("초기화 중...".to_string());
        }
        self.error_notice_ko = None;
        self.model_default_dirty = false;
    }

    pub fn apply_list_response(&mut self, resp: AfCompositionListResponse) {
        let load_editor = self.loading || self.selected_id.is_none();
        self.loading = false;
        self.kit = resp.kit;
        self.has_live_runs = resp.has_live_runs;
        self.active_run_count = resp.active_run_count;
        self.builtins = resp.builtins;
        self.customs = resp.customs;

        if self.selected_is_new_draft || self.pending_save.is_some() {
            return;
        }
        if let Some(id) = &self.selected_id
            && let Some(item) = self
                .customs
                .iter()
                .chain(&self.builtins)
                .find(|item| &item.id == id)
        {
            if load_editor
                || (!self.editor_modified
                    && !self.model_default_dirty
                    && item.sha256 != self.expected_sha256)
            {
                self.load_composition_item(&item.clone());
            }
            return;
        }
        if !load_editor {
            return;
        }
        if let Some(first_custom) = self.customs.first().cloned() {
            self.load_composition_item(&first_custom);
        } else if let Some(core) = self
            .builtins
            .iter()
            .find(|b| b.id == "core-stage1")
            .or_else(|| self.builtins.first())
            .cloned()
        {
            self.load_composition_item(&core);
        }
    }

    pub fn load_composition_item(&mut self, item: &AfCompositionItem) {
        self.leave_save_target();
        self.loading = false;
        self.editor_modified = false;
        self.selected_id = Some(item.id.clone());
        self.selected_rel_path = item.rel_path.clone();
        self.selected_is_builtin = item.source == AfCompositionSource::Builtin || item.read_only;
        self.selected_is_new_draft = false;
        self.expected_sha256 = item.sha256.clone();
        self.custom_id_composer.clear();
        self.custom_id_composer
            .replace_text_in_range(None, &item.id);
        let raw_yaml = item
            .yaml
            .clone()
            .or_else(|| fallback_builtin_template_yaml(&item.id).map(str::to_string))
            .unwrap_or_default();
        self.set_raw_yaml_without_reformat(&raw_yaml);
        self.check_result = if !item.errors.is_empty()
            || item.digest_expanded.is_some()
            || item.fuel_bound.is_some()
        {
            Some(AfCheckCompositionResponse {
                ok: item.valid && item.errors.is_empty(),
                digest: item.sha256.clone(),
                digest_expanded: item.digest_expanded.clone(),
                fuel_bound: item.fuel_bound,
                entry: None,
                graph_id: Some(item.id.clone()),
                version: Some(1),
                disposition: item.disposition,
                errors: item.errors.clone(),
                nodes: item.nodes.clone(),
                edges: item.edges.clone(),
            })
        } else {
            None
        };
        self.status_notice_ko = None;
        self.error_notice_ko = None;
        self.conflict_notice_ko = None;
        self.conflict_remote_sha256 = None;
        self.raw_diagnostic_detail = build_raw_diagnostic_from_check(self.check_result.as_ref());
        self.diagnostics_open = false;
        self.sync_model_default_draft_from_saved();
    }

    pub fn clone_builtin_template(&mut self, builtin_id: &str) {
        self.leave_save_target();
        self.loading = false;
        let inherited_model =
            if self.selected_is_builtin && self.selected_id.as_deref() == Some(builtin_id) {
                Some(
                    AfWorkflowModelDefault {
                        provider: self.model_default_provider.clone(),
                        model: self.model_default_model.clone(),
                        effort: self.model_default_effort.clone(),
                        steps: self.model_default_steps.clone(),
                    }
                    .normalized_with_registry(&self.registry),
                )
                .filter(|d| !d.is_empty())
            } else {
                lookup_workflow_default(&self.workflow_defaults, builtin_id).cloned()
            };
        let base_yaml = self
            .builtins
            .iter()
            .find(|b| b.id == builtin_id)
            .and_then(|b| b.clone_yaml.as_deref().or(b.yaml.as_deref()))
            .or_else(|| fallback_builtin_template_yaml(builtin_id))
            .unwrap_or_else(|| fallback_builtin_template_yaml("core-stage1").unwrap_or(""));
        let new_id = self.suggest_unique_custom_id(builtin_id);
        let cloned_yaml = clone_template_yaml_with_id(base_yaml, &new_id);

        self.selected_id = Some(new_id.clone());
        self.selected_rel_path = None;
        self.selected_is_builtin = false;
        self.selected_is_new_draft = true;
        self.expected_sha256 = None;
        self.custom_id_composer.clear();
        self.custom_id_composer.replace_text_in_range(None, &new_id);
        self.set_raw_yaml_without_reformat(&cloned_yaml);
        self.active_tab = AfWorkflowTab::Stages;
        self.active_field = AfWorkflowInputField::CustomId;
        self.check_result = None;
        self.error_notice_ko = None;
        self.conflict_notice_ko = None;
        self.conflict_remote_sha256 = None;
        self.raw_diagnostic_detail = None;
        self.status_notice_ko = Some(format!(
            "'{}' 템플릿을 복제했습니다. 이름과 단계를 확인한 뒤 저장해 주세요.",
            builtin_flow_label_ko(builtin_id)
        ));
        if let Some(def) = inherited_model {
            self.model_default_provider = def.provider;
            self.model_default_model = def.model;
            self.model_default_steps = def.steps;
            let eff_provider = self.effective_default_provider_id();
            self.model_default_effort = clamp_af_effort_for_model(
                &self.registry,
                &self.picker_providers,
                &eff_provider,
                self.model_default_model.as_deref(),
                def.effort.as_deref(),
                self.effort_max_available(),
            );
            self.mark_model_default_edited();
        } else {
            self.sync_model_default_draft_from_saved();
        }
    }

    fn suggest_unique_custom_id(&self, base: &str) -> String {
        let candidate = format!("{base}-custom");
        if !self.customs.iter().any(|c| c.id == candidate) {
            return candidate;
        }
        for idx in 2..=99 {
            let next = format!("{base}-custom-{idx}");
            if !self.customs.iter().any(|c| c.id == next) {
                return next;
            }
        }
        format!("{base}-custom-next")
    }

    fn set_raw_yaml_without_reformat(&mut self, raw: &str) {
        self.yaml_composer.clear();
        self.yaml_composer.replace_text_in_range(None, raw);
        self.yaml_edited_raw = false;
        self.form_edited = false;
        match parse_v2_composition_yaml(raw) {
            Ok(graph) => {
                self.parsed_graph = Some(graph);
                self.yaml_parse_error = None;
                self.selected_stage_idx = 0;
                self.sync_prompt_ref_from_selected();
            }
            Err(err) => {
                self.parsed_graph = None;
                self.yaml_parse_error = Some(err);
                self.selected_stage_idx = 0;
                self.prompt_ref_composer.clear();
            }
        }
    }

    pub fn switch_tab(&mut self, next: AfWorkflowTab) {
        if self.active_tab == next {
            return;
        }
        match next {
            AfWorkflowTab::YamlRaw => {
                if self.form_edited
                    && let Some(graph) = &self.parsed_graph
                {
                    let serialized = serialize_v2_composition_yaml(graph);
                    self.yaml_composer.clear();
                    self.yaml_composer.replace_text_in_range(None, &serialized);
                    self.form_edited = false;
                    self.yaml_edited_raw = false;
                }
                self.active_tab = AfWorkflowTab::YamlRaw;
                self.active_field = AfWorkflowInputField::YamlRaw;
            }
            AfWorkflowTab::Stages => {
                if self.yaml_edited_raw {
                    match parse_v2_composition_yaml(self.yaml_composer.text()) {
                        Ok(graph) => {
                            self.parsed_graph = Some(graph);
                            self.yaml_parse_error = None;
                            self.yaml_edited_raw = false;
                            self.selected_stage_idx = self.selected_stage_idx.min(
                                self.parsed_graph
                                    .as_ref()
                                    .map(|g| g.nodes.len().saturating_sub(1))
                                    .unwrap_or(0),
                            );
                            self.sync_prompt_ref_from_selected();
                            self.active_tab = AfWorkflowTab::Stages;
                        }
                        Err(err) => {
                            self.yaml_parse_error = Some(err);
                            self.error_notice_ko = Some(YAML_INVALID_FORM_LOCK_KO.to_string());
                        }
                    }
                } else {
                    self.active_tab = AfWorkflowTab::Stages;
                }
            }
        }
    }

    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            AfWorkflowInputField::CustomId => &self.custom_id_composer,
            AfWorkflowInputField::PromptRef => &self.prompt_ref_composer,
            AfWorkflowInputField::YamlRaw => &self.yaml_composer,
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_field {
            AfWorkflowInputField::CustomId => &mut self.custom_id_composer,
            AfWorkflowInputField::PromptRef => &mut self.prompt_ref_composer,
            AfWorkflowInputField::YamlRaw => &mut self.yaml_composer,
        }
    }

    pub fn mark_active_field_edited(&mut self) {
        self.loading = false;
        self.editor_modified = true;
        match self.active_field {
            AfWorkflowInputField::YamlRaw => {
                self.yaml_edited_raw = true;
            }
            AfWorkflowInputField::CustomId => {
                self.leave_save_target();
                if !self.selected_is_builtin {
                    let next_id = self.custom_id_composer.text().trim().to_string();
                    if !next_id.is_empty() {
                        if let Some(graph) = &mut self.parsed_graph {
                            graph.id = next_id.clone();
                        }
                        if self.yaml_parse_error.is_none() {
                            let updated =
                                clone_template_yaml_with_id(self.yaml_composer.text(), &next_id);
                            self.yaml_composer.clear();
                            self.yaml_composer.replace_text_in_range(None, &updated);
                        }
                    }
                }
            }
            AfWorkflowInputField::PromptRef => {
                self.apply_prompt_ref_to_selected();
            }
        }
    }

    pub fn sync_prompt_ref_from_selected(&mut self) {
        self.prompt_ref_composer.clear();
        if let Some(node) = self
            .parsed_graph
            .as_ref()
            .and_then(|g| g.nodes.get(self.selected_stage_idx))
            && let Some(prompt_ref) = &node.prompt_ref
        {
            self.prompt_ref_composer
                .replace_text_in_range(None, prompt_ref);
        }
    }

    pub fn apply_prompt_ref_to_selected(&mut self) {
        if self.selected_is_builtin || self.yaml_parse_error.is_some() {
            return;
        }
        let val = self.prompt_ref_composer.text().trim().to_string();
        if let Some(graph) = &mut self.parsed_graph
            && let Some(node) = graph.nodes.get_mut(self.selected_stage_idx)
        {
            node.prompt_ref = (!val.is_empty()).then_some(val);
            self.commit_form_to_yaml();
        }
    }

    pub fn commit_form_to_yaml(&mut self) {
        self.loading = false;
        self.editor_modified = true;
        if self.yaml_parse_error.is_some() {
            return;
        }
        if let Some(graph) = &self.parsed_graph {
            let serialized = serialize_v2_composition_yaml(graph);
            self.yaml_composer.clear();
            self.yaml_composer.replace_text_in_range(None, &serialized);
            self.form_edited = false;
            self.yaml_edited_raw = false;
        }
    }

    pub fn add_stage(&mut self, kind: AfStageKind) {
        if self.selected_is_builtin || self.yaml_parse_error.is_some() {
            return;
        }
        let Some(graph) = &mut self.parsed_graph else {
            return;
        };
        let base = kind.wire_name();
        let mut node_id = base.to_string();
        let mut suffix = 2u32;
        while graph.nodes.iter().any(|n| n.id == node_id) {
            node_id = format!("{base}_{suffix}");
            suffix += 1;
        }
        let node = kind.default_node_draft(node_id.clone());
        let insert_idx = graph
            .nodes
            .iter()
            .position(|n| n.kind == AfStageKind::Done)
            .unwrap_or(graph.nodes.len());
        graph.nodes.insert(insert_idx, node);
        graph.ensure_default_routes_for(&node_id, &kind);
        self.selected_stage_idx = insert_idx;
        self.sync_prompt_ref_from_selected();
        self.commit_form_to_yaml();
    }

    pub fn remove_selected_stage(&mut self, idx: usize) {
        if self.selected_is_builtin || self.yaml_parse_error.is_some() {
            return;
        }
        let Some(graph) = &mut self.parsed_graph else {
            return;
        };
        if graph.nodes.len() <= 1 || idx >= graph.nodes.len() {
            return;
        }
        let removed_id = graph.nodes.remove(idx).id;
        graph.routes.retain(|(from, _)| from != &removed_id);
        self.selected_stage_idx = self
            .selected_stage_idx
            .min(graph.nodes.len().saturating_sub(1));
        self.sync_prompt_ref_from_selected();
        self.commit_form_to_yaml();
    }

    pub fn move_stage(&mut self, idx: usize, delta: isize) {
        if self.selected_is_builtin || self.yaml_parse_error.is_some() {
            return;
        }
        let Some(graph) = &mut self.parsed_graph else {
            return;
        };
        let len = graph.nodes.len();
        if idx >= len || delta == 0 {
            return;
        }
        let target_isize = idx as isize + delta;
        if target_isize < 0 || target_isize >= len as isize {
            return;
        }
        let target = target_isize as usize;
        let node = graph.nodes.remove(idx);
        graph.nodes.insert(target, node);
        if self.selected_stage_idx == idx {
            self.selected_stage_idx = target;
        } else if idx < self.selected_stage_idx && self.selected_stage_idx <= target {
            self.selected_stage_idx -= 1;
        } else if target <= self.selected_stage_idx && self.selected_stage_idx < idx {
            self.selected_stage_idx += 1;
        }
        self.sync_prompt_ref_from_selected();
        self.commit_form_to_yaml();
    }

    pub fn toggle_collector(&mut self, idx: usize) {
        if self.selected_is_builtin || self.yaml_parse_error.is_some() {
            return;
        }
        if let Some(graph) = &mut self.parsed_graph
            && let Some(node) = graph.nodes.get_mut(idx)
        {
            node.collector = !node.collector;
            if node.collector && node.rounds_max.is_none() {
                node.rounds_max = Some(RoundsMaxValue::Count(3));
            } else if !node.collector {
                node.rounds_max = None;
            }
            self.commit_form_to_yaml();
        }
    }

    pub fn adjust_rounds_max(&mut self, idx: usize, delta: i32) {
        if self.selected_is_builtin || self.yaml_parse_error.is_some() {
            return;
        }
        if let Some(graph) = &mut self.parsed_graph
            && let Some(node) = graph.nodes.get_mut(idx)
        {
            node.collector = true;
            let current = match node.rounds_max {
                Some(RoundsMaxValue::Count(n)) => n as i32,
                _ => 3,
            };
            let clamped = (current + delta).clamp(1, 10) as u32;
            node.rounds_max = Some(RoundsMaxValue::Count(clamped));
            self.commit_form_to_yaml();
        }
    }

    pub fn set_rounds_max_policy_default(&mut self, idx: usize) {
        if self.selected_is_builtin || self.yaml_parse_error.is_some() {
            return;
        }
        if let Some(graph) = &mut self.parsed_graph
            && let Some(node) = graph.nodes.get_mut(idx)
        {
            node.collector = true;
            let policy_key = if node.kind == AfStageKind::Plan {
                "policy.max_plan_revs"
            } else {
                "policy.review_rounds_max"
            };
            node.rounds_max = Some(RoundsMaxValue::Policy(policy_key.to_string()));
            self.commit_form_to_yaml();
        }
    }

    pub fn change_stage_kind(&mut self, idx: usize, new_kind: AfStageKind) {
        if self.selected_is_builtin || self.yaml_parse_error.is_some() {
            return;
        }
        if let Some(graph) = &mut self.parsed_graph
            && let Some(node) = graph.nodes.get_mut(idx)
        {
            let node_id = node.id.clone();
            node.kind = new_kind.clone();
            node.phase = new_kind.default_phase().map(str::to_string);
            node.max_tasks = matches!(new_kind, AfStageKind::Plan).then_some(1);
            node.workspace =
                matches!(new_kind, AfStageKind::AgentStep).then(|| "integration".to_string());
            if matches!(new_kind, AfStageKind::AgentStep) && node.prompt_ref.is_none() {
                node.prompt_ref = Some("prompts/work.md".to_string());
            } else if !matches!(new_kind, AfStageKind::AgentStep) {
                node.prompt_ref = None;
            }
            node.scope = matches!(new_kind, AfStageKind::Verify | AfStageKind::Review)
                .then(|| "run".to_string());
            node.min_approvals = matches!(new_kind, AfStageKind::Review)
                .then(|| node.min_approvals.unwrap_or(DEFAULT_REVIEW_MIN_APPROVALS));
            node.disposition = matches!(new_kind, AfStageKind::Done).then(|| "pr".to_string());
            graph.ensure_default_routes_for(&node_id, &new_kind);
            self.sync_prompt_ref_from_selected();
            self.commit_form_to_yaml();
        }
    }

    pub fn cycle_route_target(&mut self, from_node: &str, key: &str, is_rework: bool) {
        if self.selected_is_builtin || self.yaml_parse_error.is_some() {
            return;
        }
        let Some(graph) = &mut self.parsed_graph else {
            return;
        };
        let mut candidates: Vec<String> = graph
            .nodes
            .iter()
            .filter(|n| n.id != from_node)
            .map(|n| n.id.clone())
            .collect();
        if matches!(key, "error" | "base_red") {
            candidates.push("@blocked".to_string());
        }
        if candidates.is_empty() {
            return;
        }
        let current = graph
            .routes_for(from_node)
            .iter()
            .find(|r| r.key == key)
            .map(|r| r.target.as_str())
            .unwrap_or("");
        let pos = candidates
            .iter()
            .position(|c| c == current)
            .map(|i| (i + 1) % candidates.len())
            .unwrap_or(0);
        let next_target = candidates[pos].clone();
        graph.set_route(from_node, key, next_target.clone());
        if is_rework && next_target != "@blocked" {
            graph.enable_collector_for(&next_target);
        }
        self.commit_form_to_yaml();
    }

    pub fn enable_collector_by_name(&mut self, node_id: &str) {
        if self.selected_is_builtin || self.yaml_parse_error.is_some() {
            return;
        }
        if let Some(graph) = &mut self.parsed_graph
            && graph.enable_collector_for(node_id)
        {
            self.commit_form_to_yaml();
            self.status_notice_ko = Some(format!(
                "'{node_id}' 단계의 반복 허용을 켰습니다. 다시 검사해 주세요."
            ));
        }
    }

    pub fn current_yaml_for_io(&mut self) -> String {
        self.yaml_composer.unmark_text();
        self.yaml_composer.text().to_string()
    }

    pub fn begin_save(&mut self) -> Result<(AfWorkflowSave, AfSaveCompositionRequest), String> {
        if self.selected_is_builtin {
            return Err(
                "내장 흐름은 읽기 전용입니다. 먼저 복제해 새 이름으로 저장해 주세요.".to_string(),
            );
        }
        self.custom_id_composer.unmark_text();
        let raw_id = self.custom_id_composer.text().trim().to_string();
        let clean_id = validate_composition_id(&raw_id).map_err(|_| {
            "흐름 이름은 영문 소문자·숫자·하이픈만 사용할 수 있습니다 (예: two-phase).".to_string()
        })?;
        if matches!(
            clean_id.as_str(),
            "core-stage1"
                | "bugfix"
                | "refactor"
                | "figure-out"
                | "doc-stage1"
                | "parallel"
                | "orchestrate"
        ) {
            return Err(
                "내장 흐름과 같은 이름은 사용할 수 없습니다. 다른 이름을 입력해 주세요."
                    .to_string(),
            );
        }
        let yaml = self.current_yaml_for_io();
        if yaml.trim().is_empty() {
            return Err("저장할 YAML 내용이 비어 있습니다.".to_string());
        }
        let has_v12_block = self.check_result.as_ref().is_some_and(|c| {
            c.errors
                .iter()
                .any(|f| finding_blocks_custom_start(&f.code))
        }) || parse_v2_composition_yaml(&yaml)
            .ok()
            .is_some_and(|draft| stage1_has_reserved_core_kind(&draft));
        if has_v12_block {
            return Err(
                "코어 실행 미지원 단계(ci_watch/exec/subgraph) 또는 V12 오류가 포함되어 있어 저장할 수 없습니다."
                    .to_string(),
            );
        }
        let expected_sha256 = if self.selected_is_new_draft {
            Some(None)
        } else {
            self.expected_sha256.clone().map(Some)
        };
        self.save_sequence += 1;
        self.pending_save = Some(self.save_sequence);
        self.editor_modified = false;
        self.busy = true;
        self.loading = false;
        self.error_notice_ko = None;
        self.conflict_notice_ko = None;
        Ok((
            AfWorkflowSave {
                connection: self.connection,
                sequence: self.save_sequence,
                id: clean_id,
                model_default: (self.stage_models_available() && self.model_default_dirty)
                    .then(|| self.draft_model_default()),
            },
            AfSaveCompositionRequest {
                project: self.project_id.clone(),
                yaml,
                expected_sha256,
            },
        ))
    }

    pub fn apply_check_result(&mut self, result: Result<AfCheckCompositionResponse, String>) {
        self.busy = false;
        match result {
            Ok(check) => {
                self.raw_diagnostic_detail = build_raw_diagnostic_from_check(Some(&check));
                if check.ok {
                    self.status_notice_ko = Some("작업 흐름 검사를 통과했습니다.".to_string());
                    self.error_notice_ko = None;
                } else {
                    self.status_notice_ko = None;
                    self.error_notice_ko = Some(
                        check
                            .errors
                            .first()
                            .map(format_finding_summary_ko)
                            .unwrap_or_else(|| {
                                "작업 흐름 검사에서 오류가 발견되었습니다.".to_string()
                            }),
                    );
                }
                self.check_result = Some(check);
            }
            Err(err) => {
                self.status_notice_ko = None;
                self.error_notice_ko = Some(
                    "작업 흐름 검사를 실행하지 못했습니다. 잠시 후 다시 시도해 주세요.".to_string(),
                );
                self.raw_diagnostic_detail = Some(err);
            }
        }
    }

    pub fn apply_save_result(
        &mut self,
        project_id: &str,
        save: AfWorkflowSave,
        result: Result<desk_protocol::AfSaveCompositionOutcome, String>,
        default_error: Option<String>,
    ) -> bool {
        if self.connection != save.connection
            || self.project_id != project_id
            || self.pending_save != Some(save.sequence)
        {
            return false;
        }
        self.pending_save = None;
        self.busy = false;
        match result {
            Ok(desk_protocol::AfSaveCompositionOutcome::Saved(saved)) => {
                if let Some(default) = save.model_default
                    && default_error.is_none()
                {
                    let unchanged = self.model_default_provider == default.provider
                        && self.model_default_model == default.model
                        && self.model_default_effort == default.effort
                        && self.model_default_steps == default.steps;
                    let value = default.normalized_with_registry(&self.registry);
                    if value.is_empty() {
                        self.workflow_defaults.remove(&save.id);
                    } else {
                        self.workflow_defaults.insert(save.id, value);
                    }
                    if unchanged {
                        self.model_default_dirty = false;
                    }
                }
                self.selected_id = Some(saved.id.clone());
                self.selected_rel_path = Some(saved.rel_path.clone());
                self.selected_is_builtin = false;
                self.selected_is_new_draft = false;
                self.expected_sha256 = Some(saved.sha256.clone());
                self.conflict_notice_ko = None;
                self.conflict_remote_sha256 = None;
                self.raw_diagnostic_detail = build_raw_diagnostic_from_check(Some(&saved.check));
                if saved.check.ok {
                    self.status_notice_ko = Some(format!(
                        "'{}' 흐름을 저장하고 검사를 통과했습니다.",
                        saved.id
                    ));
                    self.error_notice_ko = None;
                } else {
                    self.status_notice_ko = Some(format!(
                        "'{}' 흐름을 저장했지만 검사 오류가 남아 있습니다.",
                        saved.id
                    ));
                    self.error_notice_ko =
                        saved.check.errors.first().map(format_finding_summary_ko);
                }
                self.check_result = Some(saved.check);
                if let Some(error) = default_error {
                    self.error_notice_ko =
                        Some("흐름은 저장했지만 기본 모델을 저장하지 못했습니다.".into());
                    self.raw_diagnostic_detail = Some(error);
                }
                true
            }
            Ok(desk_protocol::AfSaveCompositionOutcome::Conflict {
                current_sha256,
                message,
            }) => {
                self.editor_modified = true;
                self.status_notice_ko = None;
                self.conflict_remote_sha256 = current_sha256.clone();
                self.conflict_notice_ko = Some(
                    "저장소 파일이 외부에서 변경되었습니다. 새로고침으로 최신 내용을 확인한 뒤 다시 저장해 주세요."
                        .to_string(),
                );
                self.raw_diagnostic_detail = Some(format!(
                    "conflict: {message} (remote={})",
                    current_sha256.as_deref().unwrap_or("none")
                ));
                false
            }
            Err(err) => {
                self.editor_modified = true;
                self.status_notice_ko = None;
                self.error_notice_ko = Some(
                    "작업 흐름을 저장하지 못했습니다. 아래 문제 해결 정보를 확인해 주세요."
                        .to_string(),
                );
                self.raw_diagnostic_detail = Some(err);
                false
            }
        }
    }

    pub fn apply_delete_result(&mut self, result: Result<String, String>) {
        self.busy = false;
        match result {
            Ok(deleted_id) => {
                self.selected_id = None;
                self.selected_rel_path = None;
                self.selected_is_new_draft = false;
                self.expected_sha256 = None;
                self.check_result = None;
                self.error_notice_ko = None;
                self.conflict_notice_ko = None;
                self.status_notice_ko = Some(format!("'{deleted_id}' 흐름을 삭제했습니다."));
            }
            Err(err) => {
                self.status_notice_ko = None;
                self.error_notice_ko = Some("작업 흐름을 삭제하지 못했습니다.".to_string());
                self.raw_diagnostic_detail = Some(err);
            }
        }
    }
}

fn build_raw_diagnostic_from_check(check: Option<&AfCheckCompositionResponse>) -> Option<String> {
    let check = check?;
    let mut lines = Vec::new();
    if let Some(d) = &check.digest_expanded {
        lines.push(format!("digest_expanded={d}"));
    }
    if let Some(fuel) = check.fuel_bound {
        lines.push(format!("fuel_bound={fuel}"));
    }
    for f in &check.errors {
        lines.push(format_finding_diagnostic_line(f));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

struct YamlLineMetrics {
    byte_start: usize,
    clean_len: usize,
    shaped: gpui::ShapedLine,
}

pub struct AfWorkflowModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: AfWorkflowModalState,
    cursor_blink: CursorBlink,
    id_bounds: Option<Bounds<Pixels>>,
    id_caret_x: Option<Pixels>,
    prompt_bounds: Option<Bounds<Pixels>>,
    prompt_caret_x: Option<Pixels>,
    yaml_bounds: Option<Bounds<Pixels>>,
    yaml_caret_pos: Option<Point<Pixels>>,
    yaml_lines: Vec<YamlLineMetrics>,
    pub(crate) body_scroll: ScrollHandle,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
    pub review_approvals_probe: Option<ReviewApprovalsProbe>,
    callbacks: AfWorkflowModalCallbacks,
    review_callbacks: Option<ReviewPanelCallbacks>,
}

impl AfWorkflowModal {
    pub fn new(cx: &mut Context<Self>, callbacks: AfWorkflowModalCallbacks) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state: AfWorkflowModalState::default(),
            cursor_blink: CursorBlink::default(),
            id_bounds: None,
            id_caret_x: None,
            prompt_bounds: None,
            prompt_caret_x: None,
            yaml_bounds: None,
            yaml_caret_pos: None,
            yaml_lines: Vec::new(),
            body_scroll: ScrollHandle::new(),
            layout_probe: None,
            review_approvals_probe: None,
            callbacks,
            review_callbacks: None,
        }
    }

    pub fn set_review_callbacks(&mut self, callbacks: ReviewPanelCallbacks) {
        self.review_callbacks = Some(callbacks);
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>, cx: &mut Context<Self>) {
        if self.state.capabilities != capabilities {
            self.state.set_capabilities(capabilities);
            cx.notify();
        }
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus_handle.focus(window);
    }

    fn switch_field(
        &mut self,
        field: AfWorkflowInputField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.active_composer_mut().unmark_text();
        self.state.active_field = field;
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.stop_propagation();
        cx.notify();
    }

    fn handle_yaml_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switch_field(AfWorkflowInputField::YamlRaw, window, cx);
        let Some(bounds) = self.yaml_bounds else {
            return;
        };
        if self.yaml_lines.is_empty() {
            return;
        }
        let rel_y = f32::from(ev.position.y - bounds.top()) - YAML_TOP_PAD_PX;
        let line_idx = if rel_y <= 0.0 {
            0
        } else {
            (rel_y / YAML_LINE_HEIGHT_PX).floor() as usize
        }
        .min(self.yaml_lines.len().saturating_sub(1));
        let line = &self.yaml_lines[line_idx];
        let col = if line.clean_len == 0 {
            0
        } else {
            let text_left = bounds.left() + px(YAML_GUTTER_WIDTH_PX + YAML_TEXT_PAD_X_PX);
            let rel_x = (ev.position.x - text_left).max(px(0.0));
            line.shaped.closest_index_for_x(rel_x).min(line.clean_len)
        };
        self.state
            .yaml_composer
            .set_cursor_utf8(line.byte_start + col);
        cx.notify();
    }

    fn trigger_check(&mut self, cx: &mut Context<Self>) {
        if self.state.busy || self.state.project_id.trim().is_empty() {
            return;
        }
        let yaml = self.state.current_yaml_for_io();
        if yaml.trim().is_empty() {
            self.state.error_notice_ko = Some("검사할 YAML 내용이 비어 있습니다.".to_string());
            cx.notify();
            return;
        }
        self.state.busy = true;
        self.state.error_notice_ko = None;
        (self.callbacks.on_check)(self.state.project_id.clone(), yaml);
        cx.notify();
    }

    fn trigger_save(&mut self, cx: &mut Context<Self>) {
        if self.state.busy || self.state.project_id.trim().is_empty() {
            return;
        }
        match self.state.begin_save() {
            Ok((save, req)) => {
                (self.callbacks.on_save)(save, req);
                cx.notify();
            }
            Err(msg) => {
                self.state.error_notice_ko = Some(msg);
                cx.notify();
            }
        }
    }

    fn trigger_delete(&mut self, cx: &mut Context<Self>) {
        if self.state.busy
            || self.state.selected_is_builtin
            || self.state.selected_is_new_draft
            || self.state.project_id.trim().is_empty()
        {
            return;
        }
        let Some(id) = self.state.selected_id.clone() else {
            return;
        };
        self.state.busy = true;
        self.state.error_notice_ko = None;
        (self.callbacks.on_delete)(self.state.project_id.clone(), id);
        cx.notify();
    }

    fn trigger_save_model_default(&mut self, cx: &mut Context<Self>) {
        if !self.state.stage_models_available() {
            return;
        }
        match self.state.build_model_default_save_payload() {
            Ok((key, value)) => {
                self.state.model_default_in_flight =
                    self.state.model_default_in_flight.saturating_add(1);
                (self.callbacks.on_save_model_default)(
                    self.state.connection,
                    key.clone(),
                    value.clone(),
                );
                self.state.apply_model_default_saved_locally(&key, value);
                cx.notify();
            }
            Err(msg) => {
                self.state.error_notice_ko = Some(msg);
                cx.notify();
            }
        }
    }

    fn trigger_reset_model_default(&mut self, cx: &mut Context<Self>) {
        if !self.state.stage_models_available() {
            return;
        }
        let Some(key) = self.state.selected_flow_default_key() else {
            return;
        };
        self.state.model_default_in_flight = self.state.model_default_in_flight.saturating_add(1);
        (self.callbacks.on_save_model_default)(self.state.connection, key.clone(), None);
        self.state.apply_model_default_saved_locally(&key, None);
        cx.notify();
    }

    fn trigger_apply_all_model_defaults(&mut self, cx: &mut Context<Self>) {
        if !self.state.stage_models_available() {
            return;
        }
        let (keys, value) = self.state.build_apply_all_model_defaults_payload();
        self.state.model_default_in_flight = self.state.model_default_in_flight.saturating_add(1);
        (self.callbacks.on_apply_all_model_defaults)(
            self.state.connection,
            keys.clone(),
            value.clone(),
        );
        self.state
            .apply_model_defaults_saved_all_locally(&keys, value);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            return;
        }
        let active_field = self.state.active_field;
        let is_read_only = self.state.selected_is_builtin;
        match ks.key.as_str() {
            "escape" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().unmark_text();
                (self.callbacks.on_close)();
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if active_field == AfWorkflowInputField::YamlRaw && !is_read_only {
                    self.state.yaml_composer.insert_newline();
                    self.state.mark_active_field_edited();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "tab" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if active_field == AfWorkflowInputField::YamlRaw && !is_read_only {
                    self.state.yaml_composer.replace_text_in_range(None, "  ");
                    self.state.mark_active_field_edited();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "backspace" => {
                if self.state.active_composer().is_composing() || is_read_only {
                    return;
                }
                if self.state.active_composer_mut().backspace() {
                    self.state.mark_active_field_edited();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.state.active_composer().is_composing() || is_read_only {
                    return;
                }
                if self.state.active_composer_mut().delete() {
                    self.state.mark_active_field_edited();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_left();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_right();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_home();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &AfWorkflowModalPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if self.state.selected_is_builtin {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let normalized = if self.state.active_field == AfWorkflowInputField::YamlRaw {
                text.replace("\r\n", "\n").replace('\r', "\n")
            } else {
                text.replace(['\r', '\n'], " ")
            };
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, &normalized);
            self.state.mark_active_field_edited();
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for AfWorkflowModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for AfWorkflowModal {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.state
            .active_composer()
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.state.active_composer().selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.state.active_composer().marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.active_composer_mut().unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.selected_is_builtin {
            return;
        }
        self.state
            .active_composer_mut()
            .replace_text_in_range(range_utf16, text);
        self.state.mark_active_field_edited();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.selected_is_builtin {
            return;
        }
        self.state
            .active_composer_mut()
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
        self.state.mark_active_field_edited();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        match self.state.active_field {
            AfWorkflowInputField::CustomId => {
                let base = self.id_bounds.unwrap_or(element_bounds);
                let x = self
                    .id_caret_x
                    .unwrap_or_else(|| base.left() + px(space::S2_5U));
                Some(Bounds::new(
                    gpui::point(x, base.top() + px(space::S2U)),
                    size(px(space::S3U), px(space::legacy::PX18)),
                ))
            }
            AfWorkflowInputField::PromptRef => {
                let base = self.prompt_bounds.unwrap_or(element_bounds);
                let x = self
                    .prompt_caret_x
                    .unwrap_or_else(|| base.left() + px(space::S2_5U));
                Some(Bounds::new(
                    gpui::point(x, base.top() + px(space::S2U)),
                    size(px(space::S3U), px(space::legacy::PX18)),
                ))
            }
            AfWorkflowInputField::YamlRaw => {
                let base = self.yaml_bounds.unwrap_or(element_bounds);
                let pos = self.yaml_caret_pos.unwrap_or_else(|| {
                    gpui::point(
                        base.left() + px(YAML_GUTTER_WIDTH_PX + YAML_TEXT_PAD_X_PX),
                        base.top() + px(YAML_TOP_PAD_PX),
                    )
                });
                Some(Bounds::new(
                    pos,
                    size(px(space::S3U), px(space::legacy::PX18)),
                ))
            }
        }
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct AfSingleLineInputHook {
    modal: Entity<AfWorkflowModal>,
    field: AfWorkflowInputField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    modal_focused: bool,
    read_only: bool,
}

impl IntoElement for AfSingleLineInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for AfSingleLineInputHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(space::legacy::PX34).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let single_line = self.text.replace(['\r', '\n'], " ");
        let display: SharedString = if single_line.is_empty() {
            self.placeholder.into()
        } else {
            single_line.clone().into()
        };
        let color = if single_line.is_empty() || self.read_only {
            rgb(self.palette.fg3).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(crate::theme::MONO_FONT_FAMILY);
        let runs = build_ime_text_runs(
            &display,
            &single_line,
            self.marked.as_ref(),
            font,
            color,
            self.palette,
        );
        let cursor_utf8 = if single_line.is_empty() {
            0
        } else {
            floor_char_boundary(display.as_ref(), self.selected.end)
        };
        let shaped =
            window
                .text_system()
                .shape_line(display, px(type_scale::legacy::T12), &runs, None);
        let caret_x = bounds.left() + px(space::S2_5U) + shaped.x_for_index(cursor_utf8);
        let field = self.field;
        self.modal.update(cx, |m, _| match field {
            AfWorkflowInputField::CustomId => {
                m.id_bounds = Some(bounds);
                m.id_caret_x = Some(caret_x);
            }
            AfWorkflowInputField::PromptRef => {
                m.prompt_bounds = Some(bounds);
                m.prompt_caret_x = Some(caret_x);
            }
            AfWorkflowInputField::YamlRaw => {}
        });
        Some(shaped)
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_active && !self.read_only {
            let focus_handle = self.modal.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.modal.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let origin = gpui::point(
                    bounds.left() + px(space::S2_5U),
                    bounds.top() + px(space::S2U),
                );
                let _ = line.paint(origin, px(type_scale::LH_UI), window, cx);
                if self.is_active && self.modal_focused && !self.read_only {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        floor_char_boundary(line.text.as_ref(), self.selected.end)
                    };
                    let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(cx_pos, origin.y),
                            size(px(space::S0_5U), px(space::S4U)),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            });
        }
    }
}

struct AfYamlEditorHook {
    modal: Entity<AfWorkflowModal>,
    palette: &'static ThemePalette,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    modal_focused: bool,
    read_only: bool,
}

impl IntoElement for AfYamlEditorHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

struct YamlPrepaint {
    lines: Vec<gpui::ShapedLine>,
    line_numbers: Vec<gpui::ShapedLine>,
    caret_pos: Option<Point<Pixels>>,
}

impl gpui::Element for AfYamlEditorHook {
    type RequestLayoutState = ();
    type PrepaintState = YamlPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let line_count = self.text.split('\n').count().max(12);
        let height_px = (line_count as f32 * YAML_LINE_HEIGHT_PX + 20.0).max(240.0);
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(height_px).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let font = gpui::font(crate::theme::MONO_FONT_FAMILY);
        let color: gpui::Hsla = if self.read_only {
            rgb(self.palette.fg2).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let cursor_utf8 = floor_char_boundary(&self.text, self.selected.end);
        let mut shaped_lines = Vec::new();
        let mut shaped_numbers = Vec::new();
        let mut line_metrics = Vec::new();
        let mut caret_pos = None;
        let mut offset = 0usize;

        for (line_idx, raw_line) in self.text.split('\n').enumerate() {
            let line_start = offset;
            let line_end = line_start + raw_line.len();
            let clean_line = raw_line.trim_end_matches('\r').replace('\r', " ");
            let display: SharedString = if clean_line.is_empty() {
                " ".into()
            } else {
                clean_line.clone().into()
            };
            let local_marked = if clean_line.is_empty() {
                None
            } else {
                self.marked.as_ref().and_then(|m| {
                    let s = m.start.max(line_start);
                    let e = m.end.min(line_start + clean_line.len());
                    (e > s).then_some((s - line_start)..(e - line_start))
                })
            };
            let runs = build_yaml_highlighted_runs(
                &display,
                &clean_line,
                local_marked.as_ref(),
                font.clone(),
                color,
                self.palette,
            );
            let shaped = window.text_system().shape_line(
                display,
                px(type_scale::legacy::T11_5),
                &runs,
                None,
            );
            let num_text: SharedString = format!("{:02}", line_idx + 1).into();
            let num_runs = [TextRun {
                len: num_text.len(),
                font: font.clone(),
                color: rgb(self.palette.fg4).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            let num_shaped = window.text_system().shape_line(
                num_text,
                px(type_scale::legacy::T10_5),
                &num_runs,
                None,
            );
            if caret_pos.is_none() && cursor_utf8 >= line_start && cursor_utf8 <= line_end {
                let raw_col = (cursor_utf8 - line_start).min(clean_line.len());
                let col = floor_char_boundary(&clean_line, raw_col);
                let x = bounds.left()
                    + px(YAML_GUTTER_WIDTH_PX + YAML_TEXT_PAD_X_PX)
                    + shaped.x_for_index(col);
                let y =
                    bounds.top() + px(YAML_TOP_PAD_PX) + px(line_idx as f32 * YAML_LINE_HEIGHT_PX);
                caret_pos = Some(gpui::point(x, y));
            }
            line_metrics.push(YamlLineMetrics {
                byte_start: line_start,
                clean_len: clean_line.len(),
                shaped: shaped.clone(),
            });
            shaped_lines.push(shaped);
            shaped_numbers.push(num_shaped);
            offset = line_end + 1;
        }

        self.modal.update(cx, |m, _| {
            m.yaml_bounds = Some(bounds);
            m.yaml_caret_pos = caret_pos;
            m.yaml_lines = line_metrics;
        });

        YamlPrepaint {
            lines: shaped_lines,
            line_numbers: shaped_numbers,
            caret_pos,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_active && !self.read_only {
            let focus_handle = self.modal.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.modal.clone()),
                cx,
            );
        }
        window.paint_quad(gpui::fill(
            Bounds::new(
                gpui::point(bounds.left() + px(YAML_GUTTER_WIDTH_PX), bounds.top()),
                size(px(space::legacy::PX1), bounds.size.height),
            ),
            rgba(self.palette.line),
        ));
        let text_x = bounds.left() + px(YAML_GUTTER_WIDTH_PX + YAML_TEXT_PAD_X_PX);
        let gutter_right = bounds.left() + px(YAML_GUTTER_WIDTH_PX - space::S2U);
        for (idx, (line, num_line)) in prepaint
            .lines
            .iter()
            .zip(prepaint.line_numbers.iter())
            .enumerate()
        {
            let y = bounds.top() + px(YAML_TOP_PAD_PX) + px(idx as f32 * YAML_LINE_HEIGHT_PX);
            let num_x = (gutter_right - num_line.width).max(bounds.left() + px(space::S1U));
            let _ = num_line.paint(
                gpui::point(num_x, y + px(space::legacy::PX1)),
                px(YAML_LINE_HEIGHT_PX),
                window,
                cx,
            );
            let _ = line.paint(gpui::point(text_x, y), px(YAML_LINE_HEIGHT_PX), window, cx);
        }
        if self.is_active
            && self.modal_focused
            && !self.read_only
            && let Some(pos) = prepaint.caret_pos
        {
            window.paint_quad(gpui::fill(
                Bounds::new(pos, size(px(space::S0_5U), px(space::legacy::PX15))),
                rgb(self.palette.term_cursor),
            ));
        }
    }
}

fn push_text_run(runs: &mut Vec<TextRun>, len: usize, font: &gpui::Font, color: gpui::Hsla) {
    if len == 0 {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.color == color
        && last.background_color.is_none()
        && last.underline.is_none()
        && last.strikethrough.is_none()
    {
        last.len += len;
        return;
    }
    runs.push(TextRun {
        len,
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    });
}

fn is_yaml_number(word: &str) -> bool {
    let digits = word.strip_prefix('-').unwrap_or(word);
    if digits.is_empty() {
        return false;
    }
    let mut seen_dot = false;
    for b in digits.bytes() {
        if b == b'.' {
            if seen_dot {
                return false;
            }
            seen_dot = true;
        } else if !b.is_ascii_digit() {
            return false;
        }
    }
    digits.bytes().any(|b| b.is_ascii_digit())
}

fn tokenize_yaml_line(
    line: &str,
    font: &gpui::Font,
    base_color: gpui::Hsla,
    palette: &'static ThemePalette,
) -> Vec<TextRun> {
    if line.is_empty() {
        return Vec::new();
    }
    let key_color: gpui::Hsla = rgb(palette.running).into();
    let comment_color: gpui::Hsla = rgb(palette.fg4).into();
    let string_color: gpui::Hsla = rgb(palette.done).into();
    let number_bool_color: gpui::Hsla = rgb(palette.ember).into();
    let punct_color: gpui::Hsla = rgb(palette.fg3).into();

    let mut runs = Vec::new();
    let mut idx = 0usize;
    let bytes = line.as_bytes();

    while idx < line.len() {
        let ch = line[idx..].chars().next().unwrap_or(' ');
        if ch == ' ' || ch == '\t' || ch == '\r' {
            let start = idx;
            while idx < line.len() {
                let c = line[idx..].chars().next().unwrap_or('a');
                if c == ' ' || c == '\t' || c == '\r' {
                    idx += c.len_utf8();
                } else {
                    break;
                }
            }
            push_text_run(&mut runs, idx - start, font, base_color);
            continue;
        }

        if ch == '#'
            && (idx == 0
                || line[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(|p| p == ' ' || p == '\t'))
        {
            push_text_run(&mut runs, line.len() - idx, font, comment_color);
            break;
        }

        if ch == '\'' || ch == '"' {
            let quote = ch;
            let start = idx;
            idx += quote.len_utf8();
            while idx < line.len() {
                let c = line[idx..].chars().next().unwrap_or(quote);
                idx += c.len_utf8();
                if quote == '"' && c == '\\' && idx < line.len() {
                    let esc = line[idx..].chars().next().unwrap_or(' ');
                    idx += esc.len_utf8();
                    continue;
                }
                if c == quote {
                    if quote == '\'' && idx < line.len() && bytes[idx] == b'\'' {
                        idx += 1;
                        continue;
                    }
                    break;
                }
            }
            push_text_run(&mut runs, idx - start, font, string_color);
            continue;
        }

        if matches!(ch, '{' | '}' | '[' | ']' | ',' | ':') {
            let next_idx = idx + ch.len_utf8();
            push_text_run(&mut runs, next_idx - idx, font, punct_color);
            idx = next_idx;
            continue;
        }

        let start = idx;
        while idx < line.len() {
            let c = line[idx..].chars().next().unwrap_or(' ');
            if matches!(
                c,
                ' ' | '\t' | '\r' | '{' | '}' | '[' | ']' | ',' | '\'' | '"'
            ) {
                break;
            }
            if c == ':' {
                let after = idx + 1;
                if after == line.len()
                    || matches!(bytes[after], b' ' | b'\t' | b'\r' | b',' | b'}' | b']')
                {
                    break;
                }
            }
            idx += c.len_utf8();
        }
        let token = &line[start..idx];
        let is_mapping_key = idx < line.len()
            && bytes[idx] == b':'
            && (idx + 1 == line.len()
                || matches!(bytes[idx + 1], b' ' | b'\t' | b'\r' | b',' | b'}' | b']'));
        let color = if is_mapping_key {
            key_color
        } else if matches!(token, "true" | "false" | "null" | "~") || is_yaml_number(token) {
            number_bool_color
        } else {
            base_color
        };
        push_text_run(&mut runs, idx - start, font, color);
    }

    runs
}

fn layer_ime_over_runs(
    runs: Vec<TextRun>,
    marked: Range<usize>,
    palette: &'static ThemePalette,
) -> Vec<TextRun> {
    if marked.start >= marked.end {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut cursor = 0usize;
    for run in runs {
        if run.len == 0 {
            continue;
        }
        let run_start = cursor;
        let run_end = cursor + run.len;
        cursor = run_end;
        if run_end <= marked.start || run_start >= marked.end {
            out.push(run);
            continue;
        }
        if run_start < marked.start {
            out.push(TextRun {
                len: marked.start - run_start,
                font: run.font.clone(),
                color: run.color,
                background_color: run.background_color,
                underline: run.underline,
                strikethrough: run.strikethrough,
            });
        }
        let ov_start = run_start.max(marked.start);
        let ov_end = run_end.min(marked.end);
        if ov_end > ov_start {
            out.push(TextRun {
                len: ov_end - ov_start,
                font: run.font.clone(),
                color: rgb(palette.fg).into(),
                background_color: Some(rgba(palette.ime_bg).into()),
                underline: Some(UnderlineStyle {
                    color: Some(rgb(palette.term_cursor).into()),
                    thickness: px(border::THICK),
                    wavy: false,
                }),
                strikethrough: run.strikethrough,
            });
        }
        if marked.end < run_end {
            out.push(TextRun {
                len: run_end - marked.end,
                font: run.font,
                color: run.color,
                background_color: run.background_color,
                underline: run.underline,
                strikethrough: run.strikethrough,
            });
        }
    }
    out
}

pub fn build_yaml_highlighted_runs(
    display: &str,
    raw_line: &str,
    marked: Option<&Range<usize>>,
    font: gpui::Font,
    base_color: gpui::Hsla,
    palette: &'static ThemePalette,
) -> Vec<TextRun> {
    if display.is_empty() {
        return Vec::new();
    }
    if raw_line.trim_end_matches('\r').is_empty() {
        return vec![TextRun {
            len: display.len(),
            font,
            color: base_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
    }
    let runs = tokenize_yaml_line(display, &font, base_color, palette);
    if let Some(marked) = marked {
        let m_start = floor_char_boundary(display, marked.start);
        let m_end = floor_char_boundary(display, marked.end).max(m_start);
        return layer_ime_over_runs(runs, m_start..m_end, palette);
    }
    runs
}

fn build_ime_text_runs(
    display: &SharedString,
    raw_text: &str,
    marked: Option<&Range<usize>>,
    font: gpui::Font,
    color: gpui::Hsla,
    palette: &'static ThemePalette,
) -> Vec<TextRun> {
    let display_str: &str = display.as_ref();
    if display_str.is_empty() {
        return Vec::new();
    }
    let base = vec![TextRun {
        len: display_str.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    if !raw_text.trim_end_matches('\r').is_empty()
        && let Some(marked) = marked
    {
        let m_start = floor_char_boundary(display_str, marked.start);
        let m_end = floor_char_boundary(display_str, marked.end).max(m_start);
        return layer_ime_over_runs(base, m_start..m_end, palette);
    }
    base
}

impl Render for AfWorkflowModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_focused = self.focus_handle.is_focused(window);
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && !self.state.busy && window.is_window_active(),
            cx,
        );
        let (action_bg, action_fg) = primary_action_style(palette, !self.state.busy);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_close_header = self.callbacks.on_close.clone();
        let on_close_footer = self.callbacks.on_close.clone();
        let on_refresh = self.callbacks.on_refresh.clone();
        let on_install_kit = self.callbacks.on_install_kit.clone();
        let project_id_for_kit = self.state.project_id.clone();

        let header = render_fixed_row_between()
            .child(
                render_fill_row()
                    .child(render_body_title_bold(palette).child("작업 흐름 편집"))
                    .when(!self.state.project_name.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .max_w(px(dim::legacy::D240))
                                .truncate()
                                .px(px(space::legacy::PX7))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::PILL))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.fg2))
                                .child(self.state.project_name.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .id("af-wf-refresh")
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.state.project_id.is_empty() {
                                    this.state.loading = true;
                                    on_refresh(
                                        this.state.connection,
                                        this.state.project_id.clone(),
                                    );
                                    cx.notify();
                                }
                            }))
                            .child(if self.state.loading {
                                "불러오는 중…"
                            } else {
                                "새로고침"
                            }),
                    )
                    .child(
                        div()
                            .id("af-wf-close")
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_close_header())
                            .child("✕"),
                    ),
            );

        let mut body_col = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .py(px(space::S2U));

        body_col = body_col.child(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX7))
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
                        .min_w(px(dim::legacy::D140))
                        .max_w_full()
                        .flex_1()
                        .text_size(px(type_scale::legacy::T11_5))
                        .text_color(rgb(palette.fg2))
                        .child(ACTIVE_RUN_IMMUTABILITY_NOTICE_KO),
                )
                .when(self.state.has_live_runs, |d| {
                    d.child(status_pill(
                        palette,
                        "●",
                        format!("실행 중 {}건", self.state.active_run_count.max(1)),
                        StatusTone::Running,
                    ))
                }),
        );

        let needs_custom_kit_upgrade =
            !self.state.loading && !self.state.kit.supports_custom_workflows;
        let current_draft_is_report = !self.state.selected_is_builtin
            && self.state.parsed_graph.as_ref().is_some_and(|g| {
                g.nodes.iter().any(|n| {
                    n.kind == AfStageKind::Done && n.disposition.as_deref() == Some("report")
                })
            });
        let needs_report_kit_upgrade = !self.state.loading
            && self.state.kit.supports_custom_workflows
            && !self.state.kit.supports_custom_report_workflows
            && (self.state.customs.iter().any(|item| {
                item.disposition == Some(desk_protocol::AfCompositionDisposition::Report)
            }) || current_draft_is_report);
        if needs_custom_kit_upgrade || needs_report_kit_upgrade {
            let kit_banner_text = if needs_custom_kit_upgrade {
                "이 프로젝트의 작업 엔진이 구버전이라 사용자 정의 흐름 실행 전 업데이트가 필요합니다."
            } else {
                "이 프로젝트의 작업 엔진이 구버전(afdesk/12 미지원)이라 사용자 정의 보고서 흐름 실행 전 업데이트가 필요합니다."
            };
            body_col = body_col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(palette.tint_bg(palette.needs))
                    .border_1()
                    .border_color(palette.tint_border(palette.needs))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.needs))
                            .child(kit_banner_text),
                    )
                    .child(
                        div()
                            .id("af-wf-upgrade-kit")
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                if !project_id_for_kit.is_empty() {
                                    on_install_kit(project_id_for_kit.clone());
                                }
                            })
                            .child("프로젝트 엔진 업데이트"),
                    ),
            );
        }

        let mut clone_bar = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child("기본 템플릿에서 복제:"),
            );
        let clone_templates: Vec<(String, String)> = if self.state.builtins.is_empty() {
            ["core-stage1", "bugfix", "refactor"]
                .iter()
                .map(|id| ((*id).to_string(), builtin_flow_label_ko(id)))
                .collect()
        } else {
            self.state
                .builtins
                .iter()
                .filter(|b| b.cloneable)
                .map(|b| (b.id.clone(), builtin_flow_label_ko(&b.id)))
                .collect()
        };
        for (idx, (tpl_id, tpl_label)) in clone_templates.into_iter().enumerate() {
            let tpl = tpl_id;
            clone_bar = clone_bar.child(
                div()
                    .id(("af-wf-clone", idx))
                    .px(px(space::legacy::PX9))
                    .py(px(space::S1U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.clone_builtin_template(&tpl);
                        cx.notify();
                    }))
                    .child(format!("+ {tpl_label}")),
            );
        }
        body_col = body_col.child(clone_bar);

        let mut selector_col = div()
            .w_full()
            .flex_shrink_0()
            .p(px(space::S2_5U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S2U));

        let mut builtin_row = render_wrap_row_tight().child(
            div()
                .text_size(px(type_scale::legacy::T10_5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child("내장 흐름 (읽기 전용)"),
        );
        if self.state.selected_is_builtin
            && let Some(cur_builtin) = self.state.selected_id.clone()
        {
            builtin_row = builtin_row.child(
                div()
                    .id("af-wf-clone-current-builtin")
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s3))
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::legacy::T10_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.clone_builtin_template(&cur_builtin);
                        cx.notify();
                    }))
                    .child("이 흐름 복제"),
            );
        }
        let stage_models_available = self.state.stage_models_available();
        for (idx, item) in self.state.builtins.iter().cloned().enumerate() {
            let active = self.state.selected_is_builtin
                && self.state.selected_id.as_deref() == Some(item.id.as_str());
            let model_badge = stage_models_available
                .then(|| {
                    lookup_workflow_default(&self.state.workflow_defaults, &item.selector).and_then(
                        |d| {
                            d.badge_label_with_providers_ko(
                                &self.state.registry,
                                &self.state.picker_providers,
                            )
                        },
                    )
                })
                .flatten();
            let label = match model_badge {
                Some(badge) => format!("{} · {badge}", item.label),
                None => item.label.clone(),
            };
            builtin_row = builtin_row.child(
                div()
                    .id(("af-wf-builtin-item", idx))
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3_5))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.load_composition_item(&item);
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        selector_col = selector_col.child(builtin_row);

        let mut custom_row = render_wrap_row_tight().child(
            div()
                .text_size(px(type_scale::legacy::T10_5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child("이 저장소의 흐름"),
        );
        if self.state.customs.is_empty() {
            custom_row = custom_row.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("아직 저장된 사용자 정의 흐름이 없습니다. 위에서 기본 템플릿을 복제해 시작하세요."),
            );
        } else {
            for (idx, item) in self.state.customs.iter().cloned().enumerate() {
                let active = !self.state.selected_is_builtin
                    && !self.state.selected_is_new_draft
                    && self.state.selected_id.as_deref() == Some(item.id.as_str());
                let badge = if item.valid { "✓" } else { "!" };
                let model_badge = stage_models_available
                    .then(|| {
                        lookup_workflow_default(&self.state.workflow_defaults, &item.selector)
                            .and_then(|d| {
                                d.badge_label_with_providers_ko(
                                    &self.state.registry,
                                    &self.state.picker_providers,
                                )
                            })
                    })
                    .flatten();
                let label = match model_badge {
                    Some(mb) => format!("{} {badge} · {mb}", item.id),
                    None => format!("{} {badge}", item.id),
                };
                custom_row = custom_row.child(
                    div()
                        .id(("af-wf-custom-item", idx))
                        .px(px(space::S2U))
                        .py(px(space::legacy::PX3_5))
                        .rounded(px(radius::PILL))
                        .bg(if active {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .border_1()
                        .border_color(if active {
                            palette.active_border()
                        } else if !item.valid {
                            danger_border
                        } else {
                            rgba(palette.line)
                        })
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(if !item.valid {
                            danger_fg
                        } else if active {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.load_composition_item(&item);
                            cx.notify();
                        }))
                        .child(label),
                );
            }
        }
        selector_col = selector_col.child(custom_row);
        body_col = body_col.child(selector_col);

        let id_active = self.state.active_field == AfWorkflowInputField::CustomId;
        let tab_stages_active = self.state.active_tab == AfWorkflowTab::Stages;
        let tab_yaml_active = self.state.active_tab == AfWorkflowTab::YamlRaw;

        body_col = body_col.child(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .id("af-wf-tab-stages")
                                .flex_shrink_0()
                                .px(px(space::S3U))
                                .py(px(space::legacy::PX5))
                                .rounded(px(radius::MD))
                                .bg(if tab_stages_active {
                                    rgb(palette.s3)
                                } else {
                                    rgb(palette.s2)
                                })
                                .border_1()
                                .border_color(if tab_stages_active {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line)
                                })
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if tab_stages_active {
                                    rgb(palette.fg)
                                } else {
                                    rgb(palette.fg3)
                                })
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.switch_tab(AfWorkflowTab::Stages);
                                    cx.notify();
                                }))
                                .child("단계 구성"),
                        )
                        .child(
                            div()
                                .id("af-wf-tab-yaml")
                                .flex_shrink_0()
                                .px(px(space::S3U))
                                .py(px(space::legacy::PX5))
                                .rounded(px(radius::MD))
                                .bg(if tab_yaml_active {
                                    rgb(palette.s3)
                                } else {
                                    rgb(palette.s2)
                                })
                                .border_1()
                                .border_color(if tab_yaml_active {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line)
                                })
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if tab_yaml_active {
                                    rgb(palette.fg)
                                } else {
                                    rgb(palette.fg3)
                                })
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.switch_tab(AfWorkflowTab::YamlRaw);
                                    cx.notify();
                                }))
                                .child("YAML 원문"),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .whitespace_nowrap()
                                .child("흐름 이름"),
                        )
                        .child(
                            div()
                                .id("af-wf-id-input")
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(
                                    if id_active && is_focused && !self.state.selected_is_builtin {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line2)
                                    },
                                )
                                .cursor_text()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.switch_field(
                                            AfWorkflowInputField::CustomId,
                                            window,
                                            cx,
                                        );
                                    }),
                                )
                                .child(AfSingleLineInputHook {
                                    modal: cx.entity(),
                                    field: AfWorkflowInputField::CustomId,
                                    palette,
                                    placeholder: "예: two-phase",
                                    text: self.state.custom_id_composer.text().to_string(),
                                    selected: self.state.custom_id_composer.selected_range(),
                                    marked: self.state.custom_id_composer.marked_range(),
                                    is_active: id_active,
                                    modal_focused: caret_visible,
                                    read_only: self.state.selected_is_builtin,
                                }),
                        ),
                ),
        );

        if let Some(conflict_msg) = &self.state.conflict_notice_ko {
            body_col = body_col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(palette.tint_bg(palette.needs))
                    .border_1()
                    .border_color(palette.tint_border(palette.needs))
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.needs))
                    .child(conflict_msg.clone()),
            );
        }

        if let Some(err_msg) = &self.state.error_notice_ko {
            let findings: Vec<AfCompositionFinding> = self
                .state
                .check_result
                .as_ref()
                .map(|c| c.errors.clone())
                .unwrap_or_default();
            let mut banner = div()
                .w_full()
                .flex_shrink_0()
                .p(px(space::S2_5U))
                .rounded(px(radius::MD))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(danger_fg)
                        .child(err_msg.clone()),
                );
            for (fidx, finding) in findings.iter().take(4).enumerate() {
                if let Some(cycle) = &finding.cycle
                    && !cycle.is_empty()
                {
                    let target_stage = cycle[0].clone();
                    let cycle_text = cycle.join(" → ");
                    banner = banner.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .px(px(space::legacy::PX7))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::PILL))
                                    .bg(rgb(palette.s2))
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .text_color(rgb(palette.fg))
                                    .child(cycle_text),
                            )
                            .when(!self.state.selected_is_builtin, |d| {
                                d.child(
                                    div()
                                        .id(("af-wf-fix-collector", fidx))
                                        .px(px(space::S2U))
                                        .py(px(space::legacy::PX2_5))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s3))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::legacy::T10_5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.enable_collector_by_name(&target_stage);
                                            cx.notify();
                                        }))
                                        .child("반복 허용 켜기"),
                                )
                            }),
                    );
                }
            }
            body_col = body_col.child(banner);
        }

        if let Some(status_msg) = &self.state.status_notice_ko {
            body_col = body_col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg))
                    .child(status_msg.clone()),
            );
        }

        if tab_stages_active {
            body_col =
                body_col.child(self.render_stages_tab(palette, is_focused, caret_visible, cx));
        } else {
            let yaml_active = self.state.active_field == AfWorkflowInputField::YamlRaw;
            let yaml_text = self.state.yaml_composer.text();
            let yaml_line_count = yaml_text.split('\n').count().max(1);
            let file_id = if !self.state.selected_is_builtin
                && !self.state.custom_id_composer.text().trim().is_empty()
            {
                self.state.custom_id_composer.text().trim().to_string()
            } else {
                self.state
                    .selected_id
                    .clone()
                    .unwrap_or_else(|| "workflow".to_string())
            };
            let rel_path_badge = self.state.selected_rel_path.clone();

            let yaml_header = div()
                .w_full()
                .min_w_0()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX7))
                .bg(rgb(palette.s2))
                .border_b_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w(px(dim::legacy::D180))
                        .max_w_full()
                        .flex_1()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .when_some(self.layout_probe.clone(), |el, probe| {
                            el.on_children_prepainted(move |children, _, _| {
                                if let Ok(mut map) = probe.lock()
                                    && let Some(&first) = children.first()
                                {
                                    map.insert("af-yaml-header-id", first);
                                    for b in children {
                                        let w = f32::from(b.size.width);
                                        let h = f32::from(b.size.height);
                                        if w < 28.0 && h > 44.0 {
                                            map.insert("af-yaml-crushed", b);
                                        }
                                    }
                                }
                            })
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .max_w_full()
                                .truncate()
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(format!("{file_id}.yaml")),
                        )
                        .child(status_pill(
                            palette,
                            "•",
                            if self.state.selected_is_builtin {
                                "읽기 전용"
                            } else {
                                "편집 가능"
                            },
                            if self.state.selected_is_builtin {
                                StatusTone::Idle
                            } else {
                                StatusTone::Done
                            },
                        ))
                        .when(self.state.selected_is_builtin, |d| {
                            let clone_id = self
                                .state
                                .selected_id
                                .clone()
                                .unwrap_or_else(|| "core-stage1".to_string());
                            d.child(
                                div()
                                    .id("af-wf-yaml-clone-builtin")
                                    .flex_shrink_0()
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s3))
                                    .hover(|s| s.bg(rgb(palette.s2)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.clone_builtin_template(&clone_id);
                                        cx.notify();
                                    }))
                                    .child("이 흐름 복제"),
                            )
                        })
                        .when_some(rel_path_badge, |d, rel_path| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .max_w(px(dim::legacy::D220))
                                    .truncate()
                                    .px(px(space::S1_5U))
                                    .py(px(space::legacy::PX1_5))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.sunk))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .font_family(crate::theme::MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(rel_path),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(space::legacy::PX7))
                        .py(px(space::legacy::PX1_5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(palette.fg3))
                        .whitespace_nowrap()
                        .child(format!("{yaml_line_count}줄")),
                );

            body_col = body_col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .when_some(self.state.yaml_parse_error.clone(), |d, parse_err| {
                        d.child(
                            div()
                                .p(px(space::S2U))
                                .rounded(px(radius::MD))
                                .bg(danger_bg)
                                .border_1()
                                .border_color(danger_border)
                                .text_size(px(type_scale::XS2))
                                .text_color(danger_fg)
                                .child(parse_err),
                        )
                    })
                    .child(
                        div()
                            .w_full()
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(
                                if yaml_active && is_focused && !self.state.selected_is_builtin {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line2)
                                },
                            )
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(yaml_header)
                            .child(
                                div()
                                    .id("af-wf-yaml-editor")
                                    .w_full()
                                    .overflow_hidden()
                                    .cursor_text()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev, window, cx| {
                                            this.handle_yaml_mouse_down(ev, window, cx);
                                        }),
                                    )
                                    .child(AfYamlEditorHook {
                                        modal: cx.entity(),
                                        palette,
                                        text: self.state.yaml_composer.text().to_string(),
                                        selected: self.state.yaml_composer.selected_range(),
                                        marked: self.state.yaml_composer.marked_range(),
                                        is_active: yaml_active,
                                        modal_focused: caret_visible,
                                        read_only: self.state.selected_is_builtin,
                                    }),
                            ),
                    ),
            );
        }

        if let Some(raw_diag) = &self.state.raw_diagnostic_detail {
            let diag_open = self.state.diagnostics_open;
            let mut diag_box = div()
                .w_full()
                .flex_shrink_0()
                .p(px(space::S2_5U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .id("af-wf-diag-toggle")
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.diagnostics_open = !this.state.diagnostics_open;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg2))
                                .child("문제 해결 정보"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(if diag_open {
                                    "접기 ▾"
                                } else {
                                    "펼치기 ▸"
                                }),
                        ),
                );
            if diag_open {
                diag_box = diag_box.child(
                    div()
                        .w_full()
                        .p(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.sunk))
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(palette.fg3))
                        .child(raw_diag.clone()),
                );
            }
            body_col = body_col.child(diag_box);
        }

        let scroll = crate::ui_components::render_block_scroll_viewport(
            "af-workflow-modal-scroll",
            &self.body_scroll,
            body_col,
        );

        let has_v12_block = self.state.check_result.as_ref().is_some_and(|c| {
            c.errors
                .iter()
                .any(|f| finding_blocks_custom_start(&f.code))
        }) || parse_v2_composition_yaml(self.state.yaml_composer.text())
            .ok()
            .is_some_and(|draft| stage1_has_reserved_core_kind(&draft));
        let can_save = !self.state.selected_is_builtin && !self.state.busy && !has_v12_block;
        let can_delete = !self.state.selected_is_builtin
            && !self.state.selected_is_new_draft
            && !self.state.busy;

        let footer = div()
            .flex_shrink_0()
            .pt(px(space::S2U))
            .border_t_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .when(can_delete, |d| {
                        d.child(
                            div()
                                .id("af-wf-delete-btn")
                                .flex_shrink_0()
                                .px(px(space::legacy::PX11))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::MD))
                                .bg(danger_bg)
                                .border_1()
                                .border_color(danger_border)
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(danger_fg)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_delete(cx);
                                }))
                                .child("삭제"),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("af-wf-cancel-btn")
                            .flex_shrink_0()
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_close_footer())
                            .child("닫기"),
                    )
                    .child(
                        div()
                            .id("af-wf-check-btn")
                            .flex_shrink_0()
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_check(cx);
                            }))
                            .child(if self.state.busy {
                                "처리 중…"
                            } else {
                                "검사"
                            }),
                    )
                    .child(
                        div()
                            .id("af-wf-save-btn")
                            .flex_shrink_0()
                            .px(px(space::S3_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(if can_save { action_bg } else { rgb(palette.s2) })
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if can_save {
                                action_fg
                            } else {
                                rgb(palette.fg3)
                            })
                            .whitespace_nowrap()
                            .when(can_save, |d| {
                                d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_save(cx);
                                }))
                            })
                            .child("저장"),
                    ),
            );

        div()
            .id("af-workflow-modal")
            .relative()
            .key_context("AfWorkflowModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D720))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(space::legacy::PX18))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(header)
            .child(scroll)
            .child(footer)
    }
}

fn empty_af_models_notice_ko(
    registry: &ProviderRegistry,
    providers: &[PickerProvider],
    provider_id: &str,
) -> String {
    let target = normalize_af_provider_id(registry, provider_id);
    if let Some(found) = providers.iter().find(|p| {
        p.id.eq_ignore_ascii_case(provider_id.trim())
            || (target.is_some() && normalize_af_provider_id(registry, &p.id) == target)
    }) {
        if found.discovery_status.as_deref() == Some("pending") {
            return "모델 목록을 불러오는 중...".to_string();
        }
        if let Some(err) = &found.discovery_error {
            return err.clone();
        }
    }
    "CLI 모델 목록이 아직 로드되지 않았습니다. '모델 새로고침'을 눌러 주세요.".to_string()
}

fn collect_af_provider_chips(
    registry: &ProviderRegistry,
    providers: &[PickerProvider],
    extra_selected: Option<&str>,
) -> Vec<(String, String)> {
    let mut chips: Vec<(String, String)> = if !providers.is_empty() {
        providers
            .iter()
            .map(|p| {
                let label = af_provider_display_name(registry, &p.id, providers);
                (p.id.clone(), label)
            })
            .collect()
    } else {
        registry
            .ids()
            .into_iter()
            .map(|id| {
                (
                    id.to_string(),
                    af_provider_display_name(registry, id, providers),
                )
            })
            .collect()
    };
    if let Some(sel) = extra_selected.and_then(|s| normalize_af_provider_id(registry, s))
        && !chips
            .iter()
            .any(|(id, _)| normalize_af_provider_id(registry, id).as_deref() == Some(sel.as_str()))
    {
        let label = af_provider_display_name(registry, &sel, providers);
        chips.push((sel, label));
    }
    chips
}

impl AfWorkflowModal {
    fn render_step_model_section(
        &self,
        sel_id: String,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let step_override = self.state.step_override(&sel_id).cloned();
        let has_override = step_override.as_ref().is_some_and(|ov| !ov.is_empty());
        let eff_step = self.state.effective_step_model(&sel_id);
        let eff_provider = self.state.effective_step_provider_id(&sel_id);
        let available_models = self.state.available_step_models(&sel_id);
        let available_efforts = self.state.available_step_efforts(&sel_id);
        let provider_chips = collect_af_provider_chips(
            &self.state.registry,
            &self.state.picker_providers,
            step_override.as_ref().and_then(|ov| ov.provider.as_deref()),
        );
        let on_refresh_models = Arc::clone(&self.callbacks.on_refresh_models);
        let refresh_provider = eff_provider.clone();
        let (step_save_bg, step_save_fg) = primary_action_style(palette, !self.state.busy);

        let mut section = div()
            .id("af-step-model-section")
            .w_full()
            .pt(px(space::S1_5U))
            .border_t_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child("단계별 모델 (이 단계만 재정의)"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .when(self.state.model_default_dirty, |d| {
                                d.child(
                                    div()
                                        .id("af-step-save-model-default")
                                        .px(px(space::S2U))
                                        .py(px(space::legacy::PX3))
                                        .rounded(px(radius::SM))
                                        .bg(step_save_bg)
                                        .text_size(px(type_scale::legacy::T10_5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(step_save_fg)
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trigger_save_model_default(cx);
                                        }))
                                        .child("이 흐름만 저장"),
                                )
                            })
                            .child(
                                div()
                                    .id("af-step-refresh-models")
                                    .px(px(space::S2U))
                                    .py(px(space::legacy::PX3))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.sunk))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        on_refresh_models(refresh_provider.clone());
                                    })
                                    .child("새로고침"),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg3))
                    .child(format!(
                        "이 단계({sel_id})에만 다른 모델을 지정합니다. 다른 단계는 바꾸지 않으며 '이 흐름만 저장'으로 저장됩니다."
                    )),
            );

        let step_for_reset = sel_id.clone();
        let mut prov_row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(space::legacy::PX5))
            .child(
                div()
                    .id("af-step-model-follow-wf")
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3_5))
                    .rounded(px(radius::SM))
                    .bg(if !has_override {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.sunk)
                    })
                    .border_1()
                    .border_color(if !has_override {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(if !has_override {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.clear_step_override(&step_for_reset);
                        cx.notify();
                    }))
                    .child("워크플로우 기본값 따름"),
            );

        for (pidx, (pid, plabel)) in provider_chips.into_iter().enumerate() {
            let active = has_override
                && step_override
                    .as_ref()
                    .and_then(|ov| ov.provider.as_deref())
                    .and_then(|p| normalize_af_provider_id(&self.state.registry, p))
                    == normalize_af_provider_id(&self.state.registry, &pid);
            let step_for_prov = sel_id.clone();
            let next_pid = pid.clone();
            prov_row = prov_row.child(
                div()
                    .id(("af-step-provider-chip", pidx))
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3_5))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.sunk)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state
                            .select_step_provider(&step_for_prov, Some(&next_pid));
                        cx.notify();
                    }))
                    .child(plabel),
            );
        }
        section = section.child(prov_row);

        let selected_step_model = step_override.as_ref().and_then(|ov| ov.model.as_deref());
        let has_custom_step_model = selected_step_model.is_some_and(|mid| {
            !available_models
                .iter()
                .any(|m| m.id == mid || m.resolved_id.as_deref() == Some(mid))
        });

        let mut model_row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(space::legacy::PX5));
        if available_models.is_empty() && !has_custom_step_model {
            model_row = model_row.child(
                div()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg3))
                    .child(empty_af_models_notice_ko(
                        &self.state.registry,
                        &self.state.picker_providers,
                        &eff_provider,
                    )),
            );
        } else {
            let step_for_model_none = sel_id.clone();
            model_row = model_row.child(
                div()
                    .id("af-step-model-default")
                    .px(px(space::S2U))
                    .py(px(space::legacy::PX3_5))
                    .rounded(px(radius::SM))
                    .bg(if selected_step_model.is_none() {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.sunk)
                    })
                    .border_1()
                    .border_color(if selected_step_model.is_none() {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(if selected_step_model.is_none() {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.select_step_model(&step_for_model_none, None);
                        cx.notify();
                    }))
                    .child("기본값 따름"),
            );
            if has_custom_step_model && let Some(custom_id) = selected_step_model {
                model_row = model_row.child(
                    div()
                        .id("af-step-model-custom")
                        .px(px(space::S2U))
                        .py(px(space::legacy::PX3_5))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s3))
                        .border_1()
                        .border_color(palette.active_border())
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(palette.fg))
                        .child(custom_id.to_string()),
                );
            }
            for (midx, model_opt) in available_models.into_iter().enumerate() {
                let active = selected_step_model == Some(model_opt.id.as_str());
                let step_for_m = sel_id.clone();
                let next_mid = model_opt.id.clone();
                model_row = model_row.child(
                    div()
                        .id(("af-step-model-chip", midx))
                        .px(px(space::S2U))
                        .py(px(space::legacy::PX3_5))
                        .rounded(px(radius::SM))
                        .bg(if active {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.sunk)
                        })
                        .border_1()
                        .border_color(if active {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(if active {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state
                                .select_step_model(&step_for_m, Some(next_mid.clone()));
                            cx.notify();
                        }))
                        .child(model_opt.label),
                );
            }
        }
        section = section.child(model_row);

        if !available_efforts.is_empty() {
            let active_effort = eff_step.effort.as_deref();
            let mut effort_row = div()
                .id("af-step-effort-row")
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(space::legacy::PX5));
            for (eidx, eff) in available_efforts.into_iter().enumerate() {
                let active = active_effort == Some(eff.as_str());
                let step_for_eff = sel_id.clone();
                let eff_val = eff.clone();
                effort_row = effort_row.child(
                    div()
                        .id(("af-step-effort-chip", eidx))
                        .px(px(space::S2U))
                        .py(px(space::legacy::PX3_5))
                        .rounded(px(radius::SM))
                        .bg(if active {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.sunk)
                        })
                        .border_1()
                        .border_color(if active {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(if active {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state
                                .select_step_effort(&step_for_eff, Some(eff_val.clone()));
                            cx.notify();
                        }))
                        .child(effort_label_ko(&eff)),
                );
            }
            section = section.child(effort_row);
        }

        section
    }

    fn render_stages_tab(
        &self,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (danger_fg, danger_bg, _) = danger_pill_colors(palette);
        let mut container = render_fixed_column_md();

        if let Some(graph) = &self.state.parsed_graph {
            let mut list = div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(space::S0_5U));
            let node_count = graph.nodes.len();
            for (idx, node) in graph.nodes.iter().enumerate() {
                let selected = idx == self.state.selected_stage_idx;
                let routes_summary = graph
                    .routes_for(&node.id)
                    .iter()
                    .map(|r| {
                        format!(
                            "{} → {}",
                            format_route_key_ko(&r.key),
                            format_route_target_ko(&r.target)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");

                let mut row = div()
                    .id(("af-stage-row", idx))
                    .w_full()
                    .p(px(space::legacy::PX9))
                    .rounded(px(radius::LG))
                    .bg(if selected {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.sunk)
                    })
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.selected_stage_idx = idx;
                        this.state.sync_prompt_ref_from_selected();
                        cx.notify();
                    }))
                    .child(
                        render_fill_column_dense()
                            .child(
                                render_wrap_row_tight_clamped()
                                    .when_some(self.layout_probe.clone(), |el, probe| {
                                        el.on_children_prepainted(move |children, _, _| {
                                            const TITLE_KEYS: [&str; 6] = [
                                                "af-stage-title-0",
                                                "af-stage-title-1",
                                                "af-stage-title-2",
                                                "af-stage-title-3",
                                                "af-stage-title-4",
                                                "af-stage-title-5",
                                            ];
                                            if let Ok(mut map) = probe.lock() {
                                                if let (Some(&key), Some(&first)) =
                                                    (TITLE_KEYS.get(idx), children.first())
                                                {
                                                    map.insert(key, first);
                                                }
                                                for b in children {
                                                    let w = f32::from(b.size.width);
                                                    let h = f32::from(b.size.height);
                                                    if w < 28.0 && h > 44.0 {
                                                        map.insert("af-stage-crushed", b);
                                                    }
                                                }
                                            }
                                        })
                                    })
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .max_w_full()
                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                            .text_size(px(type_scale::legacy::T12))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(format!("{}. {}", idx + 1, node.id)),
                                    )
                                    .child(status_pill(
                                        palette,
                                        "•",
                                        node.display_kind_ko(),
                                        StatusTone::Idle,
                                    ))
                                    .when(node.collector, |d| {
                                        let label = match &node.rounds_max {
                                            Some(rm) => format!("반복 허용 · {}", rm.label_ko()),
                                            None => "반복 허용".to_string(),
                                        };
                                        d.child(status_pill(
                                            palette,
                                            "↻",
                                            label,
                                            StatusTone::Running,
                                        ))
                                    })
                                    .when_some(node.min_approvals, |d, min_app| {
                                        d.child(status_pill(
                                            palette,
                                            "✓",
                                            format!("최소 승인 {min_app}명"),
                                            StatusTone::Done,
                                        ))
                                    })
                                    .when(
                                        node.kind == AfStageKind::Review
                                            && self.state.parallel_review_available(),
                                        |d| {
                                            if let Some(summary) =
                                                self.state.review.stage_summary_ko()
                                            {
                                                d.child(
                                                    div()
                                                        .id("af-review-stage-summary")
                                                        .flex_shrink_0()
                                                        .child(status_pill(
                                                            palette,
                                                            "•",
                                                            summary,
                                                            StatusTone::Idle,
                                                        )),
                                                )
                                            } else {
                                                d
                                            }
                                        },
                                    )
                                    .when(self.state.stage_models_available(), |d| {
                                        d.child({
                                            let eff = self.state.effective_step_model(&node.id);
                                            let saved_eff =
                                                self.state.saved_effective_step_model(&node.id);
                                            let is_unsaved_change = eff != saved_eff;
                                            let eff_badge = AfWorkflowModelDefault {
                                                provider: eff.provider,
                                                model: eff.model,
                                                effort: eff.effort,
                                                steps: HashMap::new(),
                                            }
                                            .summary_label_with_providers_ko(
                                                &self.state.registry,
                                                &self.state.picker_providers,
                                            );
                                            let (pill_label, pill_tone) = if is_unsaved_change {
                                                let preview = match (eff.inherited, eff_badge) {
                                                    (false, Some(label)) => {
                                                        format!("저장 전 · 개별 · {label}")
                                                    }
                                                    (false, None) => {
                                                        "저장 전 · 개별 모델".to_string()
                                                    }
                                                    (true, Some(label)) => {
                                                        format!("저장 전 · 기본값 · {label}")
                                                    }
                                                    (true, None) => {
                                                        "저장 전 · 기본값 따름".to_string()
                                                    }
                                                };
                                                (preview, StatusTone::Needs)
                                            } else {
                                                match (eff.inherited, eff_badge) {
                                                    (false, Some(label)) => (
                                                        format!("개별 · {label}"),
                                                        StatusTone::Running,
                                                    ),
                                                    (false, None) => (
                                                        "개별 모델".to_string(),
                                                        StatusTone::Running,
                                                    ),
                                                    (true, Some(label)) => (
                                                        format!("기본값 · {label}"),
                                                        StatusTone::Done,
                                                    ),
                                                    (true, None) => (
                                                        "기본값 따름".to_string(),
                                                        StatusTone::Idle,
                                                    ),
                                                }
                                            };
                                            status_pill(palette, "•", pill_label, pill_tone)
                                        })
                                    }),
                            )
                            .when(!routes_summary.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child(routes_summary),
                                )
                            }),
                    );

                if !self.state.selected_is_builtin {
                    let can_up = idx > 0;
                    let can_down = idx + 1 < node_count;
                    let mut actions_row = div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1U));
                    actions_row = actions_row
                        .child(
                            div()
                                .id(("af-stage-up", idx))
                                .px(px(space::S1_5U))
                                .py(px(space::legacy::PX3))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(if can_up {
                                    rgb(palette.fg2)
                                } else {
                                    rgb(palette.fg4)
                                })
                                .when(can_up, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.state.move_stage(idx, -1);
                                            cx.notify();
                                        }))
                                })
                                .child("↑"),
                        )
                        .child(
                            div()
                                .id(("af-stage-down", idx))
                                .px(px(space::S1_5U))
                                .py(px(space::legacy::PX3))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(if can_down {
                                    rgb(palette.fg2)
                                } else {
                                    rgb(palette.fg4)
                                })
                                .when(can_down, |d| {
                                    d.cursor_pointer()
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.state.move_stage(idx, 1);
                                            cx.notify();
                                        }))
                                })
                                .child("↓"),
                        );
                    if node_count > 1 {
                        actions_row = actions_row.child(
                            div()
                                .id(("af-stage-del", idx))
                                .px(px(space::legacy::PX7))
                                .py(px(space::legacy::PX3))
                                .rounded(px(radius::SM))
                                .bg(danger_bg)
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(danger_fg)
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.state.remove_selected_stage(idx);
                                    cx.notify();
                                }))
                                .child("삭제"),
                        );
                    }
                    row = row.child(actions_row);
                }
                list = list.child(row);
                if idx + 1 < node_count {
                    list = list.child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .py(px(space::legacy::PX1))
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg4))
                            .child("↓"),
                    );
                }
            }
            container = container.child(list);

            if let Some(sel) = graph.nodes.get(self.state.selected_stage_idx) {
                let sel_idx = self.state.selected_stage_idx;
                let sel_id = sel.id.clone();
                let mut inspector = div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("선택한 단계 설정: {sel_id}")),
                    );

                if !self.state.selected_is_builtin {
                    let mut kind_chips = div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(space::legacy::PX5));
                    for (kidx, kind) in AfStageKind::CUSTOM_STAGE1_ALL.iter().enumerate() {
                        let active = sel.kind == *kind;
                        let target_kind = kind.clone();
                        kind_chips = kind_chips.child(
                            div()
                                .id(("af-stage-kind-chip", kidx))
                                .px(px(space::S2U))
                                .py(px(space::legacy::PX3))
                                .rounded(px(radius::SM))
                                .bg(if active {
                                    rgb(palette.s3)
                                } else {
                                    rgb(palette.sunk)
                                })
                                .border_1()
                                .border_color(if active {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line)
                                })
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(if active {
                                    rgb(palette.fg)
                                } else {
                                    rgb(palette.fg2)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.state.change_stage_kind(sel_idx, target_kind.clone());
                                    cx.notify();
                                }))
                                .child(kind.label_ko()),
                        );
                    }
                    inspector = inspector.child(kind_chips);

                    inspector = inspector.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .id("af-stage-collector-toggle")
                                    .px(px(space::legacy::PX9))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(if sel.collector {
                                        rgb(palette.s3)
                                    } else {
                                        rgb(palette.sunk)
                                    })
                                    .border_1()
                                    .border_color(if sel.collector {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line)
                                    })
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.toggle_collector(sel_idx);
                                        cx.notify();
                                    }))
                                    .child(if sel.collector {
                                        "반복 허용: 켜짐"
                                    } else {
                                        "반복 허용: 꺼짐"
                                    }),
                            )
                            .when(sel.collector, |d| {
                                let rm_label = sel
                                    .rounds_max
                                    .as_ref()
                                    .map(RoundsMaxValue::label_ko)
                                    .unwrap_or_else(|| "최대 3회".to_string());
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(space::S1U))
                                        .child(
                                            div()
                                                .text_size(px(type_scale::XS2))
                                                .text_color(rgb(palette.fg2))
                                                .child(format!("최대 반복 횟수: {rm_label}")),
                                        )
                                        .child(
                                            div()
                                                .id("af-stage-rounds-dec")
                                                .px(px(space::legacy::PX7))
                                                .py(px(space::legacy::PX2_5))
                                                .rounded(px(radius::SM))
                                                .bg(rgb(palette.s3))
                                                .text_size(px(type_scale::legacy::T12))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.state.adjust_rounds_max(sel_idx, -1);
                                                    cx.notify();
                                                }))
                                                .child("-"),
                                        )
                                        .child(
                                            div()
                                                .id("af-stage-rounds-inc")
                                                .px(px(space::legacy::PX7))
                                                .py(px(space::legacy::PX2_5))
                                                .rounded(px(radius::SM))
                                                .bg(rgb(palette.s3))
                                                .text_size(px(type_scale::legacy::T12))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.state.adjust_rounds_max(sel_idx, 1);
                                                    cx.notify();
                                                }))
                                                .child("+"),
                                        )
                                        .child(
                                            div()
                                                .id("af-stage-rounds-policy")
                                                .px(px(space::legacy::PX7))
                                                .py(px(space::legacy::PX2_5))
                                                .rounded(px(radius::SM))
                                                .bg(rgb(palette.sunk))
                                                .border_1()
                                                .border_color(rgba(palette.line))
                                                .text_size(px(type_scale::legacy::T10_5))
                                                .text_color(rgb(palette.fg2))
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.state
                                                        .set_rounds_max_policy_default(sel_idx);
                                                    cx.notify();
                                                }))
                                                .child("정책 기본"),
                                        ),
                                )
                            })
                            .when(sel.kind == AfStageKind::Review, |d| {
                                d.child(self.render_review_min_approvals_display(
                                    palette,
                                    sel.min_approvals,
                                ))
                                .when(
                                    self.state.parallel_review_available(),
                                    |d| {
                                        d.child(render_review_panel(
                                            &self.state.review,
                                            (self.state.connection, self.state.project_id.clone()),
                                            self.review_callbacks.as_ref(),
                                            palette,
                                            cx,
                                            |this| &mut this.state.review,
                                            |this| this.state.effort_max_available(),
                                        ))
                                    },
                                )
                            }),
                    );

                    if sel.kind == AfStageKind::AgentStep {
                        let prompt_active =
                            self.state.active_field == AfWorkflowInputField::PromptRef;
                        inspector = inspector.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .whitespace_nowrap()
                                        .child("안내 문서 경로"),
                                )
                                .child(
                                    div()
                                        .id("af-stage-prompt-ref")
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .rounded(px(radius::MD))
                                        .bg(rgb(palette.sunk))
                                        .border_1()
                                        .border_color(if prompt_active && is_focused {
                                            palette.active_border()
                                        } else {
                                            rgba(palette.line2)
                                        })
                                        .cursor_text()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                this.switch_field(
                                                    AfWorkflowInputField::PromptRef,
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .child(AfSingleLineInputHook {
                                            modal: cx.entity(),
                                            field: AfWorkflowInputField::PromptRef,
                                            palette,
                                            placeholder: "예: prompts/work.md",
                                            text: self.state.prompt_ref_composer.text().to_string(),
                                            selected: self
                                                .state
                                                .prompt_ref_composer
                                                .selected_range(),
                                            marked: self.state.prompt_ref_composer.marked_range(),
                                            is_active: prompt_active,
                                            modal_focused: caret_visible,
                                            read_only: false,
                                        }),
                                ),
                        );
                    }

                    let specs = sel.kind.outcome_specs();
                    if !specs.is_empty() {
                        let mut routes_box =
                            div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
                        for (ridx, (raw_key, label_ko, is_rework)) in specs.iter().enumerate() {
                            let current_target = graph
                                .routes_for(&sel_id)
                                .iter()
                                .find(|r| r.key == *raw_key)
                                .map(|r| format_route_target_ko(&r.target))
                                .unwrap_or_else(|| "미지정".to_string());
                            let from_clone = sel_id.clone();
                            let key_clone = (*raw_key).to_string();
                            let rework_flag = *is_rework;
                            routes_box = routes_box.child(
                                div()
                                    .id(("af-stage-route-btn", ridx))
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.sunk))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.state.cycle_route_target(
                                            &from_clone,
                                            &key_clone,
                                            rework_flag,
                                        );
                                        cx.notify();
                                    }))
                                    .child(format!("{label_ko}: {current_target} ↻")),
                            );
                        }
                        inspector = inspector.child(routes_box);
                    }
                }

                if self.state.stage_models_available() {
                    inspector =
                        inspector.child(self.render_step_model_section(sel_id, palette, cx));
                }

                container = container.child(inspector);

                if !self.state.selected_is_builtin {
                    let mut add_palette = div()
                        .w_full()
                        .flex_shrink_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::legacy::PX5))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg3))
                                .child("단계 추가:"),
                        );
                    for (aidx, kind) in AfStageKind::CUSTOM_STAGE1_ALL.iter().enumerate() {
                        let add_kind = kind.clone();
                        add_palette = add_palette.child(
                            div()
                                .id(("af-stage-add", aidx))
                                .px(px(space::S2U))
                                .py(px(space::legacy::PX3_5))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.fg2))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.state.add_stage(add_kind.clone());
                                    cx.notify();
                                }))
                                .child(format!("+ {}", kind.label_ko())),
                        );
                    }
                    container = container.child(add_palette);
                }
            }
        } else {
            container = container.child(
                div()
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child(YAML_INVALID_FORM_LOCK_KO),
            );
        }

        let saved_default = self
            .state
            .selected_flow_default_key()
            .and_then(|k| lookup_workflow_default(&self.state.workflow_defaults, &k))
            .cloned();
        let saved_badge = saved_default.as_ref().and_then(|d| {
            d.summary_label_with_providers_ko(&self.state.registry, &self.state.picker_providers)
        });
        let eff_default_provider = self.state.effective_default_provider_id();
        let available_models = self.state.available_default_models();
        let available_efforts = self.state.available_default_efforts();
        let has_custom_model = self
            .state
            .model_default_model
            .as_deref()
            .is_some_and(|mid| {
                !available_models
                    .iter()
                    .any(|m| m.id == mid || m.resolved_id.as_deref() == Some(mid))
            });
        let (save_def_bg, save_def_fg) = primary_action_style(palette, !self.state.busy);

        let follow_active = self.state.model_default_provider.is_none();
        let mut provider_row = render_wrap_row_tight().child(
            div()
                .id("af-wf-default-provider-follow")
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX4_5))
                .rounded(px(radius::MD))
                .bg(if follow_active {
                    rgb(palette.s3)
                } else {
                    rgb(palette.s2)
                })
                .border_1()
                .border_color(if follow_active {
                    palette.active_border()
                } else {
                    rgba(palette.line)
                })
                .text_size(px(type_scale::XS2))
                .text_color(if follow_active {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg2)
                })
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.select_default_provider(None);
                    cx.notify();
                }))
                .child("기본값 따름"),
        );
        let provider_chips = collect_af_provider_chips(
            &self.state.registry,
            &self.state.picker_providers,
            self.state.model_default_provider.as_deref(),
        );
        for (pidx, (pid, label)) in provider_chips.into_iter().enumerate() {
            let active = self
                .state
                .model_default_provider
                .as_deref()
                .and_then(|p| normalize_af_provider_id(&self.state.registry, p))
                == normalize_af_provider_id(&self.state.registry, &pid);
            let next_val = pid.clone();
            provider_row = provider_row.child(
                div()
                    .id(("af-wf-default-provider", pidx))
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX4_5))
                    .rounded(px(radius::MD))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.select_default_provider(Some(&next_val));
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        let on_refresh_default_models = Arc::clone(&self.callbacks.on_refresh_models);
        let refresh_default_pid = eff_default_provider.clone();
        provider_row = provider_row.child(
            div()
                .id("af-wf-default-refresh-models")
                .px(px(space::legacy::PX9))
                .py(px(space::legacy::PX4_5))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::legacy::T10_5))
                .text_color(rgb(palette.fg2))
                .cursor_pointer()
                .on_click(move |_, _, _| {
                    on_refresh_default_models(refresh_default_pid.clone());
                })
                .child("모델 새로고침"),
        );

        let mut model_row = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
        if available_models.is_empty() && !has_custom_model {
            model_row = model_row.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(empty_af_models_notice_ko(
                        &self.state.registry,
                        &self.state.picker_providers,
                        &eff_default_provider,
                    )),
            );
        } else {
            model_row = model_row.child(
                div()
                    .id("af-wf-default-model-default")
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX4_5))
                    .rounded(px(radius::MD))
                    .bg(if self.state.model_default_model.is_none() {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if self.state.model_default_model.is_none() {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(if self.state.model_default_model.is_none() {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.select_default_model(None);
                        cx.notify();
                    }))
                    .child("기본값 따름"),
            );
            if has_custom_model && let Some(custom_id) = self.state.model_default_model.clone() {
                model_row = model_row.child(
                    div()
                        .id("af-wf-default-model-custom")
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX4_5))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s3))
                        .border_1()
                        .border_color(palette.active_border())
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg))
                        .child(custom_id),
                );
            }
            for (midx, model_opt) in available_models.into_iter().enumerate() {
                let active =
                    self.state.model_default_model.as_deref() == Some(model_opt.id.as_str());
                let model_id = model_opt.id.clone();
                model_row = model_row.child(
                    div()
                        .id(("af-wf-default-model", midx))
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX4_5))
                        .rounded(px(radius::MD))
                        .bg(if active {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .border_1()
                        .border_color(if active {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS2))
                        .text_color(if active {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.select_default_model(Some(model_id.clone()));
                            cx.notify();
                        }))
                        .child(model_opt.label),
                );
            }
        }

        let model_card_title = format!("{} 기본 모델", self.state.selected_flow_display_label());
        let flow_overview = self.state.all_flow_default_overview();
        let active_flow_key = self.state.selected_flow_default_key();

        let mut model_card = div()
            .id("af-wf-model-default-card")
            .w_full()
            .flex_shrink_0()
            .p(px(space::S2_5U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                render_wrap_row_between_clamped()
                    .child(
                        div()
                            .min_w(px(dim::legacy::D140))
                            .max_w_full()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .when_some(self.layout_probe.clone(), |el, probe| {
                                el.on_children_prepainted(move |children, _, _| {
                                    if let Ok(mut map) = probe.lock()
                                        && let Some(&first) = children.first()
                                    {
                                        map.insert("af-model-card-title", first);
                                        for b in children {
                                            let w = f32::from(b.size.width);
                                            let h = f32::from(b.size.height);
                                            if w < 28.0 && h > 44.0 {
                                                map.insert("af-model-card-crushed", b);
                                            }
                                        }
                                    }
                                })
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .max_w_full()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(model_card_title),
                            )
                            .child(status_pill(
                                palette,
                                "•",
                                saved_badge.unwrap_or_else(|| "기본값 따름".to_string()),
                                if saved_default.is_some() {
                                    StatusTone::Done
                                } else {
                                    StatusTone::Idle
                                },
                            ))
                            .when(self.state.model_default_dirty, |d| {
                                d.child(status_pill(
                                    palette,
                                    "•",
                                    "미저장 변경",
                                    StatusTone::Needs,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .id("af-wf-default-reset")
                                    .flex_shrink_0()
                                    .px(px(space::legacy::PX9))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_reset_model_default(cx);
                                    }))
                                    .child("초기화"),
                            )
                            .child(
                                div()
                                    .id("af-wf-default-apply-all")
                                    .flex_shrink_0()
                                    .px(px(space::legacy::PX9))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_apply_all_model_defaults(cx);
                                    }))
                                    .child("모든 흐름에 적용"),
                            )
                            .child(
                                div()
                                    .id("af-wf-default-save")
                                    .flex_shrink_0()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::MD))
                                    .bg(save_def_bg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(save_def_fg)
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_save_model_default(cx);
                                    }))
                                    .child("이 흐름만 저장"),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg3))
                    .child("이 흐름의 모든 단계에 적용되는 기본 모델입니다. 특정 단계만 바꾸려면 위 '선택한 단계 설정'에서 지정하세요."),
            )
            .when_some(self.state.error_notice_ko.clone(), |d, err_msg| {
                let (fg, bg, border) = palette.badge_colors(StatusTone::Failed);
                d.child(
                    div()
                        .w_full()
                        .px(px(space::S2U))
                        .py(px(space::legacy::PX5))
                        .rounded(px(radius::SM))
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .text_size(px(type_scale::XS2))
                        .text_color(fg)
                        .child(err_msg),
                )
            })
            .when_some(
                self.state
                    .error_notice_ko
                    .is_none()
                    .then(|| self.state.status_notice_ko.clone())
                    .flatten(),
                |d, notice_msg| {
                    let tone = if self.state.model_default_in_flight > 0 {
                        StatusTone::Running
                    } else {
                        StatusTone::Done
                    };
                    let (fg, bg, border) = palette.badge_colors(tone);
                    d.child(
                        div()
                            .w_full()
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX5))
                            .rounded(px(radius::SM))
                            .bg(bg)
                            .border_1()
                            .border_color(border)
                            .text_size(px(type_scale::XS2))
                            .text_color(fg)
                            .child(notice_msg),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .child("프로바이더"),
                    )
                    .child(provider_row)
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .child(af_provider_scope_hint_ko(&self.state.registry)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .child("기본 모델"),
                    )
                    .child(model_row),
            );

        if !available_efforts.is_empty() {
            let mut effort_row = div()
                .id("af-wf-default-effort-row")
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .id("af-wf-default-effort-default")
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX4_5))
                        .rounded(px(radius::MD))
                        .bg(if self.state.model_default_effort.is_none() {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .border_1()
                        .border_color(if self.state.model_default_effort.is_none() {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS2))
                        .text_color(if self.state.model_default_effort.is_none() {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.select_default_effort(None);
                            cx.notify();
                        }))
                        .child("기본값 따름"),
                );
            for (eidx, eff) in available_efforts.into_iter().enumerate() {
                let active = self.state.model_default_effort.as_deref() == Some(eff.as_str());
                let eff_val = eff.clone();
                effort_row = effort_row.child(
                    div()
                        .id(("af-wf-default-effort", eidx))
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX4_5))
                        .rounded(px(radius::MD))
                        .bg(if active {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .border_1()
                        .border_color(if active {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS2))
                        .text_color(if active {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.select_default_effort(Some(eff_val.clone()));
                            cx.notify();
                        }))
                        .child(effort_label_ko(&eff)),
                );
            }
            model_card = model_card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .child("추론 강도"),
                    )
                    .child(effort_row),
            );
        }

        if !flow_overview.is_empty() {
            let mut overview_row = div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(space::legacy::PX5));
            for (oidx, (flow_key, flow_label, summary_opt)) in flow_overview.into_iter().enumerate()
            {
                let is_selected = active_flow_key.as_deref() == Some(flow_key.as_str());
                let summary_text = summary_opt
                    .clone()
                    .unwrap_or_else(|| "기본값 따름".to_string());
                let is_configured = summary_opt.is_some();
                let target_key = flow_key.clone();
                overview_row = overview_row.child(
                    div()
                        .id(("af-wf-default-overview", oidx))
                        .flex_shrink_0()
                        .max_w_full()
                        .px(px(space::S2U))
                        .py(px(space::legacy::PX3_5))
                        .rounded(px(radius::MD))
                        .bg(if is_selected {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(if is_selected {
                            palette.active_border()
                        } else if is_configured {
                            palette.tint_border(palette.done)
                        } else {
                            rgba(palette.line)
                        })
                        .flex()
                        .items_center()
                        .gap(px(space::legacy::PX5))
                        .text_size(px(type_scale::legacy::T10_5))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.state.select_flow_by_key(&target_key) {
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .font_weight(if is_selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if is_selected {
                                    rgb(palette.fg)
                                } else {
                                    rgb(palette.fg2)
                                })
                                .child(flow_label),
                        )
                        .child(
                            div()
                                .min_w(px(space::legacy::PX36))
                                .max_w_full()
                                .truncate()
                                .text_color(if is_configured {
                                    rgb(palette.done)
                                } else {
                                    rgb(palette.fg3)
                                })
                                .child(summary_text),
                        ),
                );
            }
            model_card = model_card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .pt(px(space::S0_5U))
                    .border_t_1()
                    .border_color(rgba(palette.line))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg3))
                            .child("흐름별 적용 현황"),
                    )
                    .child(overview_row),
            );
        }

        model_card = model_card
            .child(
                div()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg3))
                    .child(MODEL_PRIORITY_SUMMARY_KO),
            )
            .child(
                div()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg3))
                    .child(BUILTIN_APPROVAL_LOCK_NOTICE_KO),
            );

        if self.state.stage_models_available() {
            container = container.child(model_card);
        }

        container
    }

    fn render_review_min_approvals_display(
        &self,
        palette: &ThemePalette,
        min_approvals: Option<u32>,
    ) -> gpui::AnyElement {
        let label = format_review_min_approvals_label_ko(min_approvals);
        let child_bounds_slot = self
            .review_approvals_probe
            .as_ref()
            .map(|_| std::rc::Rc::new(std::cell::RefCell::new(Vec::<Bounds<Pixels>>::new())));
        let display = div()
            .flex()
            .items_center()
            .gap(px(space::S1U))
            .px(px(space::S2U))
            .py(px(space::S0_5U))
            .rounded(px(radius::SM))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .when_some(child_bounds_slot.clone(), |el, slot| {
                el.on_children_prepainted(move |children, _, _| {
                    *slot.borrow_mut() = children;
                })
            })
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg2))
                    .whitespace_nowrap()
                    .child(label.clone()),
            );
        match (self.review_approvals_probe.clone(), child_bounds_slot) {
            (Some(probe), Some(child_bounds)) => ReviewApprovalsProbeElement {
                child: display.into_any_element(),
                child_bounds,
                label,
                probe,
            }
            .into_any_element(),
            _ => display.into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::af_workflow_codec::{
        BUILTIN_TEMPLATE_CORE_STAGE1, build_bulk_workflow_defaults_settings_patch,
    };
    use super::*;

    fn sample_builtin_item() -> AfCompositionItem {
        AfCompositionItem {
            id: "core-stage1".to_string(),
            selector: "core-stage1".to_string(),
            source: AfCompositionSource::Builtin,
            read_only: true,
            cloneable: true,
            label: "기본 개발 흐름".to_string(),
            summary: "표준 개발 흐름".to_string(),
            disposition: Some(desk_protocol::AfCompositionDisposition::Pr),
            rel_path: None,
            yaml: Some(BUILTIN_TEMPLATE_CORE_STAGE1.to_string()),
            clone_yaml: None,
            sha256: Some("a".repeat(64)),
            valid: true,
            digest_expanded: None,
            fuel_bound: Some(110),
            errors: Vec::new(),
            nodes: None,
            edges: None,
            nodes_summary: None,
            has_active_run: Some(false),
            pinned: false,
            selectable: None,
            blocked_reason: None,
            team_pin_conflict: None,
        }
    }

    #[test]
    fn workflow_save_list_refresh_does_not_replace_newer_editor_changes() {
        let mut state = AfWorkflowModalState::default();
        let mut item = sample_builtin_item();
        state.load_composition_item(&item);
        state.loading = true;
        state.select_default_provider(Some("codex"));
        item.sha256 = Some("new-version".into());
        let list = AfCompositionListResponse {
            project: state.project_id.clone(),
            kit: Default::default(),
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: None,
            builtins: vec![item],
            customs: Vec::new(),
        };
        state.apply_list_response(list.clone());
        assert_ne!(state.expected_sha256.as_deref(), Some("new-version"));
        assert_eq!(state.builtins[0].sha256.as_deref(), Some("new-version"));
        assert_eq!(state.model_default_provider.as_deref(), Some("codex"));
        state.loading = true;
        state.apply_list_response(list);
        assert_eq!(state.expected_sha256.as_deref(), Some("new-version"));
    }

    #[test]
    fn no_op_tab_switch_preserves_exact_raw_yaml_bytes() {
        let mut state = AfWorkflowModalState::default();
        let raw_with_comments = format!("# 사용자 주석 보존\n{BUILTIN_TEMPLATE_CORE_STAGE1}");
        let mut item = sample_builtin_item();
        item.yaml = Some(raw_with_comments.clone());
        state.load_composition_item(&item);

        state.switch_tab(AfWorkflowTab::YamlRaw);
        state.switch_tab(AfWorkflowTab::Stages);
        state.switch_tab(AfWorkflowTab::YamlRaw);

        assert_eq!(state.yaml_composer.text(), raw_with_comments);
    }

    #[test]
    fn invalid_yaml_blocks_form_tab_overwrite() {
        let mut state = AfWorkflowModalState {
            project_id: "proj-1".to_string(),
            builtins: vec![sample_builtin_item()],
            ..Default::default()
        };
        state.clone_builtin_template("core-stage1");
        state.switch_tab(AfWorkflowTab::YamlRaw);

        let broken = "id: broken\nnodes:\n  work: {kind: spec\n";
        state.yaml_composer.clear();
        state.yaml_composer.replace_text_in_range(None, broken);
        state.yaml_edited_raw = true;

        state.switch_tab(AfWorkflowTab::Stages);
        assert_eq!(state.active_tab, AfWorkflowTab::YamlRaw);
        assert!(state.yaml_parse_error.is_some());
        assert_eq!(state.yaml_composer.text(), broken);
    }

    #[test]
    fn cloning_builtin_creates_editable_custom_draft_with_new_id() {
        let mut state = AfWorkflowModalState {
            project_id: "proj-1".to_string(),
            builtins: vec![sample_builtin_item()],
            ..Default::default()
        };
        state.clone_builtin_template("core-stage1");

        assert!(!state.selected_is_builtin);
        assert!(state.selected_is_new_draft);
        assert_eq!(state.custom_id_composer.text(), "core-stage1-custom");
        assert!(
            state
                .yaml_composer
                .text()
                .starts_with("id: core-stage1-custom\n")
        );

        let (save, req) = state.begin_save().expect("valid save payload");
        assert_eq!(save.id, "core-stage1-custom");
        assert_eq!(req.expected_sha256, Some(None));
    }

    #[test]
    fn workflow_save_reopened_modal_with_same_project_and_flow_owns_only_its_own_save() {
        let mut state = AfWorkflowModalState::default();
        let project = "proj-1";
        state.reset_for_project(7, project.into(), project.into());
        state.clone_builtin_template("core-stage1");
        let (old, _) = state.begin_save().unwrap();
        state.reset_for_project(7, project.into(), project.into());
        state.clone_builtin_template("core-stage1");
        let (current, _) = state.begin_save().unwrap();
        assert_eq!(old.id, current.id);
        assert!(!state.apply_save_result(project, old, Err("old".into()), None));
        assert!(state.busy && state.error_notice_ko.is_none());
        assert_eq!(state.pending_save, Some(current.sequence));

        state.load_composition_item(&sample_builtin_item());
        assert!(!state.busy);
        assert!(!state.apply_save_result(project, current, Err("wrong flow".into()), None));
        assert!(state.error_notice_ko.is_none());
        assert_eq!(state.selected_id.as_deref(), Some("core-stage1"));
    }

    #[test]
    fn rounds_max_is_clamped_to_1_through_10() {
        let mut state = AfWorkflowModalState {
            project_id: "proj-1".to_string(),
            builtins: vec![sample_builtin_item()],
            ..Default::default()
        };
        state.clone_builtin_template("core-stage1");

        let work_idx = state
            .parsed_graph
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .position(|n| n.id == "work")
            .unwrap();
        state.adjust_rounds_max(work_idx, 50);
        assert_eq!(
            state.parsed_graph.as_ref().unwrap().nodes[work_idx].rounds_max,
            Some(RoundsMaxValue::Count(10))
        );
        state.adjust_rounds_max(work_idx, -50);
        assert_eq!(
            state.parsed_graph.as_ref().unwrap().nodes[work_idx].rounds_max,
            Some(RoundsMaxValue::Count(1))
        );
    }

    #[test]
    fn move_stage_reorders_editable_nodes_tracks_selection_and_updates_yaml() {
        let mut state = AfWorkflowModalState {
            project_id: "proj-1".to_string(),
            builtins: vec![sample_builtin_item()],
            ..Default::default()
        };
        state.clone_builtin_template("core-stage1");
        let original_order: Vec<String> = state
            .parsed_graph
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .map(|n| n.id.clone())
            .collect();
        let verify_idx = original_order.iter().position(|id| id == "verify").unwrap();
        state.selected_stage_idx = verify_idx;

        state.move_stage(verify_idx, -1);
        assert_eq!(state.selected_stage_idx, verify_idx - 1);
        assert_eq!(
            state.parsed_graph.as_ref().unwrap().nodes[verify_idx - 1].id,
            "verify"
        );
        assert!(state.yaml_composer.text().contains("verify:"));

        state.move_stage(0, -1);
        assert_eq!(
            state.parsed_graph.as_ref().unwrap().nodes[0].id,
            original_order[0]
        );
        let last_idx = state.parsed_graph.as_ref().unwrap().nodes.len() - 1;
        state.move_stage(last_idx, 1);
        assert_eq!(
            state.parsed_graph.as_ref().unwrap().nodes[last_idx].id,
            original_order[last_idx]
        );
    }

    #[test]
    fn yaml_highlighted_runs_preserve_exact_byte_sum_for_utf8_ime_comments_and_crlf() {
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let font = gpui::font(crate::theme::MONO_FONT_FAMILY);
        let base_color: gpui::Hsla = rgb(palette.fg).into();

        let cases = [
            "id: core-stage1",
            "  work: {kind: agent_step, collector: true, rounds_max: 3, prompt_ref: 'prompts/work.md'} # 한국어 주석",
            "description: \"한글 흐름 설명 123\"",
            "version: 1\r",
            " ",
        ];
        for line in cases {
            let runs =
                build_yaml_highlighted_runs(line, line, None, font.clone(), base_color, palette);
            let total: usize = runs.iter().map(|r| r.len).sum();
            assert_eq!(total, line.len(), "byte sum mismatch for `{line}`");
            let mut pos = 0usize;
            for run in &runs {
                pos += run.len;
                assert!(line.is_char_boundary(pos));
            }
        }

        let comment_line = "description: \"한글\" # 주석";
        let comment_runs = build_yaml_highlighted_runs(
            comment_line,
            comment_line,
            None,
            font.clone(),
            base_color,
            palette,
        );
        assert!(
            comment_runs
                .iter()
                .any(|r| r.color == gpui::Hsla::from(rgb(palette.running)))
        );
        assert!(
            comment_runs
                .iter()
                .any(|r| r.color == gpui::Hsla::from(rgb(palette.done)))
        );
        assert!(
            comment_runs
                .iter()
                .any(|r| r.color == gpui::Hsla::from(rgb(palette.fg4)))
        );

        let ime_line = "id: 한글조합중 # 테스트";
        let ime_start = ime_line.find("한글").unwrap() + 1;
        let ime_end = ime_line.find("조합").unwrap() + 2;
        let ime_runs = build_yaml_highlighted_runs(
            ime_line,
            ime_line,
            Some(&(ime_start..ime_end)),
            font.clone(),
            base_color,
            palette,
        );
        let ime_total: usize = ime_runs.iter().map(|r| r.len).sum();
        assert_eq!(ime_total, ime_line.len());
        let mut pos = 0usize;
        for run in &ime_runs {
            pos += run.len;
            assert!(ime_line.is_char_boundary(pos));
        }
        assert!(ime_runs.iter().any(|r| r.underline.is_some()));

        let blank_runs =
            build_yaml_highlighted_runs(" ", "", Some(&(0..1)), font, base_color, palette);
        assert_eq!(blank_runs.iter().map(|r| r.len).sum::<usize>(), 1);
    }

    #[test]
    fn workflow_modal_configures_and_resets_model_defaults_without_overwriting_yaml_draft() {
        let mut state = AfWorkflowModalState {
            project_id: "proj-1".to_string(),
            builtins: vec![sample_builtin_item()],
            ..Default::default()
        };
        state.load_composition_item(&sample_builtin_item());

        state.select_default_provider(Some("codex"));
        state.select_default_model(Some("gpt-6.1-sol".to_string()));
        state.select_default_effort(Some("high".to_string()));

        let (key, payload) = state
            .build_model_default_save_payload()
            .expect("valid builtin model default payload");
        assert_eq!(key, "core-stage1");
        assert_eq!(
            payload,
            Some(AfWorkflowModelDefault {
                provider: Some("codex".to_string()),
                model: Some("gpt-6.1-sol".to_string()),
                effort: Some("high".to_string()),
                steps: HashMap::new(),
            })
        );
        state.apply_model_default_saved_locally(&key, payload);
        assert!(!state.model_default_dirty);

        state.clone_builtin_template("core-stage1");
        assert_eq!(state.model_default_provider.as_deref(), Some("codex"));
        assert_eq!(state.model_default_model.as_deref(), Some("gpt-6.1-sol"));
        assert!(state.model_default_dirty);
        state.model_default_dirty = false;
        state.switch_tab(AfWorkflowTab::YamlRaw);
        let edited_yaml = "id: core-stage1-custom\nversion: 1\nkind: graph\nentry: spec\nnodes:\n  spec: {kind: spec}\nroutes: {}\n";
        state.yaml_composer.clear();
        state.yaml_composer.replace_text_in_range(None, edited_yaml);
        state.yaml_edited_raw = true;

        let mut synced = HashMap::new();
        synced.insert(
            "core-stage1-custom".to_string(),
            AfWorkflowModelDefault {
                provider: Some("claude".to_string()),
                model: Some("opus".to_string()),
                effort: Some("max".to_string()),
                steps: HashMap::new(),
            },
        );
        state.sync_workflow_defaults(synced);

        assert_eq!(state.yaml_composer.text(), edited_yaml);
        assert!(state.yaml_edited_raw);
        assert_eq!(state.model_default_provider.as_deref(), Some("claude"));
        assert_eq!(state.model_default_model.as_deref(), Some("opus"));
        assert_eq!(state.model_default_effort.as_deref(), Some("max"));

        state.apply_model_default_saved_locally("core-stage1-custom", None);
        assert_eq!(state.model_default_provider, None);
        assert_eq!(state.model_default_model, None);
        assert_eq!(state.model_default_effort, None);
        assert!(!state.workflow_defaults.contains_key("core-stage1-custom"));
    }

    #[test]
    fn workflow_modal_supports_bulk_apply_all_overview_and_rejects_virtual_default_model() {
        let mut bugfix_item = sample_builtin_item();
        bugfix_item.id = "bugfix".to_string();
        bugfix_item.selector = "bugfix".to_string();
        bugfix_item.label = "버그 수정".to_string();

        let custom_item = AfCompositionItem {
            id: "fast-flow".to_string(),
            selector: ".agent-flow/compositions/fast-flow.yaml".to_string(),
            source: AfCompositionSource::Custom,
            read_only: false,
            cloneable: false,
            label: "fast-flow".to_string(),
            summary: "빠른 흐름".to_string(),
            disposition: Some(desk_protocol::AfCompositionDisposition::Pr),
            rel_path: Some(".agent-flow/compositions/fast-flow.yaml".to_string()),
            yaml: Some(BUILTIN_TEMPLATE_CORE_STAGE1.to_string()),
            clone_yaml: None,
            sha256: Some("b".repeat(64)),
            valid: true,
            digest_expanded: None,
            fuel_bound: Some(110),
            errors: Vec::new(),
            nodes: None,
            edges: None,
            nodes_summary: None,
            has_active_run: Some(false),
            pinned: false,
            selectable: None,
            blocked_reason: None,
            team_pin_conflict: None,
        };

        let make_desc = |id: &str, display_name: &str| desk_protocol::ProviderDescriptorDto {
            id: id.to_string(),
            display_name: display_name.to_string(),
            aliases: Vec::new(),
            enabled: true,
            setup_label: display_name.to_string(),
            setup_subtitle: String::new(),
            login_command: None,
            login_deferred_to_session: false,
            manual_refresh_only: false,
            model_refresh: desk_protocol::ModelRefreshDto::Background,
            capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
            cli_sync_supported: false,
            cli_sync_path: None,
            config_root: None,
            ..Default::default()
        };
        let mut state = AfWorkflowModalState {
            registry: desk_protocol::ProviderRegistry::new(vec![
                make_desc("claude", "Claude"),
                make_desc("codex", "Codex"),
                make_desc("agy", "Antigravity"),
            ]),
            project_id: "proj-1".to_string(),
            builtins: vec![sample_builtin_item(), bugfix_item],
            customs: vec![custom_item],
            ..Default::default()
        };
        state.load_composition_item(&state.builtins[0].clone());
        assert_eq!(state.selected_flow_display_label(), "기본 개발 흐름");

        state.select_default_model(Some("default".to_string()));
        assert_eq!(state.model_default_model, None);
        assert_eq!(state.model_default_effort, None);

        state.select_default_provider(Some("codex"));
        state.select_default_model(Some("gpt-6.1-sol".to_string()));
        state.select_default_effort(Some("medium".to_string()));

        let (keys, value) = state.build_apply_all_model_defaults_payload();
        assert_eq!(keys, vec!["core-stage1", "bugfix", "fast-flow"]);
        assert_eq!(
            value,
            Some(AfWorkflowModelDefault {
                provider: Some("codex".to_string()),
                model: Some("gpt-6.1-sol".to_string()),
                effort: Some("medium".to_string()),
                steps: HashMap::new(),
            })
        );

        let patch =
            build_bulk_workflow_defaults_settings_patch(&state.registry, &keys, value.as_ref());
        assert_eq!(
            patch["af"]["workflowDefaults"]["fast-flow"]["model"],
            serde_json::json!("gpt-6.1-sol")
        );

        state.apply_model_defaults_saved_all_locally(&keys, value);
        let overview = state.all_flow_default_overview();
        assert_eq!(overview.len(), 3);
        assert_eq!(
            overview[0],
            (
                "core-stage1".to_string(),
                "기본 개발 흐름".to_string(),
                Some("Codex · gpt-6.1-sol · 중간".to_string())
            )
        );
        assert_eq!(
            overview[1],
            (
                "bugfix".to_string(),
                "버그 수정".to_string(),
                Some("Codex · gpt-6.1-sol · 중간".to_string())
            )
        );
        assert_eq!(
            overview[2],
            (
                "fast-flow".to_string(),
                "fast-flow".to_string(),
                Some("Codex · gpt-6.1-sol · 중간".to_string())
            )
        );

        assert!(state.select_flow_by_key("fast-flow"));
        assert_eq!(state.selected_flow_display_label(), "fast-flow");
        assert_eq!(state.model_default_provider.as_deref(), Some("codex"));
        assert_eq!(state.model_default_model.as_deref(), Some("gpt-6.1-sol"));

        state.apply_model_defaults_saved_all_locally(&keys, None);
        assert!(state.workflow_defaults.is_empty());
        assert_eq!(state.model_default_provider, None);
        assert_eq!(state.model_default_model, None);
        assert_eq!(state.model_default_effort, None);
        assert!(
            state
                .all_flow_default_overview()
                .iter()
                .all(|(_, _, summary)| summary.is_none())
        );
    }

    #[test]
    fn workflow_modal_supports_per_step_agy_overrides_cloning_inheritance_and_zero_fake_fallback() {
        let mut state = AfWorkflowModalState {
            project_id: "proj-1".to_string(),
            builtins: vec![sample_builtin_item()],
            ..Default::default()
        };
        state.load_composition_item(&sample_builtin_item());

        assert!(state.available_default_models().is_empty());
        assert!(state.available_step_models("work").is_empty());
        assert!(state.available_step_efforts("work").is_empty());

        let providers = crate::model_picker::parse_picker_providers(&[
            desk_protocol::ProviderInfo {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                capabilities: serde_json::json!({
                    "reasoningEffort": true,
                    "discoveryStatus": "live"
                }),
                models: vec![serde_json::json!({
                    "id": "opus-5-5",
                    "label": "Opus 5.5",
                    "efforts": ["low", "medium", "high"],
                    "defaultEffort": "medium",
                    "isDefault": true
                })],
            },
            desk_protocol::ProviderInfo {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                capabilities: serde_json::json!({
                    "reasoningEffort": true,
                    "discoveryStatus": "live"
                }),
                models: vec![serde_json::json!({
                    "id": "gemini-4-neon-high",
                    "label": "Gemini 4 Neon (High)",
                    "efforts": ["medium", "high", "ultra"],
                    "defaultEffort": "high",
                    "isDefault": true
                })],
            },
        ]);
        state.set_picker_providers(providers);
        state.set_capabilities(Some(Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: std::collections::BTreeMap::from([(
                CapabilityId::AfStageModels.id().to_string(),
                desk_protocol::CapabilityState::Available,
            )]),
            ..Default::default()
        }));

        state.select_default_provider(Some("claude"));
        state.select_default_model(Some("opus-5-5".to_string()));
        state.select_default_effort(Some("medium".to_string()));

        state.select_step_provider("work", Some("agy"));
        state.select_step_model("work", Some("gemini-4-neon-high".to_string()));
        state.select_step_effort("work", Some("ultra".to_string()));

        let spec_eff = state.effective_step_model("spec");
        assert!(spec_eff.inherited);
        assert_eq!(spec_eff.provider.as_deref(), Some("claude"));
        assert_eq!(spec_eff.model.as_deref(), Some("opus-5-5"));

        let work_eff = state.effective_step_model("work");
        assert!(!work_eff.inherited);
        assert_eq!(work_eff.provider.as_deref(), Some("agy"));
        assert_eq!(work_eff.model.as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(work_eff.effort.as_deref(), Some("ultra"));

        state.clone_builtin_template("core-stage1");
        assert_eq!(state.selected_id.as_deref(), Some("core-stage1-custom"));
        assert!(state.model_default_dirty);
        let (cloned_key, cloned_payload) = state
            .build_model_default_save_payload()
            .expect("cloned flow keeps workflow default and per-step overrides");
        assert_eq!(cloned_key, "core-stage1-custom");
        let saved_cloned = cloned_payload.expect("non-empty cloned model config");
        assert_eq!(saved_cloned.provider.as_deref(), Some("claude"));
        assert_eq!(saved_cloned.model.as_deref(), Some("opus-5-5"));
        assert_eq!(
            saved_cloned
                .steps
                .get("work")
                .and_then(|s| s.provider.as_deref()),
            Some("agy")
        );
        assert_eq!(
            saved_cloned
                .steps
                .get("work")
                .and_then(|s| s.effort.as_deref()),
            Some("ultra")
        );

        state.clear_step_override("work");
        assert!(state.effective_step_model("work").inherited);

        state.select_default_provider(Some("codex"));
        assert!(state.model_default_dirty);
        let project = state.project_id.clone();
        let (failed, _) = state.begin_save().unwrap();
        assert!(!state.apply_save_result(&project, failed, Err("validation error".into()), None));
        assert!(state.pending_save.is_none());
        assert!(state.model_default_dirty);

        let (save, _) = state.begin_save().unwrap();
        let saved_flush = state.apply_save_result(
            &project,
            save,
            Ok(desk_protocol::AfSaveCompositionOutcome::Saved(Box::new(
                desk_protocol::AfSaveCompositionResponse {
                    id: "core-stage1-custom".to_string(),
                    selector: ".agent-flow/compositions/core-stage1-custom.yaml".to_string(),
                    rel_path: ".agent-flow/compositions/core-stage1-custom.yaml".to_string(),
                    sha256: "abc".to_string(),
                    check: desk_protocol::AfCheckCompositionResponse {
                        ok: true,
                        digest: Some("abc".to_string()),
                        digest_expanded: None,
                        fuel_bound: None,
                        entry: Some("spec".to_string()),
                        graph_id: Some("core-stage1-custom".to_string()),
                        version: Some(1),
                        disposition: None,
                        errors: Vec::new(),
                        nodes: None,
                        edges: None,
                    },
                },
            ))),
            None,
        );
        assert!(saved_flush);
        assert!(!state.model_default_dirty);
    }

    #[test]
    fn distinguishes_saved_vs_unsaved_step_models_and_guards_in_flight_save() {
        let mut state = AfWorkflowModalState {
            registry: desk_protocol::ProviderRegistry::new(vec![
                desk_protocol::ProviderDescriptorDto {
                    id: "claude".into(),
                    display_name: "Claude".into(),
                    aliases: vec![],
                    enabled: true,
                    setup_label: "Claude".into(),
                    setup_subtitle: String::new(),
                    login_command: None,
                    login_deferred_to_session: false,
                    manual_refresh_only: false,
                    model_refresh: desk_protocol::ModelRefreshDto::Background,
                    capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
                    cli_sync_supported: false,
                    cli_sync_path: None,
                    config_root: None,
                    ..Default::default()
                },
                desk_protocol::ProviderDescriptorDto {
                    id: "agy".into(),
                    display_name: "Antigravity".into(),
                    aliases: vec!["antigravity".into()],
                    enabled: true,
                    setup_label: "Antigravity".into(),
                    setup_subtitle: String::new(),
                    login_command: None,
                    login_deferred_to_session: false,
                    manual_refresh_only: false,
                    model_refresh: desk_protocol::ModelRefreshDto::Background,
                    capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
                    cli_sync_supported: false,
                    cli_sync_path: None,
                    config_root: None,
                    ..Default::default()
                },
            ]),
            project_id: "proj-1".into(),
            builtins: vec![sample_builtin_item()],
            ..Default::default()
        };
        state.load_composition_item(&state.builtins[0].clone());

        assert_eq!(
            state.effective_step_model("work"),
            state.saved_effective_step_model("work")
        );
        assert_eq!(
            state.effective_step_model("review"),
            state.saved_effective_step_model("review")
        );

        state.select_step_provider("work", Some("agy"));
        assert_ne!(
            state.effective_step_model("work"),
            state.saved_effective_step_model("work")
        );
        assert_eq!(
            state.effective_step_model("review"),
            state.saved_effective_step_model("review")
        );
        assert_eq!(
            state.effective_step_model("work").provider.as_deref(),
            Some("agy")
        );
        assert_eq!(state.saved_effective_step_model("work").provider, None);

        state.select_default_provider(Some("agy"));
        assert_ne!(
            state.effective_step_model("review"),
            state.saved_effective_step_model("review")
        );
        assert_eq!(state.saved_effective_step_model("review").provider, None);

        let (key, payload) = state.build_model_default_save_payload().unwrap();
        state.model_default_in_flight = 1;
        state.apply_model_default_saved_locally(&key, payload.clone());
        assert!(!state.model_default_dirty);
        assert_eq!(state.status_notice_ko.as_deref(), Some("저장 중..."));

        state.sync_workflow_defaults(HashMap::new());
        assert_eq!(
            state
                .workflow_defaults
                .get("core-stage1")
                .and_then(|d| d.provider.as_deref()),
            Some("agy")
        );

        let mut confirmed = HashMap::new();
        confirmed.insert("core-stage1".to_string(), payload.unwrap());
        state.apply_model_default_save_confirmed(
            confirmed,
            "이 흐름의 기본 모델을 저장했습니다.".into(),
        );
        assert_eq!(state.model_default_in_flight, 0);
        assert_eq!(
            state.effective_step_model("review"),
            state.saved_effective_step_model("review")
        );
        assert_eq!(
            state
                .saved_effective_step_model("review")
                .provider
                .as_deref(),
            Some("agy")
        );
        assert_eq!(
            state.status_notice_ko.as_deref(),
            Some("이 흐름의 기본 모델을 저장했습니다.")
        );

        state.apply_model_default_save_error(HashMap::new(), "HTTP 500".into());
        assert_eq!(state.model_default_in_flight, 0);
        assert!(state.model_default_dirty);
        assert!(state.workflow_defaults.is_empty());
        let err_text = state.error_notice_ko.as_deref().unwrap_or("");
        assert!(!err_text.contains("HTTP 500"));
        assert!(err_text.contains("잠시 후 다시 시도해 주세요."));
    }

    #[test]
    fn workflow_modal_back_to_back_model_default_saves_guard_until_last_settles() {
        let make_desc = |id: &str, display_name: &str| desk_protocol::ProviderDescriptorDto {
            id: id.to_string(),
            display_name: display_name.to_string(),
            aliases: Vec::new(),
            enabled: true,
            setup_label: display_name.to_string(),
            setup_subtitle: String::new(),
            login_command: None,
            login_deferred_to_session: false,
            manual_refresh_only: false,
            model_refresh: desk_protocol::ModelRefreshDto::Background,
            capabilities: desk_protocol::ProviderCapabilitiesDto::default(),
            cli_sync_supported: false,
            cli_sync_path: None,
            config_root: None,
            ..Default::default()
        };
        let mut state = AfWorkflowModalState {
            registry: desk_protocol::ProviderRegistry::new(vec![
                make_desc("codex", "Codex"),
                make_desc("agy", "Antigravity"),
            ]),
            project_id: "proj-1".into(),
            builtins: vec![sample_builtin_item()],
            ..Default::default()
        };
        state.load_composition_item(&state.builtins[0].clone());

        state.select_default_provider(Some("agy"));
        let (key_a, payload_a) = state.build_model_default_save_payload().unwrap();
        state.model_default_in_flight = state.model_default_in_flight.saturating_add(1);
        state.apply_model_default_saved_locally(&key_a, payload_a.clone());
        assert_eq!(state.model_default_in_flight, 1);
        assert_eq!(state.status_notice_ko.as_deref(), Some("저장 중..."));

        state.select_default_provider(Some("codex"));
        let (key_b, payload_b) = state.build_model_default_save_payload().unwrap();
        state.model_default_in_flight = state.model_default_in_flight.saturating_add(1);
        state.apply_model_default_saved_locally(&key_b, payload_b.clone());
        assert_eq!(state.model_default_in_flight, 2);
        assert_eq!(state.status_notice_ko.as_deref(), Some("저장 중..."));

        state.sync_workflow_defaults(HashMap::new());
        assert_eq!(
            state
                .workflow_defaults
                .get("core-stage1")
                .and_then(|d| d.provider.as_deref()),
            Some("codex")
        );

        let mut confirmed_a = HashMap::new();
        confirmed_a.insert("core-stage1".to_string(), payload_a.unwrap());
        state.apply_model_default_save_confirmed(
            confirmed_a,
            "이 흐름의 기본 모델을 저장했습니다.".into(),
        );
        assert_eq!(state.model_default_in_flight, 1);
        assert_eq!(state.status_notice_ko.as_deref(), Some("저장 중..."));
        assert_eq!(
            state
                .workflow_defaults
                .get("core-stage1")
                .and_then(|d| d.provider.as_deref()),
            Some("codex")
        );

        state.sync_workflow_defaults(HashMap::new());
        assert_eq!(
            state
                .workflow_defaults
                .get("core-stage1")
                .and_then(|d| d.provider.as_deref()),
            Some("codex")
        );

        let mut confirmed_b = HashMap::new();
        confirmed_b.insert("core-stage1".to_string(), payload_b.unwrap());
        state.apply_model_default_save_confirmed(
            confirmed_b.clone(),
            "이 흐름의 기본 모델을 저장했습니다.".into(),
        );
        assert_eq!(state.model_default_in_flight, 0);
        assert_eq!(
            state.status_notice_ko.as_deref(),
            Some("이 흐름의 기본 모델을 저장했습니다.")
        );
        assert_eq!(
            state
                .workflow_defaults
                .get("core-stage1")
                .and_then(|d| d.provider.as_deref()),
            Some("codex")
        );

        state.select_default_provider(Some("agy"));
        let (key_c, payload_c) = state.build_model_default_save_payload().unwrap();
        state.model_default_in_flight = state.model_default_in_flight.saturating_add(1);
        state.apply_model_default_saved_locally(&key_c, payload_c);
        state
            .apply_model_default_save_error(confirmed_b, "Nara 서버에 연결되지 않았습니다.".into());
        assert_eq!(state.model_default_in_flight, 0);
        assert!(state.model_default_dirty);
        assert_eq!(state.status_notice_ko, None);
        assert!(
            state
                .error_notice_ko
                .as_deref()
                .unwrap_or("")
                .contains("Nara 서버에 연결되지 않았습니다.")
        );
        assert_eq!(
            state
                .workflow_defaults
                .get("core-stage1")
                .and_then(|d| d.provider.as_deref()),
            Some("codex")
        );
    }

    #[test]
    fn review_stage_min_approvals_displays_stored_or_default_two_and_writes_two_for_new_nodes() {
        assert_eq!(DEFAULT_REVIEW_MIN_APPROVALS, 2);
        assert_eq!(
            format_review_min_approvals_label_ko(None),
            "최소 승인 수: 2명 (고정)"
        );
        assert_eq!(
            format_review_min_approvals_label_ko(Some(3)),
            "최소 승인 수: 3명 (고정)"
        );

        let mut state = AfWorkflowModalState {
            project_id: "proj-1".to_string(),
            builtins: vec![sample_builtin_item()],
            ..Default::default()
        };
        state.clone_builtin_template("core-stage1");

        let graph = state.parsed_graph.as_ref().expect("parsed graph");
        let review_idx = graph
            .nodes
            .iter()
            .position(|n| n.kind == AfStageKind::Review)
            .expect("review stage");
        assert_eq!(graph.nodes[review_idx].min_approvals, Some(2));

        state.add_stage(AfStageKind::Review);
        let added_review_line = state
            .yaml_composer
            .text()
            .lines()
            .take_while(|line| line.trim() != "routes:")
            .find(|line| line.trim_start().starts_with("review_2:"))
            .expect("serialized newly added review node line");
        assert!(
            added_review_line.contains("kind: review")
                && added_review_line.contains("min_approvals: 2"),
            "expected newly added review node to serialize min_approvals: 2, got: {added_review_line}"
        );

        let verify_idx = state
            .parsed_graph
            .as_ref()
            .expect("parsed graph")
            .nodes
            .iter()
            .position(|n| n.kind == AfStageKind::Verify)
            .expect("verify stage");
        state.change_stage_kind(verify_idx, AfStageKind::Review);
        assert_eq!(
            state.parsed_graph.as_ref().unwrap().nodes[verify_idx].min_approvals,
            Some(2)
        );
        let verify_line = state
            .yaml_composer
            .text()
            .lines()
            .take_while(|line| line.trim() != "routes:")
            .find(|line| line.trim_start().starts_with("verify:"))
            .expect("serialized verify node line");
        assert!(
            verify_line.contains("kind: review") && verify_line.contains("min_approvals: 2"),
            "expected converted verify node block to serialize min_approvals: 2, got: {verify_line}"
        );

        state.change_stage_kind(verify_idx, AfStageKind::Verify);
        assert_eq!(
            state.parsed_graph.as_ref().unwrap().nodes[verify_idx].min_approvals,
            None
        );
        let verify_line_after = state
            .yaml_composer
            .text()
            .lines()
            .take_while(|line| line.trim() != "routes:")
            .find(|line| line.trim_start().starts_with("verify:"))
            .expect("serialized verify node line after revert");
        assert!(
            !verify_line_after.contains("min_approvals"),
            "expected reverted verify node block not to serialize min_approvals, got: {verify_line_after}"
        );
    }

    #[test]
    fn custom_workflow_preserves_min_approvals_three_and_matches_check_and_save() {
        let three_yaml = "\
id: custom-review-three
version: 1
kind: graph
entry: work
nodes:
  work:   {kind: agent_step, phase: executing}
  review: {kind: review, phase: verifying, scope: run, min_approvals: 3}
  done:   {kind: done, disposition: pr}
routes:
  work:   {exited: review}
  review: {approve: done, request-changes: work}
";
        let item = AfCompositionItem {
            id: "custom-review-three".to_string(),
            selector: ".agent-flow/compositions/custom-review-three.yaml".to_string(),
            source: AfCompositionSource::Custom,
            read_only: false,
            cloneable: true,
            label: "custom-review-three".to_string(),
            summary: "custom workflow with 3 approvals".to_string(),
            disposition: Some(desk_protocol::AfCompositionDisposition::Pr),
            rel_path: Some(".agent-flow/compositions/custom-review-three.yaml".to_string()),
            yaml: Some(three_yaml.to_string()),
            clone_yaml: None,
            sha256: Some("b".repeat(64)),
            valid: true,
            digest_expanded: None,
            fuel_bound: None,
            errors: Vec::new(),
            nodes: None,
            edges: None,
            nodes_summary: None,
            has_active_run: Some(false),
            pinned: false,
            selectable: None,
            blocked_reason: None,
            team_pin_conflict: None,
        };

        let mut state = AfWorkflowModalState {
            project_id: "proj-1".to_string(),
            ..Default::default()
        };
        state.load_composition_item(&item);

        let review_node = state
            .parsed_graph
            .as_ref()
            .expect("parsed custom graph")
            .nodes
            .iter()
            .find(|n| n.id == "review")
            .expect("review node");
        assert_eq!(review_node.min_approvals, Some(3));
        assert_eq!(
            format_review_min_approvals_label_ko(review_node.min_approvals),
            "최소 승인 수: 3명 (고정)"
        );

        let check_yaml = state.current_yaml_for_io();
        let (_, req) = state.begin_save().expect("save payload");
        assert_eq!(check_yaml, three_yaml);
        assert_eq!(req.yaml, three_yaml);
        assert_eq!(req.yaml, check_yaml);
    }

    #[test]
    fn custom_block_style_workflow_with_absent_min_approvals_preserves_bytes_except_edited_field_across_check_and_save()
     {
        let block_yaml = "\
# header comment to preserve
id: team-block-flow
version: 1
kind: graph
description: initial description
model: top-level-model
entry: spec
nodes:
  spec:
    kind: spec
    phase: spec_pending
  work:
    kind: agent_step
    phase: executing
    model: node-work-model
    effort: high
    prompt_ref: prompts/work.md
  review:
    kind: review
    phase: verifying
    scope: run
    model: node-review-model
    effort: medium
  done:
    kind: done
    disposition: pr
routes:
  spec:
    baselined: work
  work:
    exited: review
  review:
    approve: done
    request-changes: work
";
        let edited_yaml = block_yaml.replace(
            "description: initial description",
            "description: updated description",
        );
        let item = AfCompositionItem {
            id: "team-block-flow".to_string(),
            selector: ".agent-flow/compositions/team-block-flow.yaml".to_string(),
            source: AfCompositionSource::Custom,
            read_only: false,
            cloneable: true,
            label: "team-block-flow".to_string(),
            summary: "block style workflow".to_string(),
            disposition: Some(desk_protocol::AfCompositionDisposition::Pr),
            rel_path: Some(".agent-flow/compositions/team-block-flow.yaml".to_string()),
            yaml: Some(block_yaml.to_string()),
            clone_yaml: None,
            sha256: Some("b".repeat(64)),
            valid: true,
            digest_expanded: None,
            fuel_bound: None,
            errors: Vec::new(),
            nodes: None,
            edges: None,
            nodes_summary: None,
            has_active_run: Some(false),
            pinned: false,
            selectable: None,
            blocked_reason: None,
            team_pin_conflict: None,
        };

        let mut state = AfWorkflowModalState {
            project_id: "proj-1".to_string(),
            ..Default::default()
        };
        state.load_composition_item(&item);

        let review_node = state
            .parsed_graph
            .as_ref()
            .expect("parsed block graph")
            .nodes
            .iter()
            .find(|n| n.id == "review")
            .expect("review node");
        assert_eq!(review_node.min_approvals, None);
        assert_eq!(
            format_review_min_approvals_label_ko(review_node.min_approvals),
            "최소 승인 수: 2명 (고정)"
        );

        state.switch_tab(AfWorkflowTab::YamlRaw);
        state.yaml_composer.clear();
        state
            .yaml_composer
            .replace_text_in_range(None, &edited_yaml);
        state.yaml_edited_raw = true;
        state.switch_tab(AfWorkflowTab::Stages);
        assert_eq!(state.active_tab, AfWorkflowTab::Stages);
        assert_eq!(state.yaml_parse_error, None);

        let check_yaml = state.current_yaml_for_io();
        let (_, req) = state.begin_save().expect("save payload");
        assert_eq!(check_yaml, edited_yaml);
        assert_eq!(req.yaml, edited_yaml);
        assert_eq!(req.yaml, check_yaml);
    }

    #[test]
    fn adr35_pr10_af_workflow_modal_gates_stage_models_parallel_review_and_effort_max() {
        use desk_protocol::{CAPABILITIES_SCHEMA, CapabilityState, CapabilityUnavailableReason};
        use std::collections::BTreeMap;

        let mut state = AfWorkflowModalState::default();
        state.set_registry(desk_protocol::ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".into(),
                display_name: "Claude".into(),
                aliases: vec![],
                enabled: true,
                setup_label: "Claude".into(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: false,
                model_refresh: desk_protocol::ModelRefreshDto::Background,
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    reasoning_effort: true,
                    af_coding_delegation: true,
                    ..Default::default()
                },
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
                ..Default::default()
            },
        ]));
        state.reset_for_project(1, "proj-1".into(), "Desk".into());
        state.set_picker_providers(crate::model_picker::parse_picker_providers(&[
            desk_protocol::ProviderInfo {
                id: "claude".into(),
                display_name: "Claude".into(),
                capabilities: serde_json::json!({ "reasoningEffort": true }),
                models: vec![serde_json::json!({
                    "id": "opus",
                    "label": "Opus",
                    "efforts": ["low", "medium", "high", "max"],
                    "defaultEffort": "medium"
                })],
            },
        ]));
        state.clone_builtin_template("core-stage1");
        state.select_default_provider(Some("claude"));
        state.select_default_model(Some("opus".into()));

        assert!(!state.stage_models_available());
        assert!(!state.parallel_review_available());
        assert!(!state.effort_max_available());
        assert!(!state.available_default_efforts().iter().any(|e| e == "max"));
        assert!(
            !state
                .available_step_efforts("work")
                .iter()
                .any(|e| e == "max")
        );

        let disabled_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::AfStageModels.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
                (
                    CapabilityId::AfParallelReview.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
                (
                    CapabilityId::AfEffortMax.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
            ]),
            ..Default::default()
        };
        state.set_capabilities(Some(disabled_caps));
        state.select_default_effort(Some("max".into()));
        assert_ne!(state.model_default_effort.as_deref(), Some("max"));
        let (save_disabled, _) = state.begin_save().expect("save without stage models");
        assert!(save_disabled.model_default.is_none());

        let enabled_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::AfStageModels.id().to_string(),
                    CapabilityState::Available,
                ),
                (
                    CapabilityId::AfParallelReview.id().to_string(),
                    CapabilityState::Available,
                ),
                (
                    CapabilityId::AfEffortMax.id().to_string(),
                    CapabilityState::Available,
                ),
            ]),
            ..Default::default()
        };
        state.set_capabilities(Some(enabled_caps));
        assert!(state.stage_models_available());
        assert!(state.parallel_review_available());
        assert!(state.effort_max_available());
        assert!(state.available_default_efforts().iter().any(|e| e == "max"));
        assert!(
            state
                .available_step_efforts("work")
                .iter()
                .any(|e| e == "max")
        );
        state.select_default_effort(Some("max".into()));
        assert_eq!(state.model_default_effort.as_deref(), Some("max"));
        let (save_enabled, _) = state.begin_save().expect("save with stage models");
        assert!(save_enabled.model_default.is_some());
    }

    #[test]
    fn adr35_pr10_r1_effort_max_hidden_cannot_be_newly_chosen_but_preserves_stored_max() {
        use desk_protocol::{
            CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState,
            CapabilityUnavailableReason,
        };
        use std::collections::BTreeMap;

        let mut state = AfWorkflowModalState::default();
        state.set_registry(desk_protocol::ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".into(),
                display_name: "Claude".into(),
                aliases: vec![],
                enabled: true,
                setup_label: "Claude".into(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: false,
                model_refresh: desk_protocol::ModelRefreshDto::Background,
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    reasoning_effort: true,
                    af_coding_delegation: true,
                    ..Default::default()
                },
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
                ..Default::default()
            },
        ]));
        state.reset_for_project(1, "p1".into(), "Demo".into());
        state.set_picker_providers(crate::model_picker::parse_picker_providers(&[
            desk_protocol::ProviderInfo {
                id: "claude".into(),
                display_name: "Claude".into(),
                capabilities: serde_json::json!({ "reasoningEffort": true }),
                models: vec![serde_json::json!({
                    "id": "sonnet",
                    "label": "Sonnet",
                    "efforts": ["medium", "high", "max"],
                    "defaultEffort": "medium"
                })],
            },
        ]));
        state.clone_builtin_template("core-stage1");
        let selected_key = state.selected_flow_default_key().expect("selected key");

        let mut steps = HashMap::new();
        steps.insert(
            "work".to_string(),
            AfStepModelOverride {
                provider: Some("claude".into()),
                model: Some("sonnet".into()),
                effort: Some("max".into()),
            },
        );
        let mut defaults = HashMap::new();
        defaults.insert(
            selected_key,
            AfWorkflowModelDefault {
                provider: Some("claude".into()),
                model: Some("sonnet".into()),
                effort: Some("max".into()),
                steps,
            },
        );
        state.sync_workflow_defaults(defaults);

        let stage_on_effort_off = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::AfStageModels.id().to_string(),
                    CapabilityState::Available,
                ),
                (
                    CapabilityId::AfEffortMax.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
            ]),
            ..Default::default()
        };
        state.set_capabilities(Some(stage_on_effort_off));

        assert!(!state.available_default_efforts().iter().any(|e| e == "max"));
        assert!(
            !state
                .available_step_efforts("work")
                .iter()
                .any(|e| e == "max")
        );
        assert_eq!(state.model_default_effort.as_deref(), Some("max"));
        assert_eq!(
            state
                .model_default_steps
                .get("work")
                .and_then(|s| s.effort.as_deref()),
            Some("max")
        );

        let (_, saved_payload) = state
            .build_model_default_save_payload()
            .expect("save preserves untouched stored max");
        let saved_default = saved_payload.expect("default preserved");
        assert_eq!(saved_default.effort.as_deref(), Some("max"));
        assert_eq!(
            saved_default
                .steps
                .get("work")
                .and_then(|s| s.effort.as_deref()),
            Some("max")
        );
        let (_, apply_all) = state.build_apply_all_model_defaults_payload();
        assert_eq!(apply_all.and_then(|d| d.effort).as_deref(), Some("max"));

        state.select_default_effort(Some("high".into()));
        assert_eq!(state.model_default_effort.as_deref(), Some("high"));
        state.select_default_effort(Some("max".into()));
        assert_eq!(state.model_default_effort.as_deref(), Some("high"));

        state.select_step_effort("work", Some("high".into()));
        assert_eq!(
            state
                .model_default_steps
                .get("work")
                .and_then(|s| s.effort.as_deref()),
            Some("high")
        );
        state.select_step_effort("work", Some("max".into()));
        assert_eq!(
            state
                .model_default_steps
                .get("work")
                .and_then(|s| s.effort.as_deref()),
            Some("high")
        );
    }

    #[test]
    fn adr35_pr10_r2_set_capabilities_then_reset_for_project_preserves_review_slot_effort_max() {
        use desk_protocol::{
            AfReviewDeclaredConfig, AfReviewDeclaredSlot, AfReviewModelOption,
            AfReviewStatusResponse, CAPABILITIES_SCHEMA, Capabilities, CapabilityId,
            CapabilityState, CapabilityUnavailableReason,
        };
        use std::collections::BTreeMap;

        let make_status = || {
            let mut available_models = HashMap::new();
            available_models.insert(
                "claude".to_string(),
                vec![AfReviewModelOption {
                    id: "claude-opus-5-5".to_string(),
                    label: Some("Opus".to_string()),
                    efforts: vec!["medium".to_string(), "high".to_string(), "max".to_string()],
                    default_effort: Some("high".to_string()),
                }],
            );
            let mut supports_effort = HashMap::new();
            supports_effort.insert("claude".to_string(), true);
            AfReviewStatusResponse {
                project_id: "p1".to_string(),
                supports_review_config: true,
                supports_policy_config: false,
                degraded_reason: None,
                kit_capabilities: vec!["afdesk/6".to_string()],
                profile: Some("2".to_string()),
                backend: Some("local".to_string()),
                floor: "single".to_string(),
                required: 1,
                usable_count: 1,
                legacy_max_slot_cap: Some(2),
                runner_max_parallel_cap: Some(1),
                max_parallel_cap: 1,
                recommended_max_parallel: 1,
                effective_max_parallel: Some(1),
                independent_provider_count: Some(1),
                min_rounds_cap: Some(1),
                max_rounds_cap: Some(3),
                drift: "none".to_string(),
                revision: None,
                policy: None,
                has_extended_policy: false,
                policy_parse_error: None,
                stack_policies: Vec::new(),
                stack_conflict: false,
                declared: AfReviewDeclaredConfig {
                    slots: vec![AfReviewDeclaredSlot {
                        provider: "claude".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    }],
                    max_parallel: 1,
                },
                units: Vec::new(),
                available_models,
                supports_effort,
                checked_at: "2026-12-10T00:00:00Z".to_string(),
            }
        };

        let mut state = AfWorkflowModalState::default();
        let enabled_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(
                CapabilityId::AfEffortMax.id().to_string(),
                CapabilityState::Available,
            )]),
            ..Default::default()
        };
        state.set_capabilities(Some(enabled_caps));
        state.reset_for_project(1, "p1".into(), "Demo".into());
        state.review.apply_status_result(Ok(make_status()));

        let mut seen_enabled = Vec::new();
        for _ in 0..5 {
            let allow_max = state.effort_max_available();
            let req = state
                .review
                .cycle_slot_effort("claude", allow_max)
                .expect("cycle review slot effort when enabled");
            seen_enabled.push(req.slots[0].effort.clone());
        }
        assert!(
            seen_enabled.iter().any(|e| e.as_deref() == Some("max")),
            "set_capabilities(Available) -> reset_for_project must still allow cycling to max"
        );

        let disabled_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(
                CapabilityId::AfEffortMax.id().to_string(),
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::Disabled,
                },
            )]),
            ..Default::default()
        };
        state.set_capabilities(Some(disabled_caps));
        state.reset_for_project(2, "p1".into(), "Demo".into());
        state.review.apply_status_result(Ok(make_status()));

        let mut seen_disabled = Vec::new();
        for _ in 0..5 {
            let allow_max = state.effort_max_available();
            let req = state
                .review
                .cycle_slot_effort("claude", allow_max)
                .expect("cycle review slot effort when disabled");
            seen_disabled.push(req.slots[0].effort.clone());
        }
        assert!(
            !seen_disabled.iter().any(|e| e.as_deref() == Some("max")),
            "Disabled af.effort_max must exclude max after reset_for_project"
        );
    }

    #[test]
    fn clone_builtin_template_prefers_clone_yaml_and_falls_back_to_yaml() {
        let mut doc_item = sample_builtin_item();
        doc_item.id = "doc-stage1".to_string();
        doc_item.selector = "doc-stage1".to_string();
        doc_item.disposition = Some(desk_protocol::AfCompositionDisposition::Report);
        doc_item.yaml = Some(
            "id: doc-stage1\nversion: 1\nkind: graph\nentry: spec\nnodes:\n  spec: {kind: spec, phase: spec_pending}\n  work: {kind: agent_step, phase: executing, collector: true, rounds_max: policy.review_rounds_max}\n  findings: {kind: findings, phase: verifying}\n  decide: {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}\n  done: {kind: done, disposition: report}\nroutes:\n  spec: {baselined: work}\n  work: {exited: findings}\n  findings: {bound: decide, unbound: work}\n  decide: {approve: done, reject: work, skipped: '@blocked'}\n".to_string(),
        );
        doc_item.clone_yaml = Some(
            "id: doc-stage1\nversion: 1\nkind: graph\nentry: spec\nnodes:\n  spec: {kind: spec, phase: spec_pending}\n  work: {kind: agent_step, phase: executing, collector: true, rounds_max: policy.review_rounds_max}\n  findings: {kind: findings, phase: verifying, doc_gates: true}\n  decide: {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}\n  done: {kind: done, disposition: report}\nroutes:\n  spec: {baselined: work}\n  work: {exited: findings}\n  findings: {bound: decide, unbound: work}\n  decide: {approve: done, reject: work, skipped: '@blocked'}\n".to_string(),
        );

        let mut fig_item = sample_builtin_item();
        fig_item.id = "figure-out".to_string();
        fig_item.selector = "figure-out".to_string();
        fig_item.disposition = Some(desk_protocol::AfCompositionDisposition::Report);
        fig_item.yaml = Some(
            "id: figure-out\nversion: 1\nkind: graph\nentry: spec\nnodes:\n  spec: {kind: spec, phase: spec_pending}\n  explore: {kind: agent_step, phase: executing, collector: true, rounds_max: policy.review_rounds_max}\n  findings: {kind: findings, phase: verifying}\n  decide: {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}\n  done: {kind: done, disposition: report}\nroutes:\n  spec: {baselined: explore}\n  explore: {exited: findings}\n  findings: {bound: decide, unbound: explore}\n  decide: {approve: done, reject: explore, skipped: '@blocked'}\n".to_string(),
        );
        fig_item.clone_yaml = None;

        let mut state = AfWorkflowModalState {
            builtins: vec![doc_item, fig_item],
            ..Default::default()
        };

        state.clone_builtin_template("doc-stage1");
        assert!(state.yaml_composer.text().contains("doc_gates: true"));

        state.clone_builtin_template("figure-out");
        assert!(state.yaml_composer.text().contains("explore:"));
        assert!(!state.yaml_composer.text().contains("doc_gates: true"));
    }
}
