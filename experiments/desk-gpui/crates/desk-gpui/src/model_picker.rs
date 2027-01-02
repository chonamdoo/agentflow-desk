use crate::theme::{component_size, nara_layout};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use desk_protocol::{
    CustomModelEntry, DroppedModelsSummary, FavoriteModelEntry, ModelPickerSettings,
    OmittedModelReasonSummary, ProviderInfo, ProviderRegistry, RefreshProviderModelsResponse,
    ServiceTierOption,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Bounds, ClickEvent, Corner, Div, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, anchored, canvas,
    deferred, div, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{ThemePalette, radius, space, type_scale};
use crate::ui_components::nara::{NaraAutonomyLevel, NaraDisplayLang};

pub const FAVORITES_TAB_ID: &str = "__favorites__";
const LOCKED_PROVIDER_HINT_KO: &str = "진행 중인 대화는 현재 프로바이더 모델만 변경 가능";
const LOCKED_PROVIDER_HINT_EN: &str = "Active chat can switch models within the current provider";
const UNAVAILABLE_PROVIDER_NOTICE_KO: &str = "이 세션의 프로바이더를 현재 사용할 수 없습니다.";
const UNAVAILABLE_PROVIDER_NOTICE_EN: &str = "This chat's provider is currently unavailable.";
pub const READ_ONLY_UNSUPPORTED_INFO_KO: &str = "현재 모델 프로바이더는 읽기 전용 잠금을 지원하지 않아 편집 가능한 세션에서만 사용할 수 있습니다.";
pub const READ_ONLY_UNSUPPORTED_INFO_EN: &str =
    "This provider does not support read-only lock and requires an editable session.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerModelOption {
    pub id: String,
    pub label: String,
    pub resolved_id: Option<String>,
    pub description: Option<String>,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub is_default: bool,
    pub service_tiers: Vec<ServiceTierOption>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PickerProvider {
    pub id: String,
    pub display_name: String,
    pub supports_effort: bool,
    pub discovery_status: Option<String>,
    pub discovery_error: Option<String>,
    pub discovery_failure_kind: Option<String>,
    pub omitted_model_count: usize,
    pub omitted_model_reasons: Vec<OmittedModelReasonSummary>,
    pub models: Vec<PickerModelOption>,
    pub dropped_models: DroppedModelsSummary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderDiscoverySummary {
    None,
    AuthRequired {
        title: String,
        detail: String,
    },
    AllOmitted {
        title: String,
        detail: String,
        omitted_count: usize,
    },
    Unavailable {
        failure_kind: String,
        title: String,
        detail: String,
    },
    PartialOmitted {
        title: String,
        detail: Option<String>,
        omitted_count: usize,
    },
}

pub fn localize_discovery_error(error: Option<&str>, lang: NaraDisplayLang) -> Option<String> {
    let trimmed = error.map(str::trim).filter(|s| !s.is_empty())?;
    let mapped = match lang {
        NaraDisplayLang::Ko => match trimmed {
            "Authentication required" => "로그인이 필요해요",
            "Provider CLI timed out" => "모델 목록 조회 시간이 초과됐어요",
            "Provider CLI unavailable" => "프로바이더 CLI를 찾을 수 없어요",
            "All discovered models were filtered" => "불러온 모델이 모두 목록에서 제외됐어요",
            "Model discovery failed" => "모델 목록을 불러오지 못했어요",
            other => other,
        },
        NaraDisplayLang::En => trimmed,
    };
    Some(mapped.to_string())
}

pub fn localize_omitted_reason(reason: &str, lang: NaraDisplayLang) -> &'static str {
    match lang {
        NaraDisplayLang::Ko => match reason {
            "invalid_entry" => "형식 오류 항목",
            "empty_id" => "모델 ID 비어 있음",
            "invalid_id" => "허용되지 않은 모델 ID",
            "duplicate_id" => "중복 모델 ID",
            "unsupported_model" => "지원하지 않는 모델",
            "policy_blocked" => "목록 상한·정책으로 제외",
            _ => "기타 사유",
        },
        NaraDisplayLang::En => match reason {
            "invalid_entry" => "Malformed entries",
            "empty_id" => "Empty model ID",
            "invalid_id" => "Invalid model ID",
            "duplicate_id" => "Duplicate model ID",
            "unsupported_model" => "Unsupported model",
            "policy_blocked" => "Filtered by limit or policy",
            _ => "Other reason",
        },
    }
}

pub fn format_omitted_reasons_detail(
    reasons: &[OmittedModelReasonSummary],
    lang: NaraDisplayLang,
) -> Option<String> {
    let parts: Vec<String> = reasons
        .iter()
        .filter(|item| item.count > 0)
        .map(|item| {
            let label = localize_omitted_reason(&item.reason, lang);
            let samples: Vec<&str> = item
                .samples
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            let suffix = if samples.is_empty() {
                String::new()
            } else {
                format!(" ({})", samples.join(", "))
            };
            match lang {
                NaraDisplayLang::Ko => format!("{label} {}건{suffix}", item.count),
                NaraDisplayLang::En => {
                    if samples.is_empty() {
                        format!("{label} ({})", item.count)
                    } else {
                        format!("{label} ({}: {})", item.count, samples.join(", "))
                    }
                }
            }
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub fn resolve_discovery_summary_from_fields(
    discovery_status: Option<&str>,
    discovery_error: Option<&str>,
    discovery_failure_kind: Option<&str>,
    omitted_model_count: usize,
    omitted_model_reasons: &[OmittedModelReasonSummary],
    lang: NaraDisplayLang,
) -> ProviderDiscoverySummary {
    let status = discovery_status.map(str::trim).unwrap_or("");
    let failure_kind = discovery_failure_kind
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let raw_error = discovery_error.map(str::trim).filter(|s| !s.is_empty());
    let reasons_text = format_omitted_reasons_detail(omitted_model_reasons, lang);

    if status == "failed" {
        if failure_kind == Some("auth_required") || raw_error == Some("Authentication required") {
            return ProviderDiscoverySummary::AuthRequired {
                title: lang.text("로그인 필요", "Sign-in required").to_string(),
                detail: lang
                    .text(
                        "이 프로바이더의 모델 목록을 불러오려면 먼저 로그인해 주세요.",
                        "Sign in to this provider to load available models.",
                    )
                    .to_string(),
            };
        }
        if failure_kind == Some("all_omitted")
            || raw_error == Some("All discovered models were filtered")
        {
            let title = if omitted_model_count > 0 {
                match lang {
                    NaraDisplayLang::Ko => {
                        format!("불러온 모델 {omitted_model_count}개가 모두 제외됐어요")
                    }
                    NaraDisplayLang::En => {
                        let plural = if omitted_model_count == 1 { "" } else { "s" };
                        format!("All {omitted_model_count} discovered model{plural} were filtered")
                    }
                }
            } else {
                lang.text(
                    "불러온 모델이 모두 제외됐어요",
                    "All discovered models were filtered",
                )
                .to_string()
            };
            let detail = reasons_text.unwrap_or_else(|| {
                lang.text(
                    "표시할 수 있는 유효한 모델이 없어요.",
                    "No usable models remained after filtering.",
                )
                .to_string()
            });
            return ProviderDiscoverySummary::AllOmitted {
                title,
                detail,
                omitted_count: omitted_model_count,
            };
        }
        let localized = localize_discovery_error(raw_error, lang);
        let title = match raw_error {
            Some("Provider CLI unavailable") => lang
                .text(
                    "프로바이더 CLI를 찾을 수 없어요",
                    "Provider CLI unavailable",
                )
                .to_string(),
            Some("Provider CLI timed out") => lang
                .text("모델 조회 시간 초과", "Model discovery timed out")
                .to_string(),
            _ => lang
                .text("모델 목록을 불러오지 못했어요", "Model discovery failed")
                .to_string(),
        };
        let detail = match raw_error {
            Some("Provider CLI unavailable") => lang
                .text(
                    "설치된 프로바이더 CLI를 찾지 못했어요. 초기 설정을 확인해 주세요.",
                    "Could not find the provider CLI. Check setup.",
                )
                .to_string(),
            Some("Provider CLI timed out") => lang
                .text(
                    "프로바이더 CLI 응답이 시간 안에 오지 않았어요. 다시 불러오기를 시도해 주세요.",
                    "The provider CLI did not respond in time. Try refreshing again.",
                )
                .to_string(),
            Some("Model discovery failed") => lang
                .text(
                    "잠시 뒤 모델 목록을 다시 불러와 주세요.",
                    "Try refreshing the model list again.",
                )
                .to_string(),
            _ => match localized {
                Some(ref text) if text != &title => text.clone(),
                _ => lang
                    .text(
                        "잠시 뒤 모델 목록을 다시 불러와 주세요.",
                        "Try refreshing the model list again.",
                    )
                    .to_string(),
            },
        };
        return ProviderDiscoverySummary::Unavailable {
            failure_kind: failure_kind.unwrap_or("unavailable").to_string(),
            title,
            detail,
        };
    }

    if omitted_model_count > 0 {
        let title = match lang {
            NaraDisplayLang::Ko => format!("모델 {omitted_model_count}개를 목록에서 제외했어요"),
            NaraDisplayLang::En => {
                let plural = if omitted_model_count == 1 { "" } else { "s" };
                format!("{omitted_model_count} model{plural} omitted from this list")
            }
        };
        return ProviderDiscoverySummary::PartialOmitted {
            title,
            detail: reasons_text,
            omitted_count: omitted_model_count,
        };
    }

    ProviderDiscoverySummary::None
}

pub fn resolve_provider_discovery_summary(
    provider: &PickerProvider,
    lang: NaraDisplayLang,
) -> ProviderDiscoverySummary {
    resolve_discovery_summary_from_fields(
        provider.discovery_status.as_deref(),
        provider.discovery_error.as_deref(),
        provider.discovery_failure_kind.as_deref(),
        provider.omitted_model_count,
        &provider.omitted_model_reasons,
        lang,
    )
}

pub fn resolve_refresh_discovery_summary(
    info: &RefreshProviderModelsResponse,
    lang: NaraDisplayLang,
) -> ProviderDiscoverySummary {
    resolve_discovery_summary_from_fields(
        Some(info.status.as_str()),
        info.error.as_deref(),
        info.discovery_failure_kind.as_deref(),
        info.omitted_model_count.unwrap_or(0),
        &info.omitted_model_reasons,
        lang,
    )
}

pub fn format_dropped_models_notice(
    summary: &DroppedModelsSummary,
    lang: NaraDisplayLang,
) -> Option<String> {
    format_dropped_models_notice_with_scope(summary, false, lang)
}

pub fn format_dropped_models_notice_with_scope(
    summary: &DroppedModelsSummary,
    all_dropped: bool,
    lang: NaraDisplayLang,
) -> Option<String> {
    if summary.count == 0 {
        return None;
    }
    let count = summary.count;
    let prefix = if all_dropped {
        match lang {
            NaraDisplayLang::Ko => format!("서버가 보낸 모델 {count}개가 모두 목록에서 빠졌어요"),
            NaraDisplayLang::En => {
                format!("All {count} model(s) from the server were omitted from the list")
            }
        }
    } else {
        match lang {
            NaraDisplayLang::Ko => format!("모델 {count}개가 목록에서 빠졌어요"),
            NaraDisplayLang::En => format!("{count} model(s) omitted from the list"),
        }
    };
    if summary.reasons.is_empty() {
        Some(match lang {
            NaraDisplayLang::Ko => format!("{prefix} (사유를 받지 못했어요)"),
            NaraDisplayLang::En => format!("{prefix} (reason not received)"),
        })
    } else {
        let reasons = summary.reasons.join(", ");
        Some(format!("{prefix} ({reasons})"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSelection {
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<String>,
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
    pub fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::Session, NaraDisplayLang::Ko) => "현재 대화 설정",
            (Self::Session, NaraDisplayLang::En) => "Current chat",
            (Self::SavedDraft, NaraDisplayLang::Ko) => "저장된 초안",
            (Self::SavedDraft, NaraDisplayLang::En) => "Saved draft",
            (Self::ProjectDefault, NaraDisplayLang::Ko) => "프로젝트 기본값",
            (Self::ProjectDefault, NaraDisplayLang::En) => "Project default",
            (Self::RoleDefault, NaraDisplayLang::Ko) => "역할 기본값",
            (Self::RoleDefault, NaraDisplayLang::En) => "Role default",
            (Self::ProviderDefault, NaraDisplayLang::Ko) => "프로바이더 기본값",
            (Self::ProviderDefault, NaraDisplayLang::En) => "Provider default",
            (Self::WorkflowDefault, NaraDisplayLang::Ko) => "흐름 기본값",
            (Self::WorkflowDefault, NaraDisplayLang::En) => "Workflow default",
            (Self::RunManualOverride, NaraDisplayLang::Ko) => "이번 실행에서 변경",
            (Self::RunManualOverride, NaraDisplayLang::En) => "Run override",
        }
    }

    pub fn label_ko(self) -> &'static str {
        self.label(NaraDisplayLang::Ko)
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
    pub fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::CurrentSession, NaraDisplayLang::Ko) => "현재 대화",
            (Self::CurrentSession, NaraDisplayLang::En) => "Current chat",
            (Self::ProjectDraft, NaraDisplayLang::Ko) => "이 프로젝트 새 대화",
            (Self::ProjectDraft, NaraDisplayLang::En) => "New chat in project",
            (Self::HomeRoleDefault, NaraDisplayLang::Ko) => "기본 역할",
            (Self::HomeRoleDefault, NaraDisplayLang::En) => "Default role",
            (Self::RoleDefault("pm"), NaraDisplayLang::Ko) => "프로젝트 PM 역할",
            (Self::RoleDefault("pm"), NaraDisplayLang::En) => "Project PM role",
            (Self::RoleDefault("agent"), NaraDisplayLang::Ko) => "코딩 에이전트 역할",
            (Self::RoleDefault("agent"), NaraDisplayLang::En) => "Coding agent role",
            (Self::RoleDefault(_), NaraDisplayLang::Ko) => "기본 역할",
            (Self::RoleDefault(_), NaraDisplayLang::En) => "Default role",
            (Self::ThisRun, NaraDisplayLang::Ko) => "이번 실행",
            (Self::ThisRun, NaraDisplayLang::En) => "This run",
        }
    }

    pub fn label_ko(self) -> &'static str {
        self.label(NaraDisplayLang::Ko)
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
    pub fn summary(&self, lang: NaraDisplayLang) -> Option<String> {
        match (self, lang) {
            (Self::Exact | Self::DefaultUsed, _) => None,
            (Self::ProviderUnsupported { requested }, NaraDisplayLang::Ko) => Some(format!(
                "요청 강도 {} 미지원으로 생략됨",
                effort_label(requested, lang)
            )),
            (Self::ProviderUnsupported { requested }, NaraDisplayLang::En) => Some(format!(
                "Requested effort {} unsupported; omitted",
                effort_label(requested, lang)
            )),
            (Self::ModelUnsupported { requested }, NaraDisplayLang::Ko) => Some(format!(
                "모델이 강도 {} 미지원으로 생략됨",
                effort_label(requested, lang)
            )),
            (Self::ModelUnsupported { requested }, NaraDisplayLang::En) => Some(format!(
                "Model does not support effort {}; omitted",
                effort_label(requested, lang)
            )),
            (
                Self::UnsupportedTierClamped {
                    requested,
                    resolved,
                },
                NaraDisplayLang::Ko,
            ) => Some(format!(
                "요청 강도 {} 미지원 → {}으로 보정됨",
                effort_label(requested, lang),
                effort_label(resolved, lang)
            )),
            (
                Self::UnsupportedTierClamped {
                    requested,
                    resolved,
                },
                NaraDisplayLang::En,
            ) => Some(format!(
                "Requested effort {} unsupported → adjusted to {}",
                effort_label(requested, lang),
                effort_label(resolved, lang)
            )),
        }
    }

    pub fn summary_ko(&self) -> Option<String> {
        self.summary(NaraDisplayLang::Ko)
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

    pub fn label(&self, lang: NaraDisplayLang) -> String {
        match (self, lang) {
            (Self::Ready, NaraDisplayLang::Ko) => "적용 준비됨".to_string(),
            (Self::Ready, NaraDisplayLang::En) => "Ready".to_string(),
            (Self::UseProviderDefault, NaraDisplayLang::Ko) => "기본값 사용".to_string(),
            (Self::UseProviderDefault, NaraDisplayLang::En) => "Using default".to_string(),
            (Self::ExplicitModelNotApplied, NaraDisplayLang::Ko) => {
                "명시 모델 미적용 · 기본값 사용".to_string()
            }
            (Self::ExplicitModelNotApplied, NaraDisplayLang::En) => {
                "Explicit model not applied · using default".to_string()
            }
            (Self::ProviderDisabled, NaraDisplayLang::Ko) => {
                "프로바이더 비활성화 · 확인 필요".to_string()
            }
            (Self::ProviderDisabled, NaraDisplayLang::En) => {
                "Provider disabled · check settings".to_string()
            }
            (Self::ProviderNotReady, NaraDisplayLang::Ko) => {
                "프로바이더 미준비 · 확인 필요".to_string()
            }
            (Self::ProviderNotReady, NaraDisplayLang::En) => {
                "Provider not ready · check status".to_string()
            }
            (Self::UnsupportedModel { requested }, NaraDisplayLang::Ko) => {
                format!("지원하지 않는 모델({requested}) · 확인 필요")
            }
            (Self::UnsupportedModel { requested }, NaraDisplayLang::En) => {
                format!("Unsupported model ({requested}) · check selection")
            }
            (Self::DiscoveryFailed { error }, NaraDisplayLang::Ko) => match error {
                Some(err) if !err.trim().is_empty() => {
                    format!("목록 조회 실패 · 확인 필요 ({err})")
                }
                _ => "목록 조회 실패 · 확인 필요".to_string(),
            },
            (Self::DiscoveryFailed { error }, NaraDisplayLang::En) => match error {
                Some(err) if !err.trim().is_empty() => {
                    format!("Model lookup failed · check provider ({err})")
                }
                _ => "Model lookup failed · check provider".to_string(),
            },
            (Self::DiscoveryPending, NaraDisplayLang::Ko) => "목록 확인 중".to_string(),
            (Self::DiscoveryPending, NaraDisplayLang::En) => "Loading models".to_string(),
        }
    }

    pub fn label_ko(&self) -> String {
        self.label(NaraDisplayLang::Ko)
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

    pub fn source_summary(&self, lang: NaraDisplayLang) -> String {
        if self.availability.is_unverified_or_blocked() {
            return self.availability.label(lang);
        }
        match (self.model_source, self.effort_source, lang) {
            (Some(ms), Some(es), NaraDisplayLang::Ko) if ms != es => {
                format!("모델: {} · 강도: {}", ms.label(lang), es.label(lang))
            }
            (Some(ms), Some(es), NaraDisplayLang::En) if ms != es => {
                format!("Model: {} · Effort: {}", ms.label(lang), es.label(lang))
            }
            (Some(ms), _, _) => ms.label(lang).to_string(),
            (None, Some(es), NaraDisplayLang::Ko) => {
                format!("모델: 기본값 사용 · 강도: {}", es.label(lang))
            }
            (None, Some(es), NaraDisplayLang::En) => {
                format!("Model: Default · Effort: {}", es.label(lang))
            }
            (None, None, NaraDisplayLang::Ko) => self
                .provider_source
                .map(|ps| format!("{} · 기본값 사용", ps.label(lang)))
                .unwrap_or_else(|| self.availability.label(lang)),
            (None, None, NaraDisplayLang::En) => self
                .provider_source
                .map(|ps| format!("{} · Default", ps.label(lang)))
                .unwrap_or_else(|| self.availability.label(lang)),
        }
    }

    pub fn source_summary_ko(&self) -> String {
        self.source_summary(NaraDisplayLang::Ko)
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
            let discovery_status = provider.discovery_status().map(ToOwned::to_owned);
            let discovery_error = provider.discovery_error().map(ToOwned::to_owned);
            let discovery_failure_kind = provider.discovery_failure_kind().map(ToOwned::to_owned);
            let omitted_model_count = provider.omitted_model_count().unwrap_or(0);
            let omitted_model_reasons = provider.omitted_model_reasons();
            let mut dropped_models = provider.dropped_models_summary();
            let mut client_dropped = 0usize;
            let mut models = Vec::with_capacity(provider.models.len());
            for raw in &provider.models {
                let Some(id) = raw
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    client_dropped = client_dropped.saturating_add(1);
                    continue;
                };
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
                let service_tiers = raw
                    .get("serviceTiers")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|entry| {
                                let obj = entry.as_object()?;
                                let tid = obj.get("id")?.as_str()?.trim();
                                if tid.is_empty() || tid == "standard" {
                                    return None;
                                }
                                let tlabel = obj
                                    .get("label")
                                    .and_then(|v| v.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or(tid)
                                    .to_string();
                                let tdesc = obj
                                    .get("description")
                                    .and_then(|v| v.as_str())
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(ToOwned::to_owned);
                                Some(ServiceTierOption {
                                    id: tid.to_string(),
                                    label: tlabel,
                                    description: tdesc,
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                models.push(PickerModelOption {
                    id: id.to_string(),
                    label,
                    resolved_id,
                    description,
                    efforts,
                    default_effort,
                    is_default,
                    service_tiers,
                });
            }
            dropped_models.count = dropped_models.count.saturating_add(client_dropped);
            PickerProvider {
                id: provider.id.clone(),
                display_name: provider.display_name.clone(),
                supports_effort,
                discovery_status,
                discovery_error,
                discovery_failure_kind,
                omitted_model_count,
                omitted_model_reasons,
                models,
                dropped_models,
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
                        service_tiers: Vec::new(),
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
                discovery_failure_kind: None,
                omitted_model_count: 0,
                omitted_model_reasons: Vec::new(),
                models: Vec::new(),
                dropped_models: DroppedModelsSummary::default(),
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
pub fn effort_label(effort: &str, lang: NaraDisplayLang) -> String {
    let trimmed = effort.trim();
    if trimmed.is_empty() {
        return lang.text("기본", "Default").to_string();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "minimal" => lang.text("최소", "Minimal").to_string(),
        "low" => lang.text("낮음", "Low").to_string(),
        "medium" => lang.text("보통", "Medium").to_string(),
        "high" => lang.text("높음", "High").to_string(),
        "xhigh" => lang.text("매우 높음", "Very high").to_string(),
        "max" => lang.text("최대", "Max").to_string(),
        "ultra" => lang.text("울트라", "Ultra").to_string(),
        _ => trimmed.to_string(),
    }
}

pub fn effort_label_ko(effort: &str) -> String {
    effort_label(effort, NaraDisplayLang::Ko)
}

pub fn permission_option_label(level: NaraAutonomyLevel, lang: NaraDisplayLang) -> &'static str {
    match (level, lang) {
        (NaraAutonomyLevel::ReadOnly, NaraDisplayLang::Ko) => "읽기 전용",
        (NaraAutonomyLevel::ReadOnly, NaraDisplayLang::En) => "Read only",
        (NaraAutonomyLevel::Supervised, NaraDisplayLang::Ko) => "먼저 묻기",
        (NaraAutonomyLevel::Supervised, NaraDisplayLang::En) => "Ask first",
        (NaraAutonomyLevel::Auto, NaraDisplayLang::Ko) => "자동",
        (NaraAutonomyLevel::Auto, NaraDisplayLang::En) => "Auto",
        (NaraAutonomyLevel::Full, NaraDisplayLang::Ko) => "전체 허용",
        (NaraAutonomyLevel::Full, NaraDisplayLang::En) => "Full access",
    }
}

pub fn is_favorite_model(favorites: &[FavoriteModelEntry], provider: &str, model_id: &str) -> bool {
    favorites
        .iter()
        .any(|entry| entry.provider.eq_ignore_ascii_case(provider) && entry.model == model_id)
}

pub fn toggle_favorite_models(
    favorites: &[FavoriteModelEntry],
    provider: &str,
    model_id: &str,
    effort: Option<&str>,
) -> Vec<FavoriteModelEntry> {
    let mut next = favorites.to_vec();
    if let Some(pos) = next
        .iter()
        .position(|entry| entry.provider.eq_ignore_ascii_case(provider) && entry.model == model_id)
    {
        next.remove(pos);
    } else {
        next.push(FavoriteModelEntry {
            provider: provider.to_string(),
            model: model_id.to_string(),
            effort: effort
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            account_id: None,
        });
    }
    next
}

pub(crate) const RESELECT_MODEL_KO: &str =
    "선택한 프로바이더나 모델을 사용할 수 없습니다. 다시 선택해 주세요.";

pub fn service_tier_label(
    tier_id: &str,
    fallback_label: Option<&str>,
    lang: NaraDisplayLang,
) -> String {
    match (tier_id.trim(), lang) {
        ("fast", NaraDisplayLang::Ko) => "빠름".to_string(),
        ("fast", NaraDisplayLang::En) => "Fast".to_string(),
        ("ultrafast", NaraDisplayLang::Ko) => "초고속".to_string(),
        ("ultrafast", NaraDisplayLang::En) => "Ultrafast".to_string(),
        _ => fallback_label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tier_id.trim())
            .to_string(),
    }
}

pub fn clamp_service_tier_for_model(
    provider: &PickerProvider,
    model_id: Option<&str>,
    requested: Option<&str>,
) -> Option<String> {
    let req = requested.map(str::trim).filter(|s| !s.is_empty())?;
    let model = resolve_selected_model(provider, model_id)?;
    model
        .service_tiers
        .iter()
        .find(|t| t.id == req)
        .map(|t| t.id.clone())
}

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
    let service_tier = clamp_service_tier_for_model(
        provider,
        model.as_deref(),
        selection.service_tier.as_deref(),
    );
    Some(ModelSelection {
        provider: provider.id.clone(),
        model,
        effort,
        service_tier,
    })
}

pub fn display_model_label(label: &str, lang: NaraDisplayLang) -> String {
    let trimmed = label.trim();
    if lang == NaraDisplayLang::Ko
        && (trimmed.eq_ignore_ascii_case("default")
            || trimmed.eq_ignore_ascii_case("default (recommended)"))
    {
        return "기본 모델".to_string();
    }
    trimmed.to_string()
}

pub fn format_picker_trigger_label_for_lang_with_speed(
    providers: &[PickerProvider],
    selection: Option<&ModelSelection>,
    show_effort: bool,
    show_service_tier: bool,
    lang: NaraDisplayLang,
) -> String {
    let Some(sel) = selection else {
        if let Some(first_provider) = providers.first() {
            if let Some(default_model) = resolve_selected_model(first_provider, None) {
                let model_label = display_model_label(&default_model.label, lang);
                return if show_effort
                    && let Some(effort) =
                        clamp_effort_for_model(first_provider, Some(&default_model.id), None)
                {
                    format!("{} · {}", model_label, effort_label(&effort, lang))
                } else {
                    model_label
                };
            }
            return first_provider.display_name.clone();
        }
        return lang.text("모델 선택", "Select model").to_string();
    };
    let Some(provider) = providers.iter().find(|p| p.id == sel.provider) else {
        let mut base = sel
            .model
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| display_model_label(s, lang))
            .unwrap_or_else(|| sel.provider.clone());
        if show_effort && let Some(eff) = sel.effort.as_deref().filter(|s| !s.trim().is_empty()) {
            base = format!("{base} · {}", effort_label(eff, lang));
        }
        if show_service_tier
            && let Some(tier) = sel.service_tier.as_deref().filter(|s| !s.trim().is_empty())
        {
            base = format!("{base} · {}", service_tier_label(tier, None, lang));
        }
        return base;
    };
    let resolved_opt = resolve_selected_model(provider, sel.model.as_deref());
    let mut label = resolved_opt
        .map(|m| display_model_label(&m.label, lang))
        .or_else(|| {
            sel.model
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| display_model_label(s, lang))
        })
        .unwrap_or_else(|| provider.display_name.clone());
    if show_effort
        && let Some(effort) =
            clamp_effort_for_model(provider, sel.model.as_deref(), sel.effort.as_deref())
    {
        label = format!("{label} · {}", effort_label(&effort, lang));
    }
    if show_service_tier
        && let Some(tier_id) = clamp_service_tier_for_model(
            provider,
            sel.model.as_deref(),
            sel.service_tier.as_deref(),
        )
    {
        let fallback = resolved_opt
            .and_then(|m| m.service_tiers.iter().find(|t| t.id == tier_id))
            .map(|t| t.label.as_str());
        label = format!("{label} · {}", service_tier_label(&tier_id, fallback, lang));
    }
    label
}

pub fn format_picker_trigger_label_for_lang(
    providers: &[PickerProvider],
    selection: Option<&ModelSelection>,
    show_effort: bool,
    lang: NaraDisplayLang,
) -> String {
    format_picker_trigger_label_for_lang_with_speed(providers, selection, show_effort, true, lang)
}

pub fn format_picker_trigger_label(
    providers: &[PickerProvider],
    selection: Option<&ModelSelection>,
    show_effort: bool,
) -> String {
    format_picker_trigger_label_for_lang(providers, selection, show_effort, NaraDisplayLang::Ko)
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountIndicator {
    pub provider_id: String,
    pub account_id: Option<String>,
    pub alias: Option<String>,
    pub badge: String,
    pub is_multi: bool,
    pub is_unknown: bool,
    pub is_host: bool,
}

impl AccountIndicator {
    pub fn shows_badge(&self) -> bool {
        self.is_unknown || self.is_host || self.is_multi
    }

    pub fn display_text(&self, lang: NaraDisplayLang) -> Option<String> {
        if self.is_unknown {
            Some(lang.text("계정 미확인", "Account unverified").to_string())
        } else if self.is_host {
            Some(
                lang.text("서버 기본 로그인", "Server default login")
                    .to_string(),
            )
        } else if self.is_multi {
            self.alias.clone()
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerAccountOption {
    pub provider_id: String,
    pub account_id: String,
    pub alias: String,
    pub badge: String,
    pub is_current: bool,
    pub is_multi: bool,
}

pub(crate) fn render_provider_mark_with_badge(
    provider_id: &str,
    size: f32,
    badge: &str,
    is_unknown: bool,
    palette: &ThemePalette,
) -> AnyElement {
    if badge.is_empty() {
        return crate::icons::provider_mark_with_ring(provider_id, size, palette);
    }
    let size = component_size::ICON_LG;
    let base = crate::icons::provider_mark_with_ring(provider_id, size, palette);
    div()
        .relative()
        .flex_shrink_0()
        .size(px(size + space::S1U))
        .mr(px(space::S1U))
        .flex()
        .items_center()
        .justify_center()
        .child(base)
        .child(
            div()
                .absolute()
                .right(px(-space::S1_5U))
                .bottom(px(-space::legacy::PX3))
                .min_w(px(space::legacy::PX15))
                .h(px(type_scale::legacy::LH_16 - space::S0_5U))
                .px(px(space::legacy::PX3))
                .rounded(px(radius::XS))
                .bg(rgb(if is_unknown { palette.ambs } else { palette.s3 }))
                .border_1()
                .border_color(rgb(palette.surface_card))
                .text_size(px(type_scale::legacy::T9_5))
                .line_height(px(space::S3U))
                .whitespace_nowrap()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if is_unknown { palette.amb } else { palette.fg }))
                .flex()
                .items_center()
                .justify_center()
                .child(badge.to_string()),
        )
        .into_any_element()
}

pub(crate) struct ModelPickerTriggerOptions {
    pub full_access: bool,
    pub lang: NaraDisplayLang,
    pub layout: Option<crate::composer::ComposerLayout>,
    pub effort_cycle_hint: Option<&'static str>,
    pub account_indicator: Option<AccountIndicator>,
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
    render_sized_model_picker_trigger_with_options(
        id,
        (label, tooltip_override),
        open,
        disabled,
        ModelPickerTriggerOptions {
            full_access: false,
            lang: NaraDisplayLang::Ko,
            layout,
            effort_cycle_hint: None,
            account_indicator: None,
        },
        palette,
        trigger_bounds,
        on_click,
    )
}

pub(crate) fn render_sized_model_picker_trigger_with_options(
    id: impl Into<SharedString>,
    (label, tooltip_override): (String, Option<String>),
    open: bool,
    disabled: bool,
    options: ModelPickerTriggerOptions,
    palette: &'static ThemePalette,
    trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    let ModelPickerTriggerOptions {
        full_access,
        lang,
        layout,
        effort_cycle_hint,
        account_indicator,
    } = options;
    let id_shared: SharedString = id.into();
    let is_thread_picker = id_shared.as_ref() == "thread-model-picker-btn";
    let full_access_fallback_id =
        (!is_thread_picker).then(|| SharedString::from(format!("{id_shared}-full-access")));
    let tb_canvas = trigger_bounds;
    let in_composer = layout.is_some();
    let compact = layout.is_some_and(|l| !l.full);
    let icon_only = layout.is_some_and(|l| !l.model);
    let badged_indicator = account_indicator.filter(AccountIndicator::shows_badge);
    let label = match badged_indicator
        .as_ref()
        .and_then(|ind| ind.display_text(lang))
    {
        Some(text) => format!("{label} · {text}"),
        None => label,
    };
    let tooltip_text = tooltip_override.unwrap_or_else(|| {
        let prefix = if badged_indicator.is_some() {
            lang.text("모델과 계정 선택", "Select model and account")
        } else {
            lang.text("모델 선택", "Select model")
        };
        if label == prefix {
            label.clone()
        } else {
            format!("{prefix} · {label}")
        }
    });
    let shield_tooltip = lang.text("실행 권한: 전체 허용", "Permission: Full access");
    div().min_w_0().max_w_full().child(
        div()
            .id(id_shared)
            .relative()
            .h(px(layout
                .map_or(component_size::CONTROL_SM + space::S0_5U, |l| {
                    l.button()
                })))
            .when(!compact, |d| d.pl(px(space::S2_5U)).pr(px(space::S3U)))
            .when(compact && !icon_only, |d| d.px(px(space::S1_5U)))
            .when(icon_only && !full_access, |d| {
                d.w(px(crate::theme::composer_layout::COMPACT_SEND))
                    .justify_center()
            })
            .when(icon_only && full_access, |d| {
                d.px(px(space::S1_5U)).justify_center()
            })
            .rounded(px(radius::MD))
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .bg(if in_composer {
                if open {
                    rgba(palette.sel)
                } else {
                    crate::theme::transparent()
                }
            } else if open {
                rgb(palette.s3)
            } else {
                rgb(palette.s2)
            })
            .when(!disabled, |d| {
                d.hover(|s| {
                    if in_composer {
                        s.bg(rgba(palette.hov))
                    } else {
                        s.bg(rgb(palette.s3))
                    }
                })
            })
            .when(in_composer, |d| {
                d.tooltip(crate::bots_pane::build_room_hint_tooltip(
                    tooltip_text,
                    palette,
                ))
            })
            .text_size(px(type_scale::XS2))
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
                    .focus(|s| {
                        s.bg(if in_composer {
                            rgba(palette.hov)
                        } else {
                            rgb(palette.s3)
                        })
                        .shadow(palette.settings_outline(rgb(palette.fg3).into()))
                    })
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
                if let Some(ind) = badged_indicator.as_ref() {
                    d.child(render_provider_mark_with_badge(
                        &ind.provider_id,
                        component_size::ICON_MD,
                        &ind.badge,
                        ind.is_unknown,
                        palette,
                    ))
                } else {
                    d.child(icon_svg(
                        IconName::Settings,
                        component_size::ICON_LG,
                        Hsla::from(rgb(if disabled { palette.fg4 } else { palette.fg2 })),
                    ))
                }
            })
            .when(!icon_only, |d| {
                d.when_some(badged_indicator.as_ref(), |row, ind| {
                    row.child(render_provider_mark_with_badge(
                        &ind.provider_id,
                        component_size::ICON_MD,
                        &ind.badge,
                        ind.is_unknown,
                        palette,
                    ))
                })
                .child(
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
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(if disabled {
                            palette.fg4
                        } else if badged_indicator.as_ref().is_some_and(|ind| ind.is_unknown) {
                            palette.amb
                        } else {
                            palette.fg3
                        }))
                        .child(label),
                )
            })
            .when_some(
                effort_cycle_hint.filter(|_| !compact && !icon_only && !disabled),
                |d, hint| {
                    d.child(
                        div()
                            .id("effort-cycle-hint")
                            .flex_shrink_0()
                            .h(px(space::S5U))
                            .px(px(space::S1U))
                            .rounded(px(radius::XS))
                            .bg(rgb(palette.s2))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg2))
                            .tooltip(crate::bots_pane::build_room_hint_tooltip(
                                lang.text(
                                    "빈 입력창에서 생각하는 정도 변경",
                                    "Change reasoning effort on empty input",
                                ),
                                palette,
                            ))
                            .child(hint),
                    )
                },
            )
            .when(full_access, |d| {
                let shield = if is_thread_picker {
                    div().id("thread-full-access-indicator")
                } else {
                    div().id(full_access_fallback_id.expect("fallback shield id"))
                };
                d.child(
                    shield
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .tooltip(crate::bots_pane::build_room_hint_tooltip(
                            shield_tooltip,
                            palette,
                        ))
                        .child(icon_svg(
                            IconName::Shield,
                            component_size::ICON_MD,
                            Hsla::from(rgb(palette.needs)),
                        )),
                )
            }),
    )
}

pub type ModelTabSwitchHandler =
    Arc<dyn Fn(String, &mut gpui::Window, &mut gpui::App) + Send + Sync>;
pub type ModelSelectHandler =
    Arc<dyn Fn(ModelSelection, &mut gpui::Window, &mut gpui::App) + Send + Sync>;
pub type ModelPickerCloseHandler = Arc<dyn Fn(&mut gpui::Window, &mut gpui::App) + Send + Sync>;
pub type AccountPreviewHandler =
    Arc<dyn Fn(String, String, &mut gpui::Window, &mut gpui::App) + Send + Sync>;

#[derive(Clone, Default)]
pub struct ModelPickerAccountPicker {
    pub interactive: bool,
    pub preview_account: Option<(String, String)>,
    pub on_preview_account: Option<AccountPreviewHandler>,
    pub on_apply_account: Option<ModelPickerCloseHandler>,
    pub on_cancel_account: Option<ModelPickerCloseHandler>,
}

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

#[cfg(test)]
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

pub type ModelPermissionHandler =
    Arc<dyn Fn(NaraAutonomyLevel, &mut gpui::Window, &mut gpui::App) + Send + Sync>;

pub struct ModelPickerPopover<'a> {
    pub id_prefix: &'static str,
    pub providers: &'a [PickerProvider],
    pub selection: Option<&'a ModelSelection>,
    pub active_tab_provider: Option<&'a str>,
    pub lock_provider_for_session: bool,
    pub show_effort: bool,
    pub show_service_tier: bool,
    pub palette: &'static ThemePalette,
    pub trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    pub auth_needed_providers: Option<&'a HashSet<String>>,
}

#[derive(Default)]
pub struct ModelPickerNaraExtras<'a> {
    pub display_lang: NaraDisplayLang,
    pub favorites: &'a [FavoriteModelEntry],
    pub search_query: &'a str,
    pub search_focus: Option<gpui::FocusHandle>,
    pub on_toggle_favorite: Option<ModelSelectHandler>,
    pub on_search_change: Option<ModelTabSwitchHandler>,
    pub on_clear_search: Option<ModelPickerCloseHandler>,
    pub read_only_unsupported_providers: Option<&'a HashSet<String>>,
    pub recipient_label: Option<String>,
    pub on_switch_recipient: Option<ModelPickerCloseHandler>,
    pub active_account_indicator: Option<&'a AccountIndicator>,
    pub provider_accounts: &'a [PickerAccountOption],
    pub account_picker: ModelPickerAccountPicker,
}

