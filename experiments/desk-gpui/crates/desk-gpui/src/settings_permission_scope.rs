use desk_protocol::{
    HostMode, PolicyAutonomyLevel, PolicyAutonomyRestriction, PolicyAutonomyRestrictionReason,
    PolicyAutonomySource, PolicyEvaluateRequest, PolicyEvaluateResponse, PolicySurface, Project,
    ProjectSettingsPatch,
};
use desk_ui_kit::lang_format;
use gpui::{
    Context, Div, FontWeight, Hsla, ParentElement, SharedString, Styled, div, prelude::*, px, rgb,
    rgba,
};
use serde_json::Value;

use super::{PickerProvider, SettingsPane, SettingsTab};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, border, component_size, danger_pill_colors, dim,
    radius, space, status_pill, type_scale, well_surface,
};
use crate::ui_components::nara::{NaraDisplayLang, NaraNote, PartState, nara_note};
use crate::ui_components::{render_section_stack, render_wrap_row_between_tight_clamped};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PermissionScopeTarget {
    #[default]
    GlobalDefault,
    Project,
    ExplicitRequest,
    ManagementRole,
    Unattended,
    Conversation,
}

impl PermissionScopeTarget {
    pub const ALL: [PermissionScopeTarget; 6] = [
        Self::GlobalDefault,
        Self::Project,
        Self::ExplicitRequest,
        Self::ManagementRole,
        Self::Unattended,
        Self::Conversation,
    ];

    pub const fn id_slug(self) -> &'static str {
        match self {
            Self::GlobalDefault => "global-default",
            Self::Project => "project",
            Self::ExplicitRequest => "explicit-request",
            Self::ManagementRole => "management-role",
            Self::Unattended => "unattended",
            Self::Conversation => "conversation",
        }
    }

    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::GlobalDefault => lang.text("전체 기본", "Global default"),
            Self::Project => lang.text("프로젝트", "Project"),
            Self::ExplicitRequest => lang.text("새 대화 명시", "New chat explicit"),
            Self::ManagementRole => lang.text("관리 역할 (PM)", "Manager role (PM)"),
            Self::Unattended => lang.text("무인 실행", "Unattended"),
            Self::Conversation => lang.text("현재 대화", "Current chat"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionScopeSessionContext {
    pub session_id: String,
    pub title: Option<String>,
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionScopeRequest {
    PolicyEvaluate(PolicyEvaluateRequest),
    SessionSnapshot { session_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PermissionScopeEvalState {
    #[default]
    Idle,
    Loading,
    Offline,
    Unavailable {
        detail: String,
    },
    LegacyServer {
        response: PolicyEvaluateResponse,
    },
    Evaluated {
        response: PolicyEvaluateResponse,
    },
    ConversationEvaluated {
        session_id: String,
        effective_autonomy: PolicyAutonomyLevel,
    },
}

#[derive(Debug, Clone)]
pub struct PermissionScopeState {
    pub connection_generation: u64,
    pub connected: bool,
    pub host_mode: Option<HostMode>,
    pub estop_active: Option<bool>,
    pub raw_policy_settings_key: String,
    pub selected_target: PermissionScopeTarget,
    pub explicit_autonomy: PolicyAutonomyLevel,
    pub user_selected_target: bool,
    pub active_session: Option<PermissionScopeSessionContext>,
    pub eval_state: PermissionScopeEvalState,
    pub request_seq: u64,
    pub active_request_seq: Option<u64>,
    pub active_request_target: Option<PermissionScopeTarget>,
    pub active_request_session_id: Option<String>,
    pub last_eval_key: Option<String>,
    pub restored_inheritance_project_id: Option<String>,
}

impl Default for PermissionScopeState {
    fn default() -> Self {
        Self {
            connection_generation: 0,
            connected: true,
            host_mode: None,
            estop_active: None,
            raw_policy_settings_key: String::new(),
            selected_target: PermissionScopeTarget::GlobalDefault,
            explicit_autonomy: PolicyAutonomyLevel::Full,
            user_selected_target: false,
            active_session: None,
            eval_state: PermissionScopeEvalState::Idle,
            request_seq: 0,
            active_request_seq: None,
            active_request_target: None,
            active_request_session_id: None,
            last_eval_key: None,
            restored_inheritance_project_id: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChainStepTone {
    Neutral,
    Cap,
    Final,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PermissionScopeViewModel {
    badge_glyph: &'static str,
    badge_label: String,
    badge_tone: StatusTone,
    requested_text: String,
    effective_text: String,
    effective_tone: StatusTone,
    reason_text: String,
    chain: Vec<(String, ChainStepTone)>,
    selected_level: Option<PolicyAutonomyLevel>,
    effective_level: Option<PolicyAutonomyLevel>,
    can_clear_project_override: bool,
    show_offline_or_unavailable: bool,
}

fn trim_non_empty(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_server_effective_autonomy(raw: Option<&str>) -> Option<PolicyAutonomyLevel> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "read_only" => Some(PolicyAutonomyLevel::ReadOnly),
        "supervised" => Some(PolicyAutonomyLevel::Supervised),
        "auto" => Some(PolicyAutonomyLevel::Auto),
        "full" => Some(PolicyAutonomyLevel::Full),
        _ => None,
    }
}

fn response_has_complete_explanation(response: &PolicyEvaluateResponse) -> bool {
    response.has_autonomy_explanation()
        && response
            .autonomy_restrictions
            .as_ref()
            .is_some_and(|items| {
                !items
                    .iter()
                    .any(|r| r.reason == PolicyAutonomyRestrictionReason::Unknown)
            })
}

fn canonical_json_into(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => {
            out.push_str(&serde_json::to_string(s).unwrap_or_default());
        }
        Value::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                canonical_json_into(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut entries: Vec<(&str, &Value)> =
                map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            entries.sort_by_key(|(k, _)| *k);
            out.push('{');
            for (idx, (k, v)) in entries.into_iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push(':');
                canonical_json_into(v, out);
            }
            out.push('}');
        }
    }
}

pub fn policy_settings_fingerprint(settings_val: &Value) -> String {
    let mut out = String::new();
    for (idx, ptr) in [
        "/providers/allowlist",
        "/providers/defaultModels",
        "/providers/blackboxModels",
        "/providers/httpEndpointHosts",
        "/providers/disabled",
        "/providers/default",
        "/providers/agent",
        "/providers/pm",
        "/automations/enabled",
        "/autonomy",
        "/projects",
    ]
    .iter()
    .enumerate()
    {
        if idx > 0 {
            out.push('|');
        }
        match settings_val.pointer(ptr) {
            Some(v) => canonical_json_into(v, &mut out),
            None => out.push_str("null"),
        }
    }
    out
}

fn autonomy_level_short_label(level: PolicyAutonomyLevel, lang: NaraDisplayLang) -> &'static str {
    match level {
        PolicyAutonomyLevel::ReadOnly => lang.text("읽기 전용", "Read only"),
        PolicyAutonomyLevel::Supervised => lang.text("승인 필요", "Ask first"),
        PolicyAutonomyLevel::Auto => lang.text("자동", "Auto"),
        PolicyAutonomyLevel::Full => lang.text("전체 허용", "Full access"),
    }
}

fn autonomy_level_reference_desc(
    level: PolicyAutonomyLevel,
    lang: NaraDisplayLang,
) -> &'static str {
    match level {
        PolicyAutonomyLevel::ReadOnly => lang.text(
            "파일을 읽고 점검만 하며 수정하지 않습니다.",
            "Reads and inspects files only without editing.",
        ),
        PolicyAutonomyLevel::Supervised => lang.text(
            "수정과 명령 실행 전에 사람 승인을 묻습니다.",
            "Asks for human approval before edits and commands.",
        ),
        PolicyAutonomyLevel::Auto => lang.text(
            "작업 폴더 안 편집과 일반 명령을 허용합니다.",
            "Allows workspace edits and ordinary commands.",
        ),
        PolicyAutonomyLevel::Full => {
            lang.text("모든 확인을 건너뜁니다.", "Skips all confirmations.")
        }
    }
}

fn autonomy_source_label(
    source: PolicyAutonomySource,
    target: PermissionScopeTarget,
    project_name: Option<&str>,
    lang: NaraDisplayLang,
) -> String {
    match source {
        PolicyAutonomySource::Request => lang.text("대화 명시값", "Chat selection").to_string(),
        PolicyAutonomySource::ProjectOverride => match project_name {
            Some(name) if !name.trim().is_empty() => lang_format!(
                lang,
                "프로젝트 예외 ({})",
                "Project override ({})",
                name.trim()
            ),
            _ => lang.text("프로젝트 예외", "Project override").to_string(),
        },
        PolicyAutonomySource::GlobalDefault => {
            if target == PermissionScopeTarget::Project {
                lang.text("전체 기본 상속", "Inherited global default")
                    .to_string()
            } else {
                lang.text("전체 기본", "Global default").to_string()
            }
        }
        PolicyAutonomySource::RoleDefault => {
            lang.text("역할 기본 (PM)", "Role default (PM)").to_string()
        }
        PolicyAutonomySource::AutomationApproved => lang
            .text("자동화 승인값", "Automation approved")
            .to_string(),
        PolicyAutonomySource::SurfaceDefault => {
            lang.text("실행 표면 기본값", "Surface default").to_string()
        }
        PolicyAutonomySource::Unknown => lang.text("미확인", "Unverified").to_string(),
    }
}

fn autonomy_source_step_label(source: PolicyAutonomySource, lang: NaraDisplayLang) -> &'static str {
    match source {
        PolicyAutonomySource::Request => lang.text("대화 명시", "Chat selection"),
        PolicyAutonomySource::ProjectOverride => lang.text("프로젝트 예외", "Project override"),
        PolicyAutonomySource::GlobalDefault => lang.text("전체 기본", "Global default"),
        PolicyAutonomySource::RoleDefault => lang.text("역할 규칙(PM)", "Role rule (PM)"),
        PolicyAutonomySource::AutomationApproved => lang.text("자동화 승인", "Automation"),
        PolicyAutonomySource::SurfaceDefault => lang.text("표면 기본", "Surface default"),
        PolicyAutonomySource::Unknown => lang.text("출처 미확인", "Source unverified"),
    }
}

fn restriction_step_label(
    reason: PolicyAutonomyRestrictionReason,
    lang: NaraDisplayLang,
) -> &'static str {
    match reason {
        PolicyAutonomyRestrictionReason::PlanMode => lang.text("계획 모드", "Plan mode"),
        PolicyAutonomyRestrictionReason::RoleReadOnly => {
            lang.text("역할 규칙(읽기 전용)", "Role rule (read only)")
        }
        PolicyAutonomyRestrictionReason::OwnerCap => lang.text("소유자 상한", "Owner cap"),
        PolicyAutonomyRestrictionReason::UnattendedCap => {
            lang.text("무인 실행 상한", "Unattended cap")
        }
        PolicyAutonomyRestrictionReason::BlackboxCap => lang.text("블랙박스 상한", "Blackbox cap"),
        PolicyAutonomyRestrictionReason::ParentCap => lang.text("상위 대화 상한", "Parent cap"),
        PolicyAutonomyRestrictionReason::NonOwnerGrant => {
            lang.text("비소유자 제한", "Non-owner cap")
        }
        PolicyAutonomyRestrictionReason::Unknown => lang.text("제한 규칙", "Restriction"),
    }
}

fn restriction_reason_sentence(
    restriction: PolicyAutonomyRestriction,
    lang: NaraDisplayLang,
) -> String {
    let cap = autonomy_level_short_label(restriction.cap, lang);
    match restriction.reason {
        PolicyAutonomyRestrictionReason::PlanMode => lang_format!(
            lang,
            "계획 모드(plan_mode)로 실행 직전에 '{cap}'으로 낮췄습니다.",
            "Lowered to '{cap}' right before execution by plan mode."
        ),
        PolicyAutonomyRestrictionReason::RoleReadOnly => lang_format!(
            lang,
            "관리·읽기 전용 역할 규칙으로 '{cap}'으로 제한됩니다.",
            "Limited to '{cap}' by the read-only role rule."
        ),
        PolicyAutonomyRestrictionReason::OwnerCap => lang_format!(
            lang,
            "소유자 상한('{cap}')을 넘어 실행 직전에 낮췄습니다.",
            "Lowered to the owner cap ('{cap}') right before execution."
        ),
        PolicyAutonomyRestrictionReason::UnattendedCap => lang_format!(
            lang,
            "무인 실행은 무인 실행 상한('{cap}')을 넘지 못합니다.",
            "Unattended runs cannot exceed the unattended cap ('{cap}')."
        ),
        PolicyAutonomyRestrictionReason::BlackboxCap => lang_format!(
            lang,
            "블랙박스 실행 상한('{cap}')을 넘지 못합니다.",
            "Blackbox runs cannot exceed the blackbox cap ('{cap}')."
        ),
        PolicyAutonomyRestrictionReason::ParentCap => lang_format!(
            lang,
            "상위 대화 권한 상한('{cap}')을 넘지 못합니다.",
            "Cannot exceed the parent chat cap ('{cap}')."
        ),
        PolicyAutonomyRestrictionReason::NonOwnerGrant => lang_format!(
            lang,
            "비소유자 권한 범위('{cap}')로 제한됩니다.",
            "Limited to the non-owner permission scope ('{cap}')."
        ),
        PolicyAutonomyRestrictionReason::Unknown => lang_format!(
            lang,
            "서버 제한 규칙('{cap}')이 적용되었습니다.",
            "A server restriction ('{cap}') was applied."
        ),
    }
}

fn pick_default_provider(
    preferred: Option<&str>,
    providers: &[PickerProvider],
    disabled_providers: &[String],
) -> Option<String> {
    if let Some(pref) = trim_non_empty(preferred).filter(|p| !p.eq_ignore_ascii_case("auto"))
        && !disabled_providers
            .iter()
            .any(|d| d.eq_ignore_ascii_case(&pref))
    {
        return Some(pref);
    }
    providers
        .iter()
        .find(|p| {
            !disabled_providers
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&p.id))
        })
        .or_else(|| providers.first())
        .map(|p| p.id.clone())
}

