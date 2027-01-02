use crate::theme::dim;
use crate::ui_components::{
    render_body_title_bold, render_fill_row, render_fixed_column_sm, render_fixed_row_between,
    render_padded_section_column, render_wrap_row_between_fit,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{
    AfCompositionDisposition, AfCompositionItem, AfCompositionKitStatus, AfCompositionListResponse,
    AfCompositionSource, AfStartRunOutcome, AfStartRunRequest, AfTeamCompositionPin, Capabilities,
    CapabilityId, ProviderRegistry, filter_af_efforts, is_capability_available,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink, floor_char_boundary};
use crate::model_picker::{
    EffortClampReason, ModelApplyScope, ModelAvailabilityStatus, ModelSelectionSource,
    PickerModelOption, PickerProvider, clamp_effort_for_model_with_reason, effort_label_ko,
};
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, border, danger_pill_colors, primary_action_style, radius,
    space, status_pill, type_scale,
};

use super::af_workflow_codec::{
    AfStageKind, AfWorkflowModelDefault, StartRefusalActionKind, StartRefusalBannerKo,
    af_provider_display_name, available_af_efforts_for_model, builtin_flow_label_ko,
    clamp_af_effort_for_model, format_start_refusal_ko, format_unfinished_start_ko,
    lookup_workflow_default, normalize_af_provider_id, parse_v2_composition_yaml,
    resolve_af_models_for_provider,
};
use super::review_slots_panel::render_preflight_banner;

actions!(desk_af_start_modal, [AfStartModalPaste]);

fn is_managed_only_team_pin(id: &str, version: u64) -> bool {
    matches!((id, version), ("parallel", 1) | ("orchestrate", 1))
}

pub type AfStartClickHandler = Rc<dyn Fn(&mut Window, &mut App)>;
pub type AfStartClickProbe = Rc<RefCell<HashMap<&'static str, AfStartClickHandler>>>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AfStartProviderChoice {
    #[default]
    FollowDefault,
    Provider(String),
}

fn start_model_hidden_notice(provider_id: &str) -> String {
    format!("{provider_id} 관리 모드 비용 미관측 · 모델 없이 host 세션 워커로 시작합니다.")
}

fn supports_af_coding_delegation(registry: &ProviderRegistry, raw: &str) -> bool {
    registry
        .resolve(raw)
        .is_some_and(|desc| desc.enabled && desc.capabilities.af_coding_delegation)
}

fn first_coding_delegation_provider(registry: &ProviderRegistry) -> Option<String> {
    registry
        .descriptors()
        .iter()
        .find(|desc| desc.enabled && desc.capabilities.af_coding_delegation)
        .map(|desc| desc.id.clone())
}

impl AfStartProviderChoice {
    pub fn label_ko(
        &self,
        registry: &ProviderRegistry,
        default_provider: &str,
        providers: &[PickerProvider],
    ) -> String {
        match self {
            Self::FollowDefault => {
                let resolved = normalize_af_provider_id(registry, default_provider)
                    .or_else(|| first_coding_delegation_provider(registry))
                    .unwrap_or_default();
                let display = af_provider_display_name(registry, &resolved, providers);
                if display.is_empty() {
                    "기본값 따름".to_string()
                } else {
                    format!("기본값 따름 ({display})")
                }
            }
            Self::Provider(id) => af_provider_display_name(registry, id, providers),
        }
    }

