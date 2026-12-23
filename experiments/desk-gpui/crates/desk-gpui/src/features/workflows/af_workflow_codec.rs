use std::collections::HashMap;

use desk_protocol::{
    AfCompositionFinding, AfOperationResult, AfStartRefusalDiagnostic, ProviderRegistry,
};

use crate::model_picker::{PickerModelOption, PickerProvider, effort_label_ko};

pub const ACTIVE_RUN_IMMUTABILITY_NOTICE_KO: &str = "변경한 흐름은 다음 작업부터 적용됩니다.";
pub const MODEL_PRIORITY_SUMMARY_KO: &str =
    "이번 실행 선택 > 이 흐름의 기본 모델 > 프로젝트·호스트 기본값 > 프로필 리뷰어 설정 우선";
pub const BUILTIN_APPROVAL_LOCK_NOTICE_KO: &str =
    "조사 보고서 확인과 사람 승인 단계는 내장 흐름 전용입니다.";
pub const YAML_INVALID_FORM_LOCK_KO: &str =
    "YAML 원문에 문법 오류가 있어 단계 구성으로 덮어쓰지 않았습니다. 원문을 먼저 고쳐 주세요.";
pub const DEFAULT_REVIEW_MIN_APPROVALS: u32 = 2;

pub fn af_provider_scope_hint_ko(registry: &ProviderRegistry) -> String {
    let names: Vec<String> = registry
        .descriptors()
        .iter()
        .map(|d| registry.display_name(&d.id))
        .collect();
    if names.is_empty() {
        "워크플로우 기본 모델과 단계별 개별 모델을 선택할 수 있습니다. 단계별 설정이 워크플로우 기본값보다 우선합니다."
            .to_string()
    } else {
        format!(
            "워크플로우 기본 모델과 단계별 개별 모델({} 포함)을 선택할 수 있습니다. 단계별 설정이 워크플로우 기본값보다 우선합니다.",
            names.join("·")
        )
    }
}

pub fn normalize_af_provider_id(registry: &ProviderRegistry, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("auto")
        || trimmed.eq_ignore_ascii_case("default")
    {
        return None;
    }
    if let Some(canonical) = registry.canonical_id(trimmed) {
        return Some(canonical.to_string());
    }
    Some(trimmed.to_ascii_lowercase())
}

pub fn af_provider_display_name(
    registry: &ProviderRegistry,
    provider_id: &str,
    providers: &[PickerProvider],
) -> String {
    let target = normalize_af_provider_id(registry, provider_id);
    if let Some(found) = providers.iter().find(|p| {
        p.id.eq_ignore_ascii_case(provider_id.trim())
            || (target.is_some() && normalize_af_provider_id(registry, &p.id) == target)
    }) && !found.display_name.trim().is_empty()
    {
        return found.display_name.clone();
    }
    registry.display_name(provider_id)
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct AfStepModelOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl AfStepModelOverride {
    pub fn normalized_with_registry(self, registry: &ProviderRegistry) -> Self {
        let provider = self
            .provider
            .as_deref()
            .and_then(|p| normalize_af_provider_id(registry, p));
        let model = self
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
            .map(str::to_string);
        let effort = if model.is_some() {
            self.effort
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        } else {
            None
        };
        Self {
            provider,
            model,
            effort,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.provider.is_none() && self.model.is_none() && self.effort.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct AfWorkflowModelDefault {
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub steps: HashMap<String, AfStepModelOverride>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EffectiveStepModel {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub inherited: bool,
}

pub fn resolve_effective_step_model_with_registry(
    registry: &ProviderRegistry,
    workflow_default: Option<&AfWorkflowModelDefault>,
    step_id: &str,
) -> EffectiveStepModel {
    let wf_norm = workflow_default
        .cloned()
        .map(|d| d.normalized_with_registry(registry));
    let clean_step = step_id.trim();
    let step_ov = wf_norm
        .as_ref()
        .and_then(|d| d.steps.get(clean_step))
        .filter(|ov| !ov.is_empty());

    let Some(ov) = step_ov else {
        return EffectiveStepModel {
            provider: wf_norm.as_ref().and_then(|d| d.provider.clone()),
            model: wf_norm.as_ref().and_then(|d| d.model.clone()),
            effort: wf_norm.as_ref().and_then(|d| d.effort.clone()),
            inherited: true,
        };
    };

    if let Some(step_provider) = ov.provider.clone() {
        let same_provider = wf_norm
            .as_ref()
            .and_then(|d| d.provider.as_deref())
            .is_some_and(|p| p == step_provider);
        let model = ov.model.clone().or_else(|| {
            if same_provider {
                wf_norm.as_ref().and_then(|d| d.model.clone())
            } else {
                None
            }
        });
        let effort = ov.effort.clone().or_else(|| {
            if same_provider && ov.model.is_none() {
                wf_norm.as_ref().and_then(|d| d.effort.clone())
            } else {
                None
            }
        });
        return EffectiveStepModel {
            provider: Some(step_provider),
            model,
            effort,
            inherited: false,
        };
    }

    if let Some(step_model) = ov.model.clone() {
        return EffectiveStepModel {
            provider: wf_norm.as_ref().and_then(|d| d.provider.clone()),
            model: Some(step_model),
            effort: ov
                .effort
                .clone()
                .or_else(|| wf_norm.as_ref().and_then(|d| d.effort.clone())),
            inherited: false,
        };
    }

    EffectiveStepModel {
        provider: wf_norm.as_ref().and_then(|d| d.provider.clone()),
        model: wf_norm.as_ref().and_then(|d| d.model.clone()),
        effort: ov
            .effort
            .clone()
            .or_else(|| wf_norm.as_ref().and_then(|d| d.effort.clone())),
        inherited: false,
    }
}

fn resolve_af_model_display_label(
    registry: &ProviderRegistry,
    model_id: &str,
    provider_id: Option<&str>,
    providers: &[PickerProvider],
) -> String {
    let target = model_id.trim();
    let norm_prov = provider_id.and_then(|p| normalize_af_provider_id(registry, p));
    for prov in providers {
        if let Some(ref np) = norm_prov
            && normalize_af_provider_id(registry, &prov.id).as_deref() != Some(np.as_str())
        {
            continue;
        }
        if let Some(matched) = prov
            .models
            .iter()
            .find(|m| m.id == target || m.resolved_id.as_deref() == Some(target))
        {
            return matched.label.clone();
        }
    }
    match target {
        "opus" => "Opus".to_string(),
        "sonnet" => "Sonnet".to_string(),
        "haiku" => "Haiku".to_string(),
        other => other.to_string(),
    }
}

impl AfWorkflowModelDefault {
    pub fn normalized_with_registry(self, registry: &ProviderRegistry) -> Self {
        let provider = self
            .provider
            .as_deref()
            .and_then(|p| normalize_af_provider_id(registry, p));
        let model = self
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
            .map(str::to_string);
        let effort = if model.is_some() {
            self.effort
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        } else {
            None
        };
        let mut steps = HashMap::new();
        for (raw_step, raw_ov) in self.steps {
            let clean_step = raw_step.trim().to_string();
            if clean_step.is_empty() {
                continue;
            }
            let norm_ov = raw_ov.normalized_with_registry(registry);
            if !norm_ov.is_empty() {
                steps.insert(clean_step, norm_ov);
            }
        }
        Self {
            provider,
            model,
            effort,
            steps,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.provider.is_none()
            && self.model.is_none()
            && self.effort.is_none()
            && self.steps.is_empty()
    }

    pub fn badge_label_with_providers_ko(
        &self,
        registry: &ProviderRegistry,
        providers: &[PickerProvider],
    ) -> Option<String> {
        let norm = self.clone().normalized_with_registry(registry);
        if norm.is_empty() {
            return None;
        }
        let provider_label = norm
            .provider
            .as_deref()
            .map(|p| af_provider_display_name(registry, p, providers));
        let model_label = norm.model.as_deref().map(|m| {
            resolve_af_model_display_label(registry, m, norm.provider.as_deref(), providers)
        });
        match (provider_label, model_label) {
            (Some(p), Some(m)) => Some(format!("{p} · {m}")),
            (Some(p), None) => Some(p),
            (None, Some(m)) => Some(m),
            (None, None) => {
                (!norm.steps.is_empty()).then(|| format!("{}개 단계 개별 모델", norm.steps.len()))
            }
        }
    }

    pub fn summary_label_with_providers_ko(
        &self,
        registry: &ProviderRegistry,
        providers: &[PickerProvider],
    ) -> Option<String> {
        let norm = self.clone().normalized_with_registry(registry);
        let base = norm.badge_label_with_providers_ko(registry, providers)?;
        if norm.provider.is_none() && norm.model.is_none() {
            return Some(base);
        }
        let with_effort = if let Some(eff) = norm
            .effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            format!("{base} · {}", effort_label_ko(eff))
        } else {
            base
        };
        if norm.steps.is_empty() {
            Some(with_effort)
        } else {
            Some(format!("{with_effort} (+{}단계)", norm.steps.len()))
        }
    }
}

pub fn normalize_workflow_default_key(selector_or_id: &str) -> String {
    let trimmed = selector_or_id.trim();
    let without_prefix = trimmed
        .strip_prefix("./.agent-flow/compositions/")
        .or_else(|| trimmed.strip_prefix(".agent-flow/compositions/"))
        .unwrap_or(trimmed);
    let without_suffix = if without_prefix.len() >= 5
        && without_prefix[without_prefix.len() - 5..].eq_ignore_ascii_case(".yaml")
    {
        &without_prefix[..without_prefix.len() - 5]
    } else {
        without_prefix
    };
    without_suffix.trim().to_string()
}

pub fn parse_workflow_defaults_from_settings(
    registry: &ProviderRegistry,
    settings: &serde_json::Value,
) -> HashMap<String, AfWorkflowModelDefault> {
    let mut out = HashMap::new();
    let Some(map) = settings
        .get("af")
        .and_then(|af| af.get("workflowDefaults"))
        .and_then(|wd| wd.as_object())
    else {
        return out;
    };
    for (raw_key, raw_val) in map {
        let key = normalize_workflow_default_key(raw_key);
        if key.is_empty() {
            continue;
        }
        if let Ok(parsed) = serde_json::from_value::<AfWorkflowModelDefault>(raw_val.clone()) {
            let norm = parsed.normalized_with_registry(registry);
            if !norm.is_empty() {
                out.insert(key, norm);
            }
        }
    }
    out
}

pub fn lookup_workflow_default<'a>(
    defaults: &'a HashMap<String, AfWorkflowModelDefault>,
    selector_or_id: &str,
) -> Option<&'a AfWorkflowModelDefault> {
    let key = normalize_workflow_default_key(selector_or_id);
    if key.is_empty() {
        return None;
    }
    if let Some(exact) = defaults.get(&key) {
        return Some(exact);
    }
    defaults
        .iter()
        .find(|(k, _)| normalize_workflow_default_key(k) == key)
        .map(|(_, v)| v)
}

fn workflow_default_patch_entry(
    registry: &ProviderRegistry,
    default: Option<&AfWorkflowModelDefault>,
) -> serde_json::Value {
    match default
        .cloned()
        .map(|d| d.normalized_with_registry(registry))
    {
        Some(norm) if !norm.is_empty() => {
            let mut obj = serde_json::Map::new();
            obj.insert("provider".to_string(), serde_json::json!(norm.provider));
            obj.insert("model".to_string(), serde_json::json!(norm.model));
            obj.insert("effort".to_string(), serde_json::json!(norm.effort));
            if !norm.steps.is_empty() {
                obj.insert("steps".to_string(), serde_json::json!(norm.steps));
            }
            serde_json::Value::Object(obj)
        }
        _ => serde_json::Value::Null,
    }
}

pub fn build_workflow_default_settings_patch_with_registry(
    registry: &ProviderRegistry,
    selector_or_id: &str,
    default: Option<&AfWorkflowModelDefault>,
) -> serde_json::Value {
    let key = normalize_workflow_default_key(selector_or_id);
    let entry_val = workflow_default_patch_entry(registry, default);
    serde_json::json!({
        "af": {
            "workflowDefaults": {
                key: entry_val,
            }
        }
    })
}

pub fn build_bulk_workflow_defaults_settings_patch(
    registry: &ProviderRegistry,
    keys: &[String],
    default: Option<&AfWorkflowModelDefault>,
) -> serde_json::Value {
    let entry_val = workflow_default_patch_entry(registry, default);
    let mut map = serde_json::Map::new();
    for raw_key in keys {
        let key = normalize_workflow_default_key(raw_key);
        if !key.is_empty() {
            map.insert(key, entry_val.clone());
        }
    }
    serde_json::json!({
        "af": {
            "workflowDefaults": serde_json::Value::Object(map),
        }
    })
}

pub fn resolve_af_models_for_provider(
    registry: &ProviderRegistry,
    providers: &[PickerProvider],
    provider_id: &str,
) -> Vec<PickerModelOption> {
    let target_norm = normalize_af_provider_id(registry, provider_id);
    if let Some(found) = providers.iter().find(|p| {
        p.id.eq_ignore_ascii_case(provider_id.trim())
            || (target_norm.is_some() && normalize_af_provider_id(registry, &p.id) == target_norm)
    }) {
        return found
            .models
            .iter()
            .filter(|m| !m.id.trim().eq_ignore_ascii_case("default"))
            .cloned()
            .collect();
    }
    Vec::new()
}

pub fn available_af_efforts_for_model(
    registry: &ProviderRegistry,
    providers: &[PickerProvider],
    provider_id: &str,
    model_id: Option<&str>,
) -> Vec<String> {
    let Some(target) = model_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let models = resolve_af_models_for_provider(registry, providers, provider_id);
    models
        .iter()
        .find(|m| m.id == target || m.resolved_id.as_deref() == Some(target))
        .map(|m| m.efforts.clone())
        .unwrap_or_default()
}

pub fn clamp_af_effort_for_model(
    registry: &ProviderRegistry,
    providers: &[PickerProvider],
    provider_id: &str,
    model_id: Option<&str>,
    requested_effort: Option<&str>,
    allow_effort_max: bool,
) -> Option<String> {
    let target = model_id.map(str::trim).filter(|s| !s.is_empty())?;
    let req = requested_effort.map(str::trim).filter(|s| !s.is_empty())?;
    let models = resolve_af_models_for_provider(registry, providers, provider_id);
    let Some(matched) = models
        .iter()
        .find(|m| m.id == target || m.resolved_id.as_deref() == Some(target))
    else {
        return Some(req.to_string());
    };
    if matched.efforts.is_empty() {
        return None;
    }
    if matched.efforts.iter().any(|e| e == req) {
        return Some(req.to_string());
    }
    let selectable = |e: &str| allow_effort_max || e != "max";
    if let Some(def) = matched.default_effort.as_deref()
        && selectable(def)
        && matched.efforts.iter().any(|e| e == def)
    {
        return Some(def.to_string());
    }
    if matched.efforts.iter().any(|e| e == "medium") {
        return Some("medium".to_string());
    }
    matched.efforts.iter().find(|e| selectable(e)).cloned()
}

pub const BUILTIN_TEMPLATE_CORE_STAGE1: &str = r#"id: core-stage1
version: 1
kind: graph
description: stage-1 run — spec, one-task plan, the bound session's work, controller verify, two reviewers, spec check, done
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: work}
  work:       {exited: verify}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
"#;

pub const BUILTIN_TEMPLATE_BUGFIX: &str = r#"id: bugfix
version: 1
kind: graph
description: bug-fix run — spec, one-task plan with its reproduction test, work, controller RED/GREEN check, verify, two reviewers, spec check, done
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}
  test_first: {kind: test_first, phase: verifying}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: work}
  work:       {exited: test_first}
  test_first: {green: verify, missing: work}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