fn project_eval_key(selected_project: Option<&Project>) -> String {
    let Some(project) = selected_project else {
        return String::new();
    };
    let accounts: Vec<String> = project
        .default_accounts
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    format!(
        "{}|{}|{}|{}|{}|{}|{}",
        project.id,
        project.autonomy.as_deref().unwrap_or(""),
        project.default_provider.as_deref().unwrap_or(""),
        project.default_model.as_deref().unwrap_or(""),
        accounts.join(","),
        project.kill_switch,
        project.path
    )
}

impl PermissionScopeState {
    pub fn reset_for_connection(&mut self, generation: u64, connected: bool) {
        self.connection_generation = generation;
        self.connected = connected;
        self.host_mode = None;
        self.estop_active = None;
        self.raw_policy_settings_key.clear();
        self.active_session = None;
        self.user_selected_target = false;
        self.selected_target = PermissionScopeTarget::GlobalDefault;
        self.explicit_autonomy = PolicyAutonomyLevel::Full;
        self.eval_state = if connected {
            PermissionScopeEvalState::Idle
        } else {
            PermissionScopeEvalState::Offline
        };
        self.active_request_seq = None;
        self.active_request_target = None;
        self.active_request_session_id = None;
        self.last_eval_key = None;
        self.restored_inheritance_project_id = None;
    }

    pub fn invalidate_eval(&mut self) {
        self.active_request_seq = None;
        self.active_request_target = None;
        self.active_request_session_id = None;
        self.last_eval_key = None;
        self.eval_state = if self.connected {
            PermissionScopeEvalState::Idle
        } else {
            PermissionScopeEvalState::Offline
        };
    }

    pub fn set_connected(&mut self, connected: bool) -> bool {
        if self.connected == connected {
            return false;
        }
        self.connected = connected;
        self.active_request_seq = None;
        self.active_request_target = None;
        self.active_request_session_id = None;
        self.last_eval_key = None;
        if connected {
            if matches!(self.eval_state, PermissionScopeEvalState::Offline) {
                self.eval_state = PermissionScopeEvalState::Idle;
            }
        } else {
            self.eval_state = PermissionScopeEvalState::Offline;
        }
        true
    }

    pub fn set_runtime_safety(
        &mut self,
        host_mode: Option<HostMode>,
        estop_active: Option<bool>,
    ) -> bool {
        if self.host_mode == host_mode && self.estop_active == estop_active {
            return false;
        }
        self.host_mode = host_mode;
        self.estop_active = estop_active;
        self.invalidate_eval();
        true
    }

    pub fn set_raw_policy_settings_key(&mut self, key: String) -> bool {
        if self.raw_policy_settings_key == key {
            return false;
        }
        self.raw_policy_settings_key = key;
        self.invalidate_eval();
        true
    }

    pub fn set_active_session(&mut self, session: Option<PermissionScopeSessionContext>) -> bool {
        if self.active_session == session {
            return false;
        }
        let prev_id = self.active_session.as_ref().map(|s| s.session_id.as_str());
        let next_id = session.as_ref().map(|s| s.session_id.as_str());
        let prev_project = self
            .active_session
            .as_ref()
            .and_then(|s| s.project_id.as_deref());
        let next_project = session.as_ref().and_then(|s| s.project_id.as_deref());
        let scope_changed = prev_id != next_id || prev_project != next_project;
        self.active_session = session;
        if self.active_session.is_none()
            && self.selected_target == PermissionScopeTarget::Conversation
        {
            self.selected_target = PermissionScopeTarget::GlobalDefault;
            self.invalidate_eval();
        } else if scope_changed && self.selected_target == PermissionScopeTarget::Conversation {
            self.invalidate_eval();
        }
        true
    }

    pub fn select_target(&mut self, target: PermissionScopeTarget, has_project: bool) -> bool {
        let resolved = match target {
            PermissionScopeTarget::Conversation if self.active_session.is_none() => {
                if has_project {
                    PermissionScopeTarget::Project
                } else {
                    PermissionScopeTarget::GlobalDefault
                }
            }
            PermissionScopeTarget::Project if !has_project => PermissionScopeTarget::GlobalDefault,
            other => other,
        };
        let changed = self.selected_target != resolved;
        self.selected_target = resolved;
        self.user_selected_target = true;
        if changed {
            self.invalidate_eval();
        }
        changed
    }

    pub fn select_explicit_autonomy(&mut self, level: PolicyAutonomyLevel) -> bool {
        if self.explicit_autonomy == level {
            return false;
        }
        self.explicit_autonomy = level;
        if self.selected_target == PermissionScopeTarget::ExplicitRequest {
            self.invalidate_eval();
        }
        true
    }

    pub fn reconcile_target(&mut self, has_project: bool) {
        if !self.user_selected_target {
            let next = if has_project {
                PermissionScopeTarget::Project
            } else {
                PermissionScopeTarget::GlobalDefault
            };
            if self.selected_target != next {
                self.selected_target = next;
                self.invalidate_eval();
            }
            return;
        }
        if self.selected_target == PermissionScopeTarget::Conversation
            && self.active_session.is_none()
        {
            self.selected_target = if has_project {
                PermissionScopeTarget::Project
            } else {
                PermissionScopeTarget::GlobalDefault
            };
            self.invalidate_eval();
        } else if self.selected_target == PermissionScopeTarget::Project && !has_project {
            self.selected_target = PermissionScopeTarget::GlobalDefault;
            self.invalidate_eval();
        }
    }

    pub fn build_request(
        &self,
        selected_project: Option<&Project>,
        providers: &[PickerProvider],
        disabled_providers: &[String],
        preferred_agent_provider: Option<&str>,
        preferred_pm_provider: Option<&str>,
    ) -> Option<PolicyEvaluateRequest> {
        let fallback_agent =
            pick_default_provider(preferred_agent_provider, providers, disabled_providers);
        match self.selected_target {
            PermissionScopeTarget::Conversation => None,
            PermissionScopeTarget::GlobalDefault => {
                let provider = fallback_agent?;
                let mut req = PolicyEvaluateRequest::new(provider, PolicySurface::Session);
                req.role = Some("worker".to_string());
                Some(req)
            }
            PermissionScopeTarget::Project => {
                let project = selected_project?;
                let proj_provider = trim_non_empty(project.default_provider.as_deref())
                    .filter(|p| !p.eq_ignore_ascii_case("auto"));
                let provider = proj_provider.clone().or(fallback_agent)?;
                let mut req = PolicyEvaluateRequest::new(provider, PolicySurface::Session);
                if proj_provider.is_some() {
                    req.model = trim_non_empty(project.default_model.as_deref());
                }
                req.project_id = Some(project.id.clone());
                req.role = Some("worker".to_string());
                Some(req)
            }
            PermissionScopeTarget::ExplicitRequest => {
                let proj_provider = selected_project
                    .and_then(|p| trim_non_empty(p.default_provider.as_deref()))
                    .filter(|p| !p.eq_ignore_ascii_case("auto"));
                let provider = proj_provider.clone().or(fallback_agent)?;
                let mut req = PolicyEvaluateRequest::new(provider, PolicySurface::Session);
                if proj_provider.is_some() {
                    req.model =
                        selected_project.and_then(|p| trim_non_empty(p.default_model.as_deref()));
                }
                req.project_id = selected_project.map(|p| p.id.clone());
                req.role = Some("worker".to_string());
                req.autonomy = Some(self.explicit_autonomy.as_str().to_string());
                Some(req)
            }
            PermissionScopeTarget::ManagementRole => {
                let provider = pick_default_provider(
                    preferred_pm_provider.or(preferred_agent_provider),
                    providers,
                    disabled_providers,
                )?;
                let mut req = PolicyEvaluateRequest::new(provider, PolicySurface::Session);
                req.project_id = selected_project.map(|p| p.id.clone());
                req.role = Some("pm".to_string());
                Some(req)
            }
            PermissionScopeTarget::Unattended => {
                let provider = fallback_agent?;
                let mut req = PolicyEvaluateRequest::new(provider, PolicySurface::Automation);
                req.project_id = selected_project.map(|p| p.id.clone());
                Some(req)
            }
        }
    }

    fn runtime_safety_key(&self) -> (&'static str, &'static str) {
        let host = self.host_mode.map(HostMode::as_str).unwrap_or("unknown");
        let estop = match self.estop_active {
            Some(true) => "true",
            Some(false) => "false",
            None => "unknown",
        };
        (host, estop)
    }

    fn compute_conversation_request_and_key(
        &self,
        session_project: Option<&Project>,
        autonomy_settings_key: &str,
    ) -> Option<(String, String)> {
        let session = self.active_session.as_ref()?;
        let sid = session.session_id.trim();
        if sid.is_empty() {
            return None;
        }
        let (host_key, estop_key) = self.runtime_safety_key();
        let proj_id = session.project_id.as_deref().unwrap_or("");
        let proj_key = project_eval_key(session_project);
        let eval_key = format!(
            "{}:{}:{}:{}:{}:{}:{}:{}",
            self.connection_generation,
            PermissionScopeTarget::Conversation.id_slug(),
            sid,
            proj_id,
            host_key,
            estop_key,
            autonomy_settings_key,
            proj_key
        );
        Some((sid.to_string(), eval_key))
    }

    fn compute_request_and_key(
        &self,
        selected_project: Option<&Project>,
        providers: &[PickerProvider],
        disabled_providers: &[String],
        preferred_agent_provider: Option<&str>,
        preferred_pm_provider: Option<&str>,
        autonomy_settings_key: &str,
    ) -> Option<(PolicyEvaluateRequest, String)> {
        let req = self.build_request(
            selected_project,
            providers,
            disabled_providers,
            preferred_agent_provider,
            preferred_pm_provider,
        )?;
        let req_json = serde_json::to_string(&req).unwrap_or_default();
        let proj_key = project_eval_key(selected_project);
        let (host_key, estop_key) = self.runtime_safety_key();
        let eval_key = format!(
            "{}:{}:{}:{}:{}:{}:{}",
            self.connection_generation,
            self.selected_target.id_slug(),
            host_key,
            estop_key,
            req_json,
            autonomy_settings_key,
            proj_key
        );
        Some((req, eval_key))
    }

    pub fn invalidate_if_key_changed(
        &mut self,
        force: bool,
        selected_project: Option<&Project>,
        session_project: Option<&Project>,
        providers: &[PickerProvider],
        disabled_providers: &[String],
        preferred_agent_provider: Option<&str>,
        preferred_pm_provider: Option<&str>,
        autonomy_settings_key: &str,
    ) {
        self.reconcile_target(selected_project.is_some());
        if !self.connected {
            self.invalidate_eval();
            return;
        }
        let next_key = if self.selected_target == PermissionScopeTarget::Conversation {
            self.compute_conversation_request_and_key(session_project, autonomy_settings_key)
                .map(|(_, key)| key)
        } else {
            self.compute_request_and_key(
                selected_project,
                providers,
                disabled_providers,
                preferred_agent_provider,
                preferred_pm_provider,
                autonomy_settings_key,
            )
            .map(|(_, key)| key)
        };
        if force || self.last_eval_key != next_key {
            self.invalidate_eval();
        }
    }