pub(crate) fn is_provider_read_only_unsupported(
    provider_id: &str,
    unsupported: Option<&HashSet<String>>,
) -> bool {
    let trimmed = provider_id.trim();
    !trimmed.is_empty()
        && unsupported.is_some_and(|set| {
            set.contains(trimmed) || set.iter().any(|item| item.eq_ignore_ascii_case(trimmed))
        })
}

#[derive(Clone)]
pub struct PermissionFooter {
    pub label: &'static str,
    pub hint: &'static str,
    pub capped_note: Option<String>,
    pub full_access: bool,
    pub selected: NaraAutonomyLevel,
    pub owner_cap: Option<NaraAutonomyLevel>,
    pub read_only_unsupported: bool,
    pub error_message: Option<String>,
    pub on_select: Option<ModelPermissionHandler>,
}

pub struct AccountFooter {
    pub label: String,
    pub indicator: Option<AccountIndicator>,
    pub on_switch: Option<ModelPickerCloseHandler>,
}

fn render_account_footer(
    footer: AccountFooter,
    is_recipient: bool,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
) -> AnyElement {
    let row_label = if is_recipient {
        lang.text("받는 이", "Recipient")
    } else {
        lang.text("계정", "Account")
    };
    let badged = footer.indicator.filter(AccountIndicator::shows_badge);
    let is_unknown = badged.as_ref().is_some_and(|ind| ind.is_unknown);
    div()
        .id("model-picker-account")
        .flex_shrink_0()
        .px(px(space::S2U))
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
                .child(row_label),
        )
        .when_some(badged, |row, ind| {
            row.child(render_provider_mark_with_badge(
                &ind.provider_id,
                component_size::ICON_MD,
                &ind.badge,
                ind.is_unknown,
                palette,
            ))
        })
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_color(rgb(if is_unknown { palette.amb } else { palette.fg }))
                .font_weight(FontWeight::MEDIUM)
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
                        .text_color(rgb(palette.fg2))
                        .child(lang.text("전환", "Switch")),
                )
        })
        .into_any_element()
}