"#;

pub const BUILTIN_TEMPLATE_REFACTOR: &str = r#"id: refactor
version: 1
kind: graph
description: refactoring run — spec, one-task plan, work, controller contract check, verify, two reviewers, spec check, done
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: policy.review_rounds_max}
  contract:   {kind: contract, phase: verifying}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: work}
  work:       {exited: contract}
  contract:   {held: verify, broken: work, base_red: '@blocked'}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
"#;

pub fn fallback_builtin_template_yaml(id: &str) -> Option<&'static str> {
    match id {
        "core-stage1" => Some(BUILTIN_TEMPLATE_CORE_STAGE1),
        "bugfix" => Some(BUILTIN_TEMPLATE_BUGFIX),
        "refactor" => Some(BUILTIN_TEMPLATE_REFACTOR),
        _ => None,
    }
}

pub fn builtin_flow_label_ko(id: &str) -> String {
    match id {
        "core-stage1" => "기본 개발 흐름".to_string(),
        "bugfix" => "버그 수정".to_string(),
        "refactor" => "리팩터링".to_string(),
        "figure-out" => "조사 보고서".to_string(),
        "doc-stage1" => "문서 작성".to_string(),
        "parallel" => "병렬 작업".to_string(),
        "orchestrate" => "복합 오케스트레이션".to_string(),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfStageKind {
    Spec,
    Plan,
    AgentStep,
    TestFirst,
    Contract,
    Verify,
    Review,
    SpecCheck,
    Done,
    CiWatch,
    Exec,
    Subgraph,
    BuiltinOnly(String),
}

impl AfStageKind {
    pub const CUSTOM_STAGE1_ALL: [Self; 9] = [
        Self::Spec,
        Self::Plan,
        Self::AgentStep,
        Self::TestFirst,
        Self::Contract,
        Self::Verify,
        Self::Review,
        Self::SpecCheck,
        Self::Done,
    ];

    pub fn from_wire(raw: &str) -> Self {
        match raw.trim() {
            "spec" => Self::Spec,
            "plan" => Self::Plan,
            "agent_step" => Self::AgentStep,
            "test_first" => Self::TestFirst,
            "contract" => Self::Contract,
            "verify" => Self::Verify,
            "review" => Self::Review,
            "spec_check" => Self::SpecCheck,
            "done" => Self::Done,
            "ci_watch" => Self::CiWatch,
            "exec" => Self::Exec,
            "subgraph" => Self::Subgraph,
            other => Self::BuiltinOnly(other.to_string()),
        }
    }

    pub fn wire_name(&self) -> &str {
        match self {
            Self::Spec => "spec",
            Self::Plan => "plan",
            Self::AgentStep => "agent_step",
            Self::TestFirst => "test_first",
            Self::Contract => "contract",
            Self::Verify => "verify",
            Self::Review => "review",
            Self::SpecCheck => "spec_check",
            Self::Done => "done",
            Self::CiWatch => "ci_watch",
            Self::Exec => "exec",
            Self::Subgraph => "subgraph",
            Self::BuiltinOnly(raw) => raw.as_str(),
        }
    }

    pub fn is_reserved_core_kind(&self) -> bool {
        matches!(self, Self::CiWatch | Self::Exec | Self::Subgraph)
    }

    pub fn label_ko(&self) -> &'static str {
        match self {
            Self::Spec => "요구사항 정리",
            Self::Plan => "작업 계획",
            Self::AgentStep => "에이전트 실행",
            Self::TestFirst => "재현 테스트 확인",
            Self::Contract => "기존 테스트 계약 확인",
            Self::Verify => "자동 검증",
            Self::Review => "코드 리뷰",
            Self::SpecCheck => "요구사항 충족 확인",
            Self::Done => "완료",
            Self::CiWatch => "CI 감시 (코어 실행 미지원)",
            Self::Exec => "명령 실행 (코어 실행 미지원)",
            Self::Subgraph => "하위 흐름 (코어 실행 미지원)",
            Self::BuiltinOnly(raw) => match raw.as_str() {
                "findings" => "조사 보고서 확인 (내장 전용)",
                "approval" => "사람 승인 (내장 전용)",
                "fan_out" => "병렬 분기 (내장 전용)",
                "integrate" => "결과 통합 (내장 전용)",
                "exit" => "분기 종료 (내장 전용)",
                _ => "내장 전용 단계",
            },
        }
    }

    pub fn default_phase(&self) -> Option<&'static str> {
        match self {
            Self::Spec => Some("spec_pending"),
            Self::Plan => Some("planned"),
            Self::AgentStep => Some("executing"),
            Self::TestFirst | Self::Contract | Self::Verify | Self::Review | Self::SpecCheck => {
                Some("verifying")
            }
            Self::Done | Self::CiWatch | Self::Exec | Self::Subgraph | Self::BuiltinOnly(_) => None,
        }
    }

    pub fn outcome_specs(&self) -> &'static [(&'static str, &'static str, bool)] {
        match self {
            Self::Spec => &[("baselined", "다음 단계 (정리 완료)", false)],
            Self::Plan => &[("validated", "다음 단계 (계획 확정)", false)],
            Self::AgentStep => &[("exited", "다음 단계 (실행 종료)", false)],
            Self::TestFirst => &[
                ("green", "다음 단계 (통과)", false),
                ("missing", "다시 하기 (재현 테스트 누락)", true),
            ],
            Self::Contract => &[
                ("held", "다음 단계 (계약 유지)", false),
                ("broken", "다시 하기 (계약 깨짐)", true),
                ("base_red", "오류 시 멈춤 (기준 실패)", true),
            ],
            Self::Verify => &[
                ("green", "다음 단계 (검증 통과)", false),
                ("fail", "다시 하기 (검증 실패)", true),
                ("error", "오류 시 멈춤", true),
            ],
            Self::Review => &[
                ("approve", "다음 단계 (승인)", false),
                ("request-changes", "다시 하기 (수정 요청)", true),
            ],
            Self::SpecCheck => &[
                ("met", "다음 단계 (충족)", false),
                ("unmet", "다시 하기 (미충족)", true),
            ],
            Self::CiWatch => &[
                ("green", "통과", false),
                ("merged", "병합됨", false),
                ("skipped", "건너뜀", false),
                ("closed", "닫힘", false),
                ("error", "오류 시 멈춤", true),
                ("comments", "리뷰 코멘트 있음", true),
                ("ci-failed", "CI 실패", true),
            ],
            Self::Exec => &[
                ("ok", "성공", false),
                ("unavailable", "도구 없음", true),
                ("fail", "실패", true),
                ("error", "오류 시 멈춤", true),
            ],
            Self::Done | Self::Subgraph | Self::BuiltinOnly(_) => &[],
        }
    }

    pub fn default_node_draft(&self, id: String) -> AfV2NodeDraft {
        AfV2NodeDraft {
            id,
            kind: self.clone(),
            phase: self.default_phase().map(str::to_string),
            max_tasks: matches!(self, Self::Plan).then_some(1),
            workspace: matches!(self, Self::AgentStep).then(|| "integration".to_string()),
            prompt_ref: matches!(self, Self::AgentStep).then(|| "prompts/work.md".to_string()),
            scope: matches!(self, Self::Verify | Self::Review).then(|| "run".to_string()),
            min_approvals: matches!(self, Self::Review).then_some(DEFAULT_REVIEW_MIN_APPROVALS),
            disposition: matches!(self, Self::Done).then(|| "pr".to_string()),
            collector: matches!(self, Self::Plan | Self::AgentStep),
            rounds_max: match self {
                Self::Plan => Some(RoundsMaxValue::Policy("policy.max_plan_revs".to_string())),
                Self::AgentStep => Some(RoundsMaxValue::Count(3)),
                _ => None,
            },
            skills: Vec::new(),
            extra_fields: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoundsMaxValue {
    Count(u32),
    Policy(String),
}

impl RoundsMaxValue {
    pub fn label_ko(&self) -> String {
        match self {
            Self::Count(n) => format!("최대 {n}회"),
            Self::Policy(_) => "정책 기본값".to_string(),
        }
    }

    pub fn to_yaml_scalar(&self) -> String {
        match self {
            Self::Count(n) => n.to_string(),
            Self::Policy(key) => key.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfV2NodeDraft {
    pub id: String,
    pub kind: AfStageKind,
    pub phase: Option<String>,
    pub max_tasks: Option<u32>,
    pub workspace: Option<String>,
    pub prompt_ref: Option<String>,
    pub scope: Option<String>,
    pub min_approvals: Option<u32>,
    pub disposition: Option<String>,
    pub collector: bool,
    pub rounds_max: Option<RoundsMaxValue>,
    pub skills: Vec<String>,
    pub extra_fields: Vec<(String, String)>,
}

impl AfV2NodeDraft {
    pub fn display_kind_ko(&self) -> &'static str {
        if self.kind == AfStageKind::Done {
            match self.disposition.as_deref() {
                Some("report") => "보고서 완료",
                _ => "PR 생성 완료",
            }
        } else {
            self.kind.label_ko()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfV2RouteEntry {
    pub key: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfV2GraphDraft {
    pub header_comments: Vec<String>,
    pub id: String,
    pub version: u32,
    pub kind: String,
    pub description: Option<String>,
    pub entry: String,
    pub extra_top_lines: Vec<String>,
    pub nodes: Vec<AfV2NodeDraft>,
    pub routes: Vec<(String, Vec<AfV2RouteEntry>)>,
}

impl AfV2GraphDraft {
    pub fn routes_for(&self, node_id: &str) -> &[AfV2RouteEntry] {
        self.routes
            .iter()
            .find(|(id, _)| id == node_id)
            .map(|(_, entries)| entries.as_slice())
            .unwrap_or(&[])
    }

    pub fn set_route(&mut self, from_node: &str, key: &str, target: String) {
        if let Some((_, entries)) = self.routes.iter_mut().find(|(id, _)| id == from_node) {
            if let Some(existing) = entries.iter_mut().find(|e| e.key == key) {
                existing.target = target;
            } else {
                entries.push(AfV2RouteEntry {
                    key: key.to_string(),
                    target,
                });
            }
        } else {
            self.routes.push((
                from_node.to_string(),
                vec![AfV2RouteEntry {
                    key: key.to_string(),
                    target,
                }],
            ));
        }
    }

    pub fn ensure_default_routes_for(&mut self, node_id: &str, kind: &AfStageKind) {
        let fallback_next = self
            .nodes
            .iter()
            .position(|n| n.id == node_id)
            .and_then(|idx| self.nodes.get(idx + 1))
            .map(|n| n.id.clone())
            .unwrap_or_else(|| "done".to_string());
        let rework_target = self
            .nodes
            .iter()
            .find(|n| n.collector && n.id != node_id)
            .map(|n| n.id.clone())
            .unwrap_or_else(|| "work".to_string());

        let entries: Vec<AfV2RouteEntry> = kind
            .outcome_specs()
            .iter()
            .map(|(key, _, is_rework)| {
                let target = if matches!(*key, "error" | "base_red") {
                    "@blocked".to_string()
                } else if *is_rework {
                    rework_target.clone()
                } else {
                    fallback_next.clone()
                };
                AfV2RouteEntry {
                    key: (*key).to_string(),
                    target,
                }
            })
            .collect();

        if let Some((_, existing)) = self.routes.iter_mut().find(|(id, _)| id == node_id) {
            *existing = entries;
        } else if !entries.is_empty() {
            self.routes.push((node_id.to_string(), entries));
        }
    }

    pub fn enable_collector_for(&mut self, node_id: &str) -> bool {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            node.collector = true;
            if node.rounds_max.is_none() {
                node.rounds_max = Some(RoundsMaxValue::Count(3));
            }
            return true;
        }
        false
    }

    pub fn summarize_stages_ko(&self) -> String {
        self.nodes
            .iter()
            .map(AfV2NodeDraft::display_kind_ko)
            .collect::<Vec<_>>()
            .join(" → ")
    }
}

pub fn format_route_key_ko(key: &str) -> &'static str {
    match key {
        "baselined" => "정리 완료",
        "validated" => "계획 확정",
        "exited" => "실행 종료",
        "green" => "통과",
        "missing" => "테스트 누락",
        "held" => "계약 유지",
        "broken" => "계약 깨짐",
        "base_red" => "기준 실패",
        "fail" => "실패",
        "error" => "오류",
        "approve" => "승인",
        "request-changes" => "수정 요청",
        "met" => "충족",
        "unmet" => "미충족",
        "bound" => "보고서 확정",
        "unbound" => "보고서 보완",
        "skipped" => "건너뜀",
        "reject" => "반려",
        _ => "다음",
    }
}

pub fn format_route_target_ko(target: &str) -> String {
    if target == "@blocked" {
        "멈춤".to_string()
    } else {
        target.to_string()
    }
}

pub fn format_finding_summary_ko(finding: &AfCompositionFinding) -> String {
    let path = finding.path.as_deref().unwrap_or("");
    match finding.code.trim() {
        "V01" => "이 작업 흐름 형식에 맞지 않는 항목이 있습니다. 필수 항목과 단계 이름을 확인해 주세요."
            .to_string(),
        "V02" => "알 수 없는 단계 종류가 포함되어 있습니다. 지원 목록에서 단계를 선택해 주세요."
            .to_string(),
        "V03" => "연결할 수 없는 결과 조건이 있습니다. 해당 단계가 내보내는 결과만 연결해 주세요."
            .to_string(),
        "V04" => "처리되지 않았거나 중복된 결과 분기가 있습니다. 모든 결과에 다음 단계를 하나씩 연결해 주세요."
            .to_string(),
        "V05" => "시작에서 닿지 않거나 완료까지 이어지지 않는 단계가 있습니다. 끊어진 연결을 이어 주세요."
            .to_string(),
        "V06" => "시작 단계 또는 완료 단계 구성이 올바르지 않습니다. 완료 단계는 정확히 하나여야 하며 이후 연결이 없어야 합니다."
            .to_string(),
        "V07" => "끝나지 않는 순환 경로가 있습니다. 되돌아갈 단계를 반복 허용 단계로 지정하거나 다음 단계를 수정해 주세요."
            .to_string(),
        "V08" => "앞 단계에서 만들어져야 할 산출물이 빠진 경로가 있습니다. 단계 순서를 확인해 주세요."
            .to_string(),
        "V09" | "V09'" | "V09′" => "완료 전에 반드시 자동 검증을 거쳐야 하며, 마지막 검증 이후 코드를 다시 수정할 수 없습니다."
            .to_string(),
        "V10" | "V10r" => "코드 변경 완료 전 자동 검증·최소 2인 코드 리뷰·요구사항 확인을 모두 거쳐야 합니다."
            .to_string(),
        "V11" => "사람 승인 단계의 승인자·차단 조건 또는 대상 보고서 설정이 올바르지 않습니다."
            .to_string(),
        "V12" => "이 프로젝트 엔진에서는 아직 사용할 수 없는 단계가 포함되어 있습니다. 지원되는 기본 단계로 바꾸거나 내장 흐름을 사용해 주세요."
            .to_string(),
        "V14" => {
            if path.contains("max_node_invocations") {
                "전체 실행 횟수 상한이 허용 범위를 벗어났습니다. 반복 설정을 줄여 주세요."
                    .to_string()
            } else {
                "반복 횟수 상한이 허용 범위(1~10회)를 벗어났거나 반복 허용 설정과 맞지 않습니다."
                    .to_string()
            }
        }
        "V21" => {
            if path.contains("prompt_ref") {
                "안내 문서 경로 형식이 올바르지 않습니다. 저장소 내부 상대 경로를 확인해 주세요."
                    .to_string()
            } else {
                "예약된 이름이나 필수 요구사항·계획 단계 배치 규칙을 어겼습니다.".to_string()
            }
        }
        "V25" | "V26" => "단계에 연결한 스킬 설정을 확인해 주세요.".to_string(),
        _ => "작업 흐름 정의에 오류가 있습니다. 단계 구성과 연결을 확인해 주세요.".to_string(),
    }
}

pub fn format_finding_diagnostic_line(finding: &AfCompositionFinding) -> String {
    let mut parts = vec![finding.code.clone()];
    if let Some(path) = &finding.path
        && !path.trim().is_empty()
    {
        parts.push(format!("path={path}"));
    }
    if let Some(cycle) = &finding.cycle
        && !cycle.is_empty()
    {
        parts.push(format!("cycle={}", cycle.join(" -> ")));
    }
    parts.push(finding.message.clone());
    parts.join(" | ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRefusalActionKind {
    EditWorkflow,
    InstallKit,
    OpenTasksPr,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartRefusalBannerKo {
    pub summary_ko: String,
    pub action_label_ko: Option<&'static str>,
    pub action_kind: StartRefusalActionKind,
    pub finding_summaries_ko: Vec<String>,
    pub raw_detail: String,
}

pub fn format_start_refusal_ko(
    diagnostic: &AfStartRefusalDiagnostic,
    stderr: &str,
) -> StartRefusalBannerKo {
    let mut raw_lines = vec![format!(
        "code={} exitCode={} message={}",
        diagnostic.code(),
        diagnostic.exit_code(),
        diagnostic.message()
    )];
    for finding in diagnostic.findings() {
        raw_lines.push(format_finding_diagnostic_line(finding));
    }
    let trimmed_err = stderr.trim();
    if !trimmed_err.is_empty() {
        raw_lines.push(format!("stderr={trimmed_err}"));
    }
    let raw_detail = raw_lines.join("\n");

    match diagnostic {
        AfStartRefusalDiagnostic::CompositionInvalid { errors, .. } => {
            let mut finding_summaries_ko = Vec::new();
            if let Some(list) = errors {
                for item in list.iter().take(4) {
                    let msg = format_finding_summary_ko(item);
                    if !finding_summaries_ko.contains(&msg) {
                        finding_summaries_ko.push(msg);
                    }
                }
            }
            StartRefusalBannerKo {
                summary_ko: "작업 흐름 정의에 오류가 있어 시작하지 않았습니다. 변경된 기록은 없습니다."
                    .to_string(),
                action_label_ko: Some("작업 흐름 편집"),
                action_kind: StartRefusalActionKind::EditWorkflow,
                finding_summaries_ko,
                raw_detail,
            }
        }
        AfStartRefusalDiagnostic::KitTooOld { .. } => StartRefusalBannerKo {
            summary_ko: "이 프로젝트의 작업 엔진이 구버전이라 사용자 정의 작업 흐름을 실행할 수 없습니다. 프로젝트 엔진을 업데이트해 주세요."
                .to_string(),
            action_label_ko: Some("프로젝트 엔진 업데이트"),
            action_kind: StartRefusalActionKind::InstallKit,
            finding_summaries_ko: Vec::new(),
            raw_detail,
        },
        AfStartRefusalDiagnostic::KitUpgradeBlocked { .. } => StartRefusalBannerKo {
            summary_ko: "진행 중인 작업이 있어 프로젝트 엔진을 지금 업데이트할 수 없습니다. 실행 중인 작업을 마치거나 작업 끝내기 후 다시 시도해 주세요."
                .to_string(),
            action_label_ko: Some("작업 · PR 보기"),
            action_kind: StartRefusalActionKind::OpenTasksPr,
            finding_summaries_ko: Vec::new(),
            raw_detail,
        },
    }
}

fn explain_start_refusal_ko(stdout: &str) -> Option<String> {
    let report = stdout
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|report| report["refused"].is_string())?;
    let text = match report["refused"].as_str()? {
        "composition_conflicts_team_pin" => {
            let pin = &report["team_pin"];
            if pin["routable"] == false {
                "팀이 정해 둔 흐름 파일은 아직 실행할 수 없습니다. .agent-flow/team.yaml의 composition을 바꾸거나 지워 주세요."
            } else if let Some(label) = pin["label"].as_str() {
                return Some(format!(
                    "이 프로젝트는 팀이 {label} 흐름을 쓰도록 정해 두었습니다. 그 흐름을 고르거나 .agent-flow/team.yaml의 composition을 바꿔 주세요."
                ));
            } else {
                "이 프로젝트는 팀이 쓸 흐름을 정해 두었습니다. .agent-flow/team.yaml의 composition을 확인해 주세요."
            }
        }
        "managed_required" => {
            "이 작업 흐름은 관리 모드로만 시작할 수 있습니다. 관리 모드를 쓸 수 없으면 다른 흐름을 골라 주세요."
        }
        "unknown_composition" => "고른 작업 흐름을 찾지 못했습니다. 작업 흐름을 다시 골라 주세요.",
        "dirty_leader" => {
            "프로젝트에 커밋하지 않은 변경이 있어 시작하지 않았습니다. 커밋한 뒤 다시 시작해 주세요."
        }
        "detached_head" => {
            "프로젝트가 브랜치를 쓰고 있지 않습니다. 브랜치로 바꾼 뒤 다시 시작해 주세요."
        }
        "on_hold" => "작업이 멈춰 있어 새로 시작할 수 없습니다. 멈춤을 푼 뒤 다시 시작해 주세요.",
        "at_capacity" => {
            "동시에 실행할 수 있는 작업 수를 모두 쓰고 있습니다. 실행 중인 작업이 끝난 뒤 다시 시작해 주세요."
        }
        _ => return None,
    };
    Some(text.to_string())
}

pub fn format_unfinished_start_ko(op: &AfOperationResult) -> StartRefusalBannerKo {
    let stderr = op.stderr.trim();
    let stdout = op.stdout.trim();
    let mut raw_lines = vec![format!("exitCode={} timedOut={}", op.code, op.timed_out)];
    if !stderr.is_empty() {
        raw_lines.push(format!("stderr={stderr}"));
    }
    if !stdout.is_empty() {
        raw_lines.push(format!("stdout={stdout}"));
    }
    let known = if op.timed_out {
        Some("작업이 시작됐는지 확인하지 못했습니다. 작업 목록을 먼저 확인해 주세요.".to_string())
    } else {
        explain_start_refusal_ko(stdout)
    };
    let finding_summaries_ko = match (&known, stderr, stdout) {
        (Some(_), _, _) => Vec::new(),
        (None, "", "") => vec![format!("종료 코드 {}", op.code)],
        (None, "", reason) | (None, reason, _) => vec![reason.to_string()],
    };
    StartRefusalBannerKo {
        summary_ko: known.unwrap_or_else(|| "작업을 시작하지 못했습니다.".to_string()),
        action_label_ko: None,
        action_kind: StartRefusalActionKind::None,
        finding_summaries_ko,
        raw_detail: raw_lines.join("\n"),
    }
}

pub fn clone_template_yaml_with_id(raw: &str, new_id: &str) -> String {
    let mut replaced = false;
    let mut lines: Vec<String> = Vec::new();
    for line in raw.lines() {
        if !replaced && line.starts_with("id:") {
            lines.push(format!("id: {}", format_yaml_scalar(new_id)));
            replaced = true;
        } else {
            lines.push(line.to_string());
        }
    }
    if !replaced {
        lines.insert(0, format!("id: {}", format_yaml_scalar(new_id)));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

pub fn stage1_has_reserved_core_kind(draft: &AfV2GraphDraft) -> bool {
    draft.nodes.iter().any(|n| n.kind.is_reserved_core_kind())
}

pub fn finding_blocks_custom_start(code: &str) -> bool {
    code.trim().eq_ignore_ascii_case("V12")
}

pub fn parse_v2_composition_yaml(raw: &str) -> Result<AfV2GraphDraft, String> {
    if raw.trim().is_empty() {
        return Err("YAML 내용이 비어 있습니다.".to_string());
    }

    let mut header_comments = Vec::new();
    let mut seen_non_comment = false;
    let mut id: Option<String> = None;
    let mut version: u32 = 1;
    let mut kind = "graph".to_string();
    let mut description: Option<String> = None;
    let mut entry: Option<String> = None;
    let mut extra_top_lines = Vec::new();
    let mut nodes: Vec<AfV2NodeDraft> = Vec::new();
    let mut routes: Vec<(String, Vec<AfV2RouteEntry>)> = Vec::new();

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Top,
        Nodes,
        Routes,
        Edges,
        ExtraBlock,
    }

    let mut section = Section::Top;
    let mut current_node_idx: Option<usize> = None;
    let mut current_route_node: Option<String> = None;
    let mut current_edge_from: Option<String> = None;
    let mut current_edge_key: Option<String> = None;
    let mut current_edge_to: Option<String> = None;

    let flush_edge = |routes: &mut Vec<(String, Vec<AfV2RouteEntry>)>,
                      from: &mut Option<String>,
                      key: &mut Option<String>,
                      to: &mut Option<String>| {
        if let (Some(f), Some(k), Some(t)) = (from.take(), key.take(), to.take()) {
            push_route_entry(routes, &f, k, t);
        }
    };

    for (line_no, raw_line) in raw.lines().enumerate() {
        let indent = raw_line.bytes().take_while(|b| *b == b' ').count();
        if raw_line.starts_with('\t') {
            return Err(format!(
                "{}번째 줄에 탭 문자가 포함되어 있습니다.",
                line_no + 1
            ));
        }
        let stripped = strip_yaml_comment(raw_line);
        let trimmed = stripped.trim();

        if trimmed.is_empty() {
            let raw_trimmed = raw_line.trim();
            if !seen_non_comment && raw_trimmed.starts_with('#') {
                header_comments.push(raw_line.to_string());
            } else if section == Section::ExtraBlock && indent > 0 {
                extra_top_lines.push(raw_line.to_string());
            }
            continue;
        }
        seen_non_comment = true;

        if indent == 0 {
            flush_edge(
                &mut routes,
                &mut current_edge_from,
                &mut current_edge_key,
                &mut current_edge_to,
            );
            current_node_idx = None;
            current_route_node = None;

            let (k, v) = split_yaml_kv(trimmed)
                .ok_or_else(|| format!("{}번째 줄의 형식이 올바르지 않습니다.", line_no + 1))?;
            match k {
                "id" => {
                    id = Some(unquote_yaml_scalar(v)?);
                    section = Section::Top;
                }
                "version" => {
                    let scalar = unquote_yaml_scalar(v)?;
                    version = scalar.parse::<u32>().map_err(|_| {
                        format!("{}번째 줄의 버전 값이 숫자가 아닙니다.", line_no + 1)
                    })?;
                    section = Section::Top;
                }
                "kind" => {
                    kind = unquote_yaml_scalar(v)?;
                    section = Section::Top;
                }
                "description" => {
                    description = Some(unquote_yaml_scalar(v)?);
                    section = Section::Top;
                }
                "entry" => {
                    entry = Some(unquote_yaml_scalar(v)?);
                    section = Section::Top;
                }
                "nodes" => {
                    if !v.is_empty() {
                        return Err(format!(
                            "{}번째 줄의 단계 목록은 다음 줄에 들여써서 작성해 주세요.",
                            line_no + 1
                        ));
                    }
                    section = Section::Nodes;
                }
                "routes" => {
                    if !v.is_empty() {
                        return Err(format!(
                            "{}번째 줄의 연결 목록은 다음 줄에 들여써서 작성해 주세요.",
                            line_no + 1
                        ));
                    }
                    section = Section::Routes;
                }
                "edges" => {
                    if !v.is_empty() {
                        return Err(format!(
                            "{}번째 줄의 연결 목록은 다음 줄에 들여써서 작성해 주세요.",
                            line_no + 1
                        ));
                    }
                    section = Section::Edges;
                }
                _ => {
                    extra_top_lines.push(raw_line.to_string());
                    section = if v.is_empty() {
                        Section::ExtraBlock
                    } else {
                        Section::Top
                    };
                }
            }
            continue;
        }

        match section {
            Section::ExtraBlock => {
                extra_top_lines.push(raw_line.to_string());
            }
            Section::Top => {
                return Err(format!(
                    "{}번째 줄의 들여쓰기 위치가 올바르지 않습니다.",
                    line_no + 1
                ));
            }
            Section::Nodes => {
                if indent <= 2 {
                    let (node_id, val) = split_yaml_kv(trimmed).ok_or_else(|| {
                        format!(
                            "{}번째 줄의 단계 정의 형식이 올바르지 않습니다.",
                            line_no + 1
                        )
                    })?;
                    let node_id = unquote_yaml_scalar(node_id)?;
                    if val.starts_with('{') {
                        let pairs = parse_flow_map(val, line_no + 1)?;
                        let node = build_node_from_pairs(node_id, &pairs, line_no + 1)?;
                        nodes.push(node);
                        current_node_idx = Some(nodes.len() - 1);
                    } else if val.is_empty() {
                        nodes.push(AfV2NodeDraft {
                            id: node_id,
                            kind: AfStageKind::AgentStep,
                            phase: None,
                            max_tasks: None,
                            workspace: None,
                            prompt_ref: None,
                            scope: None,
                            min_approvals: None,
                            disposition: None,
                            collector: false,
                            rounds_max: None,
                            skills: Vec::new(),
                            extra_fields: Vec::new(),
                        });
                        current_node_idx = Some(nodes.len() - 1);
                    } else {
                        return Err(format!(
                            "{}번째 줄의 단계 속성 형식이 올바르지 않습니다.",
                            line_no + 1
                        ));
                    }
                } else {
                    let idx = current_node_idx.ok_or_else(|| {
                        format!("{}번째 줄의 단계 속성에 상위 단계가 없습니다.", line_no + 1)
                    })?;
                    let (fk, fv) = split_yaml_kv(trimmed).ok_or_else(|| {
                        format!(
                            "{}번째 줄의 단계 속성 형식이 올바르지 않습니다.",
                            line_no + 1
                        )
                    })?;
                    apply_node_field(&mut nodes[idx], fk, fv, line_no + 1)?;
                }
            }
            Section::Routes => {
                if indent <= 2 {
                    let (from_id, val) = split_yaml_kv(trimmed).ok_or_else(|| {
                        format!(
                            "{}번째 줄의 연결 정의 형식이 올바르지 않습니다.",
                            line_no + 1
                        )
                    })?;
                    let from_id = unquote_yaml_scalar(from_id)?;
                    if val.starts_with('{') {
                        let pairs = parse_flow_map(val, line_no + 1)?;
                        let mut entries = Vec::new();
                        for (rk, rv) in pairs {
                            entries.push(AfV2RouteEntry {
                                key: rk,
                                target: unquote_yaml_scalar(&rv)?,
                            });
                        }
                        routes.push((from_id, entries));
                        current_route_node = None;
                    } else if val.is_empty() {
                        current_route_node = Some(from_id);
                    } else {
                        return Err(format!(
                            "{}번째 줄의 연결 값이 올바르지 않습니다.",
                            line_no + 1
                        ));
                    }
                } else {
                    let from_id = current_route_node.clone().ok_or_else(|| {
                        format!("{}번째 줄의 연결 항목에 출발 단계가 없습니다.", line_no + 1)
                    })?;
                    let (rk, rv) = split_yaml_kv(trimmed).ok_or_else(|| {
                        format!(
                            "{}번째 줄의 연결 항목 형식이 올바르지 않습니다.",
                            line_no + 1
                        )
                    })?;
                    push_route_entry(
                        &mut routes,
                        &from_id,
                        unquote_yaml_scalar(rk)?,
                        unquote_yaml_scalar(rv)?,
                    );
                }
            }
            Section::Edges => {
                if let Some(rest) = trimmed.strip_prefix('-') {
                    flush_edge(
                        &mut routes,
                        &mut current_edge_from,
                        &mut current_edge_key,
                        &mut current_edge_to,
                    );
                    let rest = rest.trim();
                    if rest.starts_with('{') {
                        let pairs = parse_flow_map(rest, line_no + 1)?;
                        for (ek, ev) in pairs {
                            match ek.as_str() {
                                "from" => current_edge_from = Some(unquote_yaml_scalar(&ev)?),
                                "key" => current_edge_key = Some(unquote_yaml_scalar(&ev)?),
                                "to" => current_edge_to = Some(unquote_yaml_scalar(&ev)?),
                                _ => {}
                            }
                        }
                        flush_edge(
                            &mut routes,
                            &mut current_edge_from,
                            &mut current_edge_key,
                            &mut current_edge_to,
                        );
                    } else if !rest.is_empty() {
                        let (ek, ev) = split_yaml_kv(rest).ok_or_else(|| {
                            format!(
                                "{}번째 줄의 연결 항목 형식이 올바르지 않습니다.",
                                line_no + 1
                            )
                        })?;
                        match ek {
                            "from" => current_edge_from = Some(unquote_yaml_scalar(ev)?),
                            "key" => current_edge_key = Some(unquote_yaml_scalar(ev)?),
                            "to" => current_edge_to = Some(unquote_yaml_scalar(ev)?),
                            _ => {}
                        }
                    }
                } else {
                    let (ek, ev) = split_yaml_kv(trimmed).ok_or_else(|| {
                        format!(
                            "{}번째 줄의 연결 항목 형식이 올바르지 않습니다.",
                            line_no + 1
                        )
                    })?;
                    match ek {
                        "from" => current_edge_from = Some(unquote_yaml_scalar(ev)?),
                        "key" => current_edge_key = Some(unquote_yaml_scalar(ev)?),
                        "to" => current_edge_to = Some(unquote_yaml_scalar(ev)?),
                        _ => {}
                    }
                }
            }
        }
    }

    flush_edge(
        &mut routes,
        &mut current_edge_from,
        &mut current_edge_key,
        &mut current_edge_to,
    );

    let id = id.ok_or_else(|| "흐름 이름 항목이 없습니다.".to_string())?;
    if nodes.is_empty() {
        return Err("최소 1개 이상의 단계가 필요합니다.".to_string());
    }
    let entry = entry.unwrap_or_else(|| nodes[0].id.clone());

    Ok(AfV2GraphDraft {
        header_comments,
        id,
        version,
        kind,
        description,
        entry,
        extra_top_lines,
        nodes,
        routes,
    })
}

pub fn serialize_v2_composition_yaml(draft: &AfV2GraphDraft) -> String {
    let mut lines: Vec<String> = Vec::new();
    for comment in &draft.header_comments {
        lines.push(comment.clone());
    }
    lines.push(format!("id: {}", format_yaml_scalar(&draft.id)));
    lines.push(format!("version: {}", draft.version.max(1)));
    lines.push(format!("kind: {}", format_yaml_scalar(&draft.kind)));
    if let Some(desc) = &draft.description
        && !desc.trim().is_empty()
    {
        lines.push(format!("description: {}", format_yaml_scalar(desc)));
    }
    lines.push(format!("entry: {}", format_yaml_scalar(&draft.entry)));
    for extra in &draft.extra_top_lines {
        lines.push(extra.clone());
    }

    lines.push("nodes:".to_string());
    let max_node_id = draft.nodes.iter().map(|n| n.id.len()).max().unwrap_or(4);
    for node in &draft.nodes {
        let mut fields: Vec<String> = Vec::new();
        fields.push(format!("kind: {}", node.kind.wire_name()));
        if let Some(phase) = &node.phase
            && !phase.trim().is_empty()
        {
            fields.push(format!("phase: {}", format_yaml_scalar(phase)));
        }
        if let Some(max_tasks) = node.max_tasks {
            fields.push(format!("max_tasks: {max_tasks}"));
        }
        if let Some(workspace) = &node.workspace
            && !workspace.trim().is_empty()
        {
            fields.push(format!("workspace: {}", format_yaml_scalar(workspace)));
        }
        if let Some(prompt_ref) = &node.prompt_ref
            && !prompt_ref.trim().is_empty()
        {
            fields.push(format!("prompt_ref: {}", format_yaml_scalar(prompt_ref)));
        }
        if let Some(scope) = &node.scope
            && !scope.trim().is_empty()
        {
            fields.push(format!("scope: {}", format_yaml_scalar(scope)));
        }
        if let Some(min_approvals) = node.min_approvals {
            fields.push(format!("min_approvals: {min_approvals}"));
        }
        if let Some(disposition) = &node.disposition
            && !disposition.trim().is_empty()
        {
            fields.push(format!("disposition: {}", format_yaml_scalar(disposition)));
        }
        if node.collector {
            fields.push("collector: true".to_string());
        }
        if let Some(rounds_max) = &node.rounds_max {
            fields.push(format!("rounds_max: {}", rounds_max.to_yaml_scalar()));
        }
        if !node.skills.is_empty() {
            let skills_list = node
                .skills
                .iter()
                .map(|s| format_yaml_scalar(s))
                .collect::<Vec<_>>()
                .join(", ");
            fields.push(format!("skills: [{skills_list}]"));
        }
        for (ek, ev) in &node.extra_fields {
            if !matches!(ek.as_str(), "model" | "effort" | "default_model") {
                fields.push(format!("{ek}: {ev}"));
            }
        }
        let pad = " ".repeat(max_node_id.saturating_sub(node.id.len()) + 1);
        lines.push(format!("  {}:{pad}{{{}}}", node.id, fields.join(", ")));
    }

    lines.push("routes:".to_string());
    let max_route_id = draft
        .routes
        .iter()
        .map(|(id, _)| id.len())
        .max()
        .unwrap_or(max_node_id);
    for (from_id, entries) in &draft.routes {
        if entries.is_empty() {
            continue;
        }
        let parts: Vec<String> = entries
            .iter()
            .map(|e| format!("{}: {}", e.key, format_yaml_scalar(&e.target)))
            .collect();
        let pad = " ".repeat(max_route_id.saturating_sub(from_id.len()) + 1);
        lines.push(format!("  {from_id}:{pad}{{{}}}", parts.join(", ")));
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn push_route_entry(
    routes: &mut Vec<(String, Vec<AfV2RouteEntry>)>,
    from: &str,
    key: String,
    target: String,
) {
    if let Some((_, entries)) = routes.iter_mut().find(|(id, _)| id == from) {
        entries.push(AfV2RouteEntry { key, target });
    } else {
        routes.push((from.to_string(), vec![AfV2RouteEntry { key, target }]));
    }
}

fn build_node_from_pairs(
    id: String,
    pairs: &[(String, String)],
    line_num: usize,
) -> Result<AfV2NodeDraft, String> {
    let mut node = AfV2NodeDraft {
        id,
        kind: AfStageKind::AgentStep,
        phase: None,
        max_tasks: None,
        workspace: None,
        prompt_ref: None,
        scope: None,
        min_approvals: None,
        disposition: None,
        collector: false,
        rounds_max: None,
        skills: Vec::new(),
        extra_fields: Vec::new(),
    };
    let mut saw_kind = false;
    for (k, v) in pairs {
        if k == "kind" {
            saw_kind = true;
        }
        apply_node_field(&mut node, k, v, line_num)?;
    }
    if !saw_kind {
        return Err(format!("{line_num}번째 줄의 단계에 kind 항목이 없습니다."));
    }
    Ok(node)
}

fn apply_node_field(
    node: &mut AfV2NodeDraft,
    key: &str,
    raw_val: &str,
    line_num: usize,
) -> Result<(), String> {
    let val = raw_val.trim();
    match key {
        "kind" => node.kind = AfStageKind::from_wire(&unquote_yaml_scalar(val)?),
        "phase" => node.phase = Some(unquote_yaml_scalar(val)?),
        "max_tasks" => {
            let parsed = unquote_yaml_scalar(val)?
                .parse::<u32>()
                .map_err(|_| format!("{line_num}번째 줄의 max_tasks 값이 숫자가 아닙니다."))?;
            node.max_tasks = Some(parsed);
        }
        "workspace" => node.workspace = Some(unquote_yaml_scalar(val)?),
        "prompt_ref" => node.prompt_ref = Some(unquote_yaml_scalar(val)?),
        "scope" => node.scope = Some(unquote_yaml_scalar(val)?),
        "min_approvals" => {
            let parsed = unquote_yaml_scalar(val)?
                .parse::<u32>()
                .map_err(|_| format!("{line_num}번째 줄의 min_approvals 값이 숫자가 아닙니다."))?;
            node.min_approvals = Some(parsed);
        }
        "disposition" => node.disposition = Some(unquote_yaml_scalar(val)?),
        "collector" => {
            let scalar = unquote_yaml_scalar(val)?;
            node.collector = match scalar.as_str() {
                "true" => true,
                "false" => false,
                _ => {
                    return Err(format!(
                        "{line_num}번째 줄의 collector 값이 true/false가 아닙니다."
                    ));
                }
            };
        }
        "rounds_max" => {
            let scalar = unquote_yaml_scalar(val)?;
            if let Ok(n) = scalar.parse::<u32>() {
                node.rounds_max = Some(RoundsMaxValue::Count(n));
            } else {
                node.rounds_max = Some(RoundsMaxValue::Policy(scalar));
            }
        }
        "skills" => {
            node.skills = parse_flow_list(val, line_num)?;
        }
        other => {
            node.extra_fields.push((other.to_string(), val.to_string()));
        }
    }
    Ok(())
}

fn strip_yaml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'"' && !in_single {
            if i == 0 || bytes[i - 1] != b'\\' {
                in_double = !in_double;
            }
        } else if b == b'#'
            && !in_single
            && !in_double
            && (i == 0 || bytes[i - 1].is_ascii_whitespace())
        {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn split_yaml_kv(text: &str) -> Option<(&str, &str)> {
    let mut in_single = false;
    let mut in_double = false;
    let bytes = text.as_bytes();
    for i in 0..bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'"' && !in_single {
            if i == 0 || bytes[i - 1] != b'\\' {
                in_double = !in_double;
            }
        } else if b == b':' && !in_single && !in_double {
            let next_is_boundary = i + 1 == bytes.len() || bytes[i + 1].is_ascii_whitespace();
            if next_is_boundary {
                let k = text[..i].trim();
                let v = text[i + 1..].trim();
                if k.is_empty() {
                    return None;
                }
                return Some((k, v));
            }
        }
    }
    None
}

fn parse_flow_map(text: &str, line_num: usize) -> Result<Vec<(String, String)>, String> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return Err(format!("{line_num}번째 줄의 중괄호 짝이 맞지 않습니다."));
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let parts = split_flow_items(inner, line_num)?;
    let mut pairs = Vec::new();
    for part in parts {
        if part.is_empty() {
            continue;
        }
        let (k, v) = split_yaml_kv(&part)
            .ok_or_else(|| format!("{line_num}번째 줄의 항목 형식이 올바르지 않습니다."))?;
        pairs.push((unquote_yaml_scalar(k)?, v.to_string()));
    }
    Ok(pairs)
}

fn parse_flow_list(text: &str, line_num: usize) -> Result<Vec<String>, String> {
    let trimmed = text.trim();
    if !trimmed.starts_with('[') || !trimmed.ends_with(']') {
        return Err(format!("{line_num}번째 줄의 대괄호 짝이 맞지 않습니다."));
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let parts = split_flow_items(inner, line_num)?;
    let mut out = Vec::new();
    for part in parts {
        if !part.is_empty() {
            out.push(unquote_yaml_scalar(&part)?);
        }
    }
    Ok(out)
}

fn split_flow_items(inner: &str, line_num: usize) -> Result<Vec<String>, String> {
    let mut items = Vec::new();
    let mut start = 0usize;
    let mut depth_brace = 0i32;
    let mut depth_bracket = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    let bytes = inner.as_bytes();
    for i in 0..bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if b == b'"' && !in_single {
            if i == 0 || bytes[i - 1] != b'\\' {
                in_double = !in_double;
            }
        } else if !in_single && !in_double {
            match b {
                b'{' => depth_brace += 1,
                b'}' => depth_brace -= 1,
                b'[' => depth_bracket += 1,
                b']' => depth_bracket -= 1,
                b',' if depth_brace == 0 && depth_bracket == 0 => {
                    items.push(inner[start..i].trim().to_string());
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    if in_single || in_double || depth_brace != 0 || depth_bracket != 0 {
        return Err(format!(
            "{line_num}번째 줄의 따옴표나 괄호가 닫히지 않았습니다."
        ));
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        items.push(tail.to_string());
    }
    Ok(items)
}

fn unquote_yaml_scalar(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.starts_with('\'') {
        if t.len() < 2 || !t.ends_with('\'') {
            return Err("작은따옴표가 닫히지 않았습니다.".to_string());
        }
        return Ok(t[1..t.len() - 1].replace("''", "'"));
    }
    if t.starts_with('"') {
        if t.len() < 2 || !t.ends_with('"') {
            return Err("큰따옴표가 닫히지 않았습니다.".to_string());
        }
        return Ok(t[1..t.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\"));
    }
    Ok(t.to_string())
}

fn format_yaml_scalar(value: &str) -> String {
    let needs_quote = value.is_empty()
        || value.starts_with('@')
        || value.starts_with('*')
        || value.starts_with('&')
        || value.starts_with('!')
        || value.starts_with('%')
        || value.starts_with('{')
        || value.starts_with('[')
        || value.contains(": ")
        || value.contains(" #")
        || value.contains(',')
        || value.contains('\n');
    if needs_quote {
        let escaped = value.replace('\'', "''");
        format!("'{escaped}'")
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effort_fallback_providers(
        efforts: &[&str],
        default_effort: Option<&str>,
    ) -> Vec<PickerProvider> {
        vec![PickerProvider {
            id: "claude".into(),
            display_name: "Claude".into(),
            supports_effort: true,
            discovery_status: None,
            discovery_error: None,
            models: vec![PickerModelOption {
                id: "sonnet".into(),
                label: "Sonnet".into(),
                resolved_id: None,
                description: None,
                efforts: efforts.iter().map(|e| e.to_string()).collect(),
                default_effort: default_effort.map(str::to_string),
                is_default: false,
            }],
        }]
    }

    #[test]
    fn clamp_af_effort_fallback_excludes_max_when_effort_max_disabled() {
        let registry = ProviderRegistry::new(Vec::new());
        let clamp = |providers: &[PickerProvider], requested: &str, allow_max: bool| {
            clamp_af_effort_for_model(
                &registry,
                providers,
                "claude",
                Some("sonnet"),
                Some(requested),
                allow_max,
            )
        };

        let default_max = effort_fallback_providers(&["low", "high", "max"], Some("max"));
        assert_eq!(clamp(&default_max, "xhigh", false).as_deref(), Some("low"));
        assert_eq!(clamp(&default_max, "xhigh", true).as_deref(), Some("max"));

        let max_first = effort_fallback_providers(&["max", "high"], None);
        assert_eq!(clamp(&max_first, "low", false).as_deref(), Some("high"));
        assert_eq!(clamp(&max_first, "low", true).as_deref(), Some("max"));

        let only_max = effort_fallback_providers(&["max"], Some("max"));
        assert_eq!(clamp(&only_max, "low", false), None);
        assert_eq!(clamp(&only_max, "low", true).as_deref(), Some("max"));

        let with_medium = effort_fallback_providers(&["medium", "max"], Some("max"));
        assert_eq!(clamp(&with_medium, "low", false).as_deref(), Some("medium"));

        assert_eq!(clamp(&default_max, "max", false).as_deref(), Some("max"));
        assert_eq!(clamp(&default_max, "high", false).as_deref(), Some("high"));
    }

    #[test]
    fn parses_and_round_trips_builtin_v2_yaml_templates() {
        for (expected_id, yaml) in [
            ("core-stage1", BUILTIN_TEMPLATE_CORE_STAGE1),
            ("bugfix", BUILTIN_TEMPLATE_BUGFIX),
            ("refactor", BUILTIN_TEMPLATE_REFACTOR),
        ] {
            let parsed = parse_v2_composition_yaml(yaml).expect("parse builtin yaml");
            assert_eq!(parsed.id, expected_id);
            assert_eq!(parsed.entry, "spec");
            assert!(parsed.nodes.iter().any(|n| n.kind == AfStageKind::Done));
            let serialized = serialize_v2_composition_yaml(&parsed);
            assert!(serialized.contains("'@blocked'"));
            assert!(!serialized.contains("edges:"));
            let reparsed = parse_v2_composition_yaml(&serialized).expect("reparse serialized");
            assert_eq!(reparsed.id, parsed.id);
            assert_eq!(reparsed.nodes, parsed.nodes);
            assert_eq!(reparsed.routes, parsed.routes);
        }
    }

    #[test]
    fn parses_block_style_nodes_and_edges_list() {
        let yaml = r#"# custom header
id: two-phase
version: 1
kind: graph
entry: spec
nodes:
  spec:
    kind: spec
    phase: spec_pending
  work:
    kind: agent_step
    workspace: integration
    prompt_ref: prompts/work.md
    collector: true
    rounds_max: 4
  done:
    kind: done
    disposition: pr
edges:
  - {from: spec, key: baselined, to: work}
  - from: work
    key: exited
    to: done
"#;
        let parsed = parse_v2_composition_yaml(yaml).expect("parse block/edges yaml");
        assert_eq!(parsed.id, "two-phase");
        assert_eq!(parsed.nodes.len(), 3);
        assert_eq!(parsed.nodes[1].rounds_max, Some(RoundsMaxValue::Count(4)));
        assert_eq!(parsed.routes_for("spec")[0].target, "work");
        assert_eq!(parsed.routes_for("work")[0].target, "done");
        let serialized = serialize_v2_composition_yaml(&parsed);
        assert!(serialized.starts_with("# custom header\n"));
        assert!(serialized.contains("routes:"));
        assert!(!serialized.contains("edges:"));
    }

    #[test]
    fn rejects_invalid_yaml_to_prevent_form_overwrite() {
        assert!(parse_v2_composition_yaml("").is_err());
        assert!(parse_v2_composition_yaml("id: bad\nnodes:\n  work: {kind: spec").is_err());
        assert!(
            parse_v2_composition_yaml("version: notanumber\nid: x\nnodes:\n  s: {kind: spec}")
                .is_err()
        );
    }

    #[test]
    fn clone_template_replaces_only_id_line() {
        let cloned = clone_template_yaml_with_id(BUILTIN_TEMPLATE_CORE_STAGE1, "two-phase");
        assert!(cloned.starts_with("id: two-phase\n"));
        assert!(cloned.contains("prompt_ref: prompts/work.md"));
        assert!(cloned.contains("'@blocked'"));
    }

    #[test]
    fn primary_korean_copy_excludes_all_adr0003_and_adr0005_forbidden_tokens() {
        let forbidden = [
            "L0",
            "L1",
            "L2",
            "L3",
            "Class B",
            "Arbiter",
            "SOUL SHA-256",
            "native_recipe_v2",
            "Inert",
            "비상정지",
            "전역 정지",
            "당신",
            "공급자",
            "제어기",
            "병합",
            "유휴",
            "금고",
            "CodeDen",
            "Warp",
            "run.done",
            "no_git_sha",
            "card_state",
            "waiting.kind",
            "bundle.pinned",
            "digest_expanded",
            "afdesk/5",
            "kit_too_old",
            "kit_upgrade_blocked",
            "composition_invalid",
            "V01",
            "V07",
            "V12",
            "V14",
            "V21",
        ];

        let mut samples = vec![
            ACTIVE_RUN_IMMUTABILITY_NOTICE_KO.to_string(),
            MODEL_PRIORITY_SUMMARY_KO.to_string(),
            af_provider_scope_hint_ko(&ProviderRegistry::default()),
            BUILTIN_APPROVAL_LOCK_NOTICE_KO.to_string(),
            YAML_INVALID_FORM_LOCK_KO.to_string(),
        ];

        for kind in AfStageKind::CUSTOM_STAGE1_ALL {
            samples.push(kind.label_ko().to_string());
            for (_, label, _) in kind.outcome_specs() {
                samples.push((*label).to_string());
            }
        }
        for builtin in [
            "core-stage1",
            "bugfix",
            "refactor",
            "figure-out",
            "doc-stage1",
            "parallel",
            "orchestrate",
        ] {
            samples.push(builtin_flow_label_ko(builtin));
        }

        for code in [
            "V01", "V02", "V03", "V04", "V05", "V06", "V07", "V08", "V09", "V09′", "V10", "V10r",
            "V11", "V12", "V14", "V21", "V25", "V26",
        ] {
            let finding = AfCompositionFinding {
                code: code.to_string(),
                path: Some("nodes.work.rounds_max".to_string()),
                message: "raw message".to_string(),
                cycle: None,
                related: None,
            };
            samples.push(format_finding_summary_ko(&finding));
        }

        for diag in [
            AfStartRefusalDiagnostic::CompositionInvalid {
                exit_code: 2,
                message: "raw".to_string(),
                errors: Some(vec![AfCompositionFinding {
                    code: "V07".to_string(),
                    path: Some("nodes.work".to_string()),
                    message: "raw cycle".to_string(),
                    cycle: Some(vec!["work".to_string(), "verify".to_string()]),
                    related: None,
                }]),
            },
            AfStartRefusalDiagnostic::KitTooOld {
                exit_code: 78,
                message: "raw".to_string(),
            },
            AfStartRefusalDiagnostic::KitUpgradeBlocked {
                exit_code: 78,
                message: "raw".to_string(),
            },
        ] {
            let banner = format_start_refusal_ko(&diag, "af: raw stderr");
            samples.push(banner.summary_ko);
            if let Some(action) = banner.action_label_ko {
                samples.push(action.to_string());
            }
            samples.extend(banner.finding_summaries_ko);
        }

        for sample in samples {
            for token in forbidden {
                assert!(
                    !sample.contains(token),
                    "forbidden token `{token}` leaked into primary UI string: `{sample}`"
                );
            }
        }
    }

    #[test]
    fn normalizes_workflow_default_keys_and_settings_patches() {
        assert_eq!(normalize_workflow_default_key("core-stage1"), "core-stage1");
        assert_eq!(
            normalize_workflow_default_key(".agent-flow/compositions/fast-flow.yaml"),
            "fast-flow"
        );
        assert_eq!(
            normalize_workflow_default_key("  ./.agent-flow/compositions/team-flow.YAML "),
            "team-flow"
        );

        let settings = serde_json::json!({
            "af": {
                "workflowDefaults": {
                    ".agent-flow/compositions/fast-flow.yaml": {
                        "provider": "codex",
                        "model": "gpt-6.1-sol",
                        "effort": "high"
                    },
                    "core-stage1": {
                        "provider": "claude",
                        "model": null,
                        "effort": "max"
                    },
                    "empty-flow": {
                        "provider": null,
                        "model": null,
                        "effort": null
                    }
                }
            }
        });
        let parsed = parse_workflow_defaults_from_settings(&ProviderRegistry::default(), &settings);
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            lookup_workflow_default(&parsed, "fast-flow"),
            Some(&AfWorkflowModelDefault {
                provider: Some("codex".to_string()),
                model: Some("gpt-6.1-sol".to_string()),
                effort: Some("high".to_string()),
                steps: HashMap::new(),
            })
        );
        assert_eq!(
            lookup_workflow_default(&parsed, "core-stage1"),
            Some(&AfWorkflowModelDefault {
                provider: Some("claude".to_string()),
                model: None,
                effort: None,
                steps: HashMap::new(),
            })
        );

        let empty_registry = ProviderRegistry::default();
        let save_patch = build_workflow_default_settings_patch_with_registry(
            &empty_registry,
            ".agent-flow/compositions/fast-flow.yaml",
            Some(&AfWorkflowModelDefault {
                provider: Some("claude".to_string()),
                model: Some("opus".to_string()),
                effort: Some("high".to_string()),
                steps: HashMap::new(),
            }),
        );
        assert_eq!(
            save_patch,
            serde_json::json!({
                "af": {
                    "workflowDefaults": {
                        "fast-flow": {
                            "provider": "claude",
                            "model": "opus",
                            "effort": "high"
                        }
                    }
                }
            })
        );

        let reset_patch = build_workflow_default_settings_patch_with_registry(
            &empty_registry,
            ".agent-flow/compositions/fast-flow.yaml",
            None,
        );
        assert_eq!(
            reset_patch,
            serde_json::json!({
                "af": {
                    "workflowDefaults": {
                        "fast-flow": null
                    }
                }
            })
        );
    }

    #[test]
    fn filters_virtual_default_model_and_builds_bulk_workflow_defaults_patch() {
        let registry = ProviderRegistry::default();
        let normalized_default = AfWorkflowModelDefault {
            provider: Some("Claude".to_string()),
            model: Some(" default ".to_string()),
            effort: Some("high".to_string()),
            steps: HashMap::new(),
        }
        .normalized_with_registry(&registry);
        assert_eq!(normalized_default.provider.as_deref(), Some("claude"));
        assert_eq!(normalized_default.model, None);
        assert_eq!(normalized_default.effort, None);

        let normalized_upper = AfWorkflowModelDefault {
            provider: Some("codex".to_string()),
            model: Some("DEFAULT".to_string()),
            effort: Some("medium".to_string()),
            steps: HashMap::new(),
        }
        .normalized_with_registry(&registry);
        assert_eq!(normalized_upper.model, None);
        assert_eq!(normalized_upper.effort, None);

        let providers_with_virtual = vec![
            PickerProvider {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                supports_effort: true,
                discovery_status: Some("live".to_string()),
                discovery_error: None,
                models: vec![
                    PickerModelOption {
                        id: "default".to_string(),
                        label: "Default".to_string(),
                        resolved_id: None,
                        description: None,
                        efforts: vec![],
                        default_effort: None,
                        is_default: true,
                    },
                    PickerModelOption {
                        id: "opus".to_string(),
                        label: "Opus".to_string(),
                        resolved_id: None,
                        description: None,
                        efforts: vec!["low".to_string(), "high".to_string()],
                        default_effort: None,
                        is_default: false,
                    },
                ],
            },
            PickerProvider {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                supports_effort: true,
                discovery_status: Some("pending".to_string()),
                discovery_error: None,
                models: vec![PickerModelOption {
                    id: " DEFAULT ".to_string(),
                    label: "Default".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec![],
                    default_effort: None,
                    is_default: true,
                }],
            },
        ];

        let empty_registry = ProviderRegistry::default();
        let claude_models =
            resolve_af_models_for_provider(&empty_registry, &providers_with_virtual, "claude");
        assert_eq!(claude_models.len(), 1);
        assert_eq!(claude_models[0].id, "opus");
        assert!(
            !claude_models
                .iter()
                .any(|m| m.id.eq_ignore_ascii_case("default"))
        );

        let codex_models =
            resolve_af_models_for_provider(&empty_registry, &providers_with_virtual, "codex");
        assert!(codex_models.is_empty());
        assert!(resolve_af_models_for_provider(&empty_registry, &[], "claude").is_empty());
        assert!(
            available_af_efforts_for_model(
                &empty_registry,
                &providers_with_virtual,
                "codex",
                Some("gpt-6.2-sol")
            )
            .is_empty()
        );
        assert_eq!(
            available_af_efforts_for_model(
                &empty_registry,
                &providers_with_virtual,
                "claude",
                Some("opus")
            ),
            vec!["low".to_string(), "high".to_string()]
        );

        let bulk_registry = ProviderRegistry::new(vec![desk_protocol::ProviderDescriptorDto {
            id: "codex".to_string(),
            display_name: "Codex".to_string(),
            aliases: vec!["openai-codex".to_string()],
            ..Default::default()
        }]);
        let bulk_patch = build_bulk_workflow_defaults_settings_patch(
            &bulk_registry,
            &[
                "core-stage1".to_string(),
                "bugfix".to_string(),
                ".agent-flow/compositions/fast-flow.yaml".to_string(),
            ],
            Some(&AfWorkflowModelDefault {
                provider: Some("openai-codex".to_string()),
                model: Some("gpt-6.1-sol".to_string()),
                effort: Some("medium".to_string()),
                steps: HashMap::new(),
            }),
        );
        assert_eq!(
            bulk_patch,
            serde_json::json!({
                "af": {
                    "workflowDefaults": {
                        "core-stage1": {
                            "provider": "codex",
                            "model": "gpt-6.1-sol",
                            "effort": "medium"
                        },
                        "bugfix": {
                            "provider": "codex",
                            "model": "gpt-6.1-sol",
                            "effort": "medium"
                        },
                        "fast-flow": {
                            "provider": "codex",
                            "model": "gpt-6.1-sol",
                            "effort": "medium"
                        }
                    }
                }
            })
        );

        let bulk_reset = build_bulk_workflow_defaults_settings_patch(
            &bulk_registry,
            &["core-stage1".to_string(), "bugfix".to_string()],
            None,
        );
        assert_eq!(
            bulk_reset,
            serde_json::json!({
                "af": {
                    "workflowDefaults": {
                        "core-stage1": null,
                        "bugfix": null
                    }
                }
            })
        );
    }

    #[test]
    fn resolves_per_step_overrides_inheritance_and_agy_provider_display_labels() {
        let providers = vec![
            PickerProvider {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                supports_effort: true,
                discovery_status: Some("live".to_string()),
                discovery_error: None,
                models: vec![PickerModelOption {
                    id: "opus-5-5".to_string(),
                    label: "Opus 5.5".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                    default_effort: Some("medium".to_string()),
                    is_default: true,
                }],
            },
            PickerProvider {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                supports_effort: true,
                discovery_status: Some("live".to_string()),
                discovery_error: None,
                models: vec![PickerModelOption {
                    id: "gpt-6.2-sol".to_string(),
                    label: "GPT-6.2-Sol".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["medium".to_string(), "high".to_string()],
                    default_effort: Some("high".to_string()),
                    is_default: true,
                }],
            },
            PickerProvider {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                supports_effort: true,
                discovery_status: Some("live".to_string()),
                discovery_error: None,
                models: vec![PickerModelOption {
                    id: "gemini-4-neon-high".to_string(),
                    label: "Gemini 4 Neon (High)".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec![
                        "low".to_string(),
                        "medium".to_string(),
                        "high".to_string(),
                        "ultra".to_string(),
                    ],
                    default_effort: Some("high".to_string()),
                    is_default: true,
                }],
            },
        ];

        let mut steps = HashMap::new();
        steps.insert(
            "work".to_string(),
            AfStepModelOverride {
                provider: Some("antigravity".to_string()),
                model: Some("gemini-4-neon-high".to_string()),
                effort: Some("ultra".to_string()),
            },
        );
        steps.insert(
            "review".to_string(),
            AfStepModelOverride {
                provider: Some("codex".to_string()),
                model: Some("gpt-6.2-sol".to_string()),
                effort: Some("high".to_string()),
            },
        );
        steps.insert(
            "plan".to_string(),
            AfStepModelOverride {
                provider: Some("claude".to_string()),
                model: None,
                effort: None,
            },
        );
        let wf = AfWorkflowModelDefault {
            provider: Some("claude-code".to_string()),
            model: Some("opus-5-5".to_string()),
            effort: Some("medium".to_string()),
            steps,
        };

        let registry = ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                aliases: vec!["claude-code".to_string()],
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                aliases: vec!["antigravity".to_string()],
                ..Default::default()
            },
        ]);
        let patch = build_workflow_default_settings_patch_with_registry(
            &registry,
            "core-stage1",
            Some(&wf),
        );
        let round_trip = parse_workflow_defaults_from_settings(&registry, &patch);
        let parsed =
            lookup_workflow_default(&round_trip, "core-stage1").expect("round-trip default");

        assert_eq!(parsed.provider.as_deref(), Some("claude"));
        assert_eq!(
            parsed
                .badge_label_with_providers_ko(&registry, &[])
                .as_deref(),
            Some("Claude · opus-5-5")
        );
        assert_eq!(
            parsed
                .summary_label_with_providers_ko(&registry, &[])
                .as_deref(),
            Some("Claude · opus-5-5 · 중간 (+3단계)")
        );
        assert_eq!(
            parsed
                .badge_label_with_providers_ko(&registry, &providers)
                .as_deref(),
            Some("Claude · Opus 5.5")
        );
        assert_eq!(
            parsed
                .summary_label_with_providers_ko(&registry, &providers)
                .as_deref(),
            Some("Claude · Opus 5.5 · 중간 (+3단계)")
        );

        let plan_eff = resolve_effective_step_model_with_registry(&registry, Some(parsed), "plan");
        assert!(!plan_eff.inherited);
        assert_eq!(plan_eff.provider.as_deref(), Some("claude"));
        assert_eq!(plan_eff.model.as_deref(), Some("opus-5-5"));
        assert_eq!(plan_eff.effort.as_deref(), Some("medium"));

        let spec_eff = resolve_effective_step_model_with_registry(&registry, Some(parsed), "spec");
        assert!(spec_eff.inherited);
        assert_eq!(spec_eff.provider.as_deref(), Some("claude"));
        assert_eq!(spec_eff.model.as_deref(), Some("opus-5-5"));
        assert_eq!(spec_eff.effort.as_deref(), Some("medium"));

        let work_eff = resolve_effective_step_model_with_registry(&registry, Some(parsed), "work");
        assert!(!work_eff.inherited);
        assert_eq!(work_eff.provider.as_deref(), Some("agy"));
        assert_eq!(work_eff.model.as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(work_eff.effort.as_deref(), Some("ultra"));

        let review_eff =
            resolve_effective_step_model_with_registry(&registry, Some(parsed), "review");
        assert!(!review_eff.inherited);
        assert_eq!(review_eff.provider.as_deref(), Some("codex"));
        assert_eq!(review_eff.model.as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(review_eff.effort.as_deref(), Some("high"));
    }

    #[test]
    fn preserves_stored_min_approvals_keeps_absent_unset_and_defaults_new_review_nodes_to_two() {
        let custom_three_yaml = "\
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
        let parsed_three =
            parse_v2_composition_yaml(custom_three_yaml).expect("parse custom three yaml");
        let review_node = parsed_three
            .nodes
            .iter()
            .find(|n| n.id == "review")
            .expect("review node");
        assert_eq!(review_node.min_approvals, Some(3));

        let serialized_three = serialize_v2_composition_yaml(&parsed_three);
        assert!(serialized_three.contains("min_approvals: 3"));
        assert!(!serialized_three.contains("min_approvals: 2"));

        let absent_yaml = "\
id: custom-review-absent
version: 1
kind: graph
entry: work
nodes:
  work:   {kind: agent_step, phase: executing}
  review: {kind: review, phase: verifying, scope: run}
  done:   {kind: done, disposition: pr}
routes:
  work:   {exited: review}
  review: {approve: done, request-changes: work}
";
        let mut parsed_absent =
            parse_v2_composition_yaml(absent_yaml).expect("parse absent min_approvals yaml");
        let absent_review = parsed_absent
            .nodes
            .iter()
            .find(|n| n.id == "review")
            .expect("review node");
        assert_eq!(absent_review.min_approvals, None);

        let created = AfStageKind::Review.default_node_draft("review_2".to_string());
        assert_eq!(created.min_approvals, Some(2));
        parsed_absent.nodes.push(created);
        let serialized_with_new = serialize_v2_composition_yaml(&parsed_absent);
        let added_line = serialized_with_new
            .lines()
            .take_while(|line| line.trim() != "routes:")
            .find(|line| line.trim_start().starts_with("review_2:"))
            .expect("serialized new review node line");
        assert!(added_line.contains("kind: review") && added_line.contains("min_approvals: 2"));
    }

    #[test]
    fn reserved_kinds_roundtrip_without_loss() {
        let yaml = "\
id: reserved-check
version: 1
kind: graph
entry: watch
nodes:
  watch: {kind: ci_watch, timeout_sec: 120}
  shell: {kind: exec, tool: lint}
  sub:   {kind: subgraph, target: inner}
  done:  {kind: done, disposition: pr}
routes:
  watch: {green: shell, ci-failed: done, comments: done, error: done}
  shell: {ok: sub, fail: done, unavailable: done, error: done}
  sub:   {done: done}
";
        let draft = parse_v2_composition_yaml(yaml).expect("parse reserved yaml");
        assert_eq!(draft.nodes[0].kind, AfStageKind::CiWatch);
        assert_eq!(draft.nodes[1].kind, AfStageKind::Exec);
        assert_eq!(draft.nodes[2].kind, AfStageKind::Subgraph);
        assert!(draft.nodes[0].kind.is_reserved_core_kind());
        assert!(draft.nodes[1].kind.is_reserved_core_kind());
        assert!(draft.nodes[2].kind.is_reserved_core_kind());
        assert!(
            !AfStageKind::CUSTOM_STAGE1_ALL.contains(&AfStageKind::CiWatch)
                && !AfStageKind::CUSTOM_STAGE1_ALL.contains(&AfStageKind::Exec)
                && !AfStageKind::CUSTOM_STAGE1_ALL.contains(&AfStageKind::Subgraph)
        );
        assert_eq!(AfStageKind::CiWatch.outcome_specs().len(), 7);
        assert_eq!(AfStageKind::Exec.outcome_specs().len(), 4);
        assert_eq!(AfStageKind::Subgraph.outcome_specs().len(), 0);
        let serialized = serialize_v2_composition_yaml(&draft);
        assert!(serialized.contains("kind: ci_watch"));
        assert!(serialized.contains("timeout_sec: 120"));
        assert!(serialized.contains("kind: exec"));
        assert!(serialized.contains("tool: lint"));
        assert!(serialized.contains("kind: subgraph"));
        assert!(serialized.contains("target: inner"));
    }

    #[test]
    fn stage1_v12_blocks_start() {
        let yaml = "\
id: v12-check
version: 1
kind: graph
entry: watch
nodes:
  watch: {kind: ci_watch}
  done:  {kind: done, disposition: pr}
routes:
  watch: {green: done}
";
        let draft = parse_v2_composition_yaml(yaml).expect("parse v12 draft");
        assert!(stage1_has_reserved_core_kind(&draft));
        assert!(finding_blocks_custom_start("V12"));
        assert!(!finding_blocks_custom_start("W01"));
    }

    #[test]
    fn fan_out_each_preserves_subgraph() {
        let yaml = "\
id: fan-out-check
version: 1
kind: graph
entry: scatter
nodes:
  scatter: {kind: fan_out, each: {subgraph: worker}}
  done:    {kind: done, disposition: pr}
routes:
  scatter: {done: done}
";
        let draft = parse_v2_composition_yaml(yaml).expect("parse fan_out yaml");
        assert_eq!(draft.nodes[0].kind.wire_name(), "fan_out");
        let serialized = serialize_v2_composition_yaml(&draft);
        assert!(serialized.contains("each: {subgraph: worker}"));
    }
}