    pub fn begin_evaluate_if_needed(
        &mut self,
        force: bool,
        selected_project: Option<&Project>,
        session_project: Option<&Project>,
        providers: &[PickerProvider],
        disabled_providers: &[String],
        preferred_agent_provider: Option<&str>,
        preferred_pm_provider: Option<&str>,
        autonomy_settings_key: &str,
    ) -> Option<(u64, PermissionScopeTarget, PermissionScopeRequest)> {
        self.reconcile_target(selected_project.is_some());
        if !self.connected {
            self.active_request_seq = None;
            self.active_request_target = None;
            self.active_request_session_id = None;
            self.last_eval_key = None;
            self.eval_state = PermissionScopeEvalState::Offline;
            return None;
        }
        let (request, eval_key, request_session_id) =
            if self.selected_target == PermissionScopeTarget::Conversation {
                let Some((session_id, eval_key)) = self
                    .compute_conversation_request_and_key(session_project, autonomy_settings_key)
                else {
                    self.active_request_seq = None;
                    self.active_request_target = None;
                    self.active_request_session_id = None;
                    self.last_eval_key = None;
                    self.eval_state = PermissionScopeEvalState::Unavailable {
                        detail: String::new(),
                    };
                    return None;
                };
                (
                    PermissionScopeRequest::SessionSnapshot {
                        session_id: session_id.clone(),
                    },
                    eval_key,
                    Some(session_id),
                )
            } else {
                let Some((req, eval_key)) = self.compute_request_and_key(
                    selected_project,
                    providers,
                    disabled_providers,
                    preferred_agent_provider,
                    preferred_pm_provider,
                    autonomy_settings_key,
                ) else {
                    self.active_request_seq = None;
                    self.active_request_target = None;
                    self.active_request_session_id = None;
                    self.last_eval_key = None;
                    self.eval_state = PermissionScopeEvalState::Unavailable {
                        detail: String::new(),
                    };
                    return None;
                };
                (PermissionScopeRequest::PolicyEvaluate(req), eval_key, None)
            };
        if !force && self.last_eval_key.as_deref() == Some(eval_key.as_str()) {
            return None;
        }
        self.request_seq = self.request_seq.wrapping_add(1).max(1);
        let seq = self.request_seq;
        self.active_request_seq = Some(seq);
        self.active_request_target = Some(self.selected_target);
        self.active_request_session_id = request_session_id;
        self.last_eval_key = Some(eval_key);
        self.eval_state = PermissionScopeEvalState::Loading;
        Some((seq, self.selected_target, request))
    }

    pub fn apply_response(
        &mut self,
        connection: u64,
        seq: u64,
        target: PermissionScopeTarget,
        result: Result<PolicyEvaluateResponse, String>,
    ) -> bool {
        if !self.connected
            || connection != self.connection_generation
            || self.active_request_seq != Some(seq)
            || self.active_request_target != Some(target)
            || self.selected_target != target
            || self.selected_target == PermissionScopeTarget::Conversation
        {
            return false;
        }
        self.active_request_seq = None;
        self.active_request_target = None;
        self.active_request_session_id = None;
        match result {
            Ok(response) => {
                if response_has_complete_explanation(&response) {
                    self.eval_state = PermissionScopeEvalState::Evaluated { response };
                } else {
                    self.eval_state = PermissionScopeEvalState::LegacyServer { response };
                }
            }
            Err(detail) => {
                self.eval_state = PermissionScopeEvalState::Unavailable { detail };
            }
        }
        true
    }

    pub fn apply_conversation_response(
        &mut self,
        connection: u64,
        seq: u64,
        target: PermissionScopeTarget,
        session_id: &str,
        result: Result<Option<String>, String>,
    ) -> bool {
        if !self.connected
            || connection != self.connection_generation
            || self.active_request_seq != Some(seq)
            || self.active_request_target != Some(target)
            || self.selected_target != target
            || target != PermissionScopeTarget::Conversation
            || self.active_request_session_id.as_deref() != Some(session_id)
            || self.active_session.as_ref().map(|s| s.session_id.as_str()) != Some(session_id)
        {
            return false;
        }
        self.active_request_seq = None;
        self.active_request_target = None;
        self.active_request_session_id = None;
        match result {
            Ok(raw_effective) => {
                if let Some(effective_autonomy) =
                    parse_server_effective_autonomy(raw_effective.as_deref())
                {
                    self.eval_state = PermissionScopeEvalState::ConversationEvaluated {
                        session_id: session_id.to_string(),
                        effective_autonomy,
                    };
                } else {
                    self.eval_state = PermissionScopeEvalState::Unavailable {
                        detail: String::new(),
                    };
                }
            }
            Err(detail) => {
                self.eval_state = PermissionScopeEvalState::Unavailable { detail };
            }
        }
        true
    }

    pub fn is_install_origin_unknown(&self) -> bool {
        match &self.eval_state {
            PermissionScopeEvalState::Evaluated { response }
            | PermissionScopeEvalState::LegacyServer { response } => {
                !response.allowed
                    && response.code.as_deref() == Some(desk_protocol::INSTALL_ORIGIN_UNKNOWN_CODE)
            }
            _ => false,
        }
    }

