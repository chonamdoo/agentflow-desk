use crate::theme::{component_size, dim};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use desk_protocol::{CustomModelEntry, ModelPickerSettings, ProviderInfo, ProviderRegistry};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Bounds, ClickEvent, Corner, Div, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, anchored, canvas,
    deferred, div, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{ThemePalette, radius, space, type_scale};

const LOCKED_PROVIDER_HINT_KO: &str = "진행 중인 대화는 현재 프로바이더 모델만 변경 가능";
const UNAVAILABLE_PROVIDER_NOTICE_KO: &str = "이 세션의 프로바이더를 현재 사용할 수 없습니다.";
pub const READ_ONLY_UNSUPPORTED_BADGE_KO: &str = "읽기 전용 미지원";
pub const READ_ONLY_UNSUPPORTED_INFO_KO: &str =
    "Antigravity(agy)는 읽기 전용 잠금을 지원하지 않아 편집 가능한 세션에서만 사용할 수 있습니다.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerModelOption {
    pub id: String,
    pub label: String,
    pub resolved_id: Option<String>,
    pub description: Option<String>,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerProvider {
    pub id: String,
    pub display_name: String,
    pub supports_effort: bool,
    pub discovery_status: Option<String>,
    pub discovery_error: Option<String>,
    pub models: Vec<PickerModelOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSelection {
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelSelectionSource {
    Session,
    SavedDraft,
    ProjectDefault,
    RoleDefault,
    ProviderDefault,
    WorkflowDefault,
    RunManualOverride,
}

impl ModelSelectionSource {
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Session => "현재 대화 설정",
            Self::SavedDraft => "저장된 초안",
            Self::ProjectDefault => "프로젝트 기본값",
            Self::RoleDefault => "역할 기본값",
            Self::ProviderDefault => "프로바이더 기본값",
            Self::WorkflowDefault => "흐름 기본값",
            Self::RunManualOverride => "이번 실행에서 변경",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelApplyScope {
    CurrentSession,
    ProjectDraft,
    HomeRoleDefault,
    RoleDefault(&'static str),
    ThisRun,
}

impl ModelApplyScope {
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::CurrentSession => "현재 대화",
            Self::ProjectDraft => "이 프로젝트 새 대화",
            Self::HomeRoleDefault => "홈 기본 역할",
            Self::RoleDefault("pm") => "프로젝트 PM 역할",
            Self::RoleDefault("agent") => "코딩 에이전트 역할",
            Self::RoleDefault(_) => "홈 기본 역할",
            Self::ThisRun => "이번 실행",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffortClampReason {
    Exact,
    ProviderUnsupported { requested: String },
    ModelUnsupported { requested: String },
    UnsupportedTierClamped { requested: String, resolved: String },
    DefaultUsed,
}

impl EffortClampReason {
    pub fn summary_ko(&self) -> Option<String> {
        match self {
            Self::Exact | Self::DefaultUsed => None,
            Self::ProviderUnsupported { requested } => Some(format!(
                "요청 강도 {} 미지원으로 생략됨",
                effort_label_ko(requested)
            )),
            Self::ModelUnsupported { requested } => Some(format!(
                "모델이 강도 {} 미지원으로 생략됨",
                effort_label_ko(requested)
            )),
            Self::UnsupportedTierClamped {
                requested,
                resolved,
            } => Some(format!(
                "요청 강도 {} 미지원 → {}으로 보정됨",
                effort_label_ko(requested),
                effort_label_ko(resolved)
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedEffort {
    pub value: Option<String>,
    pub reason: EffortClampReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelAvailabilityStatus {
    Ready,
    UseProviderDefault,
    ExplicitModelNotApplied,
    ProviderDisabled,
    ProviderNotReady,
    UnsupportedModel { requested: String },
    DiscoveryFailed { error: Option<String> },
    DiscoveryPending,
}

impl ModelAvailabilityStatus {
    pub fn is_unverified_or_blocked(&self) -> bool {
        !matches!(self, Self::Ready | Self::UseProviderDefault)
    }

    pub fn label_ko(&self) -> String {
        match self {
            Self::Ready => "적용 준비됨".to_string(),
            Self::UseProviderDefault => "기본값 사용".to_string(),
            Self::ExplicitModelNotApplied => "명시 모델 미적용 · 기본값 사용".to_string(),
            Self::ProviderDisabled => "프로바이더 비활성화 · 확인 필요".to_string(),
            Self::ProviderNotReady => "프로바이더 미준비 · 확인 필요".to_string(),
            Self::UnsupportedModel { requested } => {
                format!("지원하지 않는 모델({requested}) · 확인 필요")
            }
            Self::DiscoveryFailed { error } => match error {
                Some(err) if !err.trim().is_empty() => {
                    format!("목록 조회 실패 · 확인 필요 ({err})")
                }
                _ => "목록 조회 실패 · 확인 필요".to_string(),
            },
            Self::DiscoveryPending => "목록 확인 중".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModelSelection {
    pub selection: Option<ModelSelection>,
    pub apply_scope: ModelApplyScope,
    pub provider_source: Option<ModelSelectionSource>,
    pub model_source: Option<ModelSelectionSource>,
    pub effort_source: Option<ModelSelectionSource>,
    pub effort_clamp: Option<EffortClampReason>,
    pub availability: ModelAvailabilityStatus,
    pub observed_model: Option<String>,
}

impl ResolvedModelSelection {
    pub fn can_reset_to_default(&self) -> bool {
        matches!(
            self.provider_source,
            Some(ModelSelectionSource::SavedDraft | ModelSelectionSource::RunManualOverride)
        ) || matches!(
            self.model_source,
            Some(ModelSelectionSource::SavedDraft | ModelSelectionSource::RunManualOverride)
        ) || matches!(
            self.effort_source,
            Some(ModelSelectionSource::SavedDraft | ModelSelectionSource::RunManualOverride)
        )
    }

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
            (None, None) => self
                .provider_source
                .map(|ps| format!("{} · 기본값 사용", ps.label_ko()))
                .unwrap_or_else(|| self.availability.label_ko()),
        }
    }

    pub fn scope_and_source_tooltip_ko(&self, base_label: &str) -> String {
        let mut parts = vec![
            base_label.to_string(),
            format!("적용 범위: {}", self.apply_scope.label_ko()),
            format!("출처: {}", self.source_summary_ko()),
        ];
        if !self.availability.is_unverified_or_blocked()
            && let Some(clamp) = self.effort_clamp.as_ref().and_then(|c| c.summary_ko())
        {
            parts.push(clamp);
        }
        if let Some(obs) = self
            .observed_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(format!("실행 후 관측 모델: {obs}"));
        }
        parts.join(" | ")
    }
}

pub fn parse_picker_providers(providers: &[ProviderInfo]) -> Vec<PickerProvider> {
    providers
        .iter()
        .map(|provider| {
            let supports_effort = provider
                .capabilities
                .get("reasoningEffort")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let discovery_status = provider
                .capabilities
                .get("discoveryStatus")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let discovery_error = provider
                .capabilities
                .get("discoveryError")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            let models = provider
                .models
                .iter()
                .filter_map(|raw| {
                    let id = raw.get("id")?.as_str()?.trim();
                    if id.is_empty() {
                        return None;
                    }
                    let label = raw
                        .get("label")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(id)
                        .to_string();
                    let resolved_id = raw
                        .get("resolvedId")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                    let description = raw
                        .get("description")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                    let efforts = raw
                        .get("efforts")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|e| e.as_str().map(str::trim))
                                .filter(|s| !s.is_empty())
                                .map(ToOwned::to_owned)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    let default_effort = raw
                        .get("defaultEffort")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned);
                    let is_default = raw
                        .get("isDefault")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    Some(PickerModelOption {
                        id: id.to_string(),
                        label,
                        resolved_id,
                        description,
                        efforts,
                        default_effort,
                        is_default,
                    })
                })
                .collect();
            PickerProvider {
                id: provider.id.clone(),
                display_name: provider.display_name.clone(),
                supports_effort,
                discovery_status,
                discovery_error,
                models,
            }
        })
        .collect()
}

/// Filters `models.hidden` and merges `models.custom` after listed models per provider.
pub fn apply_model_settings_to_picker_providers(
    providers: Vec<PickerProvider>,
    hidden: &BTreeMap<String, Vec<String>>,
    custom: &BTreeMap<String, Vec<CustomModelEntry>>,
) -> Vec<PickerProvider> {
    providers
        .into_iter()
        .map(|mut provider| {
            let (custom_efforts, custom_default_effort) = if provider.supports_effort {
                let default_opt = provider
                    .models
                    .iter()
                    .find(|m| m.is_default)
                    .or_else(|| provider.models.first());
                (
                    default_opt.map(|m| m.efforts.clone()).unwrap_or_default(),
                    default_opt.and_then(|m| m.default_effort.clone()),
                )
            } else {
                (Vec::new(), None)
            };

            let hidden_ids: HashSet<&str> = hidden
                .get(&provider.id)
                .map(|list| {
                    list.iter()
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();

            let listed_ids: HashSet<String> =
                provider.models.iter().map(|m| m.id.clone()).collect();

            provider
                .models
                .retain(|m| !hidden_ids.contains(m.id.as_str()));

            if let Some(custom_entries) = custom.get(&provider.id) {
                let mut seen_custom: HashSet<String> = HashSet::new();
                for entry in custom_entries {
                    let clean_id = entry.id.trim();
                    if clean_id.is_empty()
                        || listed_ids.contains(clean_id)
                        || hidden_ids.contains(clean_id)
                        || !seen_custom.insert(clean_id.to_string())
                    {
                        continue;
                    }
                    let label = entry
                        .label
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(clean_id)
                        .to_string();
                    provider.models.push(PickerModelOption {
                        id: clean_id.to_string(),
                        label,
                        resolved_id: None,
                        description: Some("사용자 지정 모델".to_string()),
                        efforts: custom_efforts.clone(),
                        default_effort: custom_default_effort.clone(),
                        is_default: false,
                    });
                }
            }

            provider
        })
        .collect()
}

/// Parses runner providers and applies `settings.models.hidden` and `settings.models.custom`.
#[allow(dead_code)]
pub fn parse_picker_providers_with_settings(
    providers: &[ProviderInfo],
    model_settings: &ModelPickerSettings,
) -> Vec<PickerProvider> {
    apply_model_settings_to_picker_providers(
        parse_picker_providers(providers),
        &model_settings.hidden,
        &model_settings.custom,
    )
}

pub fn parse_picker_providers_with_registry(
    registry: &ProviderRegistry,
    runner_providers: &[ProviderInfo],
    model_settings: &ModelPickerSettings,
) -> Vec<PickerProvider> {
    let mut parsed_live = parse_picker_providers(runner_providers);
    if registry.is_empty() {
        return apply_model_settings_to_picker_providers(
            parsed_live,
            &model_settings.hidden,
            &model_settings.custom,
        );
    }
    let mut combined: Vec<PickerProvider> = Vec::with_capacity(registry.len());
    for desc in registry.descriptors() {
        let live_pos = parsed_live.iter().position(|p| {
            p.id.eq_ignore_ascii_case(&desc.id)
                || desc.aliases.iter().any(|a| p.id.eq_ignore_ascii_case(a))
        });
        let display_name = if desc.display_name.trim().is_empty() {
            desc.id.clone()
        } else {
            desc.display_name.clone()
        };
        if let Some(pos) = live_pos {
            let mut live = parsed_live.remove(pos);
            live.id = desc.id.clone();
            live.display_name = display_name;
            live.supports_effort = live.supports_effort || desc.capabilities.reasoning_effort;
            combined.push(live);
        } else {
            combined.push(PickerProvider {
                id: desc.id.clone(),
                display_name,
                supports_effort: desc.capabilities.reasoning_effort,
                discovery_status: None,
                discovery_error: None,
                models: Vec::new(),
            });
        }
    }
    combined.extend(parsed_live);
    apply_model_settings_to_picker_providers(
        combined,
        &model_settings.hidden,
        &model_settings.custom,
    )
}

/// Maps known reasoning-effort tiers to Korean labels while preserving any future unknown tier verbatim.
pub fn effort_label_ko(effort: &str) -> String {
    let trimmed = effort.trim();
    if trimmed.is_empty() {
        return "기본".to_string();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "minimal" => "최소".to_string(),
        "low" => "낮음".to_string(),
        "medium" => "중간".to_string(),
        "high" => "높음".to_string(),
        "xhigh" => "매우 높음".to_string(),
        "max" => "최대".to_string(),
        "ultra" => "울트라".to_string(),
        _ => trimmed.to_string(),
    }
}

pub(crate) const RESELECT_MODEL_KO: &str =
    "선택한 프로바이더나 모델을 사용할 수 없습니다. 다시 선택해 주세요.";

pub fn resolve_selected_model<'a>(
    provider: &'a PickerProvider,
    model_id: Option<&str>,
) -> Option<&'a PickerModelOption> {
    if let Some(target) = model_id.map(str::trim).filter(|s| !s.is_empty()) {
        return provider
            .models
            .iter()
            .find(|opt| opt.id == target || opt.resolved_id.as_deref() == Some(target));
    }
    provider
        .models
        .iter()
        .find(|opt| opt.is_default)
        .or_else(|| provider.models.first())
}

pub fn clamp_effort_for_model_with_reason(
    provider: &PickerProvider,
    model_id: Option<&str>,
    requested: Option<&str>,
) -> ResolvedEffort {
    let req_trimmed = requested.map(str::trim).filter(|s| !s.is_empty());
    if !provider.supports_effort {
        return ResolvedEffort {
            value: None,
            reason: match req_trimmed {
                Some(req) => EffortClampReason::ProviderUnsupported {
                    requested: req.to_string(),
                },
                None => EffortClampReason::DefaultUsed,
            },
        };
    }
    let Some(model) = resolve_selected_model(provider, model_id) else {
        return ResolvedEffort {
            value: None,
            reason: match req_trimmed {
                Some(req) => EffortClampReason::ModelUnsupported {
                    requested: req.to_string(),
                },
                None => EffortClampReason::DefaultUsed,
            },
        };
    };
    if model.efforts.is_empty() {
        return ResolvedEffort {
            value: None,
            reason: match req_trimmed {
                Some(req) => EffortClampReason::ModelUnsupported {
                    requested: req.to_string(),
                },
                None => EffortClampReason::DefaultUsed,
            },
        };
    }
    if let Some(req) = req_trimmed
        && model.efforts.iter().any(|e| e == req)
    {
        return ResolvedEffort {
            value: Some(req.to_string()),
            reason: EffortClampReason::Exact,
        };
    }
    let fallback = if let Some(default_effort) = model.default_effort.as_deref()
        && model.efforts.iter().any(|e| e == default_effort)
    {
        Some(default_effort.to_string())
    } else if model.efforts.iter().any(|e| e == "medium") {
        Some("medium".to_string())
    } else {
        model.efforts.first().cloned()
    };
    let reason = match (req_trimmed, fallback.as_ref()) {
        (Some(req), Some(resolved)) => EffortClampReason::UnsupportedTierClamped {
            requested: req.to_string(),
            resolved: resolved.clone(),
        },
        (Some(req), None) => EffortClampReason::ModelUnsupported {
            requested: req.to_string(),
        },
        (None, _) => EffortClampReason::DefaultUsed,
    };
    ResolvedEffort {
        value: fallback,
        reason,
    }
}

pub fn clamp_effort_for_model(
    provider: &PickerProvider,
    model_id: Option<&str>,
    requested: Option<&str>,
) -> Option<String> {
    clamp_effort_for_model_with_reason(provider, model_id, requested).value
}

pub fn normalize_selection(
    providers: &[PickerProvider],
    selection: &ModelSelection,
    show_effort: bool,
) -> Option<ModelSelection> {
    let provider = providers.iter().find(|p| p.id == selection.provider)?;
    let model_opt = resolve_selected_model(provider, selection.model.as_deref());
    if model_opt.is_none()
        && selection
            .model
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty())
    {
        return None;
    }
    let model = model_opt
        .map(|m| m.id.clone())
        .or_else(|| selection.model.clone());
    let effort = if show_effort {
        clamp_effort_for_model(provider, model.as_deref(), selection.effort.as_deref())
    } else {
        None
    };
    Some(ModelSelection {
        provider: provider.id.clone(),
        model,
        effort,
    })
}

pub fn format_picker_trigger_label(
    providers: &[PickerProvider],
    selection: Option<&ModelSelection>,
    show_effort: bool,
) -> String {
    let Some(sel) = selection else {
        if let Some(first_provider) = providers.first() {
            if let Some(default_model) = resolve_selected_model(first_provider, None) {
                return if show_effort
                    && let Some(effort) =
                        clamp_effort_for_model(first_provider, Some(&default_model.id), None)
                {
                    format!("{} · {}", default_model.label, effort_label_ko(&effort))
                } else {
                    default_model.label.clone()
                };
            }
            return first_provider.display_name.clone();
        }
        return "모델 선택".to_string();
    };
    let Some(provider) = providers.iter().find(|p| p.id == sel.provider) else {
        let base = sel
            .model
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&sel.provider);
        return if show_effort
            && let Some(eff) = sel.effort.as_deref().filter(|s| !s.trim().is_empty())
        {
            format!("{base} · {}", effort_label_ko(eff))
        } else {
            base.to_string()
        };
    };
    let model_label = resolve_selected_model(provider, sel.model.as_deref())
        .map(|m| m.label.as_str())
        .or_else(|| sel.model.as_deref().filter(|s| !s.trim().is_empty()))
        .unwrap_or(&provider.display_name);
    if show_effort
        && let Some(effort) =
            clamp_effort_for_model(provider, sel.model.as_deref(), sel.effort.as_deref())
    {
        return format!("{model_label} · {}", effort_label_ko(&effort));
    }
    model_label.to_string()
}

pub fn render_model_picker_trigger(
    id: impl Into<SharedString>,
    label: String,
    open: bool,
    disabled: bool,
    palette: &'static ThemePalette,
    trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    render_sized_model_picker_trigger(
        id,
        label,
        open,
        disabled,
        palette,
        trigger_bounds,
        (None, on_click),
    )
}

pub(crate) fn render_sized_model_picker_trigger(
    id: impl Into<SharedString>,
    label: String,
    open: bool,
    disabled: bool,
    palette: &'static ThemePalette,
    trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    (layout, on_click): (
        Option<crate::composer::ComposerLayout>,
        impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    ),
) -> Div {
    render_sized_model_picker_trigger_with_hint(
        id,
        (label, None),
        open,
        disabled,
        palette,
        trigger_bounds,
        (layout, on_click),
    )
}

pub(crate) fn render_sized_model_picker_trigger_with_hint(
    id: impl Into<SharedString>,
    (label, tooltip_override): (String, Option<String>),
    open: bool,
    disabled: bool,
    palette: &'static ThemePalette,
    trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    (layout, on_click): (
        Option<crate::composer::ComposerLayout>,
        impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    ),
) -> Div {
    let id_shared: SharedString = id.into();
    let tb_canvas = trigger_bounds;
    let compact = layout.is_some_and(|l| !l.full);
    let icon_only = layout.is_some_and(|l| !l.model);
    let tooltip_text = tooltip_override.unwrap_or_else(|| label.clone());
    div().min_w_0().max_w_full().child(
        div()
            .id(id_shared)
            .relative()
            .h(px(layout.map_or(
                crate::theme::component_size::CONTROL_SM + space::S0_5U,
                |l| l.button(),
            )))
            .when(!compact, |d| d.pl(px(space::S2_5U)).pr(px(space::S3U)))
            .when(compact && !icon_only, |d| d.px(px(space::S1_5U)))
            .when(icon_only, |d| {
                d.w(px(crate::theme::composer_layout::COMPACT_SEND))
                    .justify_center()
            })
            .rounded(px(radius::MD))
            .flex()
            .items_center()
            .gap(px(space::legacy::PX5))
            .bg(if open {
                rgb(palette.s3)
            } else {
                rgb(palette.s2)
            })
            .when(!disabled, |d| d.hover(|s| s.bg(rgb(palette.s3))))
            .when(layout.is_some(), |d| {
                d.bg(if open {
                    rgb(palette.s3)
                } else {
                    rgb(palette.s1)
                })
                .tooltip(crate::bots_pane::build_room_hint_tooltip(
                    tooltip_text,
                    palette,
                ))
            })
            .text_size(px(type_scale::legacy::T11_5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if disabled {
                rgb(palette.fg4)
            } else if open {
                rgb(palette.fg)
            } else {
                rgb(palette.fg2)
            })
            .when(!disabled, |d| {
                d.tab_index(0)
                    .focus(|s| s.bg(rgb(palette.s3)))
                    .cursor_pointer()
                    .on_click(move |ev, win, app| on_click(ev, win, app))
            })
            .child(
                canvas(
                    move |bounds, _, _| {
                        if let Ok(mut guard) = tb_canvas.lock() {
                            *guard = Some(bounds);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .when(icon_only, |d| {
                d.child(icon_svg(
                    IconName::Settings,
                    crate::theme::component_size::ICON_LG,
                    Hsla::from(rgb(if disabled { palette.fg4 } else { palette.fg2 })),
                ))
            })
            .when(!icon_only, |d| {
                d.child(
                    div()
                        .min_w_0()
                        .max_w(px(space::S8U
                            + space::S8U
                            + space::S8U
                            + space::S8U
                            + space::S4U
                            + space::S0_5U))
                        .when(compact, |d| {
                            d.max_w(px(if layout.is_some_and(|l| l.percent) {
                                space::S9U + space::S8U
                            } else {
                                space::S9U
                            }))
                        })
                        .truncate()
                        .child(label),
                )
                .child(icon_svg(
                    IconName::ChevronDown,
                    12.0,
                    Hsla::from(rgb(if disabled { palette.fg4 } else { palette.fg3 })),
                ))
            }),
    )
}

pub type ModelTabSwitchHandler =
    Arc<dyn Fn(String, &mut gpui::Window, &mut gpui::App) + Send + Sync>;
pub type ModelSelectHandler =
    Arc<dyn Fn(ModelSelection, &mut gpui::Window, &mut gpui::App) + Send + Sync>;
pub type ModelPickerCloseHandler = Arc<dyn Fn(&mut gpui::Window, &mut gpui::App) + Send + Sync>;

fn resolve_active_popover_provider<'a>(
    providers: &'a [PickerProvider],
    selection: Option<&'a ModelSelection>,
    active_tab_provider: Option<&'a str>,
    lock_provider_for_session: bool,
) -> Option<&'a PickerProvider> {
    let resolved_tab_id = if lock_provider_for_session {
        selection
            .map(|s| s.provider.as_str())
            .or(active_tab_provider)
    } else {
        active_tab_provider
            .filter(|id| providers.iter().any(|p| p.id == *id))
            .or_else(|| selection.map(|s| s.provider.as_str()))
            .or_else(|| providers.first().map(|p| p.id.as_str()))
    };

    if lock_provider_for_session {
        resolved_tab_id.and_then(|id| providers.iter().find(|p| p.id == id))
    } else {
        resolved_tab_id
            .and_then(|id| providers.iter().find(|p| p.id == id))
            .or_else(|| providers.first())
    }
}

fn should_render_popover_header(
    provider_count: usize,
    has_refresh: bool,
    has_active_provider: bool,
) -> bool {
    provider_count > 1 || (has_refresh && has_active_provider)
}

fn provider_needs_auth(provider_id: &str, auth_needed_providers: Option<&HashSet<String>>) -> bool {
    auth_needed_providers
        .is_some_and(|set| set.iter().any(|id| id.eq_ignore_ascii_case(provider_id)))
}

fn render_provider_connect_shortcut(
    id_prefix: &'static str,
    elem_ix: usize,
    provider_id: String,
    label: &'static str,
    palette: &'static ThemePalette,
    on_close: ModelPickerCloseHandler,
    on_connect: ModelTabSwitchHandler,
) -> AnyElement {
    div()
        .id((id_prefix, elem_ix))
        .px(px(space::S2_5U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .bg(rgb(palette.s2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .border_1()
        .border_color(palette.tint_border(palette.needs))
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg))
        .cursor_pointer()
        .on_click(move |_, win, app| {
            on_close(win, app);
            on_connect(provider_id.clone(), win, app);
        })
        .child(icon_svg(
            IconName::Link,
            type_scale::XS2,
            Hsla::from(rgb(palette.needs)),
        ))
        .child(label)
        .into_any_element()
}

pub struct ModelPickerPopover<'a> {
    pub id_prefix: &'static str,
    pub providers: &'a [PickerProvider],
    pub selection: Option<&'a ModelSelection>,
    pub active_tab_provider: Option<&'a str>,
    pub lock_provider_for_session: bool,
    pub show_effort: bool,
    pub palette: &'static ThemePalette,
    pub trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    pub auth_needed_providers: Option<&'a HashSet<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionFooter {
    pub label: &'static str,
    pub hint: &'static str,
    pub capped_note: Option<String>,
    pub full_access: bool,
}

pub struct AccountFooter {
    pub label: String,
    pub on_switch: Option<ModelPickerCloseHandler>,
}

fn render_account_footer(footer: AccountFooter, palette: &'static ThemePalette) -> AnyElement {
    div()
        .id("model-picker-account")
        .w_full()
        .flex_shrink_0()
        .px(px(space::S1_5U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .gap(px(space::S1_5U))
        .text_size(px(type_scale::XS2))
        .child(
            div()
                .flex_shrink_0()
                .text_color(rgb(palette.fg3))
                .child("계정"),
        )
        .child(
            div()
                .flex_1()
                .truncate()
                .text_right()
                .text_color(rgb(palette.fg2))
                .child(footer.label),
        )
        .when_some(footer.on_switch, |row, on_switch| {
            row.cursor_pointer()
                .hover(|s| s.bg(rgba(palette.hov)))
                .on_click(move |_, window, app| on_switch(window, app))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child("전환"),
                )
        })
        .into_any_element()
}

fn render_permission_footer(
    id_prefix: &'static str,
    footer: PermissionFooter,
    palette: &'static ThemePalette,
) -> AnyElement {
    let tone = if footer.full_access {
        palette.needs
    } else {
        palette.fg2
    };
    div()
        .id((id_prefix, 600usize))
        .w_full()
        .flex_shrink_0()
        .pt(px(space::S2U))
        .border_t_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(icon_svg(
                    IconName::Shield,
                    component_size::ICON_SM,
                    Hsla::from(rgb(tone)),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("실행 권한"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tone))
                        .child(footer.label),
                ),
        )
        .child(
            div()
                .w_full()
                .text_size(px(type_scale::legacy::T10_5))
                .text_color(rgb(palette.fg3))
                .child(
                    footer
                        .capped_note
                        .unwrap_or_else(|| footer.hint.to_string()),
                ),
        )
        .into_any_element()
}

pub struct ModelPickerHandlers {
    pub on_switch_tab: ModelTabSwitchHandler,
    pub on_select: ModelSelectHandler,
    pub on_close: ModelPickerCloseHandler,
    pub on_refresh: Option<ModelTabSwitchHandler>,
    pub on_connect: Option<ModelTabSwitchHandler>,
}

pub fn render_model_picker_popover(
    popover: ModelPickerPopover<'_>,
    handlers: ModelPickerHandlers,
) -> AnyElement {
    render_model_picker_popover_with_meta(popover, handlers, None, None, None, None)
}

pub fn render_model_picker_popover_with_meta(
    ModelPickerPopover {
        id_prefix,
        providers,
        selection,
        active_tab_provider,
        lock_provider_for_session,
        show_effort,
        palette,
        trigger_bounds,
        auth_needed_providers,
    }: ModelPickerPopover<'_>,
    ModelPickerHandlers {
        on_switch_tab,
        on_select,
        on_close,
        on_refresh,
        on_connect,
    }: ModelPickerHandlers,
    resolved_meta: Option<&ResolvedModelSelection>,
    on_reset_default: Option<ModelPickerCloseHandler>,
    account: Option<AccountFooter>,
    permission: Option<PermissionFooter>,
) -> AnyElement {
    let active_provider = resolve_active_popover_provider(
        providers,
        selection,
        active_tab_provider,
        lock_provider_for_session,
    );

    let selected_provider_id = selection.map(|s| s.provider.as_str());
    let selected_model_id = selection.and_then(|s| s.model.as_deref());
    let selected_effort = selection.and_then(|s| s.effort.as_deref());

    let tab_close_cb = Arc::clone(&on_close);
    let tb_out = trigger_bounds;
    let mut card = div()
        .id((id_prefix, 0usize))
        .occlude()
        .on_mouse_down_out(move |ev, win, app| {
            if tb_out
                .lock()
                .ok()
                .and_then(|g| *g)
                .is_some_and(|b| b.contains(&ev.position))
            {
                return;
            }
            tab_close_cb(win, app);
        })
        .w(px(dim::legacy::D330))
        .max_w(px(dim::legacy::D370))
        .rounded(px(radius::LG))
        .bg(rgb(palette.surface_popover))
        .shadow(palette.lift_2())
        .p(px(space::S2_5U))
        .flex()
        .flex_col()
        .gap(px(space::S2U));

    if should_render_popover_header(
        providers.len(),
        on_refresh.is_some(),
        active_provider.is_some(),
    ) {
        let mut header_row = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S1_5U))
            .pb(px(space::S1_5U))
            .border_b_1()
            .border_color(rgba(palette.line));

        if providers.len() > 1 {
            let mut tabs = div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1U));
            for (ix, provider) in providers.iter().enumerate() {
                let is_active = active_provider.is_some_and(|p| p.id == provider.id);
                let is_locked_other = lock_provider_for_session && !is_active;
                let tab_needs_connect = !is_locked_other
                    && (provider_needs_auth(&provider.id, auth_needed_providers)
                        || (provider.models.is_empty()
                            && provider.discovery_status.as_deref() != Some("pending")));
                let pid = provider.id.clone();
                let switch_cb = Arc::clone(&on_switch_tab);
                tabs = tabs.child(
                    div()
                        .id((id_prefix, 100 + ix))
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .bg(if is_active {
                            rgb(palette.s2)
                        } else {
                            rgb(palette.surface_popover)
                        })
                        .when(!is_active && !is_locked_other, |d| {
                            d.hover(|s| s.bg(rgb(palette.s2)))
                        })
                        .text_size(px(type_scale::XS2))
                        .font_weight(if is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_locked_other {
                            rgb(palette.fg4)
                        } else if is_active {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg2)
                        })
                        .when(!is_locked_other, |d| {
                            d.cursor_pointer().on_click(move |_, win, app| {
                                switch_cb(pid.clone(), win, app);
                            })
                        })
                        .child(provider.display_name.clone())
                        .when(tab_needs_connect, |d| {
                            d.child(
                                div()
                                    .size(px(space::S1_5U))
                                    .rounded(px(radius::PILL))
                                    .bg(rgb(palette.needs)),
                            )
                        }),
                );
            }
            header_row = header_row.child(tabs);
        } else if let Some(provider) = active_provider {
            header_row = header_row.child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child(provider.display_name.clone()),
            );
        }

        if let (Some(refresh_cb), Some(provider)) = (on_refresh.as_ref(), active_provider) {
            let pid = provider.id.clone();
            let cb = Arc::clone(refresh_cb);
            header_row = header_row.child(
                div()
                    .id((id_prefix, 99usize))
                    .flex_shrink_0()
                    .size(px(component_size::REFRESH_BUTTON_SIZE))
                    .rounded(px(radius::SM))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .cursor_pointer()
                    .on_click(move |_, win, app| {
                        cb(pid.clone(), win, app);
                    })
                    .child(icon_svg(
                        IconName::Refresh,
                        11.5,
                        Hsla::from(rgb(palette.fg2)),
                    )),
            );
        }

        card = card.child(header_row);
    }

    if lock_provider_for_session && providers.len() > 1 {
        card = card.child(
            div()
                .text_size(px(type_scale::legacy::T10_5))
                .text_color(rgb(palette.fg3))
                .child(LOCKED_PROVIDER_HINT_KO),
        );
    }

    if let Some(provider) = active_provider {
        let needs_auth = provider_needs_auth(&provider.id, auth_needed_providers);
        let is_pending = provider.discovery_status.as_deref() == Some("pending");
        if provider.models.is_empty() {
            let empty_notice = if is_pending {
                "모델 목록을 불러오는 중...".to_string()
            } else if provider.discovery_status.as_deref() == Some("failed") {
                provider.discovery_error.clone().unwrap_or_else(|| {
                    "모델 목록을 불러오지 못했습니다. 연결 상태나 모델 새로고침을 확인해 주세요."
                        .to_string()
                })
            } else if needs_auth {
                format!(
                    "{}: 인증 또는 계정 연결이 필요합니다.",
                    provider.display_name
                )
            } else {
                provider.discovery_error.clone().unwrap_or_else(|| {
                    "사용 가능한 모델이 없습니다. 프로바이더 연결 후 새로고침해 주세요.".to_string()
                })
            };
            let mut notice_box = div()
                .w_full()
                .p(px(space::S2_5U))
                .rounded(px(radius::SM))
                .bg(if is_pending {
                    rgb(palette.s2)
                } else {
                    palette.tint_bg(palette.needs)
                })
                .border_1()
                .border_color(if is_pending {
                    rgba(palette.line)
                } else {
                    palette.tint_border(palette.needs)
                })
                .flex()
                .flex_col()
                .items_start()
                .gap(px(space::S2U))
                .child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::legacy::T11_5))
                        .text_color(if is_pending {
                            rgb(palette.fg3)
                        } else {
                            rgb(palette.fg2)
                        })
                        .child(empty_notice),
                );
            if !is_pending && let Some(connect_cb) = on_connect.as_ref() {
                let shortcut_label = if needs_auth {
                    "계정 연결 / 다시 로그인"
                } else {
                    "프로바이더 연결"
                };
                notice_box = notice_box.child(render_provider_connect_shortcut(
                    id_prefix,
                    300usize,
                    provider.id.clone(),
                    shortcut_label,
                    palette,
                    Arc::clone(&on_close),
                    Arc::clone(connect_cb),
                ));
            }
            card = card.child(notice_box);
        } else {
            if needs_auth {
                let mut auth_banner = div()
                    .w_full()
                    .p(px(space::S2U))
                    .rounded(px(radius::SM))
                    .bg(palette.tint_bg(palette.needs))
                    .border_1()
                    .border_color(palette.tint_border(palette.needs))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .w_full()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .child(format!(
                                "{}: 연결 또는 재인증이 필요합니다.",
                                provider.display_name
                            )),
                    );
                if let Some(connect_cb) = on_connect.as_ref() {
                    auth_banner = auth_banner.child(render_provider_connect_shortcut(
                        id_prefix,
                        301usize,
                        provider.id.clone(),
                        "계정 연결 / 다시 로그인",
                        palette,
                        Arc::clone(&on_close),
                        Arc::clone(connect_cb),
                    ));
                }
                card = card.child(auth_banner);
            }
            let active_model_in_tab = if selected_provider_id == Some(provider.id.as_str()) {
                resolve_selected_model(provider, selected_model_id).map(|m| m.id.as_str())
            } else {
                None
            };

            let mut list_inner = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .pb(px(space::S0_5U));

            for (ix, opt) in provider.models.iter().enumerate() {
                let is_selected = active_model_in_tab == Some(opt.id.as_str());
                let next_effort = if show_effort {
                    clamp_effort_for_model(provider, Some(&opt.id), selected_effort)
                } else {
                    None
                };
                let next_sel = ModelSelection {
                    provider: provider.id.clone(),
                    model: Some(opt.id.clone()),
                    effort: next_effort,
                };
                let subline = opt.description.clone().or_else(|| opt.resolved_id.clone());
                let select_cb = Arc::clone(&on_select);
                list_inner = list_inner.child(
                    div()
                        .id((id_prefix, 200 + ix))
                        .w_full()
                        .px(px(space::S2U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .bg(if is_selected {
                            palette.tint_bg(palette.ember)
                        } else {
                            rgb(palette.surface_popover)
                        })
                        .hover(|s| {
                            if is_selected {
                                s.bg(palette.tint_bg(palette.ember))
                            } else {
                                s.bg(rgb(palette.s2))
                            }
                        })
                        .cursor_pointer()
                        .on_click(move |_, win, app| {
                            select_cb(next_sel.clone(), win, app);
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::legacy::PX1_5))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(space::S1_5U))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_size(px(type_scale::legacy::T12))
                                                .font_weight(if is_selected {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(if is_selected {
                                                    rgb(palette.fg)
                                                } else {
                                                    rgb(palette.fg2)
                                                })
                                                .truncate()
                                                .child(opt.label.clone()),
                                        )
                                        .when(opt.is_default, |d| {
                                            d.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .px(px(space::legacy::PX5))
                                                    .py(px(space::legacy::PX1))
                                                    .rounded(px(radius::XS))
                                                    .bg(rgb(palette.s2))
                                                    .text_size(px(type_scale::XS3))
                                                    .text_color(rgb(palette.fg3))
                                                    .child("기본"),
                                            )
                                        }),
                                )
                                .when_some(subline, |d, desc| {
                                    d.child(
                                        div()
                                            .text_size(px(type_scale::legacy::T10_5))
                                            .text_color(rgb(palette.fg3))
                                            .truncate()
                                            .child(desc),
                                    )
                                }),
                        )
                        .when(is_selected, |d| {
                            d.child(icon_svg(
                                IconName::Check,
                                13.0,
                                Hsla::from(rgb(palette.ember)),
                            ))
                        }),
                );
            }
            card = card.child(
                div()
                    .id((id_prefix, 1usize))
                    .block()
                    .w_full()
                    .min_h_0()
                    .max_h(px(dim::legacy::D280))
                    .overflow_y_scroll()
                    .child(list_inner),
            );

            if show_effort
                && provider.supports_effort
                && let Some(model_for_effort) = resolve_selected_model(
                    provider,
                    if selected_provider_id == Some(provider.id.as_str()) {
                        selected_model_id
                    } else {
                        None
                    },
                )
                && !model_for_effort.efforts.is_empty()
            {
                let current_effort = clamp_effort_for_model(
                    provider,
                    Some(&model_for_effort.id),
                    if selected_provider_id == Some(provider.id.as_str()) {
                        selected_effort
                    } else {
                        None
                    },
                );
                let mut effort_row = div()
                    .w_full()
                    .pt(px(space::S1_5U))
                    .border_t_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg3))
                            .child("생각하는 정도"),
                    );
                let mut pills = div().w_full().flex().flex_wrap().gap(px(space::S1U));
                for (ix, effort) in model_for_effort.efforts.iter().enumerate() {
                    let is_active = current_effort.as_deref() == Some(effort.as_str());
                    let next_sel = ModelSelection {
                        provider: provider.id.clone(),
                        model: Some(model_for_effort.id.clone()),
                        effort: Some(effort.clone()),
                    };
                    let select_cb = Arc::clone(&on_select);
                    pills = pills.child(
                        div()
                            .id((id_prefix, 400 + ix))
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX3))
                            .rounded(px(radius::SM))
                            .bg(if is_active {
                                palette.tint_bg(palette.ember)
                            } else {
                                rgb(palette.s2)
                            })
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .text_size(px(type_scale::XS2))
                            .font_weight(if is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_active {
                                rgb(palette.ember)
                            } else {
                                rgb(palette.fg2)
                            })
                            .cursor_pointer()
                            .on_click(move |_, win, app| {
                                select_cb(next_sel.clone(), win, app);
                            })
                            .child(effort_label_ko(effort)),
                    );
                }
                effort_row = effort_row.child(pills);
                card = card.child(effort_row);
            }
        }
    } else if lock_provider_for_session {
        card = card.child(
            div()
                .px(px(space::S2U))
                .py(px(space::S2_5U))
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg3))
                .child(UNAVAILABLE_PROVIDER_NOTICE_KO),
        );
    } else if providers.is_empty() {
        let mut empty_card = div()
            .w_full()
            .p(px(space::S2_5U))
            .rounded(px(radius::SM))
            .bg(palette.tint_bg(palette.needs))
            .border_1()
            .border_color(palette.tint_border(palette.needs))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::S2U))
            .child(
                div()
                    .w_full()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg2))
                    .child("연결된 프로바이더가 없습니다."),
            );
        if let Some(connect_cb) = on_connect.as_ref() {
            empty_card = empty_card.child(render_provider_connect_shortcut(
                id_prefix,
                302usize,
                String::new(),
                "프로바이더 연결",
                palette,
                Arc::clone(&on_close),
                Arc::clone(connect_cb),
            ));
        }
        card = card.child(empty_card);
    }

    if let Some(meta) = resolved_meta {
        let clamp_note = (!meta.availability.is_unverified_or_blocked())
            .then(|| meta.effort_clamp.as_ref().and_then(|c| c.summary_ko()))
            .flatten();
        let observed = meta
            .observed_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let can_reset = meta.can_reset_to_default() && on_reset_default.is_some();
        let mut meta_box = div()
            .id((id_prefix, 500usize))
            .tab_index(0)
            .w_full()
            .pt(px(space::S1_5U))
            .border_t_1()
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
                            .min_w(px(dim::legacy::D140))
                            .flex_1()
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .child(format!("적용 범위: {}", meta.apply_scope.label_ko())),
                    )
                    .when(can_reset, |row| {
                        let reset_cb = on_reset_default.clone().expect("reset callback");
                        row.child(
                            div()
                                .id((id_prefix, 501usize))
                                .tab_index(0)
                                .flex_shrink_0()
                                .px(px(space::S1_5U))
                                .py(px(space::legacy::PX1_5))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg2))
                                .cursor_pointer()
                                .on_click(move |_, win, app| {
                                    reset_cb(win, app);
                                })
                                .child("기본값으로 복귀"),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(if meta.availability.is_unverified_or_blocked() {
                        palette.needs
                    } else {
                        palette.fg3
                    }))
                    .child(format!("출처: {}", meta.source_summary_ko())),
            );
        if let Some(note) = clamp_note {
            meta_box = meta_box.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.needs))
                    .child(note),
            );
        }
        if let Some(obs) = observed {
            meta_box = meta_box.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg3))
                    .child(format!("실행 후 관측 모델: {obs}")),
            );
        }
        card = card.child(meta_box);
    }

    if let Some(footer) = account {
        card = card.child(render_account_footer(footer, palette));
    }
    if let Some(footer) = permission {
        card = card.child(render_permission_footer(id_prefix, footer, palette));
    }

    card.into_any_element()
}