fn permission_disable_reason(
    level: NaraAutonomyLevel,
    owner_cap: Option<NaraAutonomyLevel>,
    read_only_unsupported: bool,
    lang: NaraDisplayLang,
) -> Option<String> {
    if let Some(cap) = owner_cap
        && level.rank() > cap.rank()
    {
        return Some(match lang {
            NaraDisplayLang::Ko => format!(
                "설정에서 {}까지만 쓰게 했어요",
                permission_option_label(cap, lang)
            ),
            NaraDisplayLang::En => format!(
                "Capped at {} in settings",
                permission_option_label(cap, lang)
            ),
        });
    }
    if level == NaraAutonomyLevel::ReadOnly && read_only_unsupported {
        return Some(
            lang.text(READ_ONLY_UNSUPPORTED_INFO_KO, READ_ONLY_UNSUPPORTED_INFO_EN)
                .to_string(),
        );
    }
    None
}

fn render_permission_footer(
    id_prefix: &'static str,
    footer: PermissionFooter,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
) -> AnyElement {
    let tone = if footer.full_access {
        palette.needs
    } else {
        palette.fg2
    };
    let mut seg = div()
        .flex()
        .items_center()
        .gap(px(space::S0_5U))
        .p(px(space::S0_5U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2));
    for (ix, level) in NaraAutonomyLevel::ALL.into_iter().enumerate() {
        let active = footer.selected == level;
        let disabled_reason =
            permission_disable_reason(level, footer.owner_cap, footer.read_only_unsupported, lang);
        let disabled = disabled_reason.is_some() || footer.on_select.is_none();
        let on_select = footer.on_select.clone();
        let opt_label = permission_option_label(level, lang);
        let tooltip_text = disabled_reason.unwrap_or_else(|| level.hint(lang).to_string());
        seg = seg.child(
            div()
                .id((id_prefix, 610 + ix))
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::XS))
                .bg(if active {
                    rgba(palette.sel)
                } else {
                    crate::theme::transparent()
                })
                .when(!disabled, |d| {
                    d.tab_index(0)
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
                        .on_click(move |_, win, app| {
                            if let Some(cb) = &on_select {
                                cb(level, win, app);
                            }
                        })
                })
                .tooltip(crate::bots_pane::build_room_hint_tooltip(
                    tooltip_text,
                    palette,
                ))
                .text_size(px(type_scale::XS2))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(rgb(if disabled && !active {
                    palette.fg4
                } else if active && level == NaraAutonomyLevel::Full {
                    palette.needs
                } else if active {
                    palette.fg
                } else {
                    palette.fg2
                }))
                .child(opt_label),
        );
    }
    let read_only_note = footer.read_only_unsupported.then(|| {
        lang.text(READ_ONLY_UNSUPPORTED_INFO_KO, READ_ONLY_UNSUPPORTED_INFO_EN)
            .to_string()
    });
    let detail_note = footer
        .error_message
        .clone()
        .or(footer.capped_note)
        .or(read_only_note)
        .unwrap_or_else(|| footer.hint.to_string());
    let detail_is_error = footer.error_message.is_some();
    let detail_is_warn = !detail_is_error && (footer.read_only_unsupported || footer.full_access);
    div()
        .id((id_prefix, 600usize))
        .flex_1()
        .min_w_0()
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
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .flex_shrink_0()
                        .child(icon_svg(
                            IconName::Shield,
                            component_size::ICON_SM,
                            Hsla::from(rgb(tone)),
                        ))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(lang.text("실행 권한", "Permission")),
                        ),
                )
                .child(seg),
        )
        .child(
            div()
                .w_full()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(if detail_is_error {
                    palette.failed
                } else if detail_is_warn {
                    palette.needs
                } else {
                    palette.fg3
                }))
                .child(detail_note),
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
    popover: ModelPickerPopover<'_>,
    handlers: ModelPickerHandlers,
    resolved_meta: Option<&ResolvedModelSelection>,
    on_reset_default: Option<ModelPickerCloseHandler>,
    account: Option<AccountFooter>,
    permission: Option<PermissionFooter>,
) -> AnyElement {
    render_model_picker_popover_full(
        popover,
        handlers,
        resolved_meta,
        on_reset_default,
        account,
        permission,
        ModelPickerNaraExtras::default(),
    )
}