    pub fn resolve_wire_provider(
        &self,
        registry: &ProviderRegistry,
        default_provider: &str,
        _providers: &[PickerProvider],
    ) -> String {
        match self {
            Self::FollowDefault => normalize_af_provider_id(registry, default_provider)
                .or_else(|| first_coding_delegation_provider(registry))
                .unwrap_or_default(),
            Self::Provider(id) => {
                normalize_af_provider_id(registry, id).unwrap_or_else(|| id.trim().to_string())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AfStartInputField {
    #[default]
    Title,
    Task,
}

#[derive(Clone)]
pub struct AfStartModalCallbacks {
    pub on_submit: Arc<dyn Fn(AfStartRunRequest) + Send + Sync>,
    pub on_open_workflow_editor: Arc<dyn Fn(String, Option<String>) + Send + Sync>,
    pub on_install_kit: Arc<dyn Fn(String) + Send + Sync>,
    pub on_refresh_models: Arc<dyn Fn(String) + Send + Sync>,
    pub on_open_tasks_pr: Arc<dyn Fn() + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AfStartModelSource {
    #[default]
    None,
    WorkflowDefault,
    ManualOverride,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfStartResolvedModelPreview {
    pub apply_scope: ModelApplyScope,
    pub wire_provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub provider_source: ModelSelectionSource,
    pub model_source: Option<ModelSelectionSource>,
    pub effort_source: Option<ModelSelectionSource>,
    pub effort_clamp: Option<EffortClampReason>,
    pub availability: ModelAvailabilityStatus,
    pub step_overrides: Vec<(String, String)>,
    pub can_reset_to_default: bool,
}

impl AfStartResolvedModelPreview {
    pub fn source_summary_ko(&self) -> String {
        if self.availability.is_unverified_or_blocked() {
            return self.availability.label_ko();
        }
        match (self.model_source, self.effort_source) {
            (Some(ms), Some(es)) if ms != es => {
                format!("모델: {} · 강도: {}", ms.label_ko(), es.label_ko())
            }
            (Some(ms), _) => ms.label_ko().to_string(),
            (None, Some(es)) => format!("모델: 기본값 사용 · 강도: {}", es.label_ko()),
            (None, None) => format!("{} · 기본값 사용", self.provider_source.label_ko()),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AfStartModalState {
    pub registry: ProviderRegistry,
    pub project_id: String,
    pub project_name: String,
    pub default_provider: String,
    pub picker_providers: Vec<PickerProvider>,
    observed_runners: HashSet<String>,
    disabled_providers: HashSet<String>,
    choice_revision: u64,
    pub workflow_defaults: HashMap<String, AfWorkflowModelDefault>,
    pub builtins: Vec<AfCompositionItem>,
    pub customs: Vec<AfCompositionItem>,
    pub kit: AfCompositionKitStatus,
    pub hidden_custom_count: usize,
    pub hidden_custom_report_count: usize,
    pub flow_reselection_needed: bool,
    pub pinned_composition: Option<AfTeamCompositionPin>,
    pub selected_selector: String,
    pub provider_choice: AfStartProviderChoice,
    pub selected_model: Option<String>,
    pub selected_effort: Option<String>,
    pub model_source: AfStartModelSource,
    pub needs_reselection: bool,
    pub active_field: AfStartInputField,
    pub title_composer: ComposerBuffer,
    pub task_composer: ComposerBuffer,
    pub loading_compositions: bool,
    pub submitting: bool,
    pub validation_error_ko: Option<String>,
    pub refusal_banner: Option<StartRefusalBannerKo>,
    pub diagnostics_open: bool,
    pub review_status: Option<desk_protocol::AfReviewStatusResponse>,
    pub review_preflight: Option<desk_protocol::AfReviewPreflightSummary>,
    pub selected_detail: Option<desk_protocol::AfCompositionDetailResponse>,
    pub detail_loading: bool,
    pub detail_error_ko: Option<String>,
    pub detail_request_gen: u64,
    pub capabilities: Option<Capabilities>,
}

impl AfStartModalState {
    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        if self.registry == registry {
            return;
        }
        let previous = self.wire_provider();
        self.registry = registry;
        self.choice_revision += 1;
        if self.model_source != AfStartModelSource::None
            && (self.wire_provider() != previous || !self.provider_available(&previous))
        {
            self.needs_reselection = true;
        }
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>) {
        self.capabilities = capabilities;
        if self.model_source != AfStartModelSource::ManualOverride {
            self.apply_workflow_default_for_selected();
        }
        self.reconcile_selected_model();
        if !self.effort_max_available() && self.selected_effort.as_deref() == Some("max") {
            self.selected_effort = None;
        }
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

    pub fn unverified_start_models_available(&self) -> bool {
        is_capability_available(
            self.capabilities.as_ref(),
            CapabilityId::AfUnverifiedStartModels,
        )
    }

    pub fn reset_for_project(
        &mut self,
        project_id: String,
        project_name: String,
        default_provider: String,
    ) {
        self.project_id = project_id;
        self.project_name = project_name;
        self.needs_reselection = false;
        self.choice_revision += 1;
        self.default_provider = normalize_af_provider_id(&self.registry, &default_provider)
            .or_else(|| first_coding_delegation_provider(&self.registry))
            .unwrap_or_default();
        self.builtins.clear();
        self.customs.clear();
        self.kit = AfCompositionKitStatus::default();
        self.hidden_custom_count = 0;
        self.hidden_custom_report_count = 0;
        self.flow_reselection_needed = false;
        self.selected_selector = "core-stage1".to_string();
        self.pinned_composition = None;
        self.active_field = AfStartInputField::Title;
        self.title_composer.clear();
        self.task_composer.clear();
        self.loading_compositions = true;
        self.submitting = false;
        self.validation_error_ko = None;
        self.refusal_banner = None;
        self.diagnostics_open = false;
        self.review_status = None;
        self.review_preflight = None;
        self.clear_composition_detail();
        self.apply_workflow_default_for_selected();
    }

    pub(crate) fn set_runner_catalog(
        &mut self,
        mut providers: Vec<PickerProvider>,
        disabled: impl Fn(&str) -> bool,
    ) {
        let active = self.wire_provider();
        let was_disabled = self.disabled_providers.contains(&active);
        self.disabled_providers.clear();
        for provider in self.registry.descriptors() {
            if disabled(&provider.id) {
                self.disabled_providers.insert(provider.id.clone());
            }
        }
        if self.disabled_providers.contains(&active) != was_disabled {
            self.choice_revision += 1;
        }
        self.remember_runners(&providers);
        providers.retain(|p| !self.disabled_providers.contains(&p.id));
        self.update_catalog(providers);
    }

    fn remember_runners(&mut self, providers: &[PickerProvider]) {
        for provider in providers {
            if !self.observed_runners.contains(&provider.id) {
                self.observed_runners.insert(provider.id.clone());
            }
        }
    }

    pub fn set_picker_providers(&mut self, providers: Vec<PickerProvider>) {
        self.remember_runners(&providers);
        self.update_catalog(providers);
    }

    fn update_catalog(&mut self, providers: Vec<PickerProvider>) {
        if self.picker_providers == providers {
            if self.model_source != AfStartModelSource::None && !self.manual_provider_available() {
                self.needs_reselection = true;
            }
            return;
        }
        self.choice_revision += 1;
        let previous = self.wire_provider();
        self.picker_providers = providers;
        if self.model_source != AfStartModelSource::None {
            if !self.provider_available(&previous) || self.wire_provider() != previous {
                self.needs_reselection = true;
            }
            self.reconcile_selected_model();
        }
        if self.model_source != AfStartModelSource::ManualOverride && !self.needs_reselection {
            self.apply_workflow_default_for_selected();
        }
        let wire = self.provider_choice.resolve_wire_provider(
            &self.registry,
            &self.default_provider,
            &self.picker_providers,
        );
        if let Some(current_effort) = self.selected_effort.as_deref() {
            let clamped = clamp_af_effort_for_model(
                &self.registry,
                &self.picker_providers,
                &wire,
                self.selected_model.as_deref(),
                Some(current_effort),
                self.effort_max_available(),
            );
            self.selected_effort =
                if !self.effort_max_available() && clamped.as_deref() == Some("max") {
                    None
                } else {
                    clamped
                };
        }
    }

    pub fn sync_workflow_defaults(&mut self, defaults: HashMap<String, AfWorkflowModelDefault>) {
        self.workflow_defaults = defaults;
        if self.model_source != AfStartModelSource::ManualOverride {
            self.apply_workflow_default_for_selected();
        }
    }

    pub fn clear_composition_detail(&mut self) {
        self.detail_request_gen = self.detail_request_gen.wrapping_add(1);
        self.selected_detail = None;
        self.detail_loading = false;
        self.detail_error_ko = None;
    }

    pub fn apply_composition_detail(
        &mut self,
        request_gen: u64,
        project_id: &str,
        composition_id: &str,
        result: Result<desk_protocol::AfCompositionDetailResponse, String>,
    ) -> bool {
        if self.detail_request_gen != request_gen || self.project_id != project_id {
            return false;
        }
        let matches_selected = self
            .selected_flow()
            .is_some_and(|item| item.id == composition_id);
        if !matches_selected {
            return false;
        }
        self.detail_loading = false;
        match result {
            Ok(detail) => {
                if detail.project != project_id || detail.item.id != composition_id {
                    self.selected_detail = None;
                    self.detail_error_ko = Some("구성 상세 대상이 일치하지 않습니다.".to_string());
                    return true;
                }
                self.selected_detail = Some(detail);
                self.detail_error_ko = None;
            }
            Err(err) => {
                self.selected_detail = None;
                self.detail_error_ko = Some(err);
            }
        }
        true
    }

    pub fn select_composition(&mut self, selector: String) {
        if self
            .all_flows()
            .any(|item| item.selector == selector && item.is_blocked_by_team_pin())
        {
            return;
        }
        self.selected_selector = selector;
        self.flow_reselection_needed = false;
        self.choice_revision += 1;
        self.clear_composition_detail();
        self.apply_workflow_default_for_selected();
    }

    pub fn apply_workflow_default_for_selected(&mut self) {
        if !self.stage_models_available() {
            self.provider_choice = AfStartProviderChoice::FollowDefault;
            self.selected_model = None;
            self.selected_effort = None;
            self.model_source = AfStartModelSource::None;
            return;
        }
        let saved =
            lookup_workflow_default(&self.workflow_defaults, &self.selected_selector).cloned();
        if let Some(def) = saved.filter(|d| !d.is_empty()) {
            self.provider_choice = def
                .provider
                .as_deref()
                .and_then(|p| normalize_af_provider_id(&self.registry, p))
                .map(AfStartProviderChoice::Provider)
                .unwrap_or(AfStartProviderChoice::FollowDefault);
            self.selected_model = def.model.as_deref().and_then(|id| self.listed_model_id(id));
            let wire = self.provider_choice.resolve_wire_provider(
                &self.registry,
                &self.default_provider,
                &self.picker_providers,
            );
            let clamped = if self.selected_model.is_some() {
                clamp_af_effort_for_model(
                    &self.registry,
                    &self.picker_providers,
                    &wire,
                    self.selected_model.as_deref(),
                    def.effort.as_deref(),
                    self.effort_max_available(),
                )
            } else {
                None
            };
            self.selected_effort =
                if !self.effort_max_available() && clamped.as_deref() == Some("max") {
                    None
                } else {
                    clamped
                };
            self.model_source = AfStartModelSource::WorkflowDefault;
        } else {
            self.provider_choice = AfStartProviderChoice::FollowDefault;
            self.selected_model = None;
            self.selected_effort = None;
            self.model_source = AfStartModelSource::None;
        }
    }

    pub fn available_provider_choices(&self) -> Vec<AfStartProviderChoice> {
        let mut choices = vec![AfStartProviderChoice::FollowDefault];
        if !self.picker_providers.is_empty() {
            for prov in &self.picker_providers {
                if let Some(norm) = normalize_af_provider_id(&self.registry, &prov.id)
                    && supports_af_coding_delegation(&self.registry, &norm)
                {
                    let choice = AfStartProviderChoice::Provider(norm);
                    if !choices.contains(&choice) {
                        choices.push(choice);
                    }
                }
            }
        }
        for desc in self.registry.descriptors() {
            if desc.enabled
                && desc.capabilities.af_coding_delegation
                && self.provider_available(&desc.id)
            {
                let choice = AfStartProviderChoice::Provider(desc.id.clone());
                if !choices.contains(&choice) {
                    choices.push(choice);
                }
            }
        }
        if let AfStartProviderChoice::Provider(active) = &self.provider_choice
            && let Some(norm) = normalize_af_provider_id(&self.registry, active)
            && self.provider_available(&norm)
        {
            let choice = AfStartProviderChoice::Provider(norm);
            if !choices.contains(&choice) {
                choices.push(choice);
            }
        }
        choices
    }

    pub fn unsupported_provider_choices(&self) -> Vec<(String, String, &'static str)> {
        let mut out: Vec<(String, String, &'static str)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for prov in &self.picker_providers {
            let Some(norm) = normalize_af_provider_id(&self.registry, &prov.id) else {
                continue;
            };
            if self.disabled_providers.contains(&norm) || !seen.insert(norm.clone()) {
                continue;
            }
            if let Some(desc) = self.registry.resolve(&norm)
                && desc.enabled
                && !desc.capabilities.af_coding_delegation
            {
                let display =
                    af_provider_display_name(&self.registry, &norm, &self.picker_providers);
                out.push((norm, display, "개발 작업 위임 미지원"));
            }
        }
        for desc in self.registry.descriptors() {
            if !desc.enabled
                || desc.capabilities.af_coding_delegation
                || self.disabled_providers.contains(&desc.id)
                || !seen.insert(desc.id.clone())
            {
                continue;
            }
            let display =
                af_provider_display_name(&self.registry, &desc.id, &self.picker_providers);
            out.push((desc.id.clone(), display, "개발 작업 위임 미지원"));
        }
        out
    }

    pub fn active_provider_unsupported_title_ko(&self) -> &'static str {
        match (&self.provider_choice, self.model_source) {
            (AfStartProviderChoice::FollowDefault, _) => "기본 제공자 미지원",
            (AfStartProviderChoice::Provider(_), AfStartModelSource::WorkflowDefault) => {
                "작업 흐름에 저장된 제공자 미지원"
            }
            (AfStartProviderChoice::Provider(_), _) => "선택한 제공자 미지원",
        }
    }

    pub fn active_provider_unsupported_reason_ko(&self) -> Option<String> {
        let wire = self.wire_provider();
        if wire.trim().is_empty() || self.disabled_providers.contains(&wire) {
            return None;
        }
        if supports_af_coding_delegation(&self.registry, &wire) {
            return None;
        }
        let display = af_provider_display_name(&self.registry, &wire, &self.picker_providers);
        let label = if display.trim().is_empty() {
            wire
        } else {
            display
        };
        Some(format!(
            "{label}은(는) 개발 작업 위임을 지원하지 않아 바로 시작할 수 없습니다. 지원하는 제공자를 직접 선택해 주세요."
        ))
    }

    pub fn selected_workflow_step_override_count(&self) -> usize {
        lookup_workflow_default(&self.workflow_defaults, &self.selected_selector)
            .map(|d| d.steps.len())
            .unwrap_or(0)
    }

    pub fn reset_to_workflow_default(&mut self) {
        self.needs_reselection = false;
        self.choice_revision += 1;
        self.apply_workflow_default_for_selected();
    }

    pub fn resolve_execution_preview(&self) -> AfStartResolvedModelPreview {
        let wire_provider = self.wire_provider();
        let saved = lookup_workflow_default(&self.workflow_defaults, &self.selected_selector);
        let provider_info = self
            .picker_providers
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(&wire_provider));
        let explicit_accepted = !self.models_hidden_for(&wire_provider);
        let listed_model = self
            .selected_model
            .as_deref()
            .and_then(|id| self.listed_model_id(id));
        let effective_model = if explicit_accepted {
            listed_model.clone()
        } else {
            None
        };
        let effective_effort = if effective_model.is_some() {
            self.selected_effort
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && (self.effort_max_available() || *s != "max"))
                .map(ToOwned::to_owned)
        } else {
            None
        };
        let availability = if self.active_provider_unsupported_reason_ko().is_some() {
            ModelAvailabilityStatus::ProviderNotReady
        } else if !self.manual_provider_available()
            || self.disabled_providers.contains(&wire_provider)
        {
            ModelAvailabilityStatus::ProviderDisabled
        } else if !explicit_accepted {
            ModelAvailabilityStatus::ExplicitModelNotApplied
        } else if provider_info
            .is_some_and(|p| p.models.is_empty() && p.discovery_status.as_deref() == Some("failed"))
        {
            ModelAvailabilityStatus::DiscoveryFailed {
                error: provider_info.and_then(|p| p.discovery_error.clone()),
            }
        } else if provider_info.is_some_and(|p| {
            p.models.is_empty() && matches!(p.discovery_status.as_deref(), None | Some("pending"))
        }) {
            ModelAvailabilityStatus::DiscoveryPending
        } else if self.needs_reselection
            || (self.selected_model.is_some() && listed_model.is_none())
        {
            let requested = self
                .selected_model
                .clone()
                .or_else(|| saved.and_then(|d| d.model.clone()))
                .unwrap_or_else(|| wire_provider.clone());
            ModelAvailabilityStatus::UnsupportedModel { requested }
        } else if effective_model.is_none() {
            ModelAvailabilityStatus::UseProviderDefault
        } else {
            ModelAvailabilityStatus::Ready
        };
        let requested_workflow_effort = saved
            .and_then(|d| d.effort.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let effort_clamp = if !availability.is_unverified_or_blocked()
            && self.model_source == AfStartModelSource::WorkflowDefault
            && effective_model.is_some()
            && let Some(req) = requested_workflow_effort
        {
            if !self.effort_max_available() && req == "max" {
                match effective_effort.as_deref() {
                    Some(res) => Some(EffortClampReason::UnsupportedTierClamped {
                        requested: req.to_string(),
                        resolved: res.to_string(),
                    }),
                    None => Some(EffortClampReason::ModelUnsupported {
                        requested: req.to_string(),
                    }),
                }
            } else {
                provider_info.map(|p| {
                    clamp_effort_for_model_with_reason(p, effective_model.as_deref(), Some(req))
                        .reason
                })
            }
        } else {
            None
        };
        let provider_source = match self.model_source {
            AfStartModelSource::ManualOverride => ModelSelectionSource::RunManualOverride,
            AfStartModelSource::WorkflowDefault => ModelSelectionSource::WorkflowDefault,
            AfStartModelSource::None => ModelSelectionSource::ProviderDefault,
        };
        let model_source = if effective_model.is_some() {
            Some(provider_source)
        } else {
            None
        };
        let effort_source = if effective_effort.is_some() {
            Some(provider_source)
        } else {
            None
        };
        let mut step_overrides: Vec<(String, String)> = saved
            .map(|def| {
                let mut rows: Vec<(String, String)> = def
                    .steps
                    .iter()
                    .map(|(step_id, ov)| {
                        let mut parts = Vec::new();
                        if let Some(p) = ov.provider.as_deref().filter(|s| !s.trim().is_empty()) {
                            parts.push(af_provider_display_name(
                                &self.registry,
                                p,
                                &self.picker_providers,
                            ));
                        }
                        if let Some(m) = ov.model.as_deref().filter(|s| !s.trim().is_empty()) {
                            parts.push(m.to_string());
                        }
                        if let Some(e) = ov.effort.as_deref().filter(|s| !s.trim().is_empty()) {
                            parts.push(effort_label_ko(e));
                        }
                        let desc = if parts.is_empty() {
                            "기본값 사용".to_string()
                        } else {
                            parts.join(" · ")
                        };
                        (step_id.clone(), desc)
                    })
                    .collect();
                rows.sort_by(|a, b| a.0.cmp(&b.0));
                rows
            })
            .unwrap_or_default();
        if !self.stage_models_available() {
            step_overrides.clear();
        }
        AfStartResolvedModelPreview {
            apply_scope: ModelApplyScope::ThisRun,
            wire_provider,
            model: effective_model,
            effort: effective_effort,
            provider_source,
            model_source,
            effort_source,
            effort_clamp,
            availability,
            step_overrides,
            can_reset_to_default: self.model_source == AfStartModelSource::ManualOverride,
        }
    }

    pub fn available_models(&self) -> Vec<PickerModelOption> {
        self.models_for(&self.wire_provider())
    }

    fn models_for(&self, provider: &str) -> Vec<PickerModelOption> {
        if self.models_hidden_for(provider) {
            return Vec::new();
        }
        resolve_af_models_for_provider(&self.registry, &self.picker_providers, provider)
    }

    fn wire_provider(&self) -> String {
        self.provider_choice.resolve_wire_provider(
            &self.registry,
            &self.default_provider,
            &self.picker_providers,
        )
    }

    fn models_hidden_for(&self, provider: &str) -> bool {
        !self.unverified_start_models_available()
            && self.registry.hides_unverified_start_models(provider)
    }

    fn listed_model_id(&self, id: &str) -> Option<String> {
        self.listed_model_for(&self.wire_provider(), id)
    }

    fn listed_model_for(&self, provider: &str, id: &str) -> Option<String> {
        self.models_for(provider)
            .into_iter()
            .find(|m| m.id == id || m.resolved_id.as_deref() == Some(id))
            .map(|m| m.id)
    }

    fn reconcile_selected_model(&mut self) {
        if let Some(id) = self.selected_model.as_deref() {
            if let Some(listed) = self.listed_model_id(id) {
                self.selected_model = Some(listed);
                return;
            }
            self.needs_reselection = true;
        }
        self.selected_effort = None;
    }

    fn workflow_badge(&self, selector: &str) -> Option<String> {
        let mut saved = lookup_workflow_default(&self.workflow_defaults, selector)?.clone();
        let provider = normalize_af_provider_id(
            &self.registry,
            saved.provider.as_deref().unwrap_or(&self.default_provider),
        );
        saved.model = saved.model.as_deref().and_then(|id| {
            let provider_id = provider.as_deref()?;
            self.listed_model_for(provider_id, id)
        });
        saved.badge_label_with_providers_ko(&self.registry, &self.picker_providers)
    }

    pub fn available_efforts(&self) -> Vec<String> {
        let wire = self.provider_choice.resolve_wire_provider(
            &self.registry,
            &self.default_provider,
            &self.picker_providers,
        );
        filter_af_efforts(
            available_af_efforts_for_model(
                &self.registry,
                &self.picker_providers,
                &wire,
                self.selected_model.as_deref(),
            ),
            self.effort_max_available(),
        )
    }

    fn provider_available(&self, id: &str) -> bool {
        supports_af_coding_delegation(&self.registry, id)
            && !self.disabled_providers.contains(id)
            && (!self.observed_runners.contains(id)
                || self
                    .picker_providers
                    .iter()
                    .any(|provider| provider.id == id))
    }

    fn manual_provider_available(&self) -> bool {
        self.provider_available(&self.wire_provider())
    }

    fn select_rendered_model(&mut self, revision: u64, model: Option<String>) {
        if self.choice_revision == revision {
            self.select_model(model);
        }
    }

    pub fn select_provider(&mut self, choice: AfStartProviderChoice) {
        self.choice_revision += 1;
        if self.provider_choice != choice {
            self.provider_choice = choice;
            self.selected_model = None;
            self.selected_effort = None;
        }
        self.needs_reselection = !self.manual_provider_available()
            || self
                .selected_model
                .as_deref()
                .is_some_and(|id| self.listed_model_id(id).is_none());
        self.model_source = AfStartModelSource::ManualOverride;
    }

    pub fn select_model(&mut self, model_id: Option<String>) {
        let normalized = model_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
            .map(str::to_string);
        if !self.manual_provider_available() {
            return;
        }
        self.selected_model = match normalized {
            Some(id) => {
                let Some(listed) = self.listed_model_id(&id) else {
                    return;
                };
                Some(listed)
            }
            None => None,
        };
        self.choice_revision += 1;
        self.needs_reselection = false;
        self.model_source = AfStartModelSource::ManualOverride;
        if self.selected_model.is_none() {
            self.selected_effort = None;
            return;
        }
        let wire = self.provider_choice.resolve_wire_provider(
            &self.registry,
            &self.default_provider,
            &self.picker_providers,
        );
        if let Some(current_effort) = self.selected_effort.as_deref() {
            let clamped = clamp_af_effort_for_model(
                &self.registry,
                &self.picker_providers,
                &wire,
                self.selected_model.as_deref(),
                Some(current_effort),
                self.effort_max_available(),
            );
            self.selected_effort =
                if !self.effort_max_available() && clamped.as_deref() == Some("max") {
                    None
                } else {
                    clamped
                };
        }
    }

    pub fn select_effort(&mut self, effort: Option<String>) {
        self.model_source = AfStartModelSource::ManualOverride;
        if self.selected_model.is_none() {
            self.selected_effort = None;
            return;
        }
        let wire = self.provider_choice.resolve_wire_provider(
            &self.registry,
            &self.default_provider,
            &self.picker_providers,
        );
        let requested = effort.filter(|e| self.effort_max_available() || e.trim() != "max");
        let clamped = clamp_af_effort_for_model(
            &self.registry,
            &self.picker_providers,
            &wire,
            self.selected_model.as_deref(),
            requested.as_deref(),
            self.effort_max_available(),
        );
        self.selected_effort = if !self.effort_max_available() && clamped.as_deref() == Some("max")
        {
            None
        } else {
            clamped
        };
    }

    pub fn apply_compositions(&mut self, resp: AfCompositionListResponse) {
        self.loading_compositions = false;
        self.kit = resp.kit.clone();
        self.pinned_composition = resp.pinned_composition;
        self.builtins = resp.builtins;
        let previous_selector = self.selected_selector.clone();
        let mut hidden_custom_count = 0usize;
        let mut hidden_custom_report_count = 0usize;
        let mut filtered_out_selected = false;
        let mut customs = Vec::new();
        for item in resp.customs {
            let is_report = item.disposition == Some(AfCompositionDisposition::Report);
            if !resp.kit.supports_custom_workflows {
                hidden_custom_count += 1;
                if is_report {
                    hidden_custom_report_count += 1;
                }
                if item.selector == previous_selector || item.id == previous_selector {
                    filtered_out_selected = true;
                }
                continue;
            }
            if is_report && !resp.kit.supports_custom_report_workflows {
                hidden_custom_report_count += 1;
                if item.selector == previous_selector || item.id == previous_selector {
                    filtered_out_selected = true;
                }
                continue;
            }
            customs.push(item);
        }
        self.customs = customs;
        self.hidden_custom_count = hidden_custom_count;
        self.hidden_custom_report_count = hidden_custom_report_count;
        let current = self
            .all_flows()
            .find(|item| item.selector == self.selected_selector);
        let keep_current = current.is_some_and(|item| {
            !item.is_blocked_by_team_pin()
                && (self.pinned_composition.is_none() || item.pinned || item.is_selectable())
        });
        if filtered_out_selected {
            let pinned_choice = self
                .all_flows()
                .find(|item| item.pinned && item.is_selectable())
                .or_else(|| self.all_flows().find(|item| item.pinned))
                .or_else(|| {
                    self.pinned_composition
                        .as_ref()
                        .and_then(AfTeamCompositionPin::selector)
                        .and_then(|sel| self.all_flows().find(|item| item.selector == sel))
                });
            if let Some(choice) = pinned_choice {
                self.selected_selector = choice.selector.clone();
                self.flow_reselection_needed = false;
            } else {
                self.flow_reselection_needed = true;
                self.clear_composition_detail();
            }
        } else if !keep_current {
            self.flow_reselection_needed = false;
            let pinned_choice = self
                .all_flows()
                .find(|item| item.pinned && item.is_selectable())
                .or_else(|| self.all_flows().find(|item| item.pinned))
                .or_else(|| {
                    self.pinned_composition
                        .as_ref()
                        .and_then(AfTeamCompositionPin::selector)
                        .and_then(|sel| self.all_flows().find(|item| item.selector == sel))
                });
            self.selected_selector = pinned_choice
                .or_else(|| self.builtins.iter().find(|b| b.id == "core-stage1"))
                .or_else(|| self.builtins.first())
                .or_else(|| self.customs.first())
                .map(|item| item.selector.clone())
                .unwrap_or_else(|| "core-stage1".to_string());
        } else {
            self.flow_reselection_needed = false;
        }
        if self.model_source != AfStartModelSource::ManualOverride {
            self.apply_workflow_default_for_selected();
        }
    }

    fn effective_managed_model(&self) -> Option<String> {
        if self.needs_reselection || !self.manual_provider_available() {
            return None;
        }
        self.selected_model
            .as_deref()
            .and_then(|id| self.listed_model_id(id))
    }

    pub fn team_pin_block_reason_ko(&self) -> Option<String> {
        if let Some(pin) = &self.pinned_composition {
            match pin {
                AfTeamCompositionPin::Path { path, source, .. } => {
                    return Some(format!(
                        "{source}에서 파일 경로 흐름으로 고정해 아직 이 창에서 시작할 수 없습니다. {source}의 composition을 바꾸거나 지워 주세요.\n고정 경로: {path}"
                    ));
                }
                AfTeamCompositionPin::Invalid { reason, source, .. } => {
                    let base = format!(
                        "{source}의 composition 고정을 확인할 수 없어 시작할 수 없습니다. 설정을 고치거나 지워 주세요."
                    );
                    return Some(
                        match reason.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                            Some(detail) => format!("{base}\n{detail}"),
                            None => base,
                        },
                    );
                }
                AfTeamCompositionPin::Unknown => {
                    return Some(
                        ".agent-flow/team.yaml의 composition 고정을 해석할 수 없어 시작할 수 없습니다. 앱을 업데이트하거나 설정을 확인해 주세요."
                            .to_string(),
                    );
                }
                AfTeamCompositionPin::Id { .. } => {}
            }
        }
        if let Some(selected) = self.selected_flow()
            && selected.is_blocked_by_team_pin()
        {
            let source = self
                .pinned_composition
                .as_ref()
                .map_or(".agent-flow/team.yaml", AfTeamCompositionPin::source);
            let pinned_label = selected
                .team_pin_conflict
                .as_ref()
                .map(|c| c.pinned_label.as_str())
                .or_else(|| {
                    self.pinned_composition
                        .as_ref()
                        .and_then(AfTeamCompositionPin::label)
                });
            let pin_unavailable = matches!(
                &self.pinned_composition,
                Some(AfTeamCompositionPin::Id { selector: None, .. })
            );
            return Some(match (pin_unavailable, pinned_label) {
                (true, Some(label)) => format!(
                    "이 프로젝트는 팀이 {label} 흐름을 쓰도록 고정했지만, 이 프로젝트에서 찾을 수 없는 버전입니다. {source}의 composition을 바꾸거나 지워 주세요."
                ),
                (false, Some(label)) => format!(
                    "이 프로젝트는 팀이 {label} 흐름을 쓰도록 고정해 두어 선택한 흐름({id})으로 시작할 수 없습니다. 고정된 흐름을 고르거나 {source}의 composition을 바꿔 주세요.",
                    id = selected.id
                ),
                _ => format!(
                    "선택한 작업 흐름이 팀 고정 설정과 충돌하여 시작할 수 없습니다. {source}의 composition을 확인해 주세요."
                ),
            });
        }
        if let Some(AfTeamCompositionPin::Id {
            id,
            version,
            label,
            source,
            ..
        }) = &self.pinned_composition
            && is_managed_only_team_pin(id, *version)
            && self.effective_managed_model().is_none()
        {
            return Some(format!(
                "{source}에서 고정한 {label} 흐름은 관리형 실행이 필요합니다. 실행 모델을 선택하거나 {source}의 composition을 바꿔 주세요."
            ));
        }
        None
    }

    pub fn all_flows(&self) -> impl Iterator<Item = &AfCompositionItem> {
        self.builtins.iter().chain(self.customs.iter())
    }

    pub fn selected_flow(&self) -> Option<&AfCompositionItem> {
        self.all_flows()
            .find(|item| item.selector == self.selected_selector)
    }

    pub fn selected_stage_summary_ko(&self) -> Option<String> {
        let item = self.selected_flow()?;
        if let Some(yaml) = &item.yaml
            && let Ok(parsed) = parse_v2_composition_yaml(yaml)
        {
            return Some(parsed.summarize_stages_ko());
        }
        if let Some(nodes) = &item.nodes_summary
            && !nodes.is_empty()
        {
            return Some(
                nodes
                    .iter()
                    .map(|n| AfStageKind::from_wire(&n.kind).label_ko())
                    .collect::<Vec<_>>()
                    .join(" → "),
            );
        }
        Some(item.summary.clone())
    }

    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            AfStartInputField::Title => &self.title_composer,
            AfStartInputField::Task => &self.task_composer,
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_field {
            AfStartInputField::Title => &mut self.title_composer,
            AfStartInputField::Task => &mut self.task_composer,
        }
    }

    pub fn build_request(&mut self) -> Result<AfStartRunRequest, String> {
        self.title_composer.unmark_text();
        self.task_composer.unmark_text();
        let title = self.title_composer.text().trim().to_string();
        if title.is_empty() {
            return Err("작업 제목을 입력해 주세요.".to_string());
        }
        let task = self.task_composer.text().trim().to_string();
        let task_text = if task.is_empty() { title.clone() } else { task };
        if task_text.starts_with('-') {
            return Err("작업 내용은 '-'로 시작할 수 없습니다.".to_string());
        }
        let composition = if self.selected_selector.trim().is_empty() {
            "core-stage1".to_string()
        } else {
            self.selected_selector.trim().to_string()
        };
        if self.flow_reselection_needed {
            return Err(
                "선택했던 작업 흐름이 현재 프로젝트 엔진에서 지원되지 않습니다. 다른 작업 흐름을 고르거나 프로젝트 엔진을 업데이트해 주세요."
                    .to_string(),
            );
        }
        if let Some(reason) = self.team_pin_block_reason_ko() {
            return Err(reason);
        }
        if let Some(reason) = self.active_provider_unsupported_reason_ko() {
            return Err(reason);
        }
        if self.needs_reselection || !self.manual_provider_available() {
            return Err(crate::model_picker::RESELECT_MODEL_KO.to_string());
        }
        let model = self
            .selected_model
            .as_deref()
            .map(|id| {
                self.listed_model_id(id)
                    .ok_or(crate::model_picker::RESELECT_MODEL_KO)
            })
            .transpose()?;
        let effort = model
            .as_ref()
            .and(
                self.selected_effort
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && (self.effort_max_available() || *s != "max")),
            )
            .map(|e| format!("worker={e}"));
        let wire_provider = self.provider_choice.resolve_wire_provider(
            &self.registry,
            &self.default_provider,
            &self.picker_providers,
        );
        if wire_provider.trim().is_empty()
            || !supports_af_coding_delegation(&self.registry, &wire_provider)
        {
            return Err(
                "코딩 위임을 지원하는 프로바이더가 없습니다. 설정에서 연결 상태를 확인해 주세요."
                    .to_string(),
            );
        }
        let managed = model.as_ref().map(|_| true);
        Ok(AfStartRunRequest {
            project: self.project_id.clone(),
            title,
            provider: wire_provider,
            task: task_text,
            composition: Some(composition),
            model,
            effort,
            managed,
            allow_dirty: None,
            reuse_existing_worktree: None,
            no_approval: None,
        })
    }

    pub fn apply_start_result(&mut self, result: Result<AfStartRunOutcome, String>) -> bool {
        self.submitting = false;
        match result {
            Ok(AfStartRunOutcome::Started(op)) if op.code == 0 && !op.timed_out => {
                self.review_preflight = op.review_preflight;
                self.validation_error_ko = None;
                self.refusal_banner = None;
                self.diagnostics_open = false;
                true
            }
            Ok(AfStartRunOutcome::Started(op)) => {
                self.validation_error_ko = None;
                self.refusal_banner = Some(format_unfinished_start_ko(&op));
                self.diagnostics_open = false;
                false
            }
            Ok(AfStartRunOutcome::Refused {
                diagnostic, stderr, ..
            }) => {
                self.validation_error_ko = None;
                self.refusal_banner = Some(format_start_refusal_ko(&diagnostic, &stderr));
                self.diagnostics_open = false;
                false
            }
            Err(err) => {
                self.validation_error_ko = None;
                self.refusal_banner = Some(StartRefusalBannerKo {
                    summary_ko:
                        "작업을 시작하지 못했습니다. 연결 상태와 프로젝트 설정을 확인해 주세요."
                            .to_string(),
                    action_label_ko: None,
                    action_kind: StartRefusalActionKind::None,
                    finding_summaries_ko: Vec::new(),
                    raw_detail: err,
                });
                self.diagnostics_open = false;
                false
            }
        }
    }
}

pub type LoadCompositionDetailCallback = Arc<dyn Fn(u64, String, String) + Send + Sync>;

pub struct AfStartTaskModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: AfStartModalState,
    cursor_blink: CursorBlink,
    title_bounds: Option<Bounds<Pixels>>,
    title_caret_x: Option<Pixels>,
    task_bounds: Option<Bounds<Pixels>>,
    task_caret_x: Option<Pixels>,
    pub(crate) body_scroll: ScrollHandle,
    callbacks: AfStartModalCallbacks,
    pub on_load_composition_detail: Option<LoadCompositionDetailCallback>,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
    pub click_probe: Option<AfStartClickProbe>,
}

impl AfStartTaskModal {
    pub fn new(cx: &mut Context<Self>, callbacks: AfStartModalCallbacks) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state: AfStartModalState::default(),
            cursor_blink: CursorBlink::default(),
            title_bounds: None,
            title_caret_x: None,
            task_bounds: None,
            task_caret_x: None,
            body_scroll: ScrollHandle::new(),
            callbacks,
            on_load_composition_detail: None,
            layout_probe: None,
            click_probe: None,
        }
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>, cx: &mut Context<Self>) {
        if self.state.capabilities != capabilities {
            self.state.set_capabilities(capabilities);
            cx.notify();
        }
    }

    pub(crate) fn request_selected_composition_detail(&mut self) {
        let (Some(cb), Some(flow)) = (
            self.on_load_composition_detail.as_ref(),
            self.state.selected_flow(),
        ) else {
            return;
        };
        let pid = self.state.project_id.clone();
        let comp_id = flow.id.clone();
        if pid.trim().is_empty() || comp_id.trim().is_empty() {
            return;
        }
        self.state.detail_request_gen = self.state.detail_request_gen.wrapping_add(1);
        let req_gen = self.state.detail_request_gen;
        self.state.selected_detail = None;
        self.state.detail_loading = true;
        self.state.detail_error_ko = None;
        cb(req_gen, pid, comp_id);
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus_handle.focus(window);
    }

    fn switch_field(
        &mut self,
        field: AfStartInputField,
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

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        match self.state.build_request() {
            Ok(req) => {
                self.state.submitting = true;
                self.state.validation_error_ko = None;
                self.state.refusal_banner = None;
                (self.callbacks.on_submit)(req);
                cx.notify();
            }
            Err(msg) => {
                self.state.validation_error_ko = Some(msg);
                cx.notify();
            }
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            return;
        }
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
                self.submit(cx);
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().backspace() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().delete() {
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

    fn on_paste(&mut self, _: &AfStartModalPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let single = text.replace(['\r', '\n'], " ");
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, &single);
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

impl Focusable for AfStartTaskModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for AfStartTaskModal {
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
        self.state
            .active_composer_mut()
            .replace_text_in_range(range_utf16, text);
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
        self.state
            .active_composer_mut()
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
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
        let (base, caret_x) = match self.state.active_field {
            AfStartInputField::Title => (self.title_bounds, self.title_caret_x),
            AfStartInputField::Task => (self.task_bounds, self.task_caret_x),
        };
        let base = base.unwrap_or(element_bounds);
        let x = caret_x.unwrap_or_else(|| base.left() + px(space::S2_5U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S2U)),
            size(px(space::S3U), px(space::legacy::PX18)),
        ))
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

struct AfStartFieldHook {
    modal: Entity<AfStartTaskModal>,
    field: AfStartInputField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    modal_focused: bool,
}

impl IntoElement for AfStartFieldHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for AfStartFieldHook {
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
        style.size.height = px(space::legacy::PX36).into();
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
        let color: gpui::Hsla = if single_line.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !single_line.is_empty()
            && let Some(marked) = &self.marked
        {
            let display_str: &str = display.as_ref();
            let m_start = floor_char_boundary(display_str, marked.start);
            let m_end = floor_char_boundary(display_str, marked.end).max(m_start);
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                r.push(TextRun {
                    len: m_end - m_start,
                    font: font.clone(),
                    color: rgb(self.palette.fg).into(),
                    background_color: Some(rgba(self.palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(self.palette.term_cursor).into()),
                        thickness: px(border::THICK),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                r.push(TextRun {
                    len: display.len() - m_end,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if r.is_empty() {
                r.push(TextRun {
                    len: display.len(),
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            r
        } else {
            vec![TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        let cursor_utf8 = if single_line.is_empty() {
            0
        } else {
            floor_char_boundary(display.as_ref(), self.selected.end)
        };
        let shaped = window
            .text_system()
            .shape_line(display, px(type_scale::UI), &runs, None);
        let caret_x = bounds.left() + px(space::S2_5U) + shaped.x_for_index(cursor_utf8);
        let field = self.field;
        self.modal.update(cx, |m, _| match field {
            AfStartInputField::Title => {
                m.title_bounds = Some(bounds);
                m.title_caret_x = Some(caret_x);
            }
            AfStartInputField::Task => {
                m.task_bounds = Some(bounds);
                m.task_caret_x = Some(caret_x);
            }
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
        if self.is_active {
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
                    bounds.top() + px(space::legacy::PX9),
                );
                let _ = line.paint(origin, px(type_scale::LH_UI), window, cx);
                if self.is_active && self.modal_focused {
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

impl Render for AfStartTaskModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_focused = self.focus_handle.is_focused(window);
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && !self.state.submitting && window.is_window_active(),
            cx,
        );
        let start_blocked_by_pin = self.state.team_pin_block_reason_ko().is_some();
        let start_blocked_by_provider =
            self.state.active_provider_unsupported_reason_ko().is_some();
        let can_submit = !self.state.submitting
            && !start_blocked_by_pin
            && !start_blocked_by_provider
            && !self.state.flow_reselection_needed;
        let (action_bg, action_fg) = primary_action_style(palette, can_submit);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_close_header = self.callbacks.on_close.clone();
        let on_close_footer = self.callbacks.on_close.clone();
        let on_edit_flow = self.callbacks.on_open_workflow_editor.clone();
        let on_install_kit = self.callbacks.on_install_kit.clone();
        let on_open_tasks_pr = self.callbacks.on_open_tasks_pr.clone();
        let project_id = self.state.project_id.clone();

        let mut body_col = render_padded_section_column();

        if let Some(err) = &self.state.validation_error_ko {
            body_col = body_col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        if let Some(banner) = self.state.refusal_banner.clone() {
            let pid_for_action = project_id.clone();
            let sel_flow_id = self.state.selected_flow().map(|f| f.id.clone());
            let diag_open = self.state.diagnostics_open;
            let mut box_el = div()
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
                        .child(banner.summary_ko.clone()),
                );

            for finding_ko in &banner.finding_summaries_ko {
                box_el = box_el.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg))
                        .child(format!("• {finding_ko}")),
                );
            }

            if let Some(action_label) = banner.action_label_ko {
                let kind = banner.action_kind;
                let edit_cb = on_edit_flow.clone();
                let kit_cb = on_install_kit.clone();
                let tasks_cb = on_open_tasks_pr.clone();
                let refusal_click: AfStartClickHandler = Rc::new(move |_, _| match kind {
                    StartRefusalActionKind::EditWorkflow => {
                        edit_cb(pid_for_action.clone(), sel_flow_id.clone());
                    }
                    StartRefusalActionKind::InstallKit => {
                        kit_cb(pid_for_action.clone());
                    }
                    StartRefusalActionKind::OpenTasksPr => {
                        tasks_cb();
                    }
                    StartRefusalActionKind::None => {}
                });
                if let Some(probe) = &self.click_probe {
                    probe
                        .borrow_mut()
                        .insert("af-start-refusal-action", Rc::clone(&refusal_click));
                }
                box_el = box_el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .when_some(self.layout_probe.clone(), |el, probe| {
                            el.on_children_prepainted(move |children, _, _| {
                                if let Ok(mut map) = probe.lock()
                                    && let Some(b) = children.first().copied()
                                {
                                    map.insert("af-start-refusal-action", b);
                                }
                            })
                        })
                        .child(
                            div()
                                .id("af-start-refusal-action")
                                .px(px(space::legacy::PX9))
                                .py(px(space::S1U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| refusal_click(window, cx))
                                .child(action_label),
                        ),
                );
            }

            box_el = box_el.child(
                div()
                    .id("af-start-diag-toggle")
                    .pt(px(space::S1U))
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
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("문제 해결 정보"),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .child(if diag_open {
                                "접기 ▾"
                            } else {
                                "펼치기 ▸"
                            }),
                    ),
            );
            if diag_open {
                box_el = box_el.child(
                    div()
                        .w_full()
                        .p(px(space::S2U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.sunk))
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(palette.fg3))
                        .child(banner.raw_detail),
                );
            }
            body_col = body_col.child(box_el);
        }

        let title_active = self.state.active_field == AfStartInputField::Title;
        let task_active = self.state.active_field == AfStartInputField::Task;

        body_col = body_col
            .child(
                render_fixed_column_sm()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("작업 제목"),
                    )
                    .child(
                        div()
                            .id("af-start-title-box")
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if title_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(AfStartInputField::Title, window, cx);
                                }),
                            )
                            .child(AfStartFieldHook {
                                modal: cx.entity(),
                                field: AfStartInputField::Title,
                                palette,
                                placeholder: "예: 카드 목록 필터 개선",
                                text: self.state.title_composer.text().to_string(),
                                selected: self.state.title_composer.selected_range(),
                                marked: self.state.title_composer.marked_range(),
                                is_active: title_active,
                                modal_focused: caret_visible,
                            }),
                    ),
            )
            .child(
                render_fixed_column_sm()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("작업 내용"),
                    )
                    .child(
                        div()
                            .id("af-start-task-box")
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if task_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(AfStartInputField::Task, window, cx);
                                }),
                            )
                            .child(AfStartFieldHook {
                                modal: cx.entity(),
                                field: AfStartInputField::Task,
                                palette,
                                placeholder: "비워 두면 작업 제목을 그대로 전달합니다",
                                text: self.state.task_composer.text().to_string(),
                                selected: self.state.task_composer.selected_range(),
                                marked: self.state.task_composer.marked_range(),
                                is_active: task_active,
                                modal_focused: caret_visible,
                            }),
                    ),
            );

        let mut flow_picker = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("작업 흐름 선택"),
                    )
                    .child({
                        let pid = project_id.clone();
                        let edit_cb = on_edit_flow.clone();
                        let sel_id = self.state.selected_flow().map(|f| f.id.clone());
                        div()
                            .id("af-start-open-wf-editor")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX2_5))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                edit_cb(pid.clone(), sel_id.clone());
                            })
                            .child("작업 흐름 편집")
                    }),
            );

        if let Some(pin) = &self.state.pinned_composition {
            let (tone, badge_label, title_ko, path_line, raw_reason) = match pin {
                AfTeamCompositionPin::Id {
                    id,
                    version,
                    selector,
                    label,
                    routable,
                    reason,
                    source,
                    ..
                } => {
                    if selector.is_none() {
                        (
                            StatusTone::Failed,
                            "고정 흐름 없음",
                            format!(
                                "{source}에서 고정한 {label} 흐름을 이 프로젝트에서 찾을 수 없습니다. {source}의 composition을 바꾸거나 지워 주세요."
                            ),
                            None,
                            reason.as_deref(),
                        )
                    } else if is_managed_only_team_pin(id, *version) {
                        if self.state.effective_managed_model().is_some() {
                            (
                                StatusTone::Running,
                                "팀 고정",
                                format!(
                                    "{source}에서 작업 흐름을 {label}로 고정했습니다. 선택한 모델로 관리형 실행(Linux 호스트 필요)을 시작합니다."
                                ),
                                None,
                                reason.as_deref(),
                            )
                        } else {
                            (
                                StatusTone::Needs,
                                "관리형 실행 필요",
                                format!(
                                    "{source}에서 작업 흐름을 {label}로 고정했습니다. 이 흐름은 관리형 실행이 필요하며(Linux 호스트) 모델을 선택해야 시작할 수 있습니다."
                                ),
                                None,
                                reason.as_deref(),
                            )
                        }
                    } else if selector.as_deref() == Some("doc-stage1") && !*routable {
                        (
                            StatusTone::Running,
                            "팀 고정",
                            format!(
                                "{source}에서 작업 흐름을 {label}로 고정했습니다. 이 창에서는 고정된 흐름으로 바로 시작할 수 있습니다."
                            ),
                            None,
                            None,
                        )
                    } else if *routable {
                        (
                            StatusTone::Running,
                            "팀 고정",
                            format!(
                                "{source}에서 작업 흐름을 {label}로 고정했습니다. 다른 흐름은 선택할 수 없습니다."
                            ),
                            None,
                            None,
                        )
                    } else {
                        (
                            StatusTone::Needs,
                            "팀 고정 주의",
                            format!(
                                "{source}에서 작업 흐름을 {label}로 고정했습니다. 현재 프로젝트에서 실행할 수 있는지 확인해 주세요."
                            ),
                            None,
                            reason.as_deref(),
                        )
                    }
                }
                AfTeamCompositionPin::Path {
                    path,
                    reason,
                    source,
                    ..
                } => (
                    StatusTone::Failed,
                    "실행 불가",
                    format!(
                        "{source}에서 파일 경로 흐름으로 고정했습니다. 이 창에서는 아직 경로 고정 흐름을 시작할 수 없습니다."
                    ),
                    Some(path.as_str()),
                    reason.as_deref(),
                ),
                AfTeamCompositionPin::Invalid { reason, source, .. } => (
                    StatusTone::Failed,
                    "고정 설정 오류",
                    format!(
                        "{source}의 composition 고정을 확인할 수 없습니다. 설정을 고치거나 지운 뒤 다시 시작해 주세요."
                    ),
                    None,
                    reason.as_deref(),
                ),
                AfTeamCompositionPin::Unknown => (
                    StatusTone::Needs,
                    "팀 고정 확인",
                    ".agent-flow/team.yaml의 composition 고정을 해석할 수 없습니다. 앱을 업데이트하거나 설정을 확인해 주세요."
                        .to_string(),
                    None,
                    None,
                ),
            };
            let (pin_fg, pin_bg, pin_border) = match tone {
                StatusTone::Failed => {
                    let (fg, bg, border) = danger_pill_colors(palette);
                    (fg.into(), bg, border)
                }
                other => palette.badge_colors(other),
            };
            let mut pin_box = div()
                .id("af-start-team-pin-banner")
                .w_full()
                .p(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(pin_bg)
                .border_1()
                .border_color(pin_border)
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(status_pill(
                            palette,
                            if matches!(tone, StatusTone::Running) {
                                "◈"
                            } else {
                                "!"
                            },
                            badge_label,
                            tone,
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pin_fg)
                                .child(title_ko),
                        ),
                );
            if let Some(path) = path_line.map(str::trim).filter(|s| !s.is_empty()) {
                pin_box = pin_box.child(
                    div()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg2))
                        .child(path.to_string()),
                );
            }
            if let Some(detail) = raw_reason.map(str::trim).filter(|s| !s.is_empty()) {
                pin_box = pin_box.child(
                    div()
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(detail.to_string()),
                );
            }
            flow_picker = flow_picker.child(pin_box);
        }

        let stage_models_available = self.state.stage_models_available();
        let mut flow_chips = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
        let mut blocked_by_pin_count = 0usize;
        if self.state.builtins.is_empty() && self.state.customs.is_empty() {
            for (idx, id) in ["core-stage1", "bugfix", "refactor"].iter().enumerate() {
                let active = self.state.selected_selector == *id;
                let sel_val = (*id).to_string();
                let model_badge = stage_models_available
                    .then(|| self.state.workflow_badge(id))
                    .flatten();
                let label = match model_badge {
                    Some(badge) => format!("{} · {badge}", builtin_flow_label_ko(id)),
                    None => builtin_flow_label_ko(id),
                };
                flow_chips = flow_chips.child(
                    div()
                        .id(("af-start-fallback-flow", idx))
                        .px(px(space::legacy::PX9))
                        .py(px(space::S1U))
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
                        .text_color(rgb(palette.fg))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.select_composition(sel_val.clone());
                            this.request_selected_composition_detail();
                            cx.notify();
                        }))
                        .child(label),
                );
            }
        } else {
            let items: Vec<AfCompositionItem> = self.state.all_flows().cloned().collect();
            let running_border = palette.badge_colors(StatusTone::Running).2;
            for (idx, item) in items.into_iter().enumerate() {
                let active = self.state.selected_selector == item.selector;
                let selector = item.selector.clone();
                let is_custom = item.source == AfCompositionSource::Custom;
                let blocked_by_pin = item.is_blocked_by_team_pin();
                if blocked_by_pin {
                    blocked_by_pin_count += 1;
                }
                let is_pinned = item.pinned;
                let mut base_label = if is_custom {
                    format!("{} (이 저장소)", item.id)
                } else {
                    item.label.clone()
                };
                if is_pinned {
                    base_label.push_str(" (팀 고정)");
                }
                let model_badge = stage_models_available
                    .then(|| self.state.workflow_badge(&selector))
                    .flatten();
                let mut label = match model_badge {
                    Some(badge) => format!("{base_label} · {badge}"),
                    None => base_label,
                };
                if blocked_by_pin {
                    label.push_str(" · 선택 불가");
                }
                let chip = div()
                    .id(("af-start-flow-chip", idx))
                    .px(px(space::legacy::PX9))
                    .py(px(space::S1U))
                    .rounded(px(radius::MD))
                    .bg(if blocked_by_pin {
                        rgb(palette.sunk)
                    } else if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if blocked_by_pin {
                        rgba(palette.line)
                    } else if active {
                        palette.active_border()
                    } else if is_pinned {
                        running_border
                    } else if !item.valid {
                        danger_border
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(if blocked_by_pin {
                        rgb(palette.fg4)
                    } else if !item.valid {
                        danger_fg
                    } else if active || is_pinned {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .child(label);
                let chip = if blocked_by_pin {
                    chip.cursor_default()
                } else {
                    chip.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.select_composition(selector.clone());
                            this.request_selected_composition_detail();
                            cx.notify();
                        }))
                };
                flow_chips = flow_chips.child(chip);
            }
        }
        flow_picker = flow_picker.child(flow_chips);
        if blocked_by_pin_count > 0 {
            let blocked_note = match self
                .state
                .pinned_composition
                .as_ref()
                .and_then(AfTeamCompositionPin::label)
            {
                Some(label) => format!(
                    "팀 고정({label})과 다른 흐름 {blocked_by_pin_count}개는 선택할 수 없습니다."
                ),
                None => format!(
                    "팀 고정 설정과 충돌하는 흐름 {blocked_by_pin_count}개는 선택할 수 없습니다."
                ),
            };
            flow_picker = flow_picker.child(
                div()
                    .id("af-start-team-pin-blocked-note")
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(blocked_note),
            );
        }

        if self.state.flow_reselection_needed
            || self.state.hidden_custom_count > 0
            || self.state.hidden_custom_report_count > 0
        {
            let is_reselect = self.state.flow_reselection_needed;
            let notice_text = if is_reselect {
                if !self.state.kit.supports_custom_workflows {
                    "선택했던 사용자 정의 작업 흐름이 현재 프로젝트 엔진에서 지원되지 않습니다. 다른 작업 흐름을 고르거나 프로젝트 엔진을 업데이트해 주세요.".to_string()
                } else {
                    "선택했던 사용자 정의 보고서 작업 흐름은 afdesk/12 지원 프로젝트 엔진이 필요합니다. 다른 작업 흐름을 고르거나 프로젝트 엔진을 업데이트해 주세요.".to_string()
                }
            } else if !self.state.kit.supports_custom_workflows {
                format!(
                    "프로젝트 엔진이 구버전이라 사용자 정의 작업 흐름 {}개를 숨겼습니다.",
                    self.state.hidden_custom_count
                )
            } else {
                format!(
                    "프로젝트 엔진이 구버전(afdesk/12 미지원)이라 사용자 정의 보고서 작업 흐름 {}개를 숨겼습니다.",
                    self.state.hidden_custom_report_count
                )
            };
            let (notice_fg, notice_bg, notice_border) = if is_reselect {
                (danger_fg, danger_bg, danger_border)
            } else {
                (
                    rgb(palette.needs),
                    palette.tint_bg(palette.needs),
                    palette.tint_border(palette.needs),
                )
            };
            let kit_cb = on_install_kit.clone();
            let pid_for_kit = project_id.clone();
            flow_picker = flow_picker.child(
                div()
                    .w_full()
                    .p(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(notice_bg)
                    .border_1()
                    .border_color(notice_border)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::XS2))
                            .text_color(notice_fg)
                            .child(notice_text),
                    )
                    .child(
                        div()
                            .id("af-start-upgrade-kit")
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                if !pid_for_kit.is_empty() {
                                    kit_cb(pid_for_kit.clone());
                                }
                            })
                            .child("프로젝트 엔진 업데이트"),
                    ),
            );
        }

        if let Some(summary) = self.state.selected_stage_summary_ko() {
            flow_picker = flow_picker.child(
                div()
                    .w_full()
                    .p(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(summary),
            );
        }
        if self.state.detail_loading {
            flow_picker = flow_picker.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child("구성 상세 정보를 불러오는 중…"),
            );
        } else if let Some(ref err) = self.state.detail_error_ko {
            flow_picker = flow_picker.child(
                div()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.needs))
                    .child(format!("상세 조회 오류: {err}")),
            );
        } else if let Some(ref detail) = self.state.selected_detail {
            let ro_label = if detail.item.read_only {
                "읽기 전용"
            } else {
                "편집 가능"
            };
            let valid_label = if detail.item.valid {
                "유효함"
            } else {
                "오류 있음"
            };
            let live_label = if detail.has_live_runs {
                format!("활성 실행 {}건", detail.active_run_count)
            } else {
                "활성 실행 없음".to_string()
            };
            flow_picker = flow_picker.child(
                div()
                    .id("af-start-composition-detail")
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(format!(
                        "{} · {ro_label} · {valid_label} · {live_label}",
                        detail.item.id
                    )),
            );
        }
        body_col = body_col.child(flow_picker);

        let mut provider_row = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
        for (pidx, choice) in self
            .state
            .available_provider_choices()
            .into_iter()
            .enumerate()
        {
            let active = self.state.provider_choice == choice;
            let label = choice.label_ko(
                &self.state.registry,
                &self.state.default_provider,
                &self.state.picker_providers,
            );
            provider_row = provider_row.child(
                div()
                    .id(("af-start-provider", pidx))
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
                        this.state.select_provider(choice.clone());
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        for (uidx, (_uid, display, reason)) in self
            .state
            .unsupported_provider_choices()
            .into_iter()
            .enumerate()
        {
            provider_row =
                provider_row.child(crate::ui_components::nara::nara_unavailable_feature_chip(
                    ("af-start-provider-unavail", uidx),
                    display,
                    reason,
                    palette,
                ));
        }
        let unsupported_provider_reason = self.state.active_provider_unsupported_reason_ko();

        let preview = self.state.resolve_execution_preview();
        let step_override_count = if stage_models_available {
            self.state.selected_workflow_step_override_count()
        } else {
            0
        };
        let mut badges_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        if stage_models_available {
            if step_override_count > 0 {
                badges_row = badges_row.child(status_pill(
                    palette,
                    "•",
                    format!("{step_override_count}개 단계 개별 모델"),
                    StatusTone::Running,
                ));
            }
            if preview.availability.is_unverified_or_blocked() {
                badges_row =
                    badges_row.child(div().id("af-start-model-source-badge").child(status_pill(
                        palette,
                        "!",
                        preview.availability.label_ko(),
                        StatusTone::Needs,
                    )));
            } else {
                match self.state.model_source {
                    AfStartModelSource::WorkflowDefault => {
                        badges_row =
                            badges_row.child(div().id("af-start-model-source-badge").child(
                                status_pill(palette, "•", "흐름 기본값 적용됨", StatusTone::Done),
                            ));
                    }
                    AfStartModelSource::ManualOverride => {
                        badges_row = badges_row.child(
                            div().id("af-start-model-source-badge").child(status_pill(
                                palette,
                                "•",
                                "이 실행에서 직접 변경됨",
                                StatusTone::Needs,
                            )),
                        );
                    }
                    AfStartModelSource::None => {}
                }
            }
        }

        let provider_header = render_wrap_row_between_fit()
            .child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child("실행 프로바이더 (선택)"),
            )
            .child(badges_row);

        let clamp_note = preview.effort_clamp.as_ref().and_then(|c| c.summary_ko());
        let mut preview_strip = div()
            .id("af-start-model-preview-strip")
            .tab_index(0)
            .w_full()
            .px(px(space::S2_5U))
            .py(px(space::S1_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .min_w(px(dim::legacy::D180))
                            .flex_1()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg2))
                            .child(format!(
                                "적용 범위: {} · 출처: {}",
                                preview.apply_scope.label_ko(),
                                preview.source_summary_ko()
                            )),
                    )
                    .when(preview.can_reset_to_default, |row| {
                        row.child(
                            div()
                                .id("af-start-reset-default-btn")
                                .tab_index(0)
                                .flex_shrink_0()
                                .px(px(space::S2U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.reset_to_workflow_default();
                                    cx.notify();
                                }))
                                .child("기본값으로 복귀"),
                        )
                    }),
            );
        if let Some(note) = clamp_note {
            preview_strip = preview_strip.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.needs))
                    .child(note),
            );
        }
        if !preview.step_overrides.is_empty() {
            let step_line = preview
                .step_overrides
                .iter()
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join(" · ");
            preview_strip = preview_strip.child(
                div()
                    .id("af-start-step-overrides-summary")
                    .w_full()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg3))
                    .child(format!("단계 예외: {step_line}")),
            );
        }

        body_col = body_col.child(
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(space::legacy::PX5))
                .child(provider_header)
                .child(provider_row)
                .when_some(unsupported_provider_reason, |col, reason| {
                    col.child(crate::ui_components::nara::nara_unavailable_feature_row(
                        "af-start-provider-unsupported-banner",
                        self.state.active_provider_unsupported_title_ko(),
                        reason,
                        palette,
                    ))
                })
                .child(preview_strip),
        );

        let available_models = self.state.available_models();
        let models_empty = available_models.is_empty();
        let active_provider_id = self.state.provider_choice.resolve_wire_provider(
            &self.state.registry,
            &self.state.default_provider,
            &self.state.picker_providers,
        );
        let active_provider_info = self
            .state
            .picker_providers
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(&active_provider_id));
        let discovery_status_ko =
            active_provider_info.and_then(|p| match p.discovery_status.as_deref() {
                Some("failed") => {
                    let message = if models_empty {
                        "모델 목록을 받지 못함"
                    } else {
                        "모델 목록 갱신 실패 · 마지막 조회 목록을 표시합니다."
                    };
                    Some(match &p.discovery_error {
                        Some(error) => format!("{message} ({error})"),
                        None => message.to_string(),
                    })
                }
                Some("pending") => Some("CLI에서 모델 목록을 조회하는 중입니다...".to_string()),
                _ => None,
            });
        let revision = self.state.choice_revision;
        let mut model_row = div()
            .id("af-start-model-row")
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .id("af-start-model-default")
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX4_5))
                    .rounded(px(radius::MD))
                    .bg(if self.state.selected_model.is_none() {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if self.state.selected_model.is_none() {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(if self.state.selected_model.is_none() {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.select_rendered_model(revision, None);
                        cx.notify();
                    }))
                    .child("기본값 따름"),
            );
        for (midx, model_opt) in available_models.into_iter().enumerate() {
            let active = self.state.selected_model.as_deref() == Some(model_opt.id.as_str());
            let model_id = model_opt.id.clone();
            model_row = model_row.child(
                div()
                    .id(("af-start-model", midx))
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
                        this.state
                            .select_rendered_model(revision, Some(model_id.clone()));
                        cx.notify();
                    }))
                    .child(model_opt.label),
            );
        }
        let on_refresh_models = self.callbacks.on_refresh_models.clone();
        let refresh_provider_id = active_provider_id.clone();
        if self.state.models_hidden_for(&active_provider_id) {
            body_col = body_col.child(
                div()
                    .id("af-start-codex-model-hidden")
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(start_model_hidden_notice(&active_provider_id)),
            );
        } else {
            body_col = body_col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::legacy::PX5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("모델 (선택)"),
                            )
                            .child(
                                div()
                                    .id("af-start-refresh-models")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2U))
                                    .py(px(space::legacy::PX3))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| {
                                        on_refresh_models(refresh_provider_id.clone());
                                    })
                                    .child("모델 새로고침"),
                            ),
                    )
                    .child(model_row)
                    .when(self.state.selected_model.is_some(), |d| {
                        d.child(
                            div()
                                .id("af-start-managed-notice")
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .child("관리 모드로 실행 · 제어기가 워커를 시작합니다."),
                        )
                    })
                    .when(models_empty || discovery_status_ko.is_some(), |d| {
                        let msg = discovery_status_ko
                            .unwrap_or_else(|| "모델 목록을 받지 못함".to_string());
                        d.child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.fg3))
                                .child(msg),
                        )
                    }),
            );
        }
        let available_efforts = self.state.available_efforts();
        if !available_efforts.is_empty() {
            let mut effort_row = div()
                .id("af-start-effort-row")
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .id("af-start-effort-default")
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX4_5))
                        .rounded(px(radius::MD))
                        .bg(if self.state.selected_effort.is_none() {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .border_1()
                        .border_color(if self.state.selected_effort.is_none() {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS2))
                        .text_color(if self.state.selected_effort.is_none() {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.select_effort(None);
                            cx.notify();
                        }))
                        .child("기본값 따름"),
                );
            for (eidx, eff) in available_efforts.into_iter().enumerate() {
                let active = self.state.selected_effort.as_deref() == Some(eff.as_str());
                let eff_val = eff.clone();
                effort_row = effort_row.child(
                    div()
                        .id(("af-start-effort", eidx))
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
                            this.state.select_effort(Some(eff_val.clone()));
                            cx.notify();
                        }))
                        .child(effort_label_ko(&eff)),
                );
            }
            body_col = body_col.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::legacy::PX5))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("추론 강도 (선택)"),
                    )
                    .child(effort_row),
            );
        }

        if self.state.parallel_review_available()
            && let Some(banner) = render_preflight_banner(
                self.state.review_status.as_ref(),
                self.state.review_preflight.as_ref(),
                palette,
            )
        {
            body_col = body_col.child(banner);
        }

        let scroll = crate::ui_components::render_block_scroll_viewport(
            "af-start-modal-scroll",
            &self.body_scroll,
            body_col,
        );

        div()
            .id("af-start-task-modal")
            .relative()
            .key_context("AfStartTaskModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D600))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .shadow(palette.lift_3())
            .p(px(space::legacy::PX18))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_fixed_row_between()
                    .child(
                        render_fill_row()
                            .child(
                                render_body_title_bold(palette)
                                    .child("새 작업 시작"),
                            )
                            .when(!self.state.project_name.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .max_w(px(dim::legacy::D260))
                                        .truncate()
                                        .px(px(space::S2U))
                                        .py(px(space::legacy::PX2_5))
                                        .rounded(px(radius::PILL))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg2))
                                        .child(format!("• {}", self.state.project_name)),
                                )
                            }),
                    )
                    .child(
                        crate::ui_components::render_modal_close_button(
                            "af-start-modal-close",
                            "닫기",
                            palette,
                        )
                        .on_click(move |_, _, _| on_close_header()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child("작업 흐름과 프로바이더를 확인한 뒤 시작합니다. 보내는 순간 작업 흐름이 고정됩니다."),
            )
            .child(scroll)
            .child(
                div()
                    .flex_shrink_0()
                    .pt(px(space::S2U))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(space::S2U))
                    .when_some(self.layout_probe.clone(), |el, probe| {
                        el.on_children_prepainted(move |children, _, _| {
                            if let Ok(mut map) = probe.lock() {
                                if let Some(b) = children.first().copied() {
                                    map.insert("af-start-cancel", b);
                                }
                                if let Some(b) = children.get(1).copied() {
                                    map.insert("af-start-submit", b);
                                }
                            }
                        })
                    })
                    .child({
                        let cancel_click: AfStartClickHandler =
                            Rc::new(move |_, _| on_close_footer());
                        if let Some(probe) = &self.click_probe {
                            probe.borrow_mut().insert("af-start-cancel", Rc::clone(&cancel_click));
                        }
                        div()
                            .id("af-start-cancel")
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
                            .on_click(move |_, window, cx| cancel_click(window, cx))
                            .child("취소")
                    })
                    .child({
                        let modal_entity = cx.entity().clone();
                        let submit_click: AfStartClickHandler = Rc::new(move |_, cx| {
                            modal_entity.update(cx, |this, cx| {
                                this.submit(cx);
                            });
                        });
                        if let Some(probe) = &self.click_probe {
                            probe.borrow_mut().insert("af-start-submit", Rc::clone(&submit_click));
                        }
                        div()
                            .id("af-start-submit")
                            .flex_shrink_0()
                            .px(px(space::S3_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(action_fg)
                            .whitespace_nowrap()
                            .when(can_submit, |el| el.cursor_pointer())
                            .when(!can_submit, |el| el.cursor_default())
                            .on_click(move |_, window, cx| submit_click(window, cx))
                            .child(if self.state.submitting {
                                "시작하는 중…"
                            } else {
                                "시작하기"
                            })
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::{AfCompositionFinding, AfStartRefusalDiagnostic};

    #[test]
    fn start_modal_builds_af_start_request_with_selected_composition_and_provider() {
        let mut state = AfStartModalState::default();
        state.set_capabilities(Some(Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: std::collections::BTreeMap::from([(
                CapabilityId::AfStageModels.id().to_string(),
                desk_protocol::CapabilityState::Available,
            )]),
            ..Default::default()
        }));
        state.set_registry(sample_af_start_registry(false));
        state.reset_for_project(
            "proj-1".to_string(),
            "Desk".to_string(),
            "codex".to_string(),
        );
        state
            .title_composer
            .replace_text_in_range(None, "커스텀 흐름 적용");
        state.selected_selector = ".agent-flow/compositions/two-phase.yaml".to_string();

        let req = state.build_request().expect("valid start request");
        assert_eq!(req.project, "proj-1");
        assert_eq!(req.provider, "codex");
        assert_eq!(
            req.composition.as_deref(),
            Some(".agent-flow/compositions/two-phase.yaml")
        );

        state.provider_choice = AfStartProviderChoice::Provider("claude".to_string());
        let req2 = state.build_request().expect("override provider");
        assert_eq!(req2.provider, "claude");
    }

    #[test]
    fn start_modal_surfaces_422_and_409_refusal_banners_with_collapsed_diagnostics() {
        let mut state = AfStartModalState::default();
        state.set_capabilities(Some(Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: std::collections::BTreeMap::from([(
                CapabilityId::AfStageModels.id().to_string(),
                desk_protocol::CapabilityState::Available,
            )]),
            ..Default::default()
        }));
        state.set_registry(sample_af_start_registry(false));
        state.reset_for_project(
            "proj-1".to_string(),
            "Desk".to_string(),
            "claude".to_string(),
        );

        let closed = state.apply_start_result(Ok(AfStartRunOutcome::Refused {
            status: 422,
            diagnostic: AfStartRefusalDiagnostic::CompositionInvalid {
                exit_code: 2,
                message: "invalid".to_string(),
                errors: Some(vec![AfCompositionFinding {
                    code: "V14".to_string(),
                    path: Some("nodes.work.rounds_max".to_string()),
                    message: "rounds_max 11 is outside 1..10".to_string(),
                    cycle: None,
                    related: None,
                }]),
            },
            stdout: String::new(),
            stderr: "af: composition_invalid".to_string(),
        }));
        assert!(!closed);
        assert!(!state.diagnostics_open);
        let banner = state.refusal_banner.as_ref().expect("refusal banner");
        assert_eq!(banner.action_kind, StartRefusalActionKind::EditWorkflow);
        assert!(!banner.summary_ko.contains("V14"));
        assert!(banner.raw_detail.contains("V14"));

        let closed_old = state.apply_start_result(Ok(AfStartRunOutcome::Refused {
            status: 409,
            diagnostic: AfStartRefusalDiagnostic::KitTooOld {
                exit_code: 78,
                message: "need afdesk/5".to_string(),
            },
            stdout: String::new(),
            stderr: String::new(),
        }));
        assert!(!closed_old);
        assert_eq!(
            state.refusal_banner.as_ref().unwrap().action_kind,
            StartRefusalActionKind::InstallKit
        );

        let closed_blocked = state.apply_start_result(Ok(AfStartRunOutcome::Refused {
            status: 409,
            diagnostic: AfStartRefusalDiagnostic::KitUpgradeBlocked {
                exit_code: 78,
                message: "active runs present".to_string(),
            },
            stdout: String::new(),
            stderr: String::new(),
        }));
        assert!(!closed_blocked);
        let blocked_banner = state.refusal_banner.as_ref().unwrap();
        assert_eq!(
            blocked_banner.action_kind,
            StartRefusalActionKind::OpenTasksPr
        );
        assert_eq!(blocked_banner.action_label_ko, Some("작업 · PR 보기"));
    }

    #[test]
    fn start_modal_stays_open_and_explains_a_start_the_core_refused() {
        let samples: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../../../../../design/fixtures/af-start-refusals.json"
        ))
        .expect("start refusal samples");
        assert!(samples.iter().any(|sample| sample["shows"].is_null()));
        for sample in &samples {
            let name = &sample["name"];
            let raw = sample["stderr"].as_str().expect("stderr").trim();
            let mut state = AfStartModalState {
                submitting: true,
                ..Default::default()
            };
            let op: desk_protocol::AfOperationResult = serde_json::from_value(serde_json::json!({
                "code": sample["exitCode"],
                "stdout": sample["stdout"],
                "stderr": sample["stderr"],
                "timedOut": false,
            }))
            .expect("af operation result");

            let closed = state.apply_start_result(Ok(AfStartRunOutcome::Started(Box::new(op))));

            assert!(!closed, "{name}");
            assert!(!state.submitting, "{name}");
            assert!(!state.diagnostics_open, "{name}");
            let banner = state.refusal_banner.as_ref().expect("refusal banner");
            assert!(banner.raw_detail.contains(raw), "{name}: {banner:?}");
            match sample["shows"].as_str() {
                Some(text) => {
                    assert_eq!(banner.summary_ko, text, "{name}");
                    assert!(banner.finding_summaries_ko.is_empty(), "{name}: {banner:?}");
                }
                None => {
                    assert_eq!(banner.summary_ko, "작업을 시작하지 못했습니다.", "{name}");
                    assert_eq!(banner.finding_summaries_ko, [raw], "{name}");
                }
            }
        }
    }

    #[test]
    fn start_modal_closes_only_for_a_start_that_finished_with_success() {
        let finished = |code: i32, timed_out: bool| {
            Ok(AfStartRunOutcome::Started(Box::new(
                desk_protocol::AfOperationResult {
                    code,
                    timed_out,
                    ..Default::default()
                },
            )))
        };
        let mut state = AfStartModalState::default();

        assert!(!state.apply_start_result(finished(1, false)));
        let banner = state.refusal_banner.as_ref().expect("banner without text");
        assert_eq!(banner.finding_summaries_ko, ["종료 코드 1"]);

        assert!(!state.apply_start_result(finished(0, true)));
        let banner = state.refusal_banner.as_ref().expect("timeout banner");
        assert_eq!(
            banner.summary_ko,
            "작업이 시작됐는지 확인하지 못했습니다. 작업 목록을 먼저 확인해 주세요."
        );

        assert!(state.apply_start_result(finished(0, false)));
        assert_eq!(state.refusal_banner, None);
    }

    fn sample_af_start_registry(include_fourth: bool) -> ProviderRegistry {
        let make = |id: &str, display_name: &str, enabled: bool, delegation: bool| {
            desk_protocol::ProviderDescriptorDto {
                id: id.to_string(),
                display_name: display_name.to_string(),
                aliases: Vec::new(),
                enabled,
                setup_label: display_name.to_string(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: false,
                model_refresh: desk_protocol::ModelRefreshDto::Background,
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    reasoning_effort: true,
                    routing_tools: false,
                    auto_fallback: delegation,
                    af_coding_delegation: delegation,
                    read_only: delegation,
                    ..Default::default()
                },
                usage_mode: if id == "codex" {
                    "cumulative_thread".to_string()
                } else {
                    String::new()
                },
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
                ..Default::default()
            }
        };
        let mut items = vec![
            make("claude", "Claude", true, true),
            make("codex", "Codex", true, true),
            make("agy", "Antigravity", true, false),
        ];
        if include_fourth {
            items.push(make("acme", "Acme CLI", true, true));
            items.push(make("disabled_cli", "Disabled CLI", false, true));
        }
        ProviderRegistry::new(items)
    }

    #[test]
    fn start_modal_builds_request_with_selected_model_and_effort_and_resets_on_provider_switch() {
        let providers = crate::model_picker::parse_picker_providers(&[
            desk_protocol::ProviderInfo {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                capabilities: serde_json::json!({ "reasoningEffort": true }),
                models: vec![
                    serde_json::json!({
                        "id": "opus",
                        "label": "Opus",
                        "efforts": ["low", "medium", "high"],
                        "defaultEffort": "medium",
                        "isDefault": true
                    }),
                    serde_json::json!({
                        "id": "sonnet",
                        "label": "Sonnet",
                        "efforts": ["low", "medium"],
                        "defaultEffort": "medium"
                    }),
                ],
                dropped_models: None,
            },
            desk_protocol::ProviderInfo {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                capabilities: serde_json::json!({ "reasoningEffort": true }),
                models: vec![serde_json::json!({
                    "id": "gpt-5.4",
                    "label": "GPT-5.4",
                    "efforts": ["medium", "high", "xhigh"],
                    "defaultEffort": "high",
                    "isDefault": true
                })],
                dropped_models: None,
            },
        ]);

        let mut state = AfStartModalState::default();
        state.set_capabilities(Some(Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: std::collections::BTreeMap::from([(
                CapabilityId::AfStageModels.id().to_string(),
                desk_protocol::CapabilityState::Available,
            )]),
            ..Default::default()
        }));
        state.set_registry(sample_af_start_registry(false));
        state.reset_for_project(
            "proj-1".to_string(),
            "Desk".to_string(),
            "claude".to_string(),
        );
        state.set_picker_providers(providers);
        state
            .title_composer
            .replace_text_in_range(None, "모델 지정 테스트");

        assert!(state.available_efforts().is_empty());

        state.select_model(Some("opus".to_string()));
        assert!(!state.available_efforts().is_empty());
        state.selected_effort = Some("high".to_string());

        let req = state
            .build_request()
            .expect("valid request with model+effort");
        assert_eq!(req.provider, "claude");
        assert_eq!(req.model.as_deref(), Some("opus"));
        assert_eq!(req.effort.as_deref(), Some("worker=high"));
        assert_eq!(req.managed, Some(true));

        state.select_model(Some("sonnet".to_string()));
        assert_eq!(state.selected_effort.as_deref(), Some("medium"));
        let mut refreshed = state.picker_providers.clone();
        refreshed[0].models.retain(|m| m.id != "opus");
        state.set_picker_providers(refreshed);
        state.select_model(Some("opus".into()));
        assert_eq!(state.selected_model.as_deref(), Some("sonnet"));
        assert_eq!(state.selected_effort.as_deref(), Some("medium"));
        assert_eq!(
            state.build_request().unwrap().model.as_deref(),
            Some("sonnet")
        );

        state.select_model(None);
        assert_eq!(state.selected_effort, None);
        assert!(state.available_efforts().is_empty());

        state.selected_effort = Some("medium".to_string());
        let req_cleared = state
            .build_request()
            .expect("valid request without model omits stale effort");
        assert_eq!(req_cleared.model, None);
        assert_eq!(req_cleared.effort, None);
        assert_eq!(req_cleared.managed, None);

        state.select_provider(AfStartProviderChoice::Provider("codex".to_string()));
        assert_eq!(state.selected_model, None);
        assert_eq!(state.selected_effort, None);

        let req_default = state.build_request().expect("valid default request");
        assert_eq!(req_default.provider, "codex");
        assert_eq!(req_default.model, None);
        assert_eq!(req_default.effort, None);
        assert_eq!(req_default.managed, None);
    }

    #[test]
    fn registry_only_host_is_not_a_fallback_for_a_removed_or_disabled_runner() {
        let mut state = AfStartModalState::default();
        state.set_registry(sample_af_start_registry(true));
        state.reset_for_project("p".into(), "Demo".into(), "acme".into());
        state.title_composer.replace_text_in_range(None, "검증");
        let choice = AfStartProviderChoice::Provider("acme".into());
        state.select_provider(choice.clone());
        state.set_runner_catalog(vec![], |_| false);
        assert!(state.available_provider_choices().contains(&choice));
        assert_eq!(state.build_request().unwrap().provider, "acme");
        let before_registry = state.choice_revision;
        state.set_registry(ProviderRegistry::default());
        state.set_registry(sample_af_start_registry(true));
        state.select_rendered_model(before_registry, None);
        assert!(state.build_request().is_err());
        state.select_provider(choice.clone());
        let before_disable = state.choice_revision;
        state.set_runner_catalog(vec![], |id| id == "acme");
        state.select_model(None);
        assert!(state.build_request().is_err());
        state.set_runner_catalog(vec![], |_| false);
        state.select_rendered_model(before_disable, None);
        assert!(state.build_request().is_err());
        state.select_provider(choice.clone());
        assert!(state.build_request().is_ok());
        state.set_runner_catalog(
            vec![PickerProvider {
                id: "acme".into(),
                display_name: "Acme CLI".into(),
                models: vec![],
                supports_effort: false,
                discovery_status: None,
                discovery_error: None,
                discovery_failure_kind: None,
                omitted_model_count: 0,
                omitted_model_reasons: Vec::new(),
                dropped_models: Default::default(),
            }],
            |_| false,
        );
        state.set_runner_catalog(vec![], |_| false);
        assert!(!state.available_provider_choices().contains(&choice));
        state.select_provider(choice);
        state.select_model(None);
        assert!(state.build_request().is_err());
    }

    #[test]
    fn start_modal_auto_applies_workflow_defaults_and_tracks_manual_overrides() {
        let mut defaults = HashMap::new();
        defaults.insert(
            "core-stage1".to_string(),
            AfWorkflowModelDefault {
                provider: Some("claude".to_string()),
                model: Some("opus".to_string()),
                effort: Some("high".to_string()),
                steps: HashMap::new(),
            },
        );
        defaults.insert(
            "fast-flow".to_string(),
            AfWorkflowModelDefault {
                provider: Some("codex".to_string()),
                model: None,
                effort: None,
                steps: HashMap::new(),
            },
        );

        let mut state = AfStartModalState::default();
        state.set_capabilities(Some(Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: std::collections::BTreeMap::from([(
                CapabilityId::AfStageModels.id().to_string(),
                desk_protocol::CapabilityState::Available,
            )]),
            ..Default::default()
        }));
        state.set_registry(sample_af_start_registry(false));
        state.reset_for_project(
            "proj-1".to_string(),
            "Desk".to_string(),
            "claude".to_string(),
        );
        state.set_picker_providers(crate::model_picker::parse_picker_providers(&[
            desk_protocol::ProviderInfo {
                id: "claude".into(),
                display_name: "Claude".into(),
                capabilities: serde_json::json!({"reasoningEffort":true}),
                models: vec![
                    serde_json::json!({"id":"opus","label":"Opus","efforts":["high"]}),
                    serde_json::json!({"id":"sonnet","label":"Sonnet","efforts":["high"]}),
                ],
                dropped_models: None,
            },
        ]));
        state.sync_workflow_defaults(defaults);
        state
            .title_composer
            .replace_text_in_range(None, "기본 모델 자동 적용");

        assert_eq!(
            state.provider_choice,
            AfStartProviderChoice::Provider("claude".to_string())
        );
        assert_eq!(state.selected_model.as_deref(), Some("opus"));
        assert_eq!(state.selected_effort.as_deref(), Some("high"));
        assert_eq!(state.model_source, AfStartModelSource::WorkflowDefault);

        let req1 = state
            .build_request()
            .expect("request with core-stage1 default");
        assert_eq!(req1.provider, "claude");
        assert_eq!(req1.model.as_deref(), Some("opus"));
        assert_eq!(req1.effort.as_deref(), Some("worker=high"));
        assert_eq!(req1.managed, Some(true));

        state.select_model(Some("sonnet".to_string()));
        assert_eq!(state.model_source, AfStartModelSource::ManualOverride);
        assert_eq!(state.selected_effort.as_deref(), Some("high"));

        state.select_composition(".agent-flow/compositions/fast-flow.yaml".to_string());
        assert_eq!(
            state.provider_choice,
            AfStartProviderChoice::Provider("codex".to_string())
        );
        assert_eq!(state.selected_model, None);
        assert_eq!(state.selected_effort, None);
        assert_eq!(state.model_source, AfStartModelSource::WorkflowDefault);

        let req2 = state
            .build_request()
            .expect("request with provider-only workflow default");
        assert_eq!(req2.provider, "codex");
        assert_eq!(req2.model, None);
        assert_eq!(req2.effort, None);
        assert_eq!(req2.managed, None);

        let catalog = state.picker_providers.clone();
        state.set_runner_catalog(catalog.clone(), |id| id == "codex");
        state.set_runner_catalog(catalog, |_| false);
        assert!(state.build_request().is_err());
        state.select_model(None);
        assert_eq!(state.build_request().unwrap().provider, "codex");
        state.select_composition("bugfix".to_string());
        assert_eq!(state.provider_choice, AfStartProviderChoice::FollowDefault);
        assert_eq!(state.selected_model, None);
        assert_eq!(state.selected_effort, None);
        assert_eq!(state.model_source, AfStartModelSource::None);
    }

    #[test]
    fn workflow_badge_omits_unlisted_model_and_preserves_step_only_defaults() {
        let mut state = AfStartModalState::default();
        state.set_registry(sample_af_start_registry(false));
        let step = super::super::af_workflow_codec::AfStepModelOverride {
            model: Some("sonnet".into()),
            ..Default::default()
        };
        let saved = AfWorkflowModelDefault {
            provider: Some("claude".into()),
            model: Some("retired-model".into()),
            steps: HashMap::from([("work".into(), step)]),
            ..Default::default()
        };
        state.sync_workflow_defaults(HashMap::from([("bugfix".into(), saved.clone())]));
        assert_eq!(state.workflow_badge("bugfix").as_deref(), Some("Claude"));

        state.sync_workflow_defaults(HashMap::from([(
            "bugfix".into(),
            AfWorkflowModelDefault {
                provider: None,
                ..saved
            },
        )]));
        assert_eq!(
            state.workflow_badge("bugfix").as_deref(),
            Some("1개 단계 개별 모델")
        );
    }

    #[test]
    fn start_modal_switches_between_distinct_per_workflow_defaults_and_supports_manual_override() {
        let providers = crate::model_picker::parse_picker_providers(&[
            desk_protocol::ProviderInfo {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                capabilities: serde_json::json!({ "reasoningEffort": true }),
                models: vec![
                    serde_json::json!({ "id": "default", "label": "Default" }),
                    serde_json::json!({
                        "id": "opus",
                        "label": "Opus",
                        "efforts": ["low", "medium", "high"],
                        "defaultEffort": "medium"
                    }),
                    serde_json::json!({
                        "id": "sonnet",
                        "label": "Sonnet",
                        "efforts": ["low", "medium", "high"],
                        "defaultEffort": "medium"
                    }),
                ],
                dropped_models: None,
            },
            desk_protocol::ProviderInfo {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                capabilities: serde_json::json!({ "reasoningEffort": true }),
                models: vec![serde_json::json!({
                    "id": "gpt-6.1-sol",
                    "label": "gpt-6.1-sol",
                    "efforts": ["low", "medium", "high"],
                    "defaultEffort": "medium"
                })],
                dropped_models: None,
            },
            desk_protocol::ProviderInfo {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                capabilities: serde_json::json!({ "reasoningEffort": true }),
                models: vec![serde_json::json!({
                    "id": "gemini-4-neon-high",
                    "label": "Gemini 4 Neon (High)",
                    "efforts": ["low", "medium", "high", "ultra"],
                    "defaultEffort": "high"
                })],
                dropped_models: None,
            },
        ]);

        let mut steps = HashMap::new();
        steps.insert(
            "work".to_string(),
            super::super::af_workflow_codec::AfStepModelOverride {
                provider: Some("agy".to_string()),
                model: Some("gemini-4-neon-high".to_string()),
                effort: Some("ultra".to_string()),
            },
        );
        let mut defaults = HashMap::new();
        defaults.insert(
            "core-stage1".to_string(),
            AfWorkflowModelDefault {
                provider: Some("claude".to_string()),
                model: Some("opus".to_string()),
                effort: Some("high".to_string()),
                steps,
            },
        );
        defaults.insert(
            "bugfix".to_string(),
            AfWorkflowModelDefault {
                provider: Some("codex".to_string()),
                model: Some("gpt-6.1-sol".to_string()),
                effort: Some("medium".to_string()),
                steps: HashMap::new(),
            },
        );

        let mut state = AfStartModalState::default();
        state.set_capabilities(Some(Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: std::collections::BTreeMap::from([
                (
                    CapabilityId::AfStageModels.id().to_string(),
                    desk_protocol::CapabilityState::Available,
                ),
                (
                    CapabilityId::AfUnverifiedStartModels.id().to_string(),
                    desk_protocol::CapabilityState::Available,
                ),
            ]),
            ..Default::default()
        }));
        state.set_registry(sample_af_start_registry(true));
        state.reset_for_project(
            "proj-1".to_string(),
            "Desk".to_string(),
            "claude".to_string(),
        );
        state.set_picker_providers(providers);
        state.sync_workflow_defaults(defaults);
        state
            .title_composer
            .replace_text_in_range(None, "흐름별 전환 테스트");

        assert!(!state.available_models().iter().any(|m| m.id == "default"));
        assert_eq!(
            state.provider_choice,
            AfStartProviderChoice::Provider("claude".to_string())
        );
        assert_eq!(state.selected_workflow_step_override_count(), 1);
        assert_eq!(state.selected_model.as_deref(), Some("opus"));
        assert_eq!(state.selected_effort.as_deref(), Some("high"));
        assert_eq!(state.model_source, AfStartModelSource::WorkflowDefault);

        state.select_composition("bugfix".to_string());
        assert_eq!(state.selected_workflow_step_override_count(), 0);
        assert_eq!(
            state.provider_choice,
            AfStartProviderChoice::Provider("codex".to_string())
        );
        assert_eq!(state.selected_model.as_deref(), Some("gpt-6.1-sol"));
        assert_eq!(state.selected_effort.as_deref(), Some("medium"));
        assert_eq!(state.model_source, AfStartModelSource::WorkflowDefault);
        let req_bugfix = state.build_request().expect("bugfix request");
        assert_eq!(req_bugfix.provider, "codex");
        assert_eq!(req_bugfix.model.as_deref(), Some("gpt-6.1-sol"));
        assert_eq!(req_bugfix.effort.as_deref(), Some("worker=medium"));
        assert_eq!(req_bugfix.managed, Some(true));

        state.select_composition("refactor".to_string());
        assert_eq!(state.provider_choice, AfStartProviderChoice::FollowDefault);
        assert_eq!(state.selected_model, None);
        assert_eq!(state.selected_effort, None);
        assert_eq!(state.model_source, AfStartModelSource::None);
        let req_refactor = state.build_request().expect("refactor request");
        assert_eq!(req_refactor.provider, "claude");
        assert_eq!(req_refactor.model, None);
        assert_eq!(req_refactor.effort, None);
        assert_eq!(req_refactor.managed, None);

        let choices = state.available_provider_choices();
        assert!(choices.contains(&AfStartProviderChoice::Provider("claude".to_string())));
        assert!(choices.contains(&AfStartProviderChoice::Provider("codex".to_string())));
        assert!(choices.contains(&AfStartProviderChoice::Provider("acme".to_string())));
        assert!(!choices.contains(&AfStartProviderChoice::Provider("agy".to_string())));
        assert!(!choices.contains(&AfStartProviderChoice::Provider("disabled_cli".to_string())));

        state.select_provider(AfStartProviderChoice::Provider("acme".to_string()));
        let original = state.registry.clone();
        state.set_registry(ProviderRegistry::default());
        assert!(state.build_request().is_err());
        state.set_registry(original);
        assert!(state.build_request().is_err());
        state.select_provider(AfStartProviderChoice::Provider("acme".to_string()));
        let req_fourth = state
            .build_request()
            .expect("fourth coding delegation provider");
        assert_eq!(req_fourth.provider, "acme");

        state.select_provider(AfStartProviderChoice::Provider("disabled_cli".to_string()));
        assert!(state.build_request().is_err());

        state.select_provider(AfStartProviderChoice::Provider("agy".to_string()));
        assert!(state.build_request().is_err());

        let mut empty_state = AfStartModalState::default();
        empty_state.reset_for_project("proj-1".to_string(), "Desk".to_string(), String::new());
        empty_state
            .title_composer
            .replace_text_in_range(None, "빈 프로바이더 차단");
        assert!(empty_state.build_request().is_err());
    }

    #[test]
    fn adr35_pr10_start_modal_hides_stage_defaults_effort_max_unverified_models_and_review() {
        use desk_protocol::{CAPABILITIES_SCHEMA, CapabilityState, CapabilityUnavailableReason};
        use std::collections::BTreeMap;

        let providers = crate::model_picker::parse_picker_providers(&[
            desk_protocol::ProviderInfo {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                capabilities: serde_json::json!({ "reasoningEffort": true }),
                models: vec![
                    serde_json::json!({
                        "id": "sonnet",
                        "label": "Sonnet",
                        "efforts": ["low", "medium", "high", "max"],
                        "defaultEffort": "medium"
                    }),
                    serde_json::json!({
                        "id": "haiku",
                        "label": "Haiku",
                        "efforts": ["low", "medium"],
                        "defaultEffort": "medium"
                    }),
                ],
                dropped_models: None,
            },
            desk_protocol::ProviderInfo {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                capabilities: serde_json::json!({ "reasoningEffort": true }),
                models: vec![
                    serde_json::json!({
                        "id": "gpt-6.1-sol",
                        "label": "gpt-6.1-sol",
                        "efforts": ["medium", "high", "max"],
                        "defaultEffort": "medium"
                    }),
                    serde_json::json!({
                        "id": "codex:gpt-5.4-codex",
                        "label": "GPT 5.4 Codex",
                        "efforts": ["medium", "high"],
                        "defaultEffort": "medium"
                    }),
                ],
                dropped_models: None,
            },
        ]);

        let mut defaults = HashMap::new();
        defaults.insert(
            "core-stage1".to_string(),
            AfWorkflowModelDefault {
                provider: Some("claude".to_string()),
                model: Some("sonnet".to_string()),
                effort: Some("max".to_string()),
                steps: HashMap::new(),
            },
        );

        let mut state = AfStartModalState::default();
        state.set_registry(sample_af_start_registry(false));
        state.reset_for_project("proj-1".into(), "Desk".into(), "claude".into());
        state.set_picker_providers(providers);
        state.sync_workflow_defaults(defaults);
        state
            .title_composer
            .replace_text_in_range(None, "PR10 검증");

        assert!(!state.stage_models_available());
        assert!(!state.parallel_review_available());
        assert!(!state.effort_max_available());
        assert!(!state.unverified_start_models_available());
        assert_eq!(state.provider_choice, AfStartProviderChoice::FollowDefault);
        assert_eq!(state.selected_model, None);
        assert_eq!(state.selected_effort, None);
        assert_eq!(state.model_source, AfStartModelSource::None);
        assert_eq!(state.workflow_defaults.len(), 1);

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
                (
                    CapabilityId::AfUnverifiedStartModels.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
            ]),
            ..Default::default()
        };
        state.set_capabilities(Some(disabled_caps));

        let claude_models: Vec<String> =
            state.available_models().into_iter().map(|m| m.id).collect();
        assert_eq!(claude_models, ["sonnet", "haiku"]);

        state.select_model(Some("sonnet".into()));
        let efforts_disabled = state.available_efforts();
        assert!(!efforts_disabled.iter().any(|e| e == "max"));
        state.select_effort(Some("max".into()));
        assert_ne!(state.selected_effort.as_deref(), Some("max"));
        let req_disabled = state.build_request().expect("request without max");
        assert_ne!(req_disabled.effort.as_deref(), Some("worker=max"));

        state.select_provider(AfStartProviderChoice::Provider("codex".into()));
        let codex_models: Vec<String> =
            state.available_models().into_iter().map(|m| m.id).collect();
        assert!(codex_models.is_empty());
        state.select_model(Some("gpt-6.1-sol".into()));
        let host = state.build_request().expect("host start");
        assert_eq!((host.model, host.effort, host.managed), (None, None, None));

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
                (
                    CapabilityId::AfUnverifiedStartModels.id().to_string(),
                    CapabilityState::Available,
                ),
            ]),
            ..Default::default()
        };
        state.set_capabilities(Some(enabled_caps));
        assert!(state.stage_models_available());
        assert!(state.parallel_review_available());
        assert!(state.effort_max_available());
        assert!(state.unverified_start_models_available());

        let codex_models_all: Vec<String> =
            state.available_models().into_iter().map(|m| m.id).collect();
        assert!(codex_models_all.iter().any(|m| m == "gpt-6.1-sol"));

        state.select_composition("core-stage1".into());
        assert_eq!(state.selected_model.as_deref(), Some("sonnet"));
        assert_eq!(state.selected_effort.as_deref(), Some("max"));
        assert_eq!(state.model_source, AfStartModelSource::WorkflowDefault);
        assert!(state.available_efforts().iter().any(|e| e == "max"));
    }

    #[test]
    fn discovered_model_survives_capability_changes_but_removal_requires_a_choice() {
        use desk_protocol::{
            CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState,
            CapabilityUnavailableReason,
        };
        use std::collections::BTreeMap;

        let mut state = AfStartModalState::default();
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
                usage_mode: String::new(),
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
                ..Default::default()
            },
        ]));
        state.reset_for_project("p1".into(), "Demo".into(), "claude".into());
        state
            .title_composer
            .replace_text_in_range(None, "검증 작업");
        state.set_picker_providers(vec![PickerProvider {
            id: "claude".into(),
            display_name: "Claude".into(),
            supports_effort: true,
            models: vec![
                PickerModelOption {
                    service_tiers: Vec::new(),
                    id: "sonnet".into(),
                    label: "Sonnet".into(),
                    resolved_id: Some("claude-sonnet-5-5".into()),
                    is_default: true,
                    efforts: vec!["medium".into(), "high".into()],
                    default_effort: Some("medium".into()),
                    description: None,
                },
                PickerModelOption {
                    service_tiers: Vec::new(),
                    id: "haiku".into(),
                    label: "Haiku".into(),
                    resolved_id: Some("claude-haiku".into()),
                    is_default: false,
                    efforts: vec!["low".into()],
                    default_effort: Some("low".into()),
                    description: None,
                },
            ],
            discovery_status: Some("live".into()),
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            dropped_models: Default::default(),
        }]);

        let saved_default = AfWorkflowModelDefault {
            provider: Some("claude".into()),
            model: Some("haiku".into()),
            effort: Some("low".into()),
            steps: Default::default(),
        };
        let mut defaults = HashMap::new();
        defaults.insert("core-stage1".to_string(), saved_default.clone());
        state.sync_workflow_defaults(defaults);

        let stage_only_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::AfStageModels.id().to_string(),
                    CapabilityState::Available,
                ),
                (
                    CapabilityId::AfUnverifiedStartModels.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
            ]),
            ..Default::default()
        };
        state.set_capabilities(Some(stage_only_caps));

        assert_eq!(
            state
                .workflow_defaults
                .get("core-stage1")
                .and_then(|d| d.model.as_deref()),
            Some("haiku")
        );
        assert_eq!(state.selected_model.as_deref(), Some("haiku"));
        state.select_model(Some("haiku".into()));
        state.set_capabilities(None);
        let req = state.build_request().expect("discovered claude model");
        assert_eq!(req.model.as_deref(), Some("haiku"));
        assert_eq!(req.managed, Some(true));
        let catalog = state.picker_providers.clone();
        state.set_picker_providers(Vec::new());
        assert!(state.build_request().is_err());
        state.select_model(None);
        assert!(state.build_request().is_err());
        state.set_picker_providers(catalog.clone());
        assert!(state.build_request().is_err());
        state.select_model(None);
        let req = state.build_request().expect("explicit host worker");
        assert_eq!((req.model, req.managed, req.effort), (None, None, None));
        assert_eq!(state.workflow_defaults["core-stage1"], saved_default);
        let mut cold = AfStartModalState::default();
        cold.set_registry(state.registry.clone());
        cold.reset_for_project("p1".into(), "Demo".into(), "claude".into());
        cold.title_composer.replace_text_in_range(None, "첫 조회");
        cold.select_provider(AfStartProviderChoice::Provider("claude".into()));
        assert!(cold.build_request().is_ok());
        cold.set_picker_providers(Vec::new());
        assert!(cold.build_request().is_ok());
        cold.set_picker_providers(catalog);
        let stale = cold.choice_revision;
        cold.select_model(None);
        cold.select_rendered_model(stale, Some("haiku".into()));
        assert_eq!(cold.build_request().unwrap().model, None);
        cold.select_model(Some("removed".into()));
        assert_eq!(cold.build_request().unwrap().model, None);
    }

    #[test]
    fn resolve_execution_preview_prioritizes_disabled_and_discovery_over_hidden_and_unsupported() {
        let mut state = AfStartModalState::default();
        state.set_registry(sample_af_start_registry(false));
        state.reset_for_project("p1".into(), "Demo".into(), "claude".into());
        state.title_composer.replace_text_in_range(None, "우선순위");
        let claude_models = vec![PickerModelOption {
            service_tiers: Vec::new(),
            id: "haiku".into(),
            label: "Haiku".into(),
            resolved_id: Some("claude-haiku".into()),
            is_default: true,
            efforts: vec!["low".into()],
            default_effort: Some("low".into()),
            description: None,
        }];
        let base_catalog = vec![
            PickerProvider {
                id: "claude".into(),
                display_name: "Claude".into(),
                supports_effort: true,
                models: claude_models,
                discovery_status: Some("live".into()),
                discovery_error: None,
                discovery_failure_kind: None,
                omitted_model_count: 0,
                omitted_model_reasons: Vec::new(),
                dropped_models: Default::default(),
            },
            PickerProvider {
                id: "codex".into(),
                display_name: "Codex".into(),
                supports_effort: true,
                models: vec![],
                discovery_status: Some("live".into()),
                discovery_error: None,
                discovery_failure_kind: None,
                omitted_model_count: 0,
                omitted_model_reasons: Vec::new(),
                dropped_models: Default::default(),
            },
        ];
        state.set_runner_catalog(base_catalog.clone(), |_| false);

        state.provider_choice = AfStartProviderChoice::FollowDefault;
        state.model_source = AfStartModelSource::None;
        assert_eq!(
            state.active_provider_unsupported_title_ko(),
            "기본 제공자 미지원"
        );
        state.provider_choice = AfStartProviderChoice::Provider("agy".into());
        state.model_source = AfStartModelSource::WorkflowDefault;
        assert_eq!(
            state.active_provider_unsupported_title_ko(),
            "작업 흐름에 저장된 제공자 미지원"
        );
        state.model_source = AfStartModelSource::ManualOverride;
        assert_eq!(
            state.active_provider_unsupported_title_ko(),
            "선택한 제공자 미지원"
        );

        state.select_provider(AfStartProviderChoice::Provider("codex".into()));
        assert_eq!(
            state.resolve_execution_preview().availability,
            ModelAvailabilityStatus::ExplicitModelNotApplied
        );
        state.set_runner_catalog(base_catalog.clone(), |id| id == "codex");
        assert_eq!(
            state.resolve_execution_preview().availability,
            ModelAvailabilityStatus::ProviderDisabled
        );
        assert!(state.build_request().is_err());

        state.set_runner_catalog(base_catalog.clone(), |_| false);
        state.select_provider(AfStartProviderChoice::Provider("claude".into()));
        state.select_model(Some("haiku".into()));
        assert_eq!(
            state.resolve_execution_preview().availability,
            ModelAvailabilityStatus::Ready
        );

        let failed_catalog = vec![PickerProvider {
            id: "claude".into(),
            display_name: "Claude".into(),
            supports_effort: true,
            models: vec![],
            discovery_status: Some("failed".into()),
            discovery_error: Some("offline".into()),
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            dropped_models: Default::default(),
        }];
        state.set_runner_catalog(failed_catalog, |_| false);
        assert_eq!(
            state.resolve_execution_preview().availability,
            ModelAvailabilityStatus::DiscoveryFailed {
                error: Some("offline".into()),
            }
        );

        let pending_catalog = vec![PickerProvider {
            id: "claude".into(),
            display_name: "Claude".into(),
            supports_effort: true,
            models: vec![],
            discovery_status: Some("pending".into()),
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            dropped_models: Default::default(),
        }];
        state.set_runner_catalog(pending_catalog, |_| false);
        assert_eq!(
            state.resolve_execution_preview().availability,
            ModelAvailabilityStatus::DiscoveryPending
        );

        let populated_missing_catalog = vec![PickerProvider {
            id: "claude".into(),
            display_name: "Claude".into(),
            supports_effort: true,
            models: vec![PickerModelOption {
                service_tiers: Vec::new(),
                id: "sonnet".into(),
                label: "Sonnet".into(),
                resolved_id: Some("claude-sonnet".into()),
                is_default: true,
                efforts: vec!["medium".into()],
                default_effort: Some("medium".into()),
                description: None,
            }],
            discovery_status: Some("live".into()),
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            dropped_models: Default::default(),
        }];
        state.set_runner_catalog(populated_missing_catalog, |_| false);
        assert_eq!(
            state.resolve_execution_preview().availability,
            ModelAvailabilityStatus::UnsupportedModel {
                requested: "haiku".into(),
            }
        );
    }

    #[test]
    fn composition_detail_rejects_stale_or_mismatched_target_and_clears_on_select() {
        let make_item = |id: &str| -> AfCompositionItem {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "selector": id,
                "label": id,
                "summary": "summary",
                "source": "builtin",
                "readOnly": true,
                "valid": true
            }))
            .unwrap()
        };
        let mut state = AfStartModalState {
            project_id: "proj-1".to_string(),
            builtins: vec![make_item("core-stage1"), make_item("core-stage2")],
            selected_selector: "core-stage1".to_string(),
            detail_request_gen: 5,
            ..Default::default()
        };

        let make_detail = |project: &str, id: &str| desk_protocol::AfCompositionDetailResponse {
            project: project.to_string(),
            kit: Default::default(),
            has_live_runs: true,
            active_run_count: 1,
            pinned_composition: None,
            item: make_item(id),
        };

        assert!(!state.apply_composition_detail(
            4,
            "proj-1",
            "core-stage1",
            Ok(make_detail("proj-1", "core-stage1"))
        ));
        assert!(!state.apply_composition_detail(
            5,
            "proj-other",
            "core-stage1",
            Ok(make_detail("proj-other", "core-stage1"))
        ));
        assert!(!state.apply_composition_detail(
            5,
            "proj-1",
            "core-stage2",
            Ok(make_detail("proj-1", "core-stage2"))
        ));
        assert!(state.selected_detail.is_none());

        assert!(state.apply_composition_detail(
            5,
            "proj-1",
            "core-stage1",
            Ok(make_detail("proj-1", "core-stage1"))
        ));
        assert!(state.selected_detail.is_some());

        state.select_composition("core-stage2".to_string());
        assert!(state.selected_detail.is_none());
        assert_eq!(state.detail_request_gen, 6);
    }

    #[test]
    fn start_modal_respects_team_pin_selection_and_blocks_conflicting_or_invalid_pins() {
        let make_item = |id: &str, pinned: bool, selectable: bool, conflict: Option<&str>| {
            let mut val = serde_json::json!({
                "id": id,
                "selector": id,
                "source": "builtin",
                "readOnly": true,
                "valid": true,
                "label": id,
                "summary": "summary",
                "pinned": pinned,
                "selectable": selectable
            });
            if let Some(pinned_label) = conflict {
                val["blockedReason"] = serde_json::json!("blocked by team pin");
                val["teamPinConflict"] = serde_json::json!({
                    "code": "composition_conflicts_team_pin",
                    "message": "blocked by team pin",
                    "pinnedLabel": pinned_label,
                    "routable": true
                });
            }
            serde_json::from_value::<AfCompositionItem>(val).unwrap()
        };

        let mut state = AfStartModalState {
            project_id: "proj-1".to_string(),
            default_provider: "claude".to_string(),
            selected_selector: "core-stage1".to_string(),
            ..Default::default()
        };
        state.set_registry(sample_af_start_registry(false));
        state
            .title_composer
            .replace_text_in_range(None, "팀 고정 테스트");

        let pinned_list = AfCompositionListResponse {
            project: "proj-1".to_string(),
            kit: Default::default(),
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: Some(AfTeamCompositionPin::Id {
                id: "bugfix".to_string(),
                version: 1,
                selector: Some("bugfix".to_string()),
                label: "bugfix@1".to_string(),
                routable: true,
                reason: None,
                source: ".agent-flow/team.yaml".to_string(),
            }),
            builtins: vec![
                make_item("core-stage1", false, false, Some("bugfix@1")),
                make_item("bugfix", true, true, None),
            ],
            customs: Vec::new(),
        };
        state.apply_compositions(pinned_list);
        assert_eq!(state.selected_selector, "bugfix");
        assert_eq!(state.team_pin_block_reason_ko(), None);

        state.select_composition("core-stage1".to_string());
        assert_eq!(state.selected_selector, "bugfix");

        let req = state.build_request().expect("pinned flow can start");
        assert_eq!(req.composition.as_deref(), Some("bugfix"));

        let opt_in_list = AfCompositionListResponse {
            project: "proj-1".to_string(),
            kit: Default::default(),
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: Some(AfTeamCompositionPin::Id {
                id: "doc-stage1".to_string(),
                version: 1,
                selector: Some("doc-stage1".to_string()),
                label: "doc-stage1@1".to_string(),
                routable: false,
                reason: Some("opt-in".to_string()),
                source: ".agent-flow/team.yaml".to_string(),
            }),
            builtins: vec![
                make_item("core-stage1", false, false, Some("doc-stage1@1")),
                make_item("doc-stage1", true, true, None),
            ],
            customs: Vec::new(),
        };
        state.apply_compositions(opt_in_list);
        assert_eq!(state.selected_selector, "doc-stage1");
        assert_eq!(state.team_pin_block_reason_ko(), None);
        assert_eq!(
            state
                .build_request()
                .expect("explicit opt-in pin starts")
                .composition
                .as_deref(),
            Some("doc-stage1")
        );

        let invalid_list = AfCompositionListResponse {
            project: "proj-1".to_string(),
            kit: Default::default(),
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: Some(AfTeamCompositionPin::Invalid {
                label: ".agent-flow/team.yaml".to_string(),
                routable: false,
                reason: Some("symlink rejected".to_string()),
                source: ".agent-flow/team.yaml".to_string(),
            }),
            builtins: vec![make_item(
                "core-stage1",
                false,
                false,
                Some(".agent-flow/team.yaml"),
            )],
            customs: Vec::new(),
        };
        state.apply_compositions(invalid_list);
        let invalid_err = state.build_request().expect_err("invalid pin blocks start");
        assert!(invalid_err.contains(".agent-flow/team.yaml"));
        assert!(invalid_err.contains("\nsymlink rejected"));
        assert!(!invalid_err.contains("(symlink rejected)"));

        let path_list = AfCompositionListResponse {
            project: "proj-1".to_string(),
            kit: Default::default(),
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: Some(AfTeamCompositionPin::Path {
                path: ".agent-flow/compositions/team.yaml".to_string(),
                blob_digest: "abc123".to_string(),
                label: "the graph at .agent-flow/compositions/team.yaml".to_string(),
                routable: false,
                reason: Some("path pin unsupported".to_string()),
                source: ".agent-flow/team.yaml".to_string(),
            }),
            builtins: vec![make_item(
                "core-stage1",
                false,
                false,
                Some("the graph at .agent-flow/compositions/team.yaml"),
            )],
            customs: Vec::new(),
        };
        state.apply_compositions(path_list);
        let path_err = state.build_request().expect_err("path pin blocks start");
        assert!(path_err.contains("\n고정 경로: .agent-flow/compositions/team.yaml"));

        let unavailable_list = AfCompositionListResponse {
            project: "proj-1".to_string(),
            kit: Default::default(),
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: Some(AfTeamCompositionPin::Id {
                id: "core-stage1".to_string(),
                version: 2,
                selector: None,
                label: "core-stage1@2".to_string(),
                routable: false,
                reason: Some("not available".to_string()),
                source: ".agent-flow/team.yaml".to_string(),
            }),
            builtins: vec![make_item(
                "core-stage1",
                false,
                false,
                Some("core-stage1@2"),
            )],
            customs: Vec::new(),
        };
        state.apply_compositions(unavailable_list);
        let unavailable_err = state
            .build_request()
            .expect_err("unavailable pin version blocks start");
        assert!(unavailable_err.contains("찾을 수 없는 버전"));
        assert!(!unavailable_err.contains("고정된 흐름을 고르거나"));

        for managed_id in ["parallel", "orchestrate"] {
            let managed_list = AfCompositionListResponse {
                project: "proj-1".to_string(),
                kit: Default::default(),
                has_live_runs: false,
                active_run_count: 0,
                pinned_composition: Some(AfTeamCompositionPin::Id {
                    id: managed_id.to_string(),
                    version: 1,
                    selector: Some(managed_id.to_string()),
                    label: format!("{managed_id}@1"),
                    routable: false,
                    reason: Some("requires managed run".to_string()),
                    source: ".agent-flow/team.yaml".to_string(),
                }),
                builtins: vec![
                    make_item(
                        "core-stage1",
                        false,
                        false,
                        Some(&format!("{managed_id}@1")),
                    ),
                    make_item(managed_id, true, true, None),
                ],
                customs: Vec::new(),
            };
            state.apply_compositions(managed_list);
            assert_eq!(state.selected_selector, managed_id);
            let managed_err = state
                .build_request()
                .expect_err("managed-only pin without model must block start");
            assert!(managed_err.contains("관리형 실행이 필요"));
        }

        state.set_picker_providers(vec![PickerProvider {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            supports_effort: true,
            models: vec![PickerModelOption {
                service_tiers: Vec::new(),
                id: "sonnet".to_string(),
                label: "Sonnet".to_string(),
                resolved_id: Some("claude-sonnet".to_string()),
                is_default: true,
                efforts: vec!["medium".to_string()],
                default_effort: Some("medium".to_string()),
                description: None,
            }],
            discovery_status: Some("live".to_string()),
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            dropped_models: Default::default(),
        }]);
        state.apply_compositions(AfCompositionListResponse {
            project: "proj-1".to_string(),
            kit: Default::default(),
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: Some(AfTeamCompositionPin::Id {
                id: "parallel".to_string(),
                version: 1,
                selector: Some("parallel".to_string()),
                label: "parallel@1".to_string(),
                routable: false,
                reason: Some("requires managed run".to_string()),
                source: ".agent-flow/team.yaml".to_string(),
            }),
            builtins: vec![
                make_item("core-stage1", false, false, Some("parallel@1")),
                make_item("parallel", true, true, None),
            ],
            customs: Vec::new(),
        });
        state.select_model(Some("sonnet".to_string()));
        assert_eq!(state.team_pin_block_reason_ko(), None);
        let parallel_req = state
            .build_request()
            .expect("managed-only pin with selected model can start");
        assert_eq!(parallel_req.composition.as_deref(), Some("parallel"));
        assert_eq!(parallel_req.managed, Some(true));

        state.apply_compositions(AfCompositionListResponse {
            project: "proj-1".to_string(),
            kit: AfCompositionKitStatus {
                supports_custom_workflows: true,
                supports_custom_report_workflows: true,
                ..Default::default()
            },
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: None,
            builtins: vec![make_item("core-stage1", false, false, Some("stale-pin@1"))],
            customs: vec![make_item("custom-old", false, false, Some("stale-pin@1"))],
        });
        assert!(state.team_pin_block_reason_ko().is_some());
        state.reset_for_project("proj-2".into(), "Proj 2".into(), "claude".into());
        assert_eq!(state.pinned_composition, None);
        assert!(state.builtins.is_empty());
        assert!(state.customs.is_empty());
        assert_eq!(state.team_pin_block_reason_ko(), None);
    }

    #[test]
    fn models_hidden_for_uses_descriptor_for_synthetic_provider_and_workflow_badge_no_fallback() {
        let mut state = AfStartModalState::default();
        state.set_registry(desk_protocol::ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "acme-ai".to_string(),
                display_name: "Acme AI".to_string(),
                enabled: true,
                usage_mode: "cumulative_thread".to_string(),
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    af_coding_delegation: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "acme-open".to_string(),
                display_name: "Acme Open".to_string(),
                enabled: true,
                usage_mode: "cumulative_thread".to_string(),
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    af_coding_delegation: true,
                    managed_cost_unobserved: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            },
        ]));
        assert!(state.models_hidden_for("acme-ai"));
        assert!(!state.models_hidden_for("acme-open"));
        assert_eq!(
            start_model_hidden_notice("acme-ai"),
            "acme-ai 관리 모드 비용 미관측 · 모델 없이 host 세션 워커로 시작합니다."
        );

        state.sync_workflow_defaults(HashMap::from([(
            "bugfix".into(),
            AfWorkflowModelDefault {
                provider: None,
                model: Some("orphan-model".into()),
                ..Default::default()
            },
        )]));
        assert_eq!(state.workflow_badge("bugfix"), None);
    }

    #[test]
    fn start_modal_filters_custom_workflows_fail_closed_by_kit_capabilities() {
        let make_builtin = |id: &str| -> AfCompositionItem {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "selector": id,
                "source": "builtin",
                "readOnly": true,
                "valid": true,
                "label": id,
                "summary": "summary",
                "disposition": "pr"
            }))
            .unwrap()
        };
        let make_custom = |id: &str, disposition: &str| -> AfCompositionItem {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "selector": id,
                "source": "custom",
                "readOnly": false,
                "valid": true,
                "label": id,
                "summary": "summary",
                "disposition": disposition
            }))
            .unwrap()
        };
        let make_list = |kit: AfCompositionKitStatus| AfCompositionListResponse {
            project: "proj-1".to_string(),
            kit,
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: None,
            builtins: vec![make_builtin("core-stage1")],
            customs: vec![
                make_custom("custom-pr", "pr"),
                make_custom("custom-report", "report"),
            ],
        };

        let mut state = AfStartModalState {
            project_id: "proj-1".to_string(),
            default_provider: "claude".to_string(),
            selected_selector: "custom-report".to_string(),
            ..Default::default()
        };
        state.set_registry(sample_af_start_registry(false));
        state
            .title_composer
            .replace_text_in_range(None, "커스텀 보고서 테스트");

        state.selected_detail = Some(desk_protocol::AfCompositionDetailResponse {
            project: "proj-1".to_string(),
            kit: AfCompositionKitStatus::default(),
            has_live_runs: false,
            active_run_count: 0,
            pinned_composition: None,
            item: make_custom("custom-report", "report"),
        });
        state.detail_loading = true;

        state.apply_compositions(make_list(AfCompositionKitStatus::default()));
        assert!(state.customs.is_empty());
        assert_eq!(state.hidden_custom_count, 2);
        assert_eq!(state.hidden_custom_report_count, 1);
        assert_eq!(state.selected_selector, "custom-report");
        assert!(state.flow_reselection_needed);
        assert!(!state.detail_loading && state.selected_detail.is_none());
        assert!(state.build_request().is_err());

        state.apply_compositions(make_list(AfCompositionKitStatus {
            version: Some("2.0.0-alpha.2".to_string()),
            capabilities: vec!["afdesk/5".to_string()],
            supports_custom_workflows: true,
            supports_custom_report_workflows: false,
            differs_from_machine: Some(true),
        }));
        assert_eq!(
            state
                .customs
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["custom-pr"]
        );
        assert_eq!(state.hidden_custom_count, 0);
        assert_eq!(state.hidden_custom_report_count, 1);
        assert_eq!(state.selected_selector, "custom-report");
        assert!(state.flow_reselection_needed);
        assert!(state.build_request().is_err());

        state.apply_compositions(make_list(AfCompositionKitStatus {
            version: Some("2.0.0-alpha.3".to_string()),
            capabilities: vec!["afdesk/5".to_string(), "afdesk/12".to_string()],
            supports_custom_workflows: true,
            supports_custom_report_workflows: true,
            differs_from_machine: Some(false),
        }));
        assert_eq!(state.customs.len(), 2);
        assert_eq!(state.hidden_custom_count, 0);
        assert_eq!(state.hidden_custom_report_count, 0);
        assert_eq!(state.selected_selector, "custom-report");
        assert!(!state.flow_reselection_needed);
        let req = state
            .build_request()
            .expect("afdesk/12 allows custom report");
        assert_eq!(req.composition.as_deref(), Some("custom-report"));

        state.apply_compositions(make_list(AfCompositionKitStatus {
            version: Some("2.0.0-alpha.2".to_string()),
            capabilities: vec!["afdesk/5".to_string()],
            supports_custom_workflows: true,
            supports_custom_report_workflows: false,
            differs_from_machine: Some(true),
        }));
        assert!(state.flow_reselection_needed);
        state.select_composition("core-stage1".to_string());
        assert!(!state.flow_reselection_needed);
        assert_eq!(state.selected_selector, "core-stage1");
        assert!(state.build_request().is_ok());
    }
}