pub fn render_model_picker_anchored_overlay(
    bounds: Bounds<Pixels>,
    popover: AnyElement,
) -> AnyElement {
    deferred(
        anchored()
            .anchor(Corner::BottomRight)
            .position(gpui::point(bounds.right(), bounds.top() - px(space::S1_5U)))
            .snap_to_window_with_margin(px(space::S2U))
            .child(popover),
    )
    .with_priority(2)
    .into_any_element()
}

pub fn render_model_picker_fallback_overlay(popover: AnyElement) -> AnyElement {
    deferred(
        div()
            .absolute()
            .bottom(px(space::legacy::PX36))
            .right_0()
            .child(popover),
    )
    .with_priority(2)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_providers() -> Vec<ProviderInfo> {
        vec![
            ProviderInfo {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                capabilities: json!({ "reasoningEffort": true }),
                models: vec![
                    json!({
                        "id": "opus",
                        "label": "Claude Opus 5.5",
                        "resolvedId": "claude-opus-5-5",
                        "efforts": ["low", "medium", "high", "max"],
                        "defaultEffort": "medium",
                        "isDefault": true
                    }),
                    json!({
                        "id": "sonnet",
                        "label": "Claude Sonnet",
                        "efforts": ["low", "medium", "high"],
                        "defaultEffort": "medium"
                    }),
                ],
            },
            ProviderInfo {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                capabilities: json!({ "reasoningEffort": true }),
                models: vec![json!({
                    "id": "gpt-6.2-sol",
                    "label": "GPT-6.2 Sol",
                    "efforts": ["low", "medium", "high", "xhigh"],
                    "defaultEffort": "high",
                    "isDefault": true
                })],
            },
        ]
    }

    #[test]
    fn parses_providers_and_clamps_effort_safely() {
        let providers = parse_picker_providers(&sample_providers());
        assert_eq!(providers.len(), 2);
        assert!(providers[0].supports_effort);
        assert_eq!(providers[0].models.len(), 2);

        assert_eq!(
            clamp_effort_for_model(&providers[0], Some("opus"), Some("high")),
            Some("high".to_string())
        );
        assert_eq!(
            clamp_effort_for_model(&providers[0], Some("sonnet"), Some("max")),
            Some("medium".to_string())
        );
        assert_eq!(
            clamp_effort_for_model(&providers[1], Some("gpt-6.2-sol"), None),
            Some("high".to_string())
        );
    }

    #[test]
    fn formats_trigger_label_with_and_without_effort() {
        let providers = parse_picker_providers(&sample_providers());
        let sel = ModelSelection {
            provider: "claude".to_string(),
            model: Some("claude-opus-5-5".to_string()),
            effort: Some("medium".to_string()),
        };
        assert_eq!(
            format_picker_trigger_label(&providers, Some(&sel), true),
            "Claude Opus 5.5 · 중간"
        );
        assert_eq!(
            format_picker_trigger_label(&providers, Some(&sel), false),
            "Claude Opus 5.5"
        );
        let fallback = ModelSelection {
            provider: "unknown".to_string(),
            model: Some("custom-model".to_string()),
            effort: Some("high".to_string()),
        };
        assert_eq!(
            format_picker_trigger_label(&providers, Some(&fallback), true),
            "custom-model · 높음"
        );
    }

    #[test]
    fn normalize_selection_rejects_missing_providers_even_without_a_model() {
        let providers = parse_picker_providers(&sample_providers());
        let missing = ModelSelection {
            provider: "missing-provider".to_string(),
            model: Some("custom-1".to_string()),
            effort: Some("high".to_string()),
        };
        assert_eq!(normalize_selection(&providers, &missing, true), None);
        for model in [None, Some(" ".to_string())] {
            let implicit = ModelSelection {
                model,
                ..missing.clone()
            };
            assert_eq!(normalize_selection(&providers, &implicit, false), None);
        }
        let provider = &providers[0];
        assert_eq!(resolve_selected_model(provider, Some("removed")), None);
        assert_eq!(
            resolve_selected_model(provider, Some("claude-opus-5-5")),
            resolve_selected_model(provider, None)
        );
    }

    #[test]
    fn parses_discovery_status_error_and_ultra_effort_label() {
        assert_eq!(effort_label_ko("ultra"), "울트라");
        let parsed = parse_picker_providers(&[
            ProviderInfo {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                capabilities: json!({
                    "reasoningEffort": true,
                    "discoveryStatus": "live"
                }),
                models: vec![json!({
                    "id": "gemini-4-neon-high",
                    "label": "Gemini 4 Neon (High)",
                    "efforts": ["low", "medium", "high", "ultra"],
                    "defaultEffort": "medium",
                    "isDefault": true
                })],
            },
            ProviderInfo {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                capabilities: json!({
                    "reasoningEffort": true,
                    "discoveryStatus": "failed",
                    "discoveryError": "binary not found"
                }),
                models: Vec::new(),
            },
        ]);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].discovery_status.as_deref(), Some("live"));
        assert_eq!(parsed[0].discovery_error, None);
        assert_eq!(
            format_picker_trigger_label(
                &parsed,
                Some(&ModelSelection {
                    provider: "agy".to_string(),
                    model: Some("gemini-4-neon-high".to_string()),
                    effort: Some("ultra".to_string()),
                }),
                true
            ),
            "Gemini 4 Neon (High) · 울트라"
        );
        assert_eq!(parsed[1].discovery_status.as_deref(), Some("failed"));
        assert_eq!(
            parsed[1].discovery_error.as_deref(),
            Some("binary not found")
        );
        assert!(parsed[1].models.is_empty());
    }

    #[test]
    fn effort_label_ko_maps_known_tiers_and_preserves_unknown_future_tiers() {
        assert_eq!(effort_label_ko("minimal"), "최소");
        assert_eq!(effort_label_ko("low"), "낮음");
        assert_eq!(effort_label_ko("medium"), "중간");
        assert_eq!(effort_label_ko("high"), "높음");
        assert_eq!(effort_label_ko("xhigh"), "매우 높음");
        assert_eq!(effort_label_ko("max"), "최대");
        assert_eq!(effort_label_ko("ultra"), "울트라");
        assert_eq!(effort_label_ko(" HIGH "), "높음");
        assert_eq!(effort_label_ko(""), "기본");
        assert_eq!(effort_label_ko("   "), "기본");

        assert_eq!(effort_label_ko("extreme"), "extreme");
        assert_eq!(effort_label_ko("xlow"), "xlow");
        assert_eq!(effort_label_ko("deep-think"), "deep-think");

        let future_providers = parse_picker_providers(&[ProviderInfo {
            id: "codex".to_string(),
            display_name: "Codex".to_string(),
            capabilities: json!({ "reasoningEffort": true }),
            models: vec![json!({
                "id": "gpt-7-frontier",
                "label": "GPT-7 Frontier",
                "efforts": ["xlow", "medium", "extreme"],
                "defaultEffort": "medium",
                "isDefault": true
            })],
        }]);
        let sel = ModelSelection {
            provider: "codex".to_string(),
            model: Some("gpt-7-frontier".to_string()),
            effort: Some("extreme".to_string()),
        };
        assert_eq!(
            format_picker_trigger_label(&future_providers, Some(&sel), true),
            "GPT-7 Frontier · extreme"
        );
    }

    #[test]
    fn popover_refresh_header_resolves_active_provider_in_dark_and_light_themes() {
        let providers = parse_picker_providers(&sample_providers());
        let active = resolve_active_popover_provider(&providers, None, Some("codex"), false)
            .expect("codex active");
        assert_eq!(active.id, "codex");

        let locked_sel = ModelSelection {
            provider: "claude".to_string(),
            model: Some("opus".to_string()),
            effort: Some("high".to_string()),
        };
        let locked =
            resolve_active_popover_provider(&providers, Some(&locked_sel), Some("codex"), true)
                .expect("locked to claude");
        assert_eq!(locked.id, "claude");

        assert!(should_render_popover_header(2, false, true));
        assert!(should_render_popover_header(1, true, true));
        assert!(!should_render_popover_header(1, false, true));
        assert!(!should_render_popover_header(1, true, false));

        for mode in [
            crate::theme::ThemeMode::Dark,
            crate::theme::ThemeMode::Light,
        ] {
            let palette = ThemePalette::for_mode(mode);
            let _with_refresh = render_model_picker_popover(
                ModelPickerPopover {
                    id_prefix: "test-picker",
                    providers: &providers,
                    selection: Some(&locked_sel),
                    active_tab_provider: Some("codex"),
                    lock_provider_for_session: false,
                    show_effort: true,
                    palette,
                    trigger_bounds: Arc::new(Mutex::new(None)),
                    auth_needed_providers: None,
                },
                ModelPickerHandlers {
                    on_switch_tab: Arc::new(|_, _, _| {}),
                    on_select: Arc::new(|_, _, _| {}),
                    on_close: Arc::new(|_, _| {}),
                    on_refresh: Some(Arc::new(|_, _, _| {})),
                    on_connect: None,
                },
            );
            let _single_provider_refresh = render_model_picker_popover(
                ModelPickerPopover {
                    id_prefix: "test-picker-single",
                    providers: &providers[..1],
                    selection: Some(&locked_sel),
                    active_tab_provider: None,
                    lock_provider_for_session: false,
                    show_effort: true,
                    palette,
                    trigger_bounds: Arc::new(Mutex::new(None)),
                    auth_needed_providers: None,
                },
                ModelPickerHandlers {
                    on_switch_tab: Arc::new(|_, _, _| {}),
                    on_select: Arc::new(|_, _, _| {}),
                    on_close: Arc::new(|_, _| {}),
                    on_refresh: Some(Arc::new(|_, _, _| {})),
                    on_connect: None,
                },
            );
            let _without_refresh = render_model_picker_popover(
                ModelPickerPopover {
                    id_prefix: "test-picker-no-refresh",
                    providers: &providers,
                    selection: Some(&locked_sel),
                    active_tab_provider: Some("claude"),
                    lock_provider_for_session: true,
                    show_effort: true,
                    palette,
                    trigger_bounds: Arc::new(Mutex::new(None)),
                    auth_needed_providers: None,
                },
                ModelPickerHandlers {
                    on_switch_tab: Arc::new(|_, _, _| {}),
                    on_select: Arc::new(|_, _, _| {}),
                    on_close: Arc::new(|_, _| {}),
                    on_refresh: None,
                    on_connect: None,
                },
            );
        }
    }

    #[test]
    fn filters_hidden_models_and_merges_custom_models_cleanly() {
        let mut hidden = BTreeMap::new();
        hidden.insert("claude".to_string(), vec!["sonnet".to_string()]);

        let mut custom = BTreeMap::new();
        custom.insert(
            "claude".to_string(),
            vec![
                CustomModelEntry {
                    id: "opus".to_string(),
                    label: Some("Duplicate Listed Wins".to_string()),
                },
                CustomModelEntry {
                    id: "claude-experimental".to_string(),
                    label: Some("Claude Exp".to_string()),
                },
                CustomModelEntry {
                    id: "claude-no-label".to_string(),
                    label: None,
                },
            ],
        );

        let model_settings = ModelPickerSettings { hidden, custom };
        let parsed = parse_picker_providers_with_settings(&sample_providers(), &model_settings);

        let claude = parsed.iter().find(|p| p.id == "claude").unwrap();
        let ids: Vec<&str> = claude.models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["opus", "claude-experimental", "claude-no-label"]);
        assert_eq!(claude.models[0].label, "Claude Opus 5.5");
        assert_eq!(claude.models[1].label, "Claude Exp");
        assert_eq!(
            claude.models[1].efforts,
            vec!["low", "medium", "high", "max"]
        );
        assert_eq!(claude.models[1].default_effort.as_deref(), Some("medium"));
        assert_eq!(claude.models[2].label, "claude-no-label");
    }

    #[test]
    fn popover_connect_shortcut_renders_for_empty_or_unauthenticated_providers() {
        let empty_provider = vec![PickerProvider {
            id: "codex".to_string(),
            display_name: "Codex".to_string(),
            supports_effort: true,
            discovery_status: Some("failed".to_string()),
            discovery_error: Some("not logged in".to_string()),
            models: Vec::new(),
        }];
        let sample = parse_picker_providers(&sample_providers());
        let mut auth_needed = HashSet::new();
        auth_needed.insert("claude".to_string());

        for mode in [
            crate::theme::ThemeMode::Dark,
            crate::theme::ThemeMode::Light,
        ] {
            let palette = ThemePalette::for_mode(mode);
            let _empty_prov = render_model_picker_popover(
                ModelPickerPopover {
                    id_prefix: "test-connect-empty",
                    providers: &empty_provider,
                    selection: None,
                    active_tab_provider: Some("codex"),
                    lock_provider_for_session: false,
                    show_effort: true,
                    palette,
                    trigger_bounds: Arc::new(Mutex::new(None)),
                    auth_needed_providers: Some(&auth_needed),
                },
                ModelPickerHandlers {
                    on_switch_tab: Arc::new(|_, _, _| {}),
                    on_select: Arc::new(|_, _, _| {}),
                    on_close: Arc::new(|_, _| {}),
                    on_refresh: None,
                    on_connect: Some(Arc::new(|_, _, _| {})),
                },
            );
            let _no_providers = render_model_picker_popover(
                ModelPickerPopover {
                    id_prefix: "test-connect-none",
                    providers: &[],
                    selection: None,
                    active_tab_provider: None,
                    lock_provider_for_session: false,
                    show_effort: true,
                    palette,
                    trigger_bounds: Arc::new(Mutex::new(None)),
                    auth_needed_providers: None,
                },
                ModelPickerHandlers {
                    on_switch_tab: Arc::new(|_, _, _| {}),
                    on_select: Arc::new(|_, _, _| {}),
                    on_close: Arc::new(|_, _| {}),
                    on_refresh: None,
                    on_connect: Some(Arc::new(|_, _, _| {})),
                },
            );
            let _needs_reauth = render_model_picker_popover(
                ModelPickerPopover {
                    id_prefix: "test-connect-reauth",
                    providers: &sample,
                    selection: None,
                    active_tab_provider: Some("claude"),
                    lock_provider_for_session: false,
                    show_effort: true,
                    palette,
                    trigger_bounds: Arc::new(Mutex::new(None)),
                    auth_needed_providers: Some(&auth_needed),
                },
                ModelPickerHandlers {
                    on_switch_tab: Arc::new(|_, _, _| {}),
                    on_select: Arc::new(|_, _, _| {}),
                    on_close: Arc::new(|_, _| {}),
                    on_refresh: None,
                    on_connect: Some(Arc::new(|_, _, _| {})),
                },
            );
        }
    }
}