pub(crate) fn next_service_tier_for_row_click(
    provider: &PickerProvider,
    opt_id: &str,
    is_same_model_and_provider: bool,
    show_service_tier: bool,
    selected_service_tier: Option<&str>,
) -> Option<String> {
    if !show_service_tier || !is_same_model_and_provider {
        return None;
    }
    clamp_service_tier_for_model(provider, Some(opt_id), selected_service_tier)
}

fn render_model_row_item(
    id_prefix: &'static str,
    row_ix: usize,
    provider: &PickerProvider,
    opt: &PickerModelOption,
    is_selected: bool,
    is_favorite: bool,
    subtitle: Option<String>,
    disabled_by_read_only: bool,
    show_effort: bool,
    show_service_tier: bool,
    selected_effort: Option<&str>,
    selected_service_tier: Option<&str>,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    on_select: &ModelSelectHandler,
    on_toggle_favorite: Option<&ModelSelectHandler>,
) -> AnyElement {
    let next_effort = if show_effort {
        clamp_effort_for_model(provider, Some(&opt.id), selected_effort)
    } else {
        None
    };
    let next_service_tier = next_service_tier_for_row_click(
        provider,
        &opt.id,
        is_selected,
        show_service_tier,
        selected_service_tier,
    );
    let next_sel = ModelSelection {
        provider: provider.id.clone(),
        model: Some(opt.id.clone()),
        effort: next_effort.clone(),
        service_tier: next_service_tier.clone(),
    };
    let fav_sel = ModelSelection {
        provider: provider.id.clone(),
        model: Some(opt.id.clone()),
        effort: next_effort,
        service_tier: next_service_tier,
    };
    let select_cb = Arc::clone(on_select);
    div()
        .id((id_prefix, 2000 + row_ix))
        .w_full()
        .px(px(space::S2U))
        .py(px(space::S1_5U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .gap(px(space::S1_5U))
        .bg(if is_selected {
            rgba(palette.sel)
        } else {
            crate::theme::transparent()
        })
        .when(!disabled_by_read_only, |d| {
            d.hover(|s| {
                if is_selected {
                    s.bg(rgba(palette.sel))
                } else {
                    s.bg(rgba(palette.hov))
                }
            })
            .cursor_pointer()
            .on_click(move |_, win, app| {
                select_cb(next_sel.clone(), win, app);
            })
        })
        .child(
            div()
                .size(px(component_size::ICON_LG))
                .flex_shrink_0()
                .rounded_full()
                .when(is_selected, |d| {
                    d.bg(rgb(palette.nara_mine())).child(icon_svg(
                        IconName::Check,
                        component_size::ICON_SM,
                        Hsla::from(rgb(palette.on_accent())),
                    ))
                })
                .when(!is_selected, |d| {
                    d.border_1().border_color(rgba(palette.line2))
                })
                .flex()
                .items_center()
                .justify_center(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .w_full()
                        .min_w(px(nara_layout::ZERO_PX))
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(type_scale::UI))
                                .font_weight(if is_selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(if disabled_by_read_only {
                                    palette.fg4
                                } else if is_selected {
                                    palette.fg
                                } else {
                                    palette.fg2
                                }))
                                .truncate()
                                .child(display_model_label(&opt.label, lang)),
                        )
                        .when(opt.is_default, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S1_5U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::XS))
                                    .bg(rgb(palette.s2))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(lang.text("기본", "Default")),
                            )
                        }),
                )
                .when_some(subtitle, |d, desc| {
                    d.child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .truncate()
                            .child(desc),
                    )
                }),
        )
        .when_some(on_toggle_favorite, |row, fav_cb| {
            let cb = Arc::clone(fav_cb);
            row.child(
                div()
                    .id((id_prefix, 4000 + row_ix))
                    .flex_shrink_0()
                    .size(px(component_size::CONTROL_SM))
                    .rounded(px(radius::SM))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(palette.hov)))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(move |_, win, app| {
                        app.stop_propagation();
                        cb(fav_sel.clone(), win, app);
                    })
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(if is_favorite { palette.fg } else { palette.fg4 }))
                    .child(if is_favorite { "★" } else { "☆" }),
            )
        })
        .into_any_element()
}