    fn build_conversation_view_model(&self, lang: NaraDisplayLang) -> PermissionScopeViewModel {
        if !self.connected || matches!(self.eval_state, PermissionScopeEvalState::Offline) {
            return PermissionScopeViewModel {
                badge_glyph: "!",
                badge_label: lang.text("확인 불가", "Unavailable").to_string(),
                badge_tone: StatusTone::Failed,
                requested_text: lang
                    .text("미확인 · 오프라인", "Unverified · offline")
                    .to_string(),
                effective_text: lang
                    .text("확인 불가 (허용 추측 안 함)", "Unavailable (no allow guess)")
                    .to_string(),
                effective_tone: StatusTone::Failed,
                reason_text: lang
                    .text(
                        "서버 연결이 끊겨 이 대화의 현재 적용 권한을 확인할 수 없습니다. 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
                        "Disconnected from the server, so this chat's effective access is unavailable. Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 writes.",
                    )
                    .to_string(),
                chain: vec![
                    (
                        lang.text("정책 조회: 오프라인", "Policy lookup: offline")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                    (
                        lang.text("실제 적용: 확인 불가", "Effective: unavailable")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                ],
                selected_level: None,
                effective_level: None,
                can_clear_project_override: false,
                show_offline_or_unavailable: true,
            };
        }

        if self.estop_active == Some(true)
            || matches!(self.host_mode, Some(mode) if mode != HostMode::Normal)
        {
            let estop_blocked = self.estop_active == Some(true);
            let reason_text = if estop_blocked {
                lang.text(
                    "전체 긴급 정지(estop_active)가 켜져 있어 실행이 차단됩니다. 정지가 풀리기 전까지 허용을 추측하지 않습니다.",
                    "Emergency stop (estop_active) is active and blocks execution. Access is not guessed until released.",
                )
            } else {
                lang.text(
                    "호스트 안전 보류 상태(host_boot_hold)에서는 실행이 차단됩니다. 정상 복귀 전까지 허용을 추측하지 않습니다.",
                    "Host safety hold (host_boot_hold) blocks execution. Access is not guessed until normal mode resumes.",
                )
            };
            return PermissionScopeViewModel {
                badge_glyph: "!",
                badge_label: lang.text("확인 불가", "Unavailable").to_string(),
                badge_tone: StatusTone::Failed,
                requested_text: lang
                    .text(
                        "미확인 (기존 대화 직접 조회 보류)",
                        "Unverified (existing chat lookup deferred)",
                    )
                    .to_string(),
                effective_text: lang
                    .text(
                        "확인 불가 · 실행 정지 중",
                        "Unavailable · execution stopped",
                    )
                    .to_string(),
                effective_tone: StatusTone::Failed,
                reason_text: reason_text.to_string(),
                chain: vec![
                    (
                        if estop_blocked {
                            lang.text("안전 정지: 긴급 정지", "Safety stop: emergency stop")
                        } else {
                            lang.text("안전 정지: 기동 보류", "Safety stop: boot hold")
                        }
                        .to_string(),
                        ChainStepTone::Unknown,
                    ),
                    (
                        lang.text("실제 적용: 확인 불가", "Effective: unavailable")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                ],
                selected_level: None,
                effective_level: None,
                can_clear_project_override: false,
                show_offline_or_unavailable: true,
            };
        }

        if self.host_mode.is_none() || self.estop_active.is_none() {
            return PermissionScopeViewModel {
                badge_glyph: "!",
                badge_label: lang.text("확인 불가", "Unavailable").to_string(),
                badge_tone: StatusTone::Failed,
                requested_text: lang
                    .text(
                        "미확인 (기존 대화 직접 조회 보류)",
                        "Unverified (existing chat lookup deferred)",
                    )
                    .to_string(),
                effective_text: lang
                    .text("확인 불가 (허용 추측 안 함)", "Unavailable (no allow guess)")
                    .to_string(),
                effective_tone: StatusTone::Failed,
                reason_text: lang
                    .text(
                        "현재 연결된 서버의 안전 상태(호스트 모드·긴급 정지)가 아직 확인되지 않아 허용 범위를 추측하지 않습니다. 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
                        "The connected server's safety state (host mode and emergency stop) is not confirmed yet, so effective access is not guessed. Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 writes.",
                    )
                    .to_string(),
                chain: vec![
                    (
                        lang.text("안전 상태: 미확인", "Safety state: unverified")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                    (
                        lang.text("실제 적용: 확인 불가", "Effective: unavailable")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                ],
                selected_level: None,
                effective_level: None,
                can_clear_project_override: false,
                show_offline_or_unavailable: true,
            };
        }

        match &self.eval_state {
            PermissionScopeEvalState::Idle => PermissionScopeViewModel {
                badge_glyph: "○",
                badge_label: lang.text("미확인", "Unverified").to_string(),
                badge_tone: StatusTone::Idle,
                requested_text: lang
                    .text(
                        "미확인 (기존 대화 직접 조회 보류)",
                        "Unverified (existing chat lookup deferred)",
                    )
                    .to_string(),
                effective_text: lang
                    .text("확인 불가 (허용 추측 안 함)", "Unavailable (no allow guess)")
                    .to_string(),
                effective_tone: StatusTone::Idle,
                reason_text: lang
                    .text(
                        "아직 이 대화의 현재 적용 권한을 서버에서 새로 확인하지 않았습니다. ‘다시 확인’으로 조회할 수 있으며 작업 시작·권한 확대·저장은 0건입니다.",
                        "This chat's current effective access has not been freshly confirmed from the server yet. Use Recheck to read it; it starts 0 tasks, performs 0 escalations, and writes 0 settings.",
                    )
                    .to_string(),
                chain: vec![
                    (
                        lang.text("대화 적용 권한: 대기", "Chat effective access: idle")
                            .to_string(),
                        ChainStepTone::Neutral,
                    ),
                    (
                        lang.text("실제 적용: 미확인", "Effective: unverified")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                ],
                selected_level: None,
                effective_level: None,
                can_clear_project_override: false,
                show_offline_or_unavailable: false,
            },
            PermissionScopeEvalState::Loading => PermissionScopeViewModel {
                badge_glyph: "●",
                badge_label: lang.text("확인 중", "Checking").to_string(),
                badge_tone: StatusTone::Running,
                requested_text: lang
                    .text(
                        "미확인 (기존 대화 직접 조회 보류)",
                        "Unverified (existing chat lookup deferred)",
                    )
                    .to_string(),
                effective_text: lang
                    .text("확인 중 (허용 추측 안 함)", "Checking (no allow guess)")
                    .to_string(),
                effective_tone: StatusTone::Running,
                reason_text: lang
                    .text(
                        "서버에서 이 대화의 현재 적용 권한(effectiveAutonomy)을 조회하고 있습니다. 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
                        "Reading this chat's current effectiveAutonomy from the server. Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 writes.",
                    )
                    .to_string(),
                chain: vec![(
                    lang.text("대화 적용 권한: 조회 중", "Chat effective access: checking")
                        .to_string(),
                    ChainStepTone::Neutral,
                )],
                selected_level: None,
                effective_level: None,
                can_clear_project_override: false,
                show_offline_or_unavailable: false,
            },
            PermissionScopeEvalState::ConversationEvaluated {
                session_id,
                effective_autonomy,
            } if self
                .active_session
                .as_ref()
                .is_some_and(|s| s.session_id == *session_id) =>
            {
                let effective_label = autonomy_level_short_label(*effective_autonomy, lang);
                PermissionScopeViewModel {
                    badge_glyph: "•",
                    badge_label: lang
                        .text("현재 대화 적용값", "Current chat effective")
                        .to_string(),
                    badge_tone: StatusTone::Idle,
                    requested_text: lang
                        .text(
                            "미확인 (기존 대화 직접 조회 보류)",
                            "Unverified (existing chat lookup deferred)",
                        )
                        .to_string(),
                    effective_text: effective_label.to_string(),
                    effective_tone: StatusTone::Running,
                    reason_text: lang
                        .text(
                            "서버가 이 대화에 계산해 보낸 현재 적용 권한(effectiveAutonomy)입니다. 선택 출처·제한 사유·프로바이더/모델 차단 여부는 기존 대화 직접 조회 보류에 따라 추측하지 않고 미확인으로 표시합니다.",
                            "Shows the current effectiveAutonomy sent by the server for this chat. Source, restriction reasons, and provider/model blocks stay unverified because direct lookup for existing chats is deferred.",
                        )
                        .to_string(),
                    chain: vec![
                        (
                            lang.text("선택 출처: 미확인", "Source: unverified")
                                .to_string(),
                            ChainStepTone::Neutral,
                        ),
                        (
                            lang.text("제한 사유: 미확인", "Restrictions: unverified")
                                .to_string(),
                            ChainStepTone::Neutral,
                        ),
                        (
                            lang_format!(
                                lang,
                                "실제 적용: {effective_label}",
                                "Effective: {effective_label}"
                            ),
                            ChainStepTone::Final,
                        ),
                    ],
                    selected_level: None,
                    effective_level: Some(*effective_autonomy),
                    can_clear_project_override: false,
                    show_offline_or_unavailable: false,
                }
            }
            PermissionScopeEvalState::Unavailable { detail } => {
                Self::conversation_unavailable_view_model(detail, lang)
            }
            _ => Self::conversation_unavailable_view_model("", lang),
        }
    }

    fn conversation_unavailable_view_model(
        detail: &str,
        lang: NaraDisplayLang,
    ) -> PermissionScopeViewModel {
        let reason_text = if detail.trim().is_empty() {
            lang.text(
                "서버 응답에 이 대화의 현재 적용 권한(effectiveAutonomy)이 없거나 인식할 수 없어 허용 범위를 추측하지 않습니다. 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
                "The server did not provide a valid effectiveAutonomy for this chat, so effective access is not guessed. Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 writes.",
            )
            .to_string()
        } else {
            lang_format!(
                lang,
                "서버 단절 또는 오류로 이 대화의 현재 적용 권한을 확인하지 못했습니다({}). 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
                "Failed to read this chat's effective access ({}). Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 writes.",
                detail.trim()
            )
        };
        PermissionScopeViewModel {
            badge_glyph: "!",
            badge_label: lang.text("확인 불가", "Unavailable").to_string(),
            badge_tone: StatusTone::Failed,
            requested_text: lang.text("미확인", "Unverified").to_string(),
            effective_text: lang
                .text(
                    "확인 불가 (허용 추측 안 함)",
                    "Unavailable (no allow guess)",
                )
                .to_string(),
            effective_tone: StatusTone::Failed,
            reason_text,
            chain: vec![
                (
                    lang.text(
                        "대화 적용 권한: 미확인",
                        "Chat effective access: unverified",
                    )
                    .to_string(),
                    ChainStepTone::Unknown,
                ),
                (
                    lang.text("실제 적용: 확인 불가", "Effective: unavailable")
                        .to_string(),
                    ChainStepTone::Unknown,
                ),
            ],
            selected_level: None,
            effective_level: None,
            can_clear_project_override: false,
            show_offline_or_unavailable: true,
        }
    }

    fn build_view_model(
        &self,
        selected_project: Option<&Project>,
        lang: NaraDisplayLang,
    ) -> PermissionScopeViewModel {
        if self.selected_target == PermissionScopeTarget::Conversation {
            return self.build_conversation_view_model(lang);
        }

        let project_name = selected_project.map(|p| p.name.as_str());
        let project_has_override = selected_project
            .and_then(|p| p.autonomy.as_deref())
            .map(str::trim)
            .is_some_and(|v| !v.is_empty());
        let restored_this_project = selected_project.is_some_and(|p| {
            self.restored_inheritance_project_id.as_deref() == Some(p.id.as_str())
                && !project_has_override
        });

        match &self.eval_state {
            PermissionScopeEvalState::Idle | PermissionScopeEvalState::ConversationEvaluated { .. } => PermissionScopeViewModel {
                badge_glyph: "○",
                badge_label: lang.text("미확인", "Unverified").to_string(),
                badge_tone: StatusTone::Idle,
                requested_text: lang.text("미확인", "Unverified").to_string(),
                effective_text: lang
                    .text("확인 불가 (허용 추측 안 함)", "Unavailable (no allow guess)")
                    .to_string(),
                effective_tone: StatusTone::Idle,
                reason_text: lang
                    .text(
                        "아직 서버 정책 조회 결과가 없습니다. ‘다시 확인’으로 조회할 수 있으며 작업 시작·권한 확대·저장은 0건입니다.",
                        "No server policy evaluation result yet. Use Recheck to query; it starts 0 tasks, performs 0 escalations, and writes 0 settings.",
                    )
                    .to_string(),
                chain: vec![
                    (
                        lang.text("정책 조회: 대기", "Policy lookup: idle").to_string(),
                        ChainStepTone::Neutral,
                    ),
                    (
                        lang.text("실제 적용: 미확인", "Effective: unverified")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                ],
                selected_level: None,
                effective_level: None,
                can_clear_project_override: false,
                show_offline_or_unavailable: false,
            },
            PermissionScopeEvalState::Loading => PermissionScopeViewModel {
                badge_glyph: "●",
                badge_label: lang.text("확인 중", "Checking").to_string(),
                badge_tone: StatusTone::Running,
                requested_text: lang.text("조회 중...", "Checking...").to_string(),
                effective_text: lang
                    .text("확인 중 (허용 추측 안 함)", "Checking (no allow guess)")
                    .to_string(),
                effective_tone: StatusTone::Running,
                reason_text: lang
                    .text(
                        "실행 직전 서버 정책 판정(POST /api/policy/evaluate)을 조회하고 있습니다.",
                        "Querying server policy evaluation (POST /api/policy/evaluate).",
                    )
                    .to_string(),
                chain: vec![(
                    lang.text("정책 조회: 진행 중", "Policy lookup: checking")
                        .to_string(),
                    ChainStepTone::Neutral,
                )],
                selected_level: None,
                effective_level: None,
                can_clear_project_override: false,
                show_offline_or_unavailable: false,
            },
            PermissionScopeEvalState::Offline => PermissionScopeViewModel {
                badge_glyph: "!",
                badge_label: lang.text("확인 불가", "Unavailable").to_string(),
                badge_tone: StatusTone::Failed,
                requested_text: lang
                    .text("미확인 · 오프라인", "Unverified · offline")
                    .to_string(),
                effective_text: lang
                    .text("확인 불가 (허용 추측 안 함)", "Unavailable (no allow guess)")
                    .to_string(),
                effective_tone: StatusTone::Failed,
                reason_text: lang
                    .text(
                        "서버 연결이 끊겨 정책 조회 결과를 받지 못했습니다. 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
                        "Disconnected from the server, so policy evaluation is unavailable. Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 writes.",
                    )
                    .to_string(),
                chain: vec![
                    (
                        lang.text("정책 조회: 오프라인", "Policy lookup: offline")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                    (
                        lang.text("실제 적용: 확인 불가", "Effective: unavailable")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                ],
                selected_level: None,
                effective_level: None,
                can_clear_project_override: false,
                show_offline_or_unavailable: true,
            },
            PermissionScopeEvalState::Unavailable { detail } => PermissionScopeViewModel {
                badge_glyph: "!",
                badge_label: lang.text("확인 불가", "Unavailable").to_string(),
                badge_tone: StatusTone::Failed,
                requested_text: lang.text("미확인", "Unverified").to_string(),
                effective_text: lang
                    .text("확인 불가 (허용 추측 안 함)", "Unavailable (no allow guess)")
                    .to_string(),
                effective_tone: StatusTone::Failed,
                reason_text: if detail.trim().is_empty() {
                    lang.text(
                        "서버 단절 또는 오류로 정책 조회 결과를 받지 못했습니다. 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
                        "Policy evaluation failed or the server is unreachable. Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 writes.",
                    )
                    .to_string()
                } else {
                    lang_format!(
                        lang,
                        "서버 단절 또는 오류로 정책 조회 결과를 받지 못했습니다({}). 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
                        "Policy evaluation failed ({}). Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 writes.",
                        detail.trim()
                    )
                },
                chain: vec![
                    (
                        lang.text("정책 조회: 실패", "Policy lookup: failed")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                    (
                        lang.text("실제 적용: 확인 불가", "Effective: unavailable")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ),
                ],
                selected_level: None,
                effective_level: None,
                can_clear_project_override: false,
                show_offline_or_unavailable: true,
            },
            PermissionScopeEvalState::LegacyServer { response } => {
                let deny_code = (!response.allowed)
                    .then(|| trim_non_empty(response.code.as_deref()))
                    .flatten();
                let reason_text = match deny_code {
                    Some(code) if code == desk_protocol::INSTALL_ORIGIN_UNKNOWN_CODE => lang
                        .text(
                            "설치 출처가 확인되지 않아 모델 허용 목록이 잠겨 있어요. 소유자 확인 복구 후 정책을 다시 확인해 주세요.",
                            "Installation origin is unverified, so the model allowlist is locked. Complete owner recovery and recheck policy.",
                        )
                        .to_string(),
                    Some(code) => lang_format!(
                        lang,
                        "구버전 서버에서 권한 출처와 제한 사유를 제공하지 않아 실제 허용 범위를 추측하지 않습니다({code}). 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
                        "The connected legacy server does not provide autonomy source or restriction fields ({code}), so effective access is not guessed. Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 writes."
                    ),
                    None => lang
                        .text(
                            "구버전 서버에서 권한 출처와 제한 사유를 제공하지 않아 실제 허용 범위를 추측하지 않습니다. 설정 조회만으로 작업 시작·권한 확대·저장은 0건입니다.",
                            "The connected legacy server does not provide autonomy source or restriction fields, so effective access is not guessed. Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 writes."
                        )
                        .to_string(),
                };
                PermissionScopeViewModel {
                    badge_glyph: "!",
                    badge_label: lang.text("확인 불가", "Unavailable").to_string(),
                    badge_tone: StatusTone::Failed,
                    requested_text: lang
                        .text("미확인 (구버전 서버)", "Unverified (legacy server)")
                        .to_string(),
                    effective_text: lang
                        .text("확인 불가 (허용 추측 안 함)", "Unavailable (no allow guess)")
                        .to_string(),
                    effective_tone: StatusTone::Failed,
                    reason_text,
                    chain: vec![
                        (
                            lang.text("정책 조회: 구버전 서버", "Policy lookup: legacy server")
                                .to_string(),
                            ChainStepTone::Unknown,
                        ),
                        (
                            lang.text("실제 적용: 확인 불가", "Effective: unavailable")
                                .to_string(),
                            ChainStepTone::Unknown,
                        ),
                    ],
                    selected_level: None,
                    effective_level: None,
                    can_clear_project_override: false,
                    show_offline_or_unavailable: true,
                }
            }
            PermissionScopeEvalState::Evaluated { response } => {
                let Some(requested) = response.requested_autonomy else {
                    return PermissionScopeViewModel {
                        badge_glyph: "!",
                        badge_label: lang.text("확인 불가", "Unavailable").to_string(),
                        badge_tone: StatusTone::Failed,
                        requested_text: lang.text("미확인", "Unverified").to_string(),
                        effective_text: lang
                            .text("확인 불가 (허용 추측 안 함)", "Unavailable (no allow guess)")
                            .to_string(),
                        effective_tone: StatusTone::Failed,
                        reason_text: lang
                            .text(
                                "서버 응답에 요청 권한 값이 없어 확인할 수 없습니다.",
                                "Server response omitted requested autonomy.",
                            )
                            .to_string(),
                        chain: vec![(
                            lang.text("실제 적용: 확인 불가", "Effective: unavailable")
                                .to_string(),
                            ChainStepTone::Unknown,
                        )],
                        selected_level: None,
                        effective_level: None,
                        can_clear_project_override: false,
                        show_offline_or_unavailable: true,
                    };
                };
                let source = response
                    .requested_autonomy_source
                    .unwrap_or(PolicyAutonomySource::Unknown);
                let restrictions = response.autonomy_restrictions.as_deref().unwrap_or(&[]);
                let requested_label = autonomy_level_short_label(requested, lang);
                let source_label =
                    autonomy_source_label(source, self.selected_target, project_name, lang);
                let requested_text = format!("{requested_label} · {source_label}");

                let mut chain = Vec::with_capacity(restrictions.len() + 2);
                chain.push((
                    format!(
                        "{}: {}",
                        autonomy_source_step_label(source, lang),
                        requested_label
                    ),
                    if restrictions.is_empty() && source == PolicyAutonomySource::ProjectOverride {
                        ChainStepTone::Final
                    } else {
                        ChainStepTone::Neutral
                    },
                ));
                for restriction in restrictions {
                    chain.push((
                        format!(
                            "{}: {}",
                            restriction_step_label(restriction.reason, lang),
                            autonomy_level_short_label(restriction.cap, lang)
                        ),
                        ChainStepTone::Cap,
                    ));
                }

                if !response.allowed {
                    let code = response.code.as_deref().unwrap_or("denied");
                    let server_reason = if code == desk_protocol::INSTALL_ORIGIN_UNKNOWN_CODE {
                        lang.text(
                            "설치 출처가 확인되지 않아 모델 허용 목록이 잠겨 있어요. 소유자 확인 복구 후 정책을 다시 확인해 주세요.",
                            "Installation origin is unverified, so the model allowlist is locked. Complete owner recovery and recheck policy.",
                        )
                        .to_string()
                    } else {
                        response
                            .reason
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| {
                                lang_format!(
                                    lang,
                                    "서버 정책 판정에서 실행이 거부되었습니다({code}).",
                                    "Execution is blocked by server policy ({code})."
                                )
                            })
                    };
                    chain.push((
                        lang_format!(lang, "실제 적용: 차단 ({code})", "Effective: blocked ({code})"),
                        ChainStepTone::Unknown,
                    ));
                    return PermissionScopeViewModel {
                        badge_glyph: "!",
                        badge_label: lang.text("실행 차단", "Blocked").to_string(),
                        badge_tone: StatusTone::Failed,
                        requested_text,
                        effective_text: lang_format!(
                            lang,
                            "확인 불가 · 차단됨 ({code})",
                            "Unavailable · blocked ({code})"
                        ),
                        effective_tone: StatusTone::Failed,
                        reason_text: server_reason,
                        chain,
                        selected_level: Some(requested),
                        effective_level: None,
                        can_clear_project_override: self.selected_target
                            == PermissionScopeTarget::Project
                            && project_has_override
                            && source == PolicyAutonomySource::ProjectOverride,
                        show_offline_or_unavailable: false,
                    };
                }

                let Some(effective) = response.effective_autonomy else {
                    chain.push((
                        lang.text("실제 적용: 확인 불가", "Effective: unavailable")
                            .to_string(),
                        ChainStepTone::Unknown,
                    ));
                    return PermissionScopeViewModel {
                        badge_glyph: "!",
                        badge_label: lang.text("확인 불가", "Unavailable").to_string(),
                        badge_tone: StatusTone::Failed,
                        requested_text,
                        effective_text: lang
                            .text("확인 불가 (허용 추측 안 함)", "Unavailable (no allow guess)")
                            .to_string(),
                        effective_tone: StatusTone::Failed,
                        reason_text: lang
                            .text(
                                "서버 응답에 실제 적용 권한 값이 없어 허용 여부를 추측하지 않습니다.",
                                "Server response omitted effective autonomy; access is not guessed.",
                            )
                            .to_string(),
                        chain,
                        selected_level: None,
                        effective_level: None,
                        can_clear_project_override: false,
                        show_offline_or_unavailable: true,
                    };
                };

                let effective_label = autonomy_level_short_label(effective, lang);
                chain.push((
                    lang_format!(lang, "실제 적용: {effective_label}", "Effective: {effective_label}"),
                    ChainStepTone::Final,
                ));

                let (badge_glyph, badge_label, badge_tone, effective_tone) =
                    if !restrictions.is_empty() {
                        if restrictions
                            .iter()
                            .any(|r| r.reason == PolicyAutonomyRestrictionReason::UnattendedCap)
                        {
                            (
                                "!",
                                lang.text("무인 상한 적용", "Unattended cap").to_string(),
                                StatusTone::Needs,
                                StatusTone::Needs,
                            )
                        } else if restrictions
                            .iter()
                            .any(|r| r.reason == PolicyAutonomyRestrictionReason::RoleReadOnly)
                        {
                            (
                                "○",
                                lang.text("관리 역할 제한", "Role limited").to_string(),
                                StatusTone::Idle,
                                StatusTone::Idle,
                            )
                        } else {
                            (
                                "!",
                                lang.text("상한으로 낮춤", "Capped").to_string(),
                                StatusTone::Needs,
                                StatusTone::Needs,
                            )
                        }
                    } else {
                        match source {
                            PolicyAutonomySource::ProjectOverride => (
                                "●",
                                lang.text("프로젝트 예외", "Project override").to_string(),
                                StatusTone::Needs,
                                StatusTone::Needs,
                            ),
                            PolicyAutonomySource::RoleDefault => (
                                "○",
                                lang.text("관리 역할 제한", "Role limited").to_string(),
                                StatusTone::Idle,
                                StatusTone::Idle,
                            ),
                            PolicyAutonomySource::GlobalDefault
                                if self.selected_target == PermissionScopeTarget::Project
                                    && restored_this_project =>
                            {
                                (
                                    "✓",
                                    lang.text("상속 복귀됨", "Inheritance restored").to_string(),
                                    StatusTone::Done,
                                    StatusTone::Done,
                                )
                            }
                            PolicyAutonomySource::GlobalDefault => (
                                "✓",
                                lang.text("전체 기본 상속", "Global default").to_string(),
                                StatusTone::Done,
                                StatusTone::Done,
                            ),
                            PolicyAutonomySource::Request => (
                                "✓",
                                lang.text("대화 명시값", "Chat selection").to_string(),
                                StatusTone::Done,
                                if effective == PolicyAutonomyLevel::Full {
                                    StatusTone::Failed
                                } else {
                                    StatusTone::Done
                                },
                            ),
                            PolicyAutonomySource::AutomationApproved => (
                                "●",
                                lang.text("자동화 승인값", "Automation approved").to_string(),
                                StatusTone::Needs,
                                StatusTone::Needs,
                            ),
                            PolicyAutonomySource::SurfaceDefault => (
                                "✓",
                                lang.text("기본값 적용", "Surface default").to_string(),
                                StatusTone::Done,
                                StatusTone::Done,
                            ),
                            PolicyAutonomySource::Unknown => (
                                "○",
                                lang.text("미확인", "Unverified").to_string(),
                                StatusTone::Idle,
                                StatusTone::Idle,
                            ),
                        }
                    };

                let reason_text = if !restrictions.is_empty() {
                    restrictions
                        .iter()
                        .map(|r| restriction_reason_sentence(*r, lang))
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    match source {
                        PolicyAutonomySource::ProjectOverride => lang
                            .text(
                                "이 프로젝트의 명시값이 전체 기본보다 우선합니다.",
                                "This project's explicit setting overrides the global default.",
                            )
                            .to_string(),
                        PolicyAutonomySource::RoleDefault => lang_format!(
                            lang,
                            "관리 역할(PM)은 대화 명시값이 없으면 '{effective_label}'으로 고정됩니다.",
                            "Manager role (PM) defaults to '{effective_label}' unless overridden."
                        ),
                        PolicyAutonomySource::GlobalDefault
                            if self.selected_target == PermissionScopeTarget::Project
                                && restored_this_project =>
                        {
                            lang_format!(
                                lang,
                                "프로젝트 예외를 지워 이 프로젝트만 전체 기본('{effective_label}')을 상속합니다.",
                                "Cleared the project override; only this project now inherits the global default ('{effective_label}')."
                            )
                        }
                        PolicyAutonomySource::GlobalDefault => lang_format!(
                            lang,
                            "프로젝트 예외와 대화 명시값이 없어 전체 기본('{effective_label}')을 상속합니다.",
                            "Inherits the global default ('{effective_label}') because no project or chat override is set."
                        ),
                        PolicyAutonomySource::Request => lang_format!(
                            lang,
                            "요청한 권한('{effective_label}')이 상한 범위 안에서 그대로 적용됩니다.",
                            "Requested permission ('{effective_label}') applies within configured caps."
                        ),
                        PolicyAutonomySource::AutomationApproved => lang_format!(
                            lang,
                            "자동화에 승인된 권한('{effective_label}')이 적용됩니다.",
                            "Approved automation permission ('{effective_label}') applies."
                        ),
                        PolicyAutonomySource::SurfaceDefault => lang_format!(
                            lang,
                            "별도 명시값이 없어 실행 표면 기본값('{effective_label}')이 적용됩니다.",
                            "No explicit override; surface default ('{effective_label}') applies."
                        ),
                        PolicyAutonomySource::Unknown => lang
                            .text("권한 출처를 확인할 수 없습니다.", "Permission source is unverified.")
                            .to_string(),
                    }
                };

                PermissionScopeViewModel {
                    badge_glyph,
                    badge_label,
                    badge_tone,
                    requested_text,
                    effective_text: effective_label.to_string(),
                    effective_tone,
                    reason_text,
                    chain,
                    selected_level: Some(requested),
                    effective_level: Some(effective),
                    can_clear_project_override: self.selected_target
                        == PermissionScopeTarget::Project
                        && project_has_override
                        && source == PolicyAutonomySource::ProjectOverride,
                    show_offline_or_unavailable: false,
                }
            }
        }
    }
}

impl SettingsPane {
    pub fn set_permission_scope_connection(
        &mut self,
        generation: u64,
        connected: bool,
        cx: &mut Context<Self>,
    ) {
        self.permission_scope
            .reset_for_connection(generation, connected);
        cx.notify();
    }

    pub fn set_permission_scope_connected(&mut self, connected: bool, cx: &mut Context<Self>) {
        if self.permission_scope.set_connected(connected) {
            if connected && self.active_tab == SettingsTab::Environment {
                self.refresh_permission_scope_if_needed(true, cx);
            }
            cx.notify();
        }
    }

    pub fn prepare_permission_scope_for_open(
        &mut self,
        connected: bool,
        host_mode: Option<HostMode>,
        estop_active: Option<bool>,
        session: Option<PermissionScopeSessionContext>,
    ) {
        self.permission_scope.set_connected(connected);
        self.permission_scope
            .set_runtime_safety(host_mode, estop_active);
        self.permission_scope.set_active_session(session);
    }

    pub fn set_permission_scope_snapshot_inputs(
        &mut self,
        host_mode: Option<HostMode>,
        estop_active: Option<bool>,
        session: Option<PermissionScopeSessionContext>,
        invalidate_conversation: bool,
    ) {
        self.permission_scope
            .set_runtime_safety(host_mode, estop_active);
        self.permission_scope.set_active_session(session);
        if invalidate_conversation
            && self.permission_scope.selected_target == PermissionScopeTarget::Conversation
        {
            self.permission_scope.invalidate_eval();
        }
    }

    pub fn set_permission_scope_runtime_safety(
        &mut self,
        host_mode: Option<HostMode>,
        estop_active: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if self
            .permission_scope
            .set_runtime_safety(host_mode, estop_active)
        {
            if self.active_tab == SettingsTab::Environment {
                self.refresh_permission_scope_if_needed(false, cx);
            }
            cx.notify();
        }
    }

    pub fn set_permission_scope_session_context(
        &mut self,
        session: Option<PermissionScopeSessionContext>,
        cx: &mut Context<Self>,
    ) {
        let changed = self.permission_scope.set_active_session(session);
        if changed {
            if self.active_tab == SettingsTab::Environment {
                self.refresh_permission_scope_if_needed(false, cx);
            }
            cx.notify();
        }
    }

    pub fn invalidate_permission_scope_conversation(&mut self, cx: &mut Context<Self>) {
        if self.permission_scope.selected_target == PermissionScopeTarget::Conversation {
            self.permission_scope.invalidate_eval();
            if self.active_tab == SettingsTab::Environment {
                self.refresh_permission_scope_if_needed(true, cx);
            }
            cx.notify();
        }
    }

    pub fn select_permission_scope_target(
        &mut self,
        target: PermissionScopeTarget,
        cx: &mut Context<Self>,
    ) {
        let has_project = self.selected_project_for_permission_scope().is_some();
        self.permission_scope.select_target(target, has_project);
        self.refresh_permission_scope_if_needed(true, cx);
        cx.notify();
    }

    pub fn select_permission_scope_explicit_autonomy(
        &mut self,
        level: PolicyAutonomyLevel,
        cx: &mut Context<Self>,
    ) {
        if self.permission_scope.select_explicit_autonomy(level) {
            if self.active_tab == SettingsTab::Environment {
                self.refresh_permission_scope_if_needed(true, cx);
            }
            cx.notify();
        }
    }

    pub fn apply_policy_evaluation(
        &mut self,
        connection: u64,
        seq: u64,
        target: PermissionScopeTarget,
        result: Result<PolicyEvaluateResponse, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let applied = self
            .permission_scope
            .apply_response(connection, seq, target, result);
        if applied {
            cx.notify();
        }
        applied
    }

    pub fn apply_conversation_permission_scope(
        &mut self,
        connection: u64,
        seq: u64,
        target: PermissionScopeTarget,
        session_id: &str,
        result: Result<Option<String>, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let applied = self
            .permission_scope
            .apply_conversation_response(connection, seq, target, session_id, result);
        if applied {
            cx.notify();
        }
        applied
    }

    pub(super) fn selected_project_for_permission_scope(&self) -> Option<&Project> {
        self.selected_project_id
            .as_ref()
            .and_then(|pid| self.projects.iter().find(|p| &p.id == pid))
    }

    pub(super) fn session_project_for_permission_scope(&self) -> Option<&Project> {
        let pid = self
            .permission_scope
            .active_session
            .as_ref()
            .and_then(|s| s.project_id.as_deref())
            .map(str::trim)
            .filter(|id| !id.is_empty())?;
        self.projects.iter().find(|p| p.id == pid)
    }

    pub(super) fn is_project_relevant_to_permission_scope(&self, project_id: &str) -> bool {
        match self.permission_scope.selected_target {
            PermissionScopeTarget::Conversation => self
                .permission_scope
                .active_session
                .as_ref()
                .and_then(|s| s.project_id.as_deref())
                .is_some_and(|pid| pid == project_id),
            PermissionScopeTarget::GlobalDefault => false,
            PermissionScopeTarget::Project
            | PermissionScopeTarget::ExplicitRequest
            | PermissionScopeTarget::ManagementRole
            | PermissionScopeTarget::Unattended => {
                self.selected_project_id.as_deref() == Some(project_id)
            }
        }
    }

    fn permission_scope_autonomy_key(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.settings.autonomy.default,
            self.settings.autonomy.owner_cap.as_deref().unwrap_or(""),
            self.settings
                .autonomy
                .unattended_cap
                .as_deref()
                .unwrap_or(""),
            self.settings.automations.enabled,
            self.settings.providers.default,
            self.settings.providers.agent.provider,
            self.settings.providers.agent.model.as_deref().unwrap_or(""),
            self.settings.providers.pm.provider,
            self.settings.providers.pm.model.as_deref().unwrap_or(""),
            self.settings.providers.disabled.join(","),
            self.settings.providers.http_endpoint_hosts.join(","),
            self.permission_scope.raw_policy_settings_key,
        )
    }

    pub(super) fn sync_permission_scope_for_current_inputs(
        &mut self,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if self.active_tab == SettingsTab::Environment {
            self.refresh_permission_scope_if_needed(force, cx);
        } else {
            let selected_project = self.selected_project_for_permission_scope().cloned();
            let session_project = self.session_project_for_permission_scope().cloned();
            let autonomy_key = self.permission_scope_autonomy_key();
            self.permission_scope.invalidate_if_key_changed(
                force,
                selected_project.as_ref(),
                session_project.as_ref(),
                &self.raw_providers,
                &self.settings.providers.disabled,
                Some(self.settings.providers.agent.provider.as_str()),
                Some(self.settings.providers.pm.provider.as_str()),
                &autonomy_key,
            );
        }
    }

    pub fn refresh_permission_scope_if_needed(
        &mut self,
        force: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        self.refresh_permission_scope_with_seq(force, cx).is_some()
    }

    pub fn refresh_permission_scope_with_seq(
        &mut self,
        force: bool,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let selected_project = self.selected_project_for_permission_scope().cloned();
        let session_project = self.session_project_for_permission_scope().cloned();
        let autonomy_key = self.permission_scope_autonomy_key();
        let maybe_req = self.permission_scope.begin_evaluate_if_needed(
            force,
            selected_project.as_ref(),
            session_project.as_ref(),
            &self.raw_providers,
            &self.settings.providers.disabled,
            Some(self.settings.providers.agent.provider.as_str()),
            Some(self.settings.providers.pm.provider.as_str()),
            &autonomy_key,
        );
        if let Some((seq, target, request)) = maybe_req {
            match request {
                PermissionScopeRequest::PolicyEvaluate(req) => {
                    (self.callbacks.on_evaluate_policy)(
                        self.permission_scope.connection_generation,
                        seq,
                        target,
                        req,
                    );
                }
                PermissionScopeRequest::SessionSnapshot { session_id } => {
                    (self.callbacks.on_load_permission_scope_session)(
                        self.permission_scope.connection_generation,
                        seq,
                        target,
                        session_id,
                    );
                }
            }
            cx.notify();
            Some(seq)
        } else {
            None
        }
    }

    pub fn clear_selected_project_autonomy_override(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.permission_scope.connected {
            return false;
        }
        let Some(proj) = self.selected_project_for_permission_scope().cloned() else {
            return false;
        };
        if proj
            .autonomy
            .as_deref()
            .map(str::trim)
            .is_none_or(str::is_empty)
        {
            return false;
        }
        self.permission_scope.restored_inheritance_project_id = Some(proj.id.clone());
        (self.callbacks.on_patch_project)(
            proj.id,
            ProjectSettingsPatch {
                autonomy: Some(None),
                ..Default::default()
            },
        );
        cx.notify();
        true
    }

    fn render_kv_row(
        palette: &'static ThemePalette,
        label: &'static str,
        value: String,
        value_color: Hsla,
    ) -> Div {
        div()
            .w_full()
            .min_w(px(dim::legacy::D120))
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap(px(space::S2U))
            .child(
                div()
                    .w(px(dim::legacy::D140))
                    .max_w_full()
                    .flex_shrink_0()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(dim::legacy::D140))
                    .max_w_full()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(value_color)
                    .child(value),
            )
    }

    pub(super) fn render_permission_scope_sections(
        &mut self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let selected_project = self.selected_project_for_permission_scope().cloned();
        self.permission_scope
            .reconcile_target(selected_project.is_some());
        let vm = self
            .permission_scope
            .build_view_model(selected_project.as_ref(), lang);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let (needs_fg, needs_bg, needs_border) = palette.badge_colors(StatusTone::Needs);
        let effective_color: Hsla = match vm.effective_tone {
            StatusTone::Failed => danger_fg.into(),
            StatusTone::Needs => needs_fg,
            StatusTone::Done => rgb(palette.done).into(),
            StatusTone::Idle => rgb(palette.fg3).into(),
            _ => rgb(palette.fg).into(),
        };

        let mut stack = render_section_stack();

        let mut policy_card = Self::render_section_card(
            palette,
            lang.text(
                "선택한 권한과 실제 허용 범위",
                "Selected permission & effective access",
            ),
            Some(lang.text(
                "실행 직전 서버 정책 판정(POST /api/policy/evaluate)으로 요청값과 실제 적용값을 함께 보여 줍니다.",
                "Shows requested and effective permissions from the server policy evaluation (POST /api/policy/evaluate) before execution.",
            )),
        );

        let mut target_bar = div()
            .w_full()
            .min_w(px(dim::legacy::D120))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U));
        let mut target_pills = div()
            .flex_1()
            .min_w(px(dim::legacy::D180))
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1U));
        for target in PermissionScopeTarget::ALL {
            if target == PermissionScopeTarget::Conversation
                && self.permission_scope.active_session.is_none()
            {
                continue;
            }
            if target == PermissionScopeTarget::Project && selected_project.is_none() {
                continue;
            }
            let active = self.permission_scope.selected_target == target;
            target_pills = target_pills.child(Self::render_pill_button(
                format!("settings-perm-scope-target-{}", target.id_slug()),
                target.label(lang),
                active,
                palette,
                move |this, _, cx| {
                    this.select_permission_scope_target(target, cx);
                },
                cx,
            ));
        }
        let controls_right = div()
            .flex_shrink_0()
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(status_pill(
                palette,
                vm.badge_glyph,
                vm.badge_label.clone(),
                vm.badge_tone,
            ))
            .child(Self::render_action_button(
                "settings-perm-scope-recheck",
                lang.text("다시 확인", "Recheck"),
                false,
                palette,
                |this, _, cx| {
                    this.refresh_permission_scope_if_needed(true, cx);
                },
                cx,
            ));
        target_bar = target_bar.child(target_pills).child(controls_right);
        policy_card = policy_card.child(target_bar);

        if self.permission_scope.selected_target == PermissionScopeTarget::ExplicitRequest {
            let mut explicit_bar = div()
                .w_full()
                .min_w(px(dim::legacy::D120))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1U))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(lang.text("새 대화 요청 권한:", "Requested for new chat:")),
                );
            for level in PolicyAutonomyLevel::ALL {
                let active = self.permission_scope.explicit_autonomy == level;
                explicit_bar = explicit_bar.child(Self::render_pill_button(
                    format!("settings-perm-scope-explicit-{}", level.as_str()),
                    autonomy_level_short_label(level, lang),
                    active,
                    palette,
                    move |this, _, cx| {
                        this.select_permission_scope_explicit_autonomy(level, cx);
                    },
                    cx,
                ));
            }
            policy_card = policy_card.child(explicit_bar);
        }

        let mut summary_box = well_surface(palette)
            .w_full()
            .min_w_0()
            .p(px(space::S3U))
            .rounded(px(radius::MD))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(Self::render_kv_row(
                palette,
                lang.text("선택값 (요청)", "Requested"),
                vm.requested_text.clone(),
                rgb(palette.fg).into(),
            ))
            .child(Self::render_kv_row(
                palette,
                lang.text("실제 허용 범위", "Effective access"),
                vm.effective_text.clone(),
                effective_color,
            ))
            .child(Self::render_kv_row(
                palette,
                lang.text("사유", "Reason"),
                vm.reason_text.clone(),
                rgb(palette.fg3).into(),
            ));

        if !vm.chain.is_empty() {
            let mut chain_row = div()
                .w_full()
                .min_w(px(dim::legacy::D120))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U));
            for (idx, (step_label, step_tone)) in vm.chain.iter().enumerate() {
                if idx > 0 {
                    chain_row = chain_row.child(div().flex_shrink_0().child(icon_svg(
                        IconName::ChevronRight,
                        component_size::ICON_SM,
                        Hsla::from(rgb(palette.fg4)),
                    )));
                }
                let (bg, border_color, fg, weight) = match step_tone {
                    ChainStepTone::Neutral => (
                        rgb(palette.s2),
                        rgba(palette.line),
                        Hsla::from(rgb(palette.fg2)),
                        FontWeight::MEDIUM,
                    ),
                    ChainStepTone::Cap => (needs_bg, needs_border, needs_fg, FontWeight::SEMIBOLD),
                    ChainStepTone::Final => (
                        rgba(palette.sel),
                        rgba(palette.line),
                        Hsla::from(rgb(palette.fg)),
                        FontWeight::SEMIBOLD,
                    ),
                    ChainStepTone::Unknown => (
                        danger_bg,
                        danger_border,
                        Hsla::from(danger_fg),
                        FontWeight::SEMIBOLD,
                    ),
                };
                chain_row = chain_row.child(
                    div()
                        .max_w_full()
                        .px(px(space::S2_5U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(bg)
                        .border(px(border::HAIRLINE))
                        .border_color(border_color)
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(weight)
                        .text_color(fg)
                        .child(step_label.clone()),
                );
            }
            summary_box = summary_box.child(chain_row);
        }

        if self.permission_scope.is_install_origin_unknown() && self.permission_scope.connected {
            summary_box = summary_box.child(
                div()
                    .w_full()
                    .min_w(px(dim::legacy::D120))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(Self::render_action_button(
                        "settings-perm-scope-install-origin-recovery",
                        lang.text("설치 출처 확인 복구", "Verify install origin"),
                        true,
                        palette,
                        |this, _, _| {
                            (this.callbacks.on_open_install_origin_recovery)();
                        },
                        cx,
                    )),
            );
        }
        if vm.can_clear_project_override && self.permission_scope.connected {
            summary_box = summary_box.child(
                div()
                    .w_full()
                    .min_w(px(dim::legacy::D120))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(Self::render_action_button(
                        "settings-perm-scope-clear-project",
                        lang.text("프로젝트 예외 지우기", "Clear project override"),
                        false,
                        palette,
                        |this, _, cx| {
                            this.clear_selected_project_autonomy_override(cx);
                        },
                        cx,
                    )),
            );
        }
        policy_card = policy_card.child(summary_box);

        let mut ref_grid = div()
            .w_full()
            .min_w(px(dim::legacy::D120))
            .flex()
            .flex_wrap()
            .gap(px(space::S2U));
        for level in PolicyAutonomyLevel::ALL {
            let is_selected = vm.selected_level == Some(level);
            let is_capped_selection =
                is_selected && vm.effective_level.is_some_and(|eff| eff != level);
            let is_effective = vm.effective_level == Some(level);
            let card_bg = if is_selected || (vm.selected_level.is_none() && is_effective) {
                rgba(palette.sel)
            } else {
                rgb(palette.s2)
            };
            let card_border = if is_capped_selection {
                needs_border
            } else if is_selected || (vm.selected_level.is_none() && is_effective) {
                rgb(palette.ring)
            } else {
                rgba(palette.line)
            };
            let badge = if is_capped_selection {
                vm.effective_level.map(|eff| {
                    status_pill(
                        palette,
                        "!",
                        lang_format!(
                            lang,
                            "실제: {}",
                            "Effective: {}",
                            autonomy_level_short_label(eff, lang)
                        ),
                        StatusTone::Needs,
                    )
                })
            } else if is_selected {
                Some(status_pill(
                    palette,
                    "✓",
                    lang.text("선택값", "Selected"),
                    StatusTone::Idle,
                ))
            } else if is_effective {
                Some(status_pill(
                    palette,
                    "✓",
                    lang.text("실제 적용", "Effective"),
                    StatusTone::Done,
                ))
            } else {
                None
            };
            ref_grid = ref_grid.child(
                div()
                    .id(SharedString::from(format!(
                        "settings-perm-scope-ref-{}",
                        level.as_str()
                    )))
                    .flex_1()
                    .min_w(px(dim::legacy::D220))
                    .max_w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::MD))
                    .bg(card_bg)
                    .border_1()
                    .border_color(card_border)
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        render_wrap_row_between_tight_clamped()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(dim::legacy::D120))
                                    .max_w_full()
                                    .text_size(px(type_scale::UI))
                                    .line_height(px(type_scale::LH_UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(autonomy_level_short_label(level, lang)),
                            )
                            .when_some(badge, |d, pill| d.child(pill)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(dim::legacy::D120))
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(autonomy_level_reference_desc(level, lang)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(dim::legacy::D120))
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg4))
                            .child(level.as_str()),
                    ),
            );
        }
        policy_card = policy_card.child(ref_grid);
        stack = stack.child(self.probe_children("perm-scope-policy", policy_card));

        let project_row_label = match selected_project.as_ref() {
            Some(proj) => lang_format!(
                lang,
                "프로젝트 권한 예외 · {}",
                "Project permission override · {}",
                proj.name
            ),
            None => lang
                .text("프로젝트 권한 예외", "Project permission override")
                .to_string(),
        };
        let chat_row_label = match self
            .permission_scope
            .active_session
            .as_ref()
            .and_then(|s| s.title.as_deref())
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            Some(title) => lang_format!(
                lang,
                "이 대화의 요청 권한 · {}",
                "Requested permission for this chat · {}",
                title
            ),
            None => lang
                .text("이 대화의 요청 권한", "Requested permission for this chat")
                .to_string(),
        };

        let scope_table_card = Self::render_section_card(
            palette,
            lang.text("설정이 적용되는 곳", "Where settings apply"),
            Some(lang.text(
                "항목마다 실제 적용 범위만 표시합니다. 새 범위나 저장 계층을 임의로 추가하지 않습니다.",
                "Shows only the real scope for each setting. No extra scopes or storage layers are added.",
            )),
        )
        .child(Self::render_setting_row(
            palette,
            lang.text(
                "소유자 · 무인 실행 권한 상한",
                "Owner & unattended permission caps",
            ),
            Some(
                lang.text(
                    "같은 서버를 보는 Mac과 웹이 같은 상한을 공유합니다.",
                    "Mac and web connected to the same server share these caps.",
                )
                .to_string(),
            ),
            status_pill(
                palette,
                "•",
                lang.text("연결 서버", "Connected server"),
                StatusTone::Idle,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("새 대화 기본 권한", "Default permission for new chats"),
            Some(
                lang.text(
                    "프로젝트 예외와 대화 명시값이 없을 때 상속합니다.",
                    "Inherited when there is no project override or chat selection.",
                )
                .to_string(),
            ),
            status_pill(
                palette,
                "•",
                lang.text("연결 서버", "Connected server"),
                StatusTone::Idle,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            project_row_label,
            Some(
                lang.text(
                    "예외를 지우면 이 프로젝트만 서버 기본 상속으로 돌아갑니다.",
                    "Clearing the override returns only this project to the server default.",
                )
                .to_string(),
            ),
            status_pill(
                palette,
                "●",
                lang.text("프로젝트", "Project"),
                StatusTone::Needs,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            chat_row_label,
            Some(
                lang.text(
                    "대화별 요청값이 있어도 실행 직전 상한을 다시 적용합니다.",
                    "Even with a per-chat selection, caps are re-applied right before execution.",
                )
                .to_string(),
            ),
            status_pill(
                palette,
                "•",
                lang.text("대화", "Chat"),
                StatusTone::Idle,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("알림 허용", "Notifications permission"),
            Some(
                lang.text(
                    "서버와 공유하지 않고 현재 기기·브라우저 상태를 따릅니다.",
                    "Not shared with the server; follows this Mac's OS state.",
                )
                .to_string(),
            ),
            status_pill(
                palette,
                "●",
                lang.text("이 Mac", "This Mac"),
                StatusTone::Needs,
            ),
        ))
        .child(Self::render_setting_row(
            palette,
            lang.text("마이크 권한", "Microphone permission"),
            Some(
                lang.text(
                    "서버와 공유하지 않고 현재 기기 OS·브라우저 상태를 따릅니다.",
                    "Not shared with the server; follows this Mac's OS state.",
                )
                .to_string(),
            ),
            status_pill(
                palette,
                "●",
                lang.text("이 Mac", "This Mac"),
                StatusTone::Needs,
            ),
        ))
        .child(nara_note(
            NaraNote {
                title: lang
                    .text("조회 전용 · 부작용 0건", "Read-only lookup · 0 side effects")
                    .to_string(),
                reason: lang
                    .text(
                        "설정 조회만으로 작업 시작·권한 확대·정책 쓰기는 0건입니다.",
                        "Viewing settings starts 0 tasks, performs 0 escalations, and makes 0 policy writes.",
                    )
                    .to_string(),
                action_label: String::new(),
                state: if vm.show_offline_or_unavailable {
                    PartState::Failed
                } else {
                    PartState::Idle
                },
            },
            palette,
        ));

        stack = stack.child(self.probe_children("perm-scope-table", scope_table_card));
        stack
    }
}

#[cfg(test)]
mod tests {
    use desk_protocol::{
        HostMode, PolicyAutonomyLevel, PolicyAutonomyRestriction, PolicyAutonomyRestrictionReason,
        PolicyAutonomySource, PolicyEvaluateResponse, PolicySurface, Project,
    };
    use serde_json::json;

    use super::{
        PermissionScopeEvalState, PermissionScopeRequest, PermissionScopeSessionContext,
        PermissionScopeState, PermissionScopeTarget, policy_settings_fingerprint,
    };
    use crate::model_picker::PickerProvider;
    use crate::ui_components::nara::NaraDisplayLang;

    fn sample_provider() -> Vec<PickerProvider> {
        vec![PickerProvider {
            id: "codex".to_string(),
            display_name: "Codex".to_string(),
            supports_effort: false,
            discovery_status: None,
            discovery_error: None,
            discovery_failure_kind: None,
            omitted_model_count: 0,
            omitted_model_reasons: Vec::new(),
            models: Vec::new(),
            dropped_models: Default::default(),
        }]
    }

    fn sample_project_with_id(id: &str, autonomy: Option<&str>) -> Project {
        Project {
            id: id.to_string(),
            name: "결제 API 개선".to_string(),
            slug: id.to_string(),
            path: format!("/tmp/{id}"),
            is_git_repo: true,
            project_mode: None,
            code_scope_globs: Vec::new(),
            default_branch: Some("main".to_string()),
            default_provider: Some("codex".to_string()),
            default_model: None,
            default_effort: None,
            default_accounts: Default::default(),
            autonomy: autonomy.map(str::to_string),
            autonomy_mode: "assisted".to_string(),
            factory_limits: None,
            pinned: true,
            sort_order: 0,
            kind: "local".to_string(),
            github: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            archived_at: None,
            kill_switch: false,
        }
    }

    fn sample_project(autonomy: Option<&str>) -> Project {
        sample_project_with_id("proj-1", autonomy)
    }

    #[test]
    fn legacy_server_and_unknown_restriction_show_unavailable_without_guessing() {
        let mut state = PermissionScopeState::default();
        let providers = sample_provider();
        let proj = sample_project(Some("supervised"));
        state.select_target(PermissionScopeTarget::Project, true);
        let (seq, target, req) = state
            .begin_evaluate_if_needed(
                true,
                Some(&proj),
                None,
                &providers,
                &[],
                None,
                None,
                "auto||",
            )
            .expect("request");
        let PermissionScopeRequest::PolicyEvaluate(req) = req else {
            panic!("expected PolicyEvaluate request");
        };
        assert_eq!(target, PermissionScopeTarget::Project);
        assert_eq!(req.surface, PolicySurface::Session);
        assert_eq!(req.project_id.as_deref(), Some("proj-1"));
        assert_eq!(req.role.as_deref(), Some("worker"));
        assert_eq!(req.autonomy, None);

        let legacy: PolicyEvaluateResponse = serde_json::from_value(json!({
            "allowed": true,
            "code": null,
            "reason": null,
            "effectiveAutonomy": "auto"
        }))
        .expect("legacy");
        assert!(state.apply_response(0, seq, target, Ok(legacy)));
        assert!(matches!(
            state.eval_state,
            PermissionScopeEvalState::LegacyServer { .. }
        ));
        let vm = state.build_view_model(Some(&proj), NaraDisplayLang::Ko);
        assert_eq!(vm.badge_label, "확인 불가");
        assert_eq!(vm.effective_text, "확인 불가 (허용 추측 안 함)");
        assert_eq!(vm.selected_level, None);
        assert_eq!(vm.effective_level, None);
        assert!(!vm.can_clear_project_override);

        let (seq2, target2, req2) = state
            .begin_evaluate_if_needed(
                true,
                Some(&proj),
                None,
                &providers,
                &[],
                None,
                None,
                "auto||",
            )
            .expect("request2");
        assert!(matches!(req2, PermissionScopeRequest::PolicyEvaluate(_)));
        let unknown_restriction: PolicyEvaluateResponse = serde_json::from_value(json!({
            "allowed": true,
            "effectiveAutonomy": "supervised",
            "requestedAutonomy": "auto",
            "requestedAutonomySource": "global_default",
            "autonomyRestrictions": [
                { "reason": "future_cap", "cap": "supervised" }
            ]
        }))
        .expect("unknown restriction");
        assert!(state.apply_response(0, seq2, target2, Ok(unknown_restriction)));
        assert!(matches!(
            state.eval_state,
            PermissionScopeEvalState::LegacyServer { .. }
        ));
        let vm2 = state.build_view_model(Some(&proj), NaraDisplayLang::Ko);
        assert_eq!(vm2.badge_label, "확인 불가");
        assert_eq!(vm2.effective_level, None);
    }

    #[test]
    fn existing_conversation_never_guesses_policy_evaluate_and_uses_only_server_effective_autonomy()
    {
        let mut state = PermissionScopeState::default();
        let providers = sample_provider();
        let selected_proj = sample_project_with_id("proj-selected", Some("auto"));
        let session_proj_auto = sample_project_with_id("proj-session", Some("auto"));
        let session_proj_ro = sample_project_with_id("proj-session", Some("read_only"));

        state.set_active_session(Some(PermissionScopeSessionContext {
            session_id: "sess-1".to_string(),
            title: Some("결제 API 리팩터링".to_string()),
            project_id: Some("proj-session".to_string()),
        }));
        state.select_target(PermissionScopeTarget::Conversation, true);

        let vm_before_read = state.build_view_model(Some(&selected_proj), NaraDisplayLang::Ko);
        assert_eq!(vm_before_read.effective_level, None);
        assert_eq!(vm_before_read.selected_level, None);

        let (seq_unknown_safety, target, req) = state
            .begin_evaluate_if_needed(
                true,
                Some(&selected_proj),
                Some(&session_proj_auto),
                &providers,
                &[],
                None,
                None,
                "auto|auto|",
            )
            .expect("session snapshot request");
        assert_eq!(target, PermissionScopeTarget::Conversation);
        assert_eq!(
            req,
            PermissionScopeRequest::SessionSnapshot {
                session_id: "sess-1".to_string(),
            }
        );
        assert!(state.apply_conversation_response(
            0,
            seq_unknown_safety,
            PermissionScopeTarget::Conversation,
            "sess-1",
            Ok(Some("supervised".to_string())),
        ));
        let vm_unknown_safety = state.build_view_model(Some(&selected_proj), NaraDisplayLang::Ko);
        assert_eq!(vm_unknown_safety.badge_label, "확인 불가");
        assert_eq!(vm_unknown_safety.effective_level, None);

        assert!(state.set_runtime_safety(Some(HostMode::Normal), Some(false)));
        let (seq1, target1, req1) = state
            .begin_evaluate_if_needed(
                false,
                Some(&selected_proj),
                Some(&session_proj_auto),
                &providers,
                &[],
                None,
                None,
                "auto|auto|",
            )
            .expect("fresh session read after safety confirmed");
        assert_eq!(target1, PermissionScopeTarget::Conversation);
        assert_eq!(
            req1,
            PermissionScopeRequest::SessionSnapshot {
                session_id: "sess-1".to_string(),
            }
        );
        assert_eq!(
            state
                .build_view_model(Some(&selected_proj), NaraDisplayLang::Ko)
                .effective_level,
            None
        );
        assert!(!state.apply_conversation_response(
            1,
            seq1,
            target1,
            "sess-1",
            Ok(Some("full".to_string())),
        ));
        assert!(!state.apply_conversation_response(
            0,
            seq_unknown_safety,
            target1,
            "sess-1",
            Ok(Some("full".to_string())),
        ));
        assert!(!state.apply_conversation_response(
            0,
            seq1,
            PermissionScopeTarget::Project,
            "sess-1",
            Ok(Some("full".to_string())),
        ));
        assert!(!state.apply_conversation_response(
            0,
            seq1,
            target1,
            "sess-other",
            Ok(Some("full".to_string())),
        ));
        assert!(state.apply_conversation_response(
            0,
            seq1,
            target1,
            "sess-1",
            Ok(Some("supervised".to_string())),
        ));
        let vm = state.build_view_model(Some(&selected_proj), NaraDisplayLang::Ko);
        assert_eq!(vm.badge_label, "현재 대화 적용값");
        assert_eq!(vm.effective_text, "승인 필요");
        assert_eq!(vm.effective_level, Some(PolicyAutonomyLevel::Supervised));
        assert_eq!(vm.selected_level, None);
        assert!(vm.requested_text.contains("미확인"));

        assert!(
            state
                .begin_evaluate_if_needed(
                    false,
                    Some(&selected_proj),
                    Some(&session_proj_auto),
                    &providers,
                    &[],
                    None,
                    None,
                    "auto|auto|",
                )
                .is_none()
        );

        let (seq_recheck, _, req_recheck) = state
            .begin_evaluate_if_needed(
                true,
                Some(&selected_proj),
                Some(&session_proj_auto),
                &providers,
                &[],
                None,
                None,
                "auto|auto|",
            )
            .expect("manual recheck after external ownerCap change");
        assert_eq!(
            req_recheck,
            PermissionScopeRequest::SessionSnapshot {
                session_id: "sess-1".to_string(),
            }
        );
        assert_eq!(
            state
                .build_view_model(Some(&selected_proj), NaraDisplayLang::Ko)
                .effective_level,
            None
        );
        assert!(state.apply_conversation_response(
            0,
            seq_recheck,
            PermissionScopeTarget::Conversation,
            "sess-1",
            Ok(Some("read_only".to_string())),
        ));
        let vm_external_cap = state.build_view_model(Some(&selected_proj), NaraDisplayLang::Ko);
        assert_eq!(vm_external_cap.badge_label, "현재 대화 적용값");
        assert_eq!(vm_external_cap.effective_text, "읽기 전용");
        assert_eq!(
            vm_external_cap.effective_level,
            Some(PolicyAutonomyLevel::ReadOnly)
        );

        let (seq_proj_change, _, _) = state
            .begin_evaluate_if_needed(
                false,
                Some(&selected_proj),
                Some(&session_proj_ro),
                &providers,
                &[],
                None,
                None,
                "auto|auto|",
            )
            .expect("session project change must re-read even when selected project differs");
        assert!(state.apply_conversation_response(
            0,
            seq_proj_change,
            PermissionScopeTarget::Conversation,
            "sess-1",
            Ok(Some("supervised".to_string())),
        ));

        let (seq_fail, _, _) = state
            .begin_evaluate_if_needed(
                true,
                Some(&selected_proj),
                Some(&session_proj_ro),
                &providers,
                &[],
                None,
                None,
                "auto|auto|",
            )
            .expect("recheck for failure");
        assert!(state.apply_conversation_response(
            0,
            seq_fail,
            PermissionScopeTarget::Conversation,
            "sess-1",
            Err("network timeout".to_string()),
        ));
        let vm_fail = state.build_view_model(Some(&selected_proj), NaraDisplayLang::Ko);
        assert_eq!(vm_fail.badge_label, "확인 불가");
        assert_eq!(vm_fail.effective_level, None);

        assert!(state.set_runtime_safety(Some(HostMode::Normal), Some(true)));
        let vm_estop = state.build_view_model(Some(&selected_proj), NaraDisplayLang::Ko);
        assert_eq!(vm_estop.badge_label, "확인 불가");
        assert_eq!(vm_estop.effective_level, None);

        assert!(state.set_runtime_safety(Some(HostMode::Normal), Some(false)));
        let (seq_missing, _, _) = state
            .begin_evaluate_if_needed(
                true,
                Some(&selected_proj),
                Some(&session_proj_ro),
                &providers,
                &[],
                None,
                None,
                "auto|auto|",
            )
            .expect("recheck for missing effectiveAutonomy");
        assert!(state.apply_conversation_response(
            0,
            seq_missing,
            PermissionScopeTarget::Conversation,
            "sess-1",
            Ok(None),
        ));
        let vm_missing = state.build_view_model(Some(&selected_proj), NaraDisplayLang::Ko);
        assert_eq!(vm_missing.badge_label, "확인 불가");
        assert_eq!(vm_missing.effective_text, "확인 불가 (허용 추측 안 함)");
        assert_eq!(vm_missing.effective_level, None);

        state.reset_for_connection(2, true);
        assert_eq!(state.host_mode, None);
        assert_eq!(state.estop_active, None);
        assert!(!state.apply_conversation_response(
            0,
            seq_missing,
            PermissionScopeTarget::Conversation,
            "sess-1",
            Ok(Some("auto".to_string())),
        ));
    }

    #[test]
    fn recheck_key_invalidates_on_allowlist_default_models_estop_and_automations_and_offline() {
        let mut state = PermissionScopeState::default();
        let providers = sample_provider();
        let proj = sample_project(Some("auto"));
        let fp1 = policy_settings_fingerprint(&json!({
            "providers": {
                "allowlist": [{ "provider": "codex", "model": "default", "account": "default" }],
                "defaultModels": { "codex": "gpt-6.2" }
            },
            "automations": { "enabled": true }
        }));
        state.set_raw_policy_settings_key(fp1.clone());
        state.select_target(PermissionScopeTarget::ExplicitRequest, true);
        let (seq1, target1, req1) = state
            .begin_evaluate_if_needed(
                false,
                Some(&proj),
                None,
                &providers,
                &[],
                None,
                None,
                &format!("auto|auto|true|{fp1}"),
            )
            .expect("explicit req");
        let PermissionScopeRequest::PolicyEvaluate(req1) = req1 else {
            panic!("expected PolicyEvaluate request");
        };
        assert_eq!(target1, PermissionScopeTarget::ExplicitRequest);
        assert_eq!(req1.autonomy.as_deref(), Some("full"));

        let capped = PolicyEvaluateResponse {
            allowed: true,
            code: None,
            reason: None,
            effective_autonomy: Some(PolicyAutonomyLevel::Auto),
            requested_autonomy: Some(PolicyAutonomyLevel::Full),
            requested_autonomy_source: Some(PolicyAutonomySource::Request),
            autonomy_restrictions: Some(vec![PolicyAutonomyRestriction {
                reason: PolicyAutonomyRestrictionReason::OwnerCap,
                cap: PolicyAutonomyLevel::Auto,
            }]),
        };
        assert!(state.apply_response(0, seq1, target1, Ok(capped.clone())));
        assert!(
            state
                .begin_evaluate_if_needed(
                    false,
                    Some(&proj),
                    None,
                    &providers,
                    &[],
                    None,
                    None,
                    &format!("auto|auto|true|{fp1}"),
                )
                .is_none()
        );

        let fp_allowlist = policy_settings_fingerprint(&json!({
            "providers": {
                "allowlist": [],
                "defaultModels": { "codex": "gpt-6.2" }
            },
            "automations": { "enabled": true }
        }));
        assert!(state.set_raw_policy_settings_key(fp_allowlist.clone()));
        assert_eq!(state.eval_state, PermissionScopeEvalState::Idle);
        let (seq2, target2, _) = state
            .begin_evaluate_if_needed(
                false,
                Some(&proj),
                None,
                &providers,
                &[],
                None,
                None,
                &format!("auto|auto|true|{fp_allowlist}"),
            )
            .expect("allowlist change must re-evaluate");
        assert!(state.apply_response(0, seq2, target2, Ok(capped.clone())));

        let fp_default_model = policy_settings_fingerprint(&json!({
            "providers": {
                "allowlist": [],
                "defaultModels": { "codex": "gpt-6.3" }
            },
            "automations": { "enabled": true }
        }));
        assert!(state.set_raw_policy_settings_key(fp_default_model.clone()));
        assert_eq!(state.eval_state, PermissionScopeEvalState::Idle);
        let (seq3, target3, _) = state
            .begin_evaluate_if_needed(
                false,
                Some(&proj),
                None,
                &providers,
                &[],
                None,
                None,
                &format!("auto|auto|true|{fp_default_model}"),
            )
            .expect("defaultModels change must re-evaluate");
        assert!(state.apply_response(0, seq3, target3, Ok(capped.clone())));

        assert!(state.set_runtime_safety(Some(HostMode::Normal), Some(true)));
        assert_eq!(state.eval_state, PermissionScopeEvalState::Idle);
        let (seq4, target4, _) = state
            .begin_evaluate_if_needed(
                false,
                Some(&proj),
                None,
                &providers,
                &[],
                None,
                None,
                &format!("auto|auto|true|{fp_default_model}"),
            )
            .expect("estop change must re-evaluate");
        assert!(state.apply_response(0, seq4, target4, Ok(capped.clone())));

        let (seq5, target5, _) = state
            .begin_evaluate_if_needed(
                false,
                Some(&proj),
                None,
                &providers,
                &[],
                None,
                None,
                &format!("auto|auto|false|{fp_default_model}"),
            )
            .expect("automations.enabled change must re-evaluate");
        assert!(state.apply_response(0, seq5, target5, Ok(capped.clone())));

        state.set_connected(false);
        assert_eq!(state.eval_state, PermissionScopeEvalState::Offline);
        assert!(!state.apply_response(0, seq5, target5, Ok(capped.clone())));

        state.reset_for_connection(2, true);
        assert_eq!(state.eval_state, PermissionScopeEvalState::Idle);
        assert!(!state.apply_response(0, seq5, target5, Ok(capped)));
    }
}