pub fn render_model_picker_popover_full(
    ModelPickerPopover {
        id_prefix,
        providers,
        selection,
        active_tab_provider,
        lock_provider_for_session,
        show_effort,
        show_service_tier,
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
    extras: ModelPickerNaraExtras<'_>,
) -> AnyElement {
    let account_picker = &extras.account_picker;
    let lang = extras.display_lang;
    let is_blocked_by_unknown_account = |provider_id: &str| -> bool {
        if !account_picker.interactive || account_picker.on_preview_account.is_none() {
            return false;
        }
        let ind_matches = extras
            .active_account_indicator
            .is_some_and(|ind| ind.is_unknown && ind.provider_id.eq_ignore_ascii_case(provider_id));
        if !ind_matches {
            return false;
        }
        let has_selectable = extras
            .provider_accounts
            .iter()
            .any(|a| a.provider_id.eq_ignore_ascii_case(provider_id));
        if !has_selectable {
            return false;
        }
        !account_picker
            .preview_account
            .as_ref()
            .is_some_and(|(p, aid)| {
                p.eq_ignore_ascii_case(provider_id)
                    && extras.provider_accounts.iter().any(|a| {
                        a.provider_id.eq_ignore_ascii_case(provider_id) && a.account_id == *aid
                    })
            })
    };
    let query_trimmed = extras.search_query.trim();
    let query_lower = query_trimmed.to_lowercase();
    let showing_search = !query_lower.is_empty();
    let showing_favorites = !showing_search && active_tab_provider == Some(FAVORITES_TAB_ID);
    let active_provider = if showing_favorites {
        None
    } else {
        resolve_active_popover_provider(
            providers,
            selection,
            active_tab_provider,
            lock_provider_for_session,
        )
    };
    let read_only_active = permission
        .as_ref()
        .is_some_and(|p| p.selected == NaraAutonomyLevel::ReadOnly);

    let selected_provider_id = selection.map(|s| s.provider.as_str());
    let selected_model_id = selection.and_then(|s| s.model.as_deref());
    let selected_effort = selection.and_then(|s| s.effort.as_deref());
    let selected_service_tier = selection.and_then(|s| s.service_tier.as_deref());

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
        .w(px(nara_layout::MODEL_PICKER_WIDE_WIDTH_PX))
        .h(px(nara_layout::MODEL_PICKER_HEIGHT_PX))
        .overflow_hidden()
        .rounded(px(radius::XL))
        .bg(rgb(palette.surface_popover))
        .shadow(palette.lift_2())
        .p(px(space::S2U))
        .flex()
        .flex_col()
        .gap(px(space::S2U));

    let mut rail = div()
        .w(px(nara_layout::MODEL_PICKER_RAIL_WIDTH_PX))
        .h_full()
        .min_h_0()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(space::S1U))
        .pr(px(space::S1_5U))
        .border_r_1()
        .border_color(rgba(palette.line));
    {
        let fav_active = showing_favorites;
        let fav_switch = Arc::clone(&on_switch_tab);
        rail = rail.child(
            div()
                .id((id_prefix, 90usize))
                .size(px(component_size::CONTROL_MD))
                .rounded(px(radius::SM))
                .flex()
                .items_center()
                .justify_center()
                .bg(if fav_active {
                    rgba(palette.sel)
                } else {
                    crate::theme::transparent()
                })
                .when(!lock_provider_for_session, |d| {
                    d.tab_index(0)
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
                        .on_click(move |_, win, app| {
                            fav_switch(FAVORITES_TAB_ID.to_string(), win, app);
                        })
                })
                .tooltip(crate::bots_pane::build_room_hint_tooltip(
                    lang.text("즐겨찾기", "Favorites"),
                    palette,
                ))
                .text_size(px(type_scale::UI))
                .text_color(rgb(if fav_active {
                    palette.fg
                } else if lock_provider_for_session {
                    palette.fg4
                } else {
                    palette.fg3
                }))
                .child("★"),
        );
    }
    for (ix, provider) in providers.iter().enumerate() {
        let is_active = !showing_search
            && !showing_favorites
            && active_provider.is_some_and(|p| p.id == provider.id);
        let is_locked_other = lock_provider_for_session && !is_active;
        let tab_all_models_dropped = provider.models.is_empty()
            && !provider.dropped_models.is_empty()
            && provider.discovery_status.as_deref() != Some("pending")
            && provider.discovery_status.as_deref() != Some("failed");
        let tab_needs_connect = !is_locked_other
            && (provider_needs_auth(&provider.id, auth_needed_providers)
                || (provider.models.is_empty()
                    && provider.discovery_status.as_deref() != Some("pending")
                    && !tab_all_models_dropped));
        let tab_ro_unsupported = read_only_active
            && is_provider_read_only_unsupported(
                &provider.id,
                extras.read_only_unsupported_providers,
            );
        let tab_tooltip = if tab_ro_unsupported {
            match lang {
                NaraDisplayLang::Ko => format!("{} · 읽기 전용 미지원", provider.display_name),
                NaraDisplayLang::En => {
                    format!("{} · Read-only unsupported", provider.display_name)
                }
            }
        } else {
            provider.display_name.clone()
        };
        let pid = provider.id.clone();
        let switch_cb = Arc::clone(&on_switch_tab);
        let provider_accts: Vec<&PickerAccountOption> = extras
            .provider_accounts
            .iter()
            .filter(|a| a.provider_id.eq_ignore_ascii_case(&provider.id))
            .collect();
        let is_indicator_provider = extras
            .active_account_indicator
            .is_some_and(|ind| ind.provider_id.eq_ignore_ascii_case(&provider.id));
        let rail_unknown = is_indicator_provider
            && extras
                .active_account_indicator
                .is_some_and(|ind| ind.is_unknown);
        let rail_host = is_indicator_provider
            && extras
                .active_account_indicator
                .is_some_and(|ind| ind.is_host);
        let rail_current = provider_accts.iter().copied().find(|a| a.is_current);
        let rail_badge = if rail_unknown {
            Some(("?".to_string(), true))
        } else if rail_host {
            Some(("@".to_string(), false))
        } else if provider_accts.len() >= 2 {
            if let Some(cur) = rail_current {
                Some((cur.badge.clone(), false))
            } else {
                Some((format!("+{}", provider_accts.len()), false))
            }
        } else {
            None
        };
        let tab_tooltip = if rail_host {
            format!(
                "{tab_tooltip} · {}",
                lang.text("서버 기본 로그인", "Server default login")
            )
        } else if let Some(cur) = rail_current.filter(|_| provider_accts.len() >= 2) {
            format!("{tab_tooltip} · {}", cur.alias)
        } else if rail_unknown {
            format!(
                "{tab_tooltip} · {}",
                lang.text("계정 미확인", "Account unverified")
            )
        } else {
            tab_tooltip
        };
        let mark = match rail_badge {
            Some((badge, unknown)) => render_provider_mark_with_badge(
                &provider.id,
                component_size::ICON_MD,
                &badge,
                unknown,
                palette,
            ),
            None => crate::icons::provider_mark_with_ring(
                &provider.id,
                component_size::ICON_MD,
                palette,
            ),
        };
        rail = rail.child(
            div()
                .id((id_prefix, 100 + ix))
                .relative()
                .size(px(component_size::CONTROL_MD))
                .rounded(px(radius::SM))
                .flex()
                .items_center()
                .justify_center()
                .bg(if is_active {
                    rgba(palette.sel)
                } else {
                    crate::theme::transparent()
                })
                .when(is_locked_other || tab_ro_unsupported, |d| {
                    d.opacity(crate::theme::opacity::DISABLED)
                })
                .when(!is_locked_other, |d| {
                    d.tab_index(0)
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(palette.hov)))
                        .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
                        .on_click(move |_, win, app| {
                            switch_cb(pid.clone(), win, app);
                        })
                })
                .tooltip(crate::bots_pane::build_room_hint_tooltip(
                    tab_tooltip,
                    palette,
                ))
                .child(mark)
                .when(tab_needs_connect, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(space::S1U))
                            .right(px(space::S1U))
                            .size(px(space::S1_5U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.needs)),
                    )
                }),
        );
    }

    let search_placeholder = lang.text("모델 찾기", "Search models");
    let search_change_cb = extras.on_search_change.clone();
    let clear_search_cb = extras.on_clear_search.clone();
    let current_query_for_key = extras.search_query.to_string();
    let close_for_btn = Arc::clone(&on_close);
    let mut search_box = div()
        .id((id_prefix, 80usize))
        .flex_1()
        .min_w_0()
        .h(px(space::legacy::PX40))
        .px(px(space::S3U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .when_some(extras.search_focus.clone(), |d, handle| {
            let focus_handle = handle.clone();
            d.track_focus(&handle)
                .on_mouse_down(gpui::MouseButton::Left, move |_, win, app| {
                    win.focus(&focus_handle);
                    app.stop_propagation();
                })
        })
        .when_some(search_change_cb, |d, cb| {
            d.tab_index(0)
                .cursor_text()
                .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
                .on_key_down(move |ev, win, app| {
                    let key = ev.keystroke.key.as_str();
                    if key == "backspace" {
                        let mut next = current_query_for_key.clone();
                        next.pop();
                        cb(next, win, app);
                        app.stop_propagation();
                    } else if key == "escape" && !current_query_for_key.is_empty() {
                        cb(String::new(), win, app);
                        app.stop_propagation();
                    } else if !ev.keystroke.modifiers.control
                        && !ev.keystroke.modifiers.platform
                        && !ev.keystroke.modifiers.alt
                        && let Some(ch) = ev.keystroke.key_char.as_deref()
                        && !ch.is_empty()
                        && !ch.chars().any(char::is_control)
                    {
                        let mut next = current_query_for_key.clone();
                        next.push_str(ch);
                        cb(next, win, app);
                        app.stop_propagation();
                    }
                })
        })
        .child(icon_svg(
            IconName::Search,
            component_size::ICON_SM,
            Hsla::from(rgb(palette.fg4)),
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(if query_trimmed.is_empty() {
                    palette.fg4
                } else {
                    palette.fg
                }))
                .child(if query_trimmed.is_empty() {
                    search_placeholder.to_string()
                } else {
                    extras.search_query.to_string()
                }),
        );
    if !query_trimmed.is_empty()
        && let Some(clear_cb) = clear_search_cb
    {
        search_box = search_box.child(
            div()
                .id((id_prefix, 81usize))
                .flex_shrink_0()
                .cursor_pointer()
                .on_click(move |_, win, app| {
                    app.stop_propagation();
                    clear_cb(win, app);
                })
                .child(icon_svg(
                    IconName::Close,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg3)),
                )),
        );
    }

    let mut center_header = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::S1_5U))
        .child(search_box);
    if let (Some(refresh_cb), Some(provider)) = (on_refresh.as_ref(), active_provider) {
        let pid = provider.id.clone();
        let cb = Arc::clone(refresh_cb);
        center_header = center_header.child(
            div()
                .id((id_prefix, 99usize))
                .flex_shrink_0()
                .size(px(component_size::REFRESH_BUTTON_SIZE))
                .rounded(px(radius::SM))
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(rgba(palette.hov)))
                .cursor_pointer()
                .on_click(move |_, win, app| {
                    cb(pid.clone(), win, app);
                })
                .child(icon_svg(
                    IconName::Refresh,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg2)),
                )),
        );
    }
    center_header = center_header.child(
        div()
            .id((id_prefix, 98usize))
            .flex_shrink_0()
            .size(px(component_size::REFRESH_BUTTON_SIZE))
            .rounded(px(radius::SM))
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(rgba(palette.hov)))
            .cursor_pointer()
            .tooltip(crate::bots_pane::build_room_hint_tooltip(
                lang.text("닫기", "Close"),
                palette,
            ))
            .on_click(move |_, win, app| {
                close_for_btn(win, app);
            })
            .child(icon_svg(
                IconName::Close,
                component_size::ICON_SM,
                Hsla::from(rgb(palette.fg3)),
            )),
    );

    let mut list_inner = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S0_5U))
        .pb(px(space::S0_5U));

    if lock_provider_for_session && providers.len() > 1 {
        list_inner = list_inner.child(
            div()
                .px(px(space::S2U))
                .pb(px(space::S1U))
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg3))
                .child(lang.text(LOCKED_PROVIDER_HINT_KO, LOCKED_PROVIDER_HINT_EN)),
        );
    }

    let mut row_ix = 0usize;
    if showing_search {
        let mut matched_any = false;
        for provider in providers {
            if lock_provider_for_session && selected_provider_id.is_some_and(|sp| sp != provider.id)
            {
                continue;
            }
            let matching_models: Vec<&PickerModelOption> = provider
                .models
                .iter()
                .filter(|opt| {
                    let display_label = display_model_label(&opt.label, lang);
                    let hay = format!(
                        "{} {} {} {} {}",
                        provider.display_name, provider.id, opt.label, display_label, opt.id
                    )
                    .to_lowercase();
                    hay.contains(&query_lower)
                })
                .collect();
            if matching_models.is_empty() {
                continue;
            }
            matched_any = true;
            list_inner = list_inner.child(
                div()
                    .px(px(space::S2U))
                    .pt(px(space::S1_5U))
                    .pb(px(space::S0_5U))
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child(provider.display_name.clone()),
            );
            let active_model_in_prov = if selected_provider_id == Some(provider.id.as_str()) {
                resolve_selected_model(provider, selected_model_id).map(|m| m.id.as_str())
            } else {
                None
            };
            let disabled_by_ro = read_only_active
                && is_provider_read_only_unsupported(
                    &provider.id,
                    extras.read_only_unsupported_providers,
                );
            let disabled_by_unknown = is_blocked_by_unknown_account(&provider.id);
            for opt in matching_models {
                let is_sel = active_model_in_prov == Some(opt.id.as_str());
                let is_fav = is_favorite_model(extras.favorites, &provider.id, &opt.id);
                let subtitle = opt.description.clone().or_else(|| opt.resolved_id.clone());
                list_inner = list_inner.child(render_model_row_item(
                    id_prefix,
                    row_ix,
                    provider,
                    opt,
                    is_sel,
                    is_fav,
                    subtitle,
                    disabled_by_ro || disabled_by_unknown,
                    show_effort,
                    show_service_tier,
                    selected_effort,
                    selected_service_tier,
                    lang,
                    palette,
                    &on_select,
                    extras.on_toggle_favorite.as_ref(),
                ));
                row_ix += 1;
            }
        }
        if !matched_any {
            list_inner = list_inner.child(
                div()
                    .px(px(space::S2U))
                    .py(px(space::S3U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text("맞는 모델이 없어요.", "No matching models.")),
            );
        }
    } else if showing_favorites {
        list_inner = list_inner.child(
            div()
                .px(px(space::S2U))
                .pb(px(space::S1U))
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(format!("★ {}", lang.text("즐겨찾기", "Favorites"))),
        );
        let mut rendered_fav = false;
        for fav in extras.favorites {
            if let Some(provider) = providers
                .iter()
                .find(|p| p.id.eq_ignore_ascii_case(&fav.provider))
                && let Some(opt) = provider.models.iter().find(|m| m.id == fav.model)
            {
                rendered_fav = true;
                let disabled_by_ro = read_only_active
                    && is_provider_read_only_unsupported(
                        &provider.id,
                        extras.read_only_unsupported_providers,
                    );
                let disabled_by_unknown = is_blocked_by_unknown_account(&provider.id);
                let is_sel = selected_provider_id == Some(provider.id.as_str())
                    && resolve_selected_model(provider, selected_model_id)
                        .is_some_and(|m| m.id == opt.id);
                list_inner = list_inner.child(render_model_row_item(
                    id_prefix,
                    row_ix,
                    provider,
                    opt,
                    is_sel,
                    true,
                    Some(provider.display_name.clone()),
                    disabled_by_ro || disabled_by_unknown,
                    show_effort,
                    show_service_tier,
                    fav.effort.as_deref().or(selected_effort),
                    selected_service_tier,
                    lang,
                    palette,
                    &on_select,
                    extras.on_toggle_favorite.as_ref(),
                ));
                row_ix += 1;
            }
        }
        if !rendered_fav {
            list_inner = list_inner.child(
                div()
                    .px(px(space::S2U))
                    .py(px(space::S3U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "별을 누르면 여기에 모여요.",
                        "Click a star on any model to pin it here.",
                    )),
            );
        }
    } else if let Some(provider) = active_provider {
        let prov_accounts: Vec<&PickerAccountOption> = extras
            .provider_accounts
            .iter()
            .filter(|a| a.provider_id.eq_ignore_ascii_case(&provider.id))
            .collect();
        let active_ind_for_prov = extras
            .active_account_indicator
            .filter(|ind| ind.provider_id.eq_ignore_ascii_case(&provider.id));
        let heading = match active_ind_for_prov {
            Some(ind) if ind.is_unknown => {
                Some(lang.text("계정 미확인", "Account unverified").to_string())
            }
            Some(ind) if ind.is_host => Some(
                lang.text("서버 기본 로그인", "Server default login")
                    .to_string(),
            ),
            Some(ind) if ind.is_multi => ind.alias.clone(),
            _ => prov_accounts
                .iter()
                .find(|a| a.is_current && a.is_multi)
                .map(|a| a.alias.clone()),
        };
        let header_text = match heading {
            Some(text) if !text.is_empty() => format!("{} · {text}", provider.display_name),
            _ => provider.display_name.clone(),
        };
        list_inner = list_inner.child(
            div()
                .px(px(space::S2U))
                .pb(px(space::S1U))
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(
                    if active_ind_for_prov.is_some_and(|ind| ind.is_unknown) {
                        palette.amb
                    } else {
                        palette.fg3
                    },
                ))
                .child(header_text),
        );
        let is_unknown_for_prov = active_ind_for_prov.is_some_and(|ind| ind.is_unknown);
        let is_host_for_prov = active_ind_for_prov.is_some_and(|ind| ind.is_host);
        let can_pick_here = account_picker.interactive
            && account_picker.on_preview_account.is_some()
            && !prov_accounts.is_empty()
            && (prov_accounts.len() >= 2 || is_unknown_for_prov);
        if is_unknown_for_prov {
            list_inner = list_inner.child(
                div()
                    .w_full()
                    .mb(px(space::S1U))
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.ambs))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.amb))
                    .child(if can_pick_here {
                        lang.text(
                            "계정을 확인할 수 없어요. 사용할 계정을 골라 주세요.",
                            "We can't verify the account. Please choose an account.",
                        )
                    } else {
                        lang.text(
                            "계정을 확인할 수 없어요. 새 대화나 설정에서 계정을 확인해 주세요.",
                            "We can't verify the account. Check the account in a new chat or Settings.",
                        )
                    }),
            );
        } else if is_host_for_prov {
            list_inner = list_inner.child(
                div()
                    .w_full()
                    .mb(px(space::S1U))
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(lang.text(
                        "서버 기본 로그인으로 대화 중이에요. 프로젝트 기본 계정과는 별개예요.",
                        "Using Server default login. This is separate from the project default account.",
                    )),
            );
        }
        if prov_accounts.len() >= 2
            || (is_unknown_for_prov && can_pick_here)
            || (is_host_for_prov && !prov_accounts.is_empty())
        {
            let can_pick_acct =
                account_picker.interactive && account_picker.on_preview_account.is_some();
            let mut acct_strip = div()
                .w_full()
                .mb(px(space::S1_5U))
                .px(px(space::S2U))
                .py(px(space::S1_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .flex()
                .flex_col()
                .gap(px(space::S1U));
            for (acct_ix, acct) in prov_accounts.iter().enumerate() {
                let is_previewed =
                    account_picker
                        .preview_account
                        .as_ref()
                        .is_some_and(|(p, aid)| {
                            p.eq_ignore_ascii_case(&acct.provider_id) && aid == &acct.account_id
                        });
                let mut row = div()
                    .id((id_prefix, 4000 + acct_ix))
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S1_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(if is_previewed {
                        rgba(palette.sel)
                    } else {
                        crate::theme::transparent()
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::S2U));
                if can_pick_acct
                    && let Some(preview_cb) = account_picker.on_preview_account.as_ref()
                {
                    let cb_click = Arc::clone(preview_cb);
                    let pid_click = acct.provider_id.clone();
                    let aid_click = acct.account_id.clone();
                    let cb_key = Arc::clone(preview_cb);
                    let pid_key = acct.provider_id.clone();
                    let aid_key = acct.account_id.clone();
                    row = row
                        .tab_index(0)
                        .cursor_pointer()
                        .hover(|s| {
                            if is_previewed {
                                s.bg(rgba(palette.sel))
                            } else {
                                s.bg(rgba(palette.hov))
                            }
                        })
                        .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
                        .on_click(move |_, win, app| {
                            cb_click(pid_click.clone(), aid_click.clone(), win, app);
                        })
                        .on_key_down(move |ev, win, app| {
                            if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                cb_key(pid_key.clone(), aid_key.clone(), win, app);
                                app.stop_propagation();
                            }
                        });
                }
                acct_strip = acct_strip.child(
                    row.child(render_provider_mark_with_badge(
                        &acct.provider_id,
                        component_size::ICON_MD,
                        &acct.badge,
                        false,
                        palette,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .font_weight(if acct.is_current || is_previewed {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(rgb(if acct.is_current || is_previewed {
                                palette.fg
                            } else {
                                palette.fg2
                            }))
                            .child(acct.alias.clone()),
                    )
                    .when(is_previewed && !acct.is_current, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::S1_5U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::XS))
                                .bg(rgb(palette.nara_mine()))
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.on_accent()))
                                .child(lang.text("선택됨", "Selected")),
                        )
                    })
                    .when(acct.is_current, |row| {
                        row.child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::S1_5U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::XS))
                                .bg(rgba(palette.sel))
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(lang.text("사용 중", "In use")),
                        )
                    }),
                );
            }
            list_inner = list_inner.child(acct_strip);
        }
        let needs_auth = provider_needs_auth(&provider.id, auth_needed_providers);
        let is_pending = provider.discovery_status.as_deref() == Some("pending");
        let disabled_by_ro = read_only_active
            && is_provider_read_only_unsupported(
                &provider.id,
                extras.read_only_unsupported_providers,
            );
        let disabled_by_unknown = is_blocked_by_unknown_account(&provider.id);
        let discovery_summary = resolve_provider_discovery_summary(provider, lang);
        let dropped_models_notice = match &discovery_summary {
            ProviderDiscoverySummary::PartialOmitted { title, detail, .. } => Some(match detail {
                Some(d) => format!("{title} · {d}"),
                None => title.clone(),
            }),
            ProviderDiscoverySummary::AllOmitted { title, detail, .. } => {
                Some(format!("{title} · {detail}"))
            }
            _ => format_dropped_models_notice_with_scope(
                &provider.dropped_models,
                provider.models.is_empty(),
                lang,
            ),
        };
        if provider.models.is_empty() {
            let dropped_only_empty = !is_pending
                && !needs_auth
                && provider.discovery_status.as_deref() != Some("failed")
                && dropped_models_notice.is_some();
            let (empty_notice, empty_detail) = if is_pending {
                (
                    lang.text("모델 목록을 불러오는 중...", "Loading models...")
                        .to_string(),
                    None,
                )
            } else if provider.discovery_status.as_deref() == Some("failed") {
                match &discovery_summary {
                    ProviderDiscoverySummary::AuthRequired { title, detail }
                    | ProviderDiscoverySummary::AllOmitted { title, detail, .. }
                    | ProviderDiscoverySummary::Unavailable { title, detail, .. } => {
                        (title.clone(), Some(detail.clone()))
                    }
                    _ => (
                        provider.discovery_error.clone().unwrap_or_else(|| {
                            lang.text(
                                "모델 목록을 불러오지 못했습니다. 연결 상태나 모델 새로고침을 확인해 주세요.",
                                "Could not load models. Check provider connection or refresh.",
                            )
                            .to_string()
                        }),
                        None,
                    ),
                }
            } else if needs_auth {
                (
                    match lang {
                        NaraDisplayLang::Ko => {
                            format!(
                                "{}: 인증 또는 계정 연결이 필요합니다.",
                                provider.display_name
                            )
                        }
                        NaraDisplayLang::En => {
                            format!(
                                "{}: sign-in or account connection required.",
                                provider.display_name
                            )
                        }
                    },
                    None,
                )
            } else if let Some(dropped_line) = dropped_models_notice.clone() {
                (dropped_line, None)
            } else {
                (
                    provider.discovery_error.clone().unwrap_or_else(|| {
                        lang.text(
                            "사용 가능한 모델이 없습니다. 프로바이더 연결 후 새로고침해 주세요.",
                            "No models available. Connect the provider and refresh.",
                        )
                        .to_string()
                    }),
                    None,
                )
            };
            let mut notice_box = div()
                .w_full()
                .min_w_0()
                .p(px(space::S2_5U))
                .rounded(px(radius::SM))
                .bg(if is_pending || dropped_only_empty {
                    rgb(palette.s2)
                } else {
                    palette.tint_bg(palette.needs)
                })
                .flex()
                .flex_col()
                .items_start()
                .gap(px(space::S2U))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_pending {
                            rgb(palette.fg3)
                        } else {
                            rgb(palette.fg)
                        })
                        .child(empty_notice),
                )
                .when_some(empty_detail, |el, detail| {
                    el.child(
                        div()
                            .id((id_prefix, 304usize))
                            .w_full()
                            .min_w_0()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg2))
                            .child(detail),
                    )
                });
            if !is_pending
                && !dropped_only_empty
                && !matches!(
                    discovery_summary,
                    ProviderDiscoverySummary::AllOmitted { .. }
                )
                && let Some(dropped_line) = dropped_models_notice
            {
                notice_box = notice_box.child(
                    div()
                        .id((id_prefix, 305usize))
                        .w_full()
                        .min_w_0()
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(dropped_line),
                );
            }
            if !is_pending
                && !dropped_only_empty
                && let Some(connect_cb) = on_connect.as_ref()
            {
                let shortcut_label = if needs_auth {
                    lang.text("계정 연결 / 다시 로그인", "Connect / Sign in again")
                } else {
                    lang.text("프로바이더 연결", "Connect provider")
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
            list_inner = list_inner.child(notice_box);
        } else {
            if needs_auth {
                let mut auth_banner = div()
                    .w_full()
                    .p(px(space::S2U))
                    .rounded(px(radius::SM))
                    .bg(palette.tint_bg(palette.needs))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .w_full()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg))
                            .child(match lang {
                                NaraDisplayLang::Ko => {
                                    format!(
                                        "{}: 연결 또는 재인증이 필요합니다.",
                                        provider.display_name
                                    )
                                }
                                NaraDisplayLang::En => {
                                    format!(
                                        "{}: connection or sign-in required.",
                                        provider.display_name
                                    )
                                }
                            }),
                    );
                if let Some(connect_cb) = on_connect.as_ref() {
                    auth_banner = auth_banner.child(render_provider_connect_shortcut(
                        id_prefix,
                        301usize,
                        provider.id.clone(),
                        lang.text("계정 연결 / 다시 로그인", "Connect / Sign in again"),
                        palette,
                        Arc::clone(&on_close),
                        Arc::clone(connect_cb),
                    ));
                }
                list_inner = list_inner.child(auth_banner);
            }
            let active_model_in_tab = if selected_provider_id == Some(provider.id.as_str()) {
                resolve_selected_model(provider, selected_model_id).map(|m| m.id.as_str())
            } else {
                None
            };
            for opt in &provider.models {
                let is_sel = active_model_in_tab == Some(opt.id.as_str());
                let is_fav = is_favorite_model(extras.favorites, &provider.id, &opt.id);
                let subtitle = opt.description.clone().or_else(|| opt.resolved_id.clone());
                list_inner = list_inner.child(render_model_row_item(
                    id_prefix,
                    row_ix,
                    provider,
                    opt,
                    is_sel,
                    is_fav,
                    subtitle,
                    disabled_by_ro || disabled_by_unknown,
                    show_effort,
                    show_service_tier,
                    selected_effort,
                    selected_service_tier,
                    lang,
                    palette,
                    &on_select,
                    extras.on_toggle_favorite.as_ref(),
                ));
                row_ix += 1;
            }
            if let Some(dropped_line) = dropped_models_notice {
                list_inner = list_inner.child(
                    div()
                        .id((id_prefix, 305usize))
                        .w_full()
                        .min_w_0()
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(dropped_line),
                );
            }
            if disabled_by_ro {
                list_inner =
                    list_inner.child(crate::ui_components::nara::nara_unavailable_feature_row(
                        (id_prefix, 306usize),
                        lang.text("읽기 전용 제한", "Read-only restriction"),
                        lang.text(
                            "읽기 전용인 동안은 이 모델을 고를 수 없어요.",
                            "This model cannot be selected while Read only is active.",
                        ),
                        palette,
                    ));
            }
            if disabled_by_unknown {
                list_inner = list_inner.child(
                    div()
                        .px(px(space::S2U))
                        .pt(px(space::S1U))
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.amb))
                        .child(if account_picker.interactive && prov_accounts.len() >= 2 {
                            lang.text(
                                "사용할 계정을 먼저 골라 주세요.",
                                "Choose an account first.",
                            )
                        } else {
                            lang.text(
                                "계정을 확인하기 전에는 모델을 바꿀 수 없어요.",
                                "You can't change the model until the account is verified.",
                            )
                        }),
                );
            }
        }
    } else if lock_provider_for_session {
        list_inner = list_inner.child(
            div()
                .px(px(space::S2U))
                .py(px(space::S2_5U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(lang.text(
                    UNAVAILABLE_PROVIDER_NOTICE_KO,
                    UNAVAILABLE_PROVIDER_NOTICE_EN,
                )),
        );
    } else if providers.is_empty() {
        let mut empty_card = div()
            .w_full()
            .p(px(space::S2_5U))
            .rounded(px(radius::SM))
            .bg(palette.tint_bg(palette.needs))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::S2U))
            .child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(lang.text("연결된 프로바이더가 없습니다.", "No providers connected.")),
            );
        if let Some(connect_cb) = on_connect.as_ref() {
            empty_card = empty_card.child(render_provider_connect_shortcut(
                id_prefix,
                302usize,
                String::new(),
                lang.text("프로바이더 연결", "Connect provider"),
                palette,
                Arc::clone(&on_close),
                Arc::clone(connect_cb),
            ));
        }
        list_inner = list_inner.child(empty_card);
    }

    let center_col = div()
        .flex_1()
        .h_full()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(center_header)
        .child(
            div()
                .id((id_prefix, 1usize))
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .child(list_inner),
        );

    let effort_provider = active_provider
        .or_else(|| selected_provider_id.and_then(|pid| providers.iter().find(|p| p.id == pid)));
    let mut effort_col = div()
        .id((id_prefix, 399usize))
        .w(px(nara_layout::MODEL_PICKER_EFFORT_WIDTH_PX))
        .h_full()
        .min_h_0()
        .flex_shrink_0()
        .overflow_y_scroll()
        .pl(px(space::S2U))
        .border_l_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .px(px(space::S1_5U))
                .pb(px(space::S1U))
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(lang.text("생각하는 정도", "Thinking effort")),
        );

    let model_for_options = effort_provider.and_then(|provider| {
        resolve_selected_model(
            provider,
            if selected_provider_id == Some(provider.id.as_str()) {
                selected_model_id
            } else {
                None
            },
        )
    });
    let current_service_tier_for_model =
        if let (Some(provider), Some(model_opt)) = (effort_provider, model_for_options) {
            clamp_service_tier_for_model(
                provider,
                Some(&model_opt.id),
                if selected_provider_id == Some(provider.id.as_str()) {
                    selected_service_tier
                } else {
                    None
                },
            )
        } else {
            None
        };
    let current_effort_for_model =
        if let (Some(provider), Some(model_opt)) = (effort_provider, model_for_options) {
            clamp_effort_for_model(
                provider,
                Some(&model_opt.id),
                if selected_provider_id == Some(provider.id.as_str()) {
                    selected_effort
                } else {
                    None
                },
            )
        } else {
            None
        };

    if show_effort
        && let Some(provider) = effort_provider
        && provider.supports_effort
        && let Some(model_for_effort) = model_for_options
        && !model_for_effort.efforts.is_empty()
    {
        for (ix, effort) in model_for_effort.efforts.iter().enumerate() {
            let is_active = current_effort_for_model.as_deref() == Some(effort.as_str());
            let next_sel = ModelSelection {
                provider: provider.id.clone(),
                model: Some(model_for_effort.id.clone()),
                effort: Some(effort.clone()),
                service_tier: current_service_tier_for_model.clone(),
            };
            let select_cb = Arc::clone(&on_select);
            effort_col = effort_col.child(
                div()
                    .id((id_prefix, 400 + ix))
                    .w_full()
                    .h(px(component_size::CONTROL_MD))
                    .px(px(space::S2U))
                    .rounded(px(radius::MD))
                    .hover(|s| s.bg(rgba(palette.hov)))
                    .tab_index(0)
                    .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .text_size(px(type_scale::BODY))
                    .font_weight(if is_active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(if is_active { palette.fg } else { palette.fg2 }))
                    .cursor_pointer()
                    .on_click(move |_, win, app| {
                        select_cb(next_sel.clone(), win, app);
                    })
                    .child(
                        div()
                            .size(px(component_size::ICON_SM))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(is_active, |d| {
                                d.child(icon_svg(
                                    IconName::Check,
                                    component_size::ICON_SM,
                                    Hsla::from(rgb(palette.fg)),
                                ))
                            }),
                    )
                    .child(effort_label(effort, lang)),
            );
        }
    } else {
        effort_col = effort_col.child(
            div()
                .px(px(space::S1_5U))
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg4))
                .child(lang.text("기본값 사용", "Default")),
        );
    }

    if show_service_tier
        && let (Some(provider), Some(model_for_speed)) = (effort_provider, model_for_options)
        && !model_for_speed.service_tiers.is_empty()
    {
        effort_col = effort_col.child(
            div()
                .w_full()
                .pt(px(space::S2U))
                .mt(px(space::S1U))
                .border_t_1()
                .border_color(rgba(palette.line))
                .px(px(space::S1_5U))
                .pb(px(space::S1U))
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(lang.text("속도", "Speed")),
        );
        let speed_choices: Vec<(Option<String>, String, Option<String>)> =
            std::iter::once((None, lang.text("보통", "Standard").to_string(), None))
                .chain(model_for_speed.service_tiers.iter().map(|tier| {
                    (
                        Some(tier.id.clone()),
                        service_tier_label(&tier.id, Some(&tier.label), lang),
                        tier.description.clone(),
                    )
                }))
                .collect();
        for (ix, (tier_id, tier_label, tier_desc)) in speed_choices.into_iter().enumerate() {
            let is_active = current_service_tier_for_model == tier_id;
            let next_sel = ModelSelection {
                provider: provider.id.clone(),
                model: Some(model_for_speed.id.clone()),
                effort: current_effort_for_model.clone(),
                service_tier: tier_id,
            };
            let select_cb = Arc::clone(&on_select);
            effort_col = effort_col.child(
                div()
                    .id((id_prefix, 450 + ix))
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .hover(|s| s.bg(rgba(palette.hov)))
                    .tab_index(0)
                    .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .cursor_pointer()
                    .on_click(move |_, win, app| {
                        select_cb(next_sel.clone(), win, app);
                    })
                    .child(
                        div()
                            .size(px(component_size::ICON_SM))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(is_active, |d| {
                                d.child(icon_svg(
                                    IconName::Check,
                                    component_size::ICON_SM,
                                    Hsla::from(rgb(palette.fg)),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::BODY))
                                    .font_weight(if is_active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(if is_active {
                                        palette.fg
                                    } else {
                                        palette.fg2
                                    }))
                                    .child(tier_label),
                            )
                            .when_some(tier_desc, |d, desc| {
                                d.child(
                                    div()
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg4))
                                        .child(desc),
                                )
                            }),
                    ),
            );
        }
    }

    let body = div()
        .w_full()
        .flex_1()
        .min_h_0()
        .flex()
        .gap(px(space::S2U))
        .child(rail)
        .child(center_col)
        .child(effort_col);
    if let Some(ind) = extras
        .active_account_indicator
        .filter(|ind| ind.shows_badge())
    {
        let provider_display = providers
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(&ind.provider_id))
            .map(|p| p.display_name.as_str())
            .unwrap_or(&ind.provider_id);
        let acct_text = ind.display_text(lang).unwrap_or_default();
        let summary_text = if provider_display.is_empty() {
            acct_text
        } else if acct_text.is_empty() {
            provider_display.to_string()
        } else {
            format!("{provider_display} · {acct_text}")
        };
        card = card.child(
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(rgb(if ind.is_unknown {
                    palette.ambs
                } else {
                    palette.s2
                }))
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg3))
                        .child(lang.text("사용 중", "In use")),
                )
                .child(render_provider_mark_with_badge(
                    &ind.provider_id,
                    component_size::ICON_MD,
                    &ind.badge,
                    ind.is_unknown,
                    palette,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if ind.is_unknown {
                            palette.amb
                        } else {
                            palette.fg2
                        }))
                        .child(summary_text),
                ),
        );
    }
    card = card.child(body);

    let has_selectable_for_unknown = account_picker.on_preview_account.is_some()
        && extras.active_account_indicator.is_some_and(|ind| {
            ind.is_unknown
                && extras
                    .provider_accounts
                    .iter()
                    .any(|a| a.provider_id.eq_ignore_ascii_case(&ind.provider_id))
        });
    if account_picker.interactive
        && (account_picker.preview_account.is_some() || has_selectable_for_unknown)
    {
        let preview_opt = account_picker
            .preview_account
            .as_ref()
            .and_then(|(pid, aid)| {
                extras
                    .provider_accounts
                    .iter()
                    .find(|a| a.provider_id.eq_ignore_ascii_case(pid) && a.account_id == *aid)
            });
        let can_apply = preview_opt.is_some() && account_picker.on_apply_account.is_some();
        let status_text = match preview_opt {
            Some(opt) => {
                let pname = providers
                    .iter()
                    .find(|p| p.id.eq_ignore_ascii_case(&opt.provider_id))
                    .map(|p| p.display_name.as_str())
                    .unwrap_or(&opt.provider_id);
                match lang {
                    NaraDisplayLang::Ko => format!("적용 예정 · {pname} · {}", opt.alias),
                    NaraDisplayLang::En => format!("Pending · {pname} · {}", opt.alias),
                }
            }
            None => lang
                .text("사용할 계정을 골라 주세요.", "Choose an account to apply.")
                .to_string(),
        };
        let mut preview_bar = div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S2U))
            .py(px(space::S1_5U))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(if preview_opt.is_some() {
                        palette.fg
                    } else {
                        palette.amb
                    }))
                    .child(status_text),
            );
        if let Some(cancel_cb) = account_picker.on_cancel_account.clone() {
            let cancel_key_cb = Arc::clone(&cancel_cb);
            preview_bar = preview_bar.child(
                div()
                    .id((id_prefix, 601usize))
                    .tab_index(0)
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s3))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
                    .on_click(move |_, win, app| cancel_cb(win, app))
                    .on_key_down(move |ev, win, app| {
                        if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                            cancel_key_cb(win, app);
                            app.stop_propagation();
                        }
                    })
                    .child(lang.text("취소", "Cancel")),
            );
        }
        let mut apply_btn = div()
            .id((id_prefix, 602usize))
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S2_5U))
            .py(px(space::S1U))
            .rounded(px(radius::SM))
            .bg(if can_apply {
                rgb(palette.nara_mine())
            } else {
                rgb(palette.s3)
            })
            .text_size(px(type_scale::XS2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if can_apply {
                rgb(palette.on_accent())
            } else {
                rgb(palette.fg4)
            })
            .child(lang.text("적용", "Apply"));
        if can_apply && let Some(apply_cb) = account_picker.on_apply_account.clone() {
            let apply_key_cb = Arc::clone(&apply_cb);
            apply_btn = apply_btn
                .tab_index(0)
                .cursor_pointer()
                .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
                .on_click(move |_, win, app| apply_cb(win, app))
                .on_key_down(move |ev, win, app| {
                    if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                        apply_key_cb(win, app);
                        app.stop_propagation();
                    }
                });
        }
        preview_bar = preview_bar.child(apply_btn);
        card = card.child(preview_bar);
    }

    if let Some(meta) = resolved_meta {
        let clamp_note = (!meta.availability.is_unverified_or_blocked())
            .then(|| meta.effort_clamp.as_ref().and_then(|c| c.summary(lang)))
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
            .gap(px(space::S0_5U))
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
                            .flex_1()
                            .min_w_0()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(if meta.availability.is_unverified_or_blocked() {
                                palette.needs
                            } else {
                                palette.fg3
                            }))
                            .child(format!(
                                "{} · {}",
                                meta.apply_scope.label(lang),
                                meta.source_summary(lang)
                            )),
                    )
                    .when(can_reset, |row| {
                        let reset_cb = on_reset_default.clone().expect("reset callback");
                        row.child(
                            div()
                                .id((id_prefix, 501usize))
                                .tab_index(0)
                                .flex_shrink_0()
                                .px(px(space::S1_5U))
                                .py(px(space::S0_5U))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg2))
                                .cursor_pointer()
                                .on_click(move |_, win, app| {
                                    reset_cb(win, app);
                                })
                                .child(lang.text("기본값으로 복귀", "Reset to default")),
                        )
                    }),
            );
        if let Some(note) = clamp_note {
            meta_box = meta_box.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.needs))
                    .child(note),
            );
        }
        if let Some(obs) = observed {
            meta_box = meta_box.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child(format!(
                        "{}: {obs}",
                        lang.text("실행 후 관측 모델", "Observed model")
                    )),
            );
        }
        card = card.child(meta_box);
    }

    let (recipient_footer, is_recipient) = match account {
        Some(acc) => (Some(acc), false),
        None => (
            extras.recipient_label.map(|label| AccountFooter {
                label,
                indicator: None,
                on_switch: extras.on_switch_recipient,
            }),
            true,
        ),
    };
    if recipient_footer.is_some() || permission.is_some() {
        let mut footer_row = div()
            .w_full()
            .flex_shrink_0()
            .pt(px(space::S2U))
            .border_t_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_wrap()
            .items_start()
            .justify_between()
            .gap(px(space::S3U));
        if let Some(acc) = recipient_footer {
            footer_row = footer_row.child(render_account_footer(acc, is_recipient, lang, palette));
        }
        if let Some(perm) = permission {
            footer_row = footer_row.child(render_permission_footer(id_prefix, perm, lang, palette));
        }
        card = card.child(footer_row);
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
                dropped_models: None,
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
                dropped_models: None,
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
            service_tier: None,
            provider: "claude".to_string(),
            model: Some("claude-opus-5-5".to_string()),
            effort: Some("medium".to_string()),
        };
        assert_eq!(
            format_picker_trigger_label(&providers, Some(&sel), true),
            "Claude Opus 5.5 · 보통"
        );
        assert_eq!(
            format_picker_trigger_label(&providers, Some(&sel), false),
            "Claude Opus 5.5"
        );
        let fallback = ModelSelection {
            service_tier: None,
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
            service_tier: None,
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
                dropped_models: None,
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
                dropped_models: None,
            },
        ]);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].discovery_status.as_deref(), Some("live"));
        assert_eq!(parsed[0].discovery_error, None);
        assert_eq!(
            format_picker_trigger_label(
                &parsed,
                Some(&ModelSelection {
                    service_tier: None,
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

        let omitted_parsed = parse_picker_providers(&[
            ProviderInfo {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                capabilities: json!({
                    "discoveryStatus": "failed",
                    "discoveryFailureKind": "all_omitted",
                    "discoveryError": "All discovered models were filtered",
                    "omittedModelCount": 2,
                    "omittedModelReasons": [
                        { "reason": "unsupported_model", "count": 2, "samples": ["legacy-1"] }
                    ]
                }),
                models: Vec::new(),
                dropped_models: None,
            },
            ProviderInfo {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                capabilities: json!({
                    "discoveryStatus": "failed",
                    "discoveryFailureKind": "auth_required",
                    "discoveryError": "Authentication required"
                }),
                models: Vec::new(),
                dropped_models: None,
            },
        ]);
        assert_eq!(
            omitted_parsed[0].discovery_failure_kind.as_deref(),
            Some("all_omitted")
        );
        assert_eq!(omitted_parsed[0].omitted_model_count, 2);
        assert!(matches!(
            resolve_provider_discovery_summary(&omitted_parsed[0], NaraDisplayLang::Ko),
            ProviderDiscoverySummary::AllOmitted {
                omitted_count: 2,
                ref detail,
                ..
            } if detail.contains("legacy-1")
        ));
        assert!(matches!(
            resolve_provider_discovery_summary(&omitted_parsed[1], NaraDisplayLang::Ko),
            ProviderDiscoverySummary::AuthRequired { .. }
        ));
    }

    #[test]
    fn effort_label_ko_maps_known_tiers_and_preserves_unknown_future_tiers() {
        assert_eq!(effort_label_ko("minimal"), "최소");
        assert_eq!(effort_label_ko("low"), "낮음");
        assert_eq!(effort_label_ko("medium"), "보통");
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
            dropped_models: None,
        }]);
        let sel = ModelSelection {
            service_tier: None,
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
    fn localizes_default_model_label_in_korean() {
        let providers = parse_picker_providers(&[ProviderInfo {
            id: "provider-a".to_string(),
            display_name: "Provider A".to_string(),
            capabilities: json!({ "reasoningEffort": true }),
            models: vec![
                json!({
                    "id": "default",
                    "label": "Default (recommended)",
                    "efforts": ["low", "medium", "high"],
                    "defaultEffort": "medium",
                    "isDefault": true
                }),
                json!({
                    "id": "plain-default",
                    "label": "Default",
                    "efforts": ["medium"],
                    "defaultEffort": "medium",
                    "isDefault": false
                }),
            ],
            dropped_models: None,
        }]);
        let recommended = ModelSelection {
            service_tier: None,
            provider: "provider-a".to_string(),
            model: Some("default".to_string()),
            effort: Some("medium".to_string()),
        };
        assert_eq!(
            display_model_label("Default (recommended)", NaraDisplayLang::Ko),
            "기본 모델"
        );
        assert_eq!(
            display_model_label("Default", NaraDisplayLang::Ko),
            "기본 모델"
        );
        assert_eq!(
            display_model_label("Default (recommended)", NaraDisplayLang::En),
            "Default (recommended)"
        );
        assert_eq!(
            format_picker_trigger_label_for_lang(
                &providers,
                Some(&recommended),
                true,
                NaraDisplayLang::Ko,
            ),
            "기본 모델 · 보통"
        );
        assert_eq!(
            format_picker_trigger_label_for_lang(
                &providers,
                Some(&recommended),
                false,
                NaraDisplayLang::Ko,
            ),
            "기본 모델"
        );
        assert_eq!(
            format_picker_trigger_label_for_lang(
                &providers,
                Some(&recommended),
                true,
                NaraDisplayLang::En,
            ),
            "Default (recommended) · Medium"
        );
        let plain = ModelSelection {
            service_tier: None,
            provider: "provider-a".to_string(),
            model: Some("plain-default".to_string()),
            effort: None,
        };
        assert_eq!(
            format_picker_trigger_label_for_lang(
                &providers,
                Some(&plain),
                false,
                NaraDisplayLang::Ko
            ),
            "기본 모델"
        );
        assert_eq!(
            format_picker_trigger_label_for_lang(&providers, None, false, NaraDisplayLang::Ko),
            "기본 모델"
        );
    }

    #[test]
    fn popover_refresh_header_resolves_active_provider_in_dark_and_light_themes() {
        let providers = parse_picker_providers(&sample_providers());
        let active = resolve_active_popover_provider(&providers, None, Some("codex"), false)
            .expect("codex active");
        assert_eq!(active.id, "codex");

        let locked_sel = ModelSelection {
            service_tier: None,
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
                    show_service_tier: true,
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
                    show_service_tier: true,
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
                    show_service_tier: true,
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

        let model_settings = ModelPickerSettings {
            favorites: Vec::new(),
            hidden,
            custom,
        };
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
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            models: Vec::new(),
            dropped_models: DroppedModelsSummary::default(),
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
                    show_service_tier: true,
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
                    show_service_tier: true,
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
                    show_service_tier: true,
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

    #[test]
    fn nara_three_column_picker_favorites_search_and_permission_rules() {
        let favs = toggle_favorite_models(&[], "claude", "opus", Some("high"));
        assert!(is_favorite_model(&favs, "claude", "opus"));
        assert!(!is_favorite_model(&favs, "claude", "sonnet"));
        let cleared = toggle_favorite_models(&favs, "claude", "opus", None);
        assert!(cleared.is_empty());

        assert!(
            permission_disable_reason(
                NaraAutonomyLevel::Full,
                Some(NaraAutonomyLevel::Auto),
                false,
                NaraDisplayLang::Ko
            )
            .is_some_and(|s| s.contains("자동"))
        );
        assert!(
            permission_disable_reason(
                NaraAutonomyLevel::Full,
                Some(NaraAutonomyLevel::Auto),
                false,
                NaraDisplayLang::En
            )
            .is_some_and(|s| s.contains("Auto"))
        );
        assert!(
            permission_disable_reason(
                NaraAutonomyLevel::ReadOnly,
                Some(NaraAutonomyLevel::Full),
                true,
                NaraDisplayLang::En
            )
            .is_some_and(|s| s.contains("read-only"))
        );
        assert_eq!(
            permission_disable_reason(
                NaraAutonomyLevel::Supervised,
                Some(NaraAutonomyLevel::Auto),
                true,
                NaraDisplayLang::Ko
            ),
            None
        );

        let providers = parse_picker_providers(&sample_providers());
        for mode in [
            crate::theme::ThemeMode::Dark,
            crate::theme::ThemeMode::Light,
        ] {
            let palette = ThemePalette::for_mode(mode);
            let _trigger = render_sized_model_picker_trigger_with_options(
                "test-full-trigger",
                ("모델 선택".to_string(), None),
                false,
                false,
                ModelPickerTriggerOptions {
                    full_access: true,
                    lang: NaraDisplayLang::En,
                    layout: None,
                    effort_cycle_hint: None,
                    account_indicator: None,
                },
                palette,
                Arc::new(Mutex::new(None)),
                |_, _, _| {},
            );
            let _popover = render_model_picker_popover_full(
                ModelPickerPopover {
                    id_prefix: "test-3col",
                    providers: &providers,
                    selection: None,
                    active_tab_provider: Some(FAVORITES_TAB_ID),
                    lock_provider_for_session: false,
                    show_effort: true,
                    show_service_tier: true,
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
                None,
                None,
                Some(AccountFooter {
                    label: "Claude".to_string(),
                    indicator: None,
                    on_switch: None,
                }),
                Some(PermissionFooter {
                    label: "Ask first",
                    hint: "Asks before edits",
                    capped_note: None,
                    full_access: false,
                    selected: NaraAutonomyLevel::Supervised,
                    owner_cap: Some(NaraAutonomyLevel::Auto),
                    read_only_unsupported: true,
                    error_message: Some("409 session_read_only".to_string()),
                    on_select: Some(Arc::new(|_, _, _| {})),
                }),
                ModelPickerNaraExtras {
                    display_lang: NaraDisplayLang::En,
                    favorites: &favs,
                    search_query: "gpt",
                    search_focus: None,
                    on_toggle_favorite: Some(Arc::new(|_, _, _| {})),
                    on_search_change: Some(Arc::new(|_, _, _| {})),
                    on_clear_search: Some(Arc::new(|_, _| {})),
                    read_only_unsupported_providers: None,
                    recipient_label: None,
                    on_switch_recipient: None,
                    active_account_indicator: None,
                    provider_accounts: &[],
                    account_picker: Default::default(),
                },
            );
        }
    }

    #[test]
    fn owner_cap_and_per_provider_read_only_and_lang_labels() {
        let owner_sup: desk_protocol::AutonomySettings = serde_json::from_value(json!({
            "default": "full",
            "ownerCap": "supervised",
            "unattendedCap": "full"
        }))
        .expect("owner supervised");
        let cap_sup = NaraAutonomyLevel::from_wire(owner_sup.effective_owner_cap());
        assert!(
            permission_disable_reason(NaraAutonomyLevel::Auto, cap_sup, false, NaraDisplayLang::En)
                .is_some()
        );
        assert!(
            permission_disable_reason(NaraAutonomyLevel::Full, cap_sup, false, NaraDisplayLang::En)
                .is_some()
        );

        let unattended_only: desk_protocol::AutonomySettings = serde_json::from_value(json!({
            "default": "full",
            "ownerCap": "full",
            "unattendedCap": "supervised"
        }))
        .expect("unattended supervised");
        let cap_full = NaraAutonomyLevel::from_wire(unattended_only.effective_owner_cap());
        assert_eq!(
            permission_disable_reason(
                NaraAutonomyLevel::Auto,
                cap_full,
                false,
                NaraDisplayLang::En
            ),
            None
        );
        assert_eq!(
            permission_disable_reason(
                NaraAutonomyLevel::Full,
                cap_full,
                false,
                NaraDisplayLang::En
            ),
            None
        );

        let mut unsupported = HashSet::new();
        unsupported.insert("agy".to_string());
        assert!(is_provider_read_only_unsupported("agy", Some(&unsupported)));
        assert!(is_provider_read_only_unsupported("AGY", Some(&unsupported)));
        assert!(!is_provider_read_only_unsupported(
            "claude",
            Some(&unsupported)
        ));

        let clamp = EffortClampReason::UnsupportedTierClamped {
            requested: "max".to_string(),
            resolved: "high".to_string(),
        };
        assert!(
            clamp
                .summary(NaraDisplayLang::En)
                .is_some_and(|s| s.contains("adjusted to High"))
        );
        let meta = ResolvedModelSelection {
            selection: None,
            apply_scope: ModelApplyScope::CurrentSession,
            provider_source: Some(ModelSelectionSource::Session),
            model_source: Some(ModelSelectionSource::SavedDraft),
            effort_source: Some(ModelSelectionSource::RoleDefault),
            effort_clamp: None,
            availability: ModelAvailabilityStatus::Ready,
            observed_model: None,
        };
        assert_eq!(
            meta.source_summary(NaraDisplayLang::En),
            "Model: Saved draft · Effort: Role default"
        );
    }

    #[test]
    fn service_tiers_are_data_driven_reset_on_switch_and_suffix_pill() {
        let providers = parse_picker_providers(&[ProviderInfo {
            id: "acme".to_string(),
            display_name: "Acme".to_string(),
            capabilities: json!({ "reasoningEffort": true }),
            models: vec![
                json!({
                    "id": "m-ultra",
                    "label": "Acme Ultra",
                    "efforts": ["medium", "high"],
                    "defaultEffort": "medium",
                    "isDefault": true,
                    "serviceTiers": [
                        { "id": "standard", "label": "Standard" },
                        { "id": "fast", "label": "Fast Label", "description": "2x faster" },
                        { "id": "ultrafast", "label": "Turbo", "description": "Fastest" },
                        { "id": "custom_speed", "label": "Express", "description": "Custom tier" }
                    ]
                }),
                json!({
                    "id": "m-fast-only",
                    "label": "Acme Fast Only",
                    "efforts": ["medium"],
                    "serviceTiers": [
                        { "id": "fast", "label": "Fast Label" }
                    ]
                }),
                json!({
                    "id": "m-plain",
                    "label": "Acme Plain",
                    "efforts": ["medium"],
                    "serviceTiers": []
                }),
            ],
            dropped_models: None,
        }]);
        let acme = &providers[0];
        assert_eq!(acme.models[0].service_tiers.len(), 3);
        assert!(acme.models[2].service_tiers.is_empty());

        let ultra_sel = ModelSelection {
            provider: "acme".to_string(),
            model: Some("m-ultra".to_string()),
            effort: Some("high".to_string()),
            service_tier: Some("ultrafast".to_string()),
        };
        assert_eq!(
            format_picker_trigger_label_for_lang(
                &providers,
                Some(&ultra_sel),
                true,
                NaraDisplayLang::Ko
            ),
            "Acme Ultra · 높음 · 초고속"
        );
        let std_sel = ModelSelection {
            service_tier: None,
            ..ultra_sel.clone()
        };
        assert_eq!(
            format_picker_trigger_label_for_lang(
                &providers,
                Some(&std_sel),
                true,
                NaraDisplayLang::Ko
            ),
            "Acme Ultra · 높음"
        );
        let custom_sel = ModelSelection {
            service_tier: Some("custom_speed".to_string()),
            ..ultra_sel.clone()
        };
        assert_eq!(
            format_picker_trigger_label_for_lang(
                &providers,
                Some(&custom_sel),
                true,
                NaraDisplayLang::Ko
            ),
            "Acme Ultra · 높음 · Express"
        );

        let switched_to_fast_only = normalize_selection(
            &providers,
            &ModelSelection {
                provider: "acme".to_string(),
                model: Some("m-fast-only".to_string()),
                effort: Some("medium".to_string()),
                service_tier: Some("ultrafast".to_string()),
            },
            true,
        )
        .expect("normalized");
        assert_eq!(switched_to_fast_only.service_tier, None);

        let kept_on_fast_only = normalize_selection(
            &providers,
            &ModelSelection {
                provider: "acme".to_string(),
                model: Some("m-fast-only".to_string()),
                effort: Some("medium".to_string()),
                service_tier: Some("fast".to_string()),
            },
            true,
        )
        .expect("normalized");
        assert_eq!(kept_on_fast_only.service_tier.as_deref(), Some("fast"));

        let switched_to_plain = normalize_selection(
            &providers,
            &ModelSelection {
                provider: "acme".to_string(),
                model: Some("m-plain".to_string()),
                effort: Some("medium".to_string()),
                service_tier: Some("fast".to_string()),
            },
            true,
        )
        .expect("normalized");
        assert_eq!(switched_to_plain.service_tier, None);

        assert_eq!(
            format_picker_trigger_label_for_lang_with_speed(
                &providers,
                Some(&ultra_sel),
                true,
                false,
                NaraDisplayLang::Ko
            ),
            "Acme Ultra · 높음"
        );
        assert_eq!(
            format_picker_trigger_label_for_lang_with_speed(
                &providers,
                Some(&ultra_sel),
                false,
                false,
                NaraDisplayLang::En
            ),
            "Acme Ultra"
        );
        assert_eq!(
            next_service_tier_for_row_click(acme, "m-ultra", true, true, Some("fast")),
            Some("fast".to_string())
        );
        assert_eq!(
            next_service_tier_for_row_click(acme, "m-fast-only", false, true, Some("fast")),
            None
        );
        assert_eq!(
            next_service_tier_for_row_click(acme, "m-ultra", true, false, Some("fast")),
            None
        );

        let partial = DroppedModelsSummary {
            count: 1,
            reasons: vec!["legacy".to_string()],
            items: Vec::new(),
        };
        assert_eq!(
            format_dropped_models_notice_with_scope(&partial, false, NaraDisplayLang::Ko)
                .as_deref(),
            Some("모델 1개가 목록에서 빠졌어요 (legacy)")
        );
        assert_eq!(
            format_dropped_models_notice_with_scope(&partial, true, NaraDisplayLang::Ko).as_deref(),
            Some("서버가 보낸 모델 1개가 모두 목록에서 빠졌어요 (legacy)")
        );
        let no_reason = DroppedModelsSummary {
            count: 2,
            reasons: Vec::new(),
            items: Vec::new(),
        };
        assert_eq!(
            format_dropped_models_notice_with_scope(&no_reason, true, NaraDisplayLang::Ko)
                .as_deref(),
            Some("서버가 보낸 모델 2개가 모두 목록에서 빠졌어요 (사유를 받지 못했어요)")
        );
    }
}
