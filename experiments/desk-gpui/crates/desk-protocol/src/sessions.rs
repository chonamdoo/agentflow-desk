use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::types::{ArchivedSession, Session};

/// Source of bytes for an image attachment on a session message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImageAttachmentSource {
    Base64 {
        data: String,
    },
    Path {
        path: String,
    },
    Artifact {
        #[serde(rename = "artifactId")]
        artifact_id: String,
    },
}

/// Source of bytes for an uploaded file attachment on a session message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FileAttachmentSource {
    Base64 {
        data: String,
    },
    Artifact {
        #[serde(rename = "artifactId")]
        artifact_id: String,
    },
}

/// Image or file attachment sent with a session message or start request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageAttachment {
    Image {
        #[serde(rename = "mediaType")]
        media_type: String,
        source: ImageAttachmentSource,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    File {
        path: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "mediaType", skip_serializing_if = "Option::is_none")]
        media_type: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        source: Option<FileAttachmentSource>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageModelSelection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub service_tier: Option<Option<String>>,
    pub account_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartSessionIssueRef {
    pub number: i64,
    pub url: String,
    pub title: String,
}

/// Request parameters for `POST /api/sessions`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartSessionRequest {
    pub project_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<String>,
    pub account_id: Option<String>,
    pub autonomy: Option<String>,
    pub purpose: Option<String>,
    pub title: Option<String>,
    pub text: Option<String>,
    pub attachments: Vec<MessageAttachment>,
    pub create_worktree: Option<bool>,
    pub work_key: Option<String>,
    pub issue: Option<StartSessionIssueRef>,
    pub pinned_skills: Vec<String>,
}

pub const CONTEXT_HANDOFF_NOTICE_CODE: &str = "context_handoff";

pub fn is_host_default_account_sentinel(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower == "default" || lower.starts_with("host:") || lower.starts_with("default:")
}

pub fn normalize_handoff_account_id(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || is_host_default_account_sentinel(trimmed) {
        return None;
    }
    Some(trimmed.to_string())
}

pub fn can_revert_session_to_host_default(
    multi_account_available: bool,
    active_provider_accounts_count: usize,
    current_account_id: Option<&str>,
) -> bool {
    normalize_handoff_account_id(current_account_id).is_some()
        && (!multi_account_available || active_provider_accounts_count == 0)
}

pub fn is_session_status_blocking_handoff(status: crate::types::SessionStatus) -> bool {
    matches!(
        status,
        crate::types::SessionStatus::Queued
            | crate::types::SessionStatus::Starting
            | crate::types::SessionStatus::Running
            | crate::types::SessionStatus::Waiting
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextHandoffBlockReason {
    CapabilityUnavailable,
    Offline,
    InFlight,
    ReadOnly,
    SessionArchived,
    ProjectArchived,
    AfSessionUnsupported,
    TurnRunning,
}

impl ContextHandoffBlockReason {
    pub const fn message(self, is_en: bool) -> &'static str {
        match (self, is_en) {
            (Self::CapabilityUnavailable, false) => {
                "이 서버에서는 컨텍스트 인계 기능을 사용할 수 없어요."
            }
            (Self::CapabilityUnavailable, true) => {
                "Context handoff is not available on this server."
            }
            (Self::Offline, false) => "서버에 연결된 뒤 컨텍스트를 인계해 주세요.",
            (Self::Offline, true) => "Connect to the server before handing off context.",
            (Self::InFlight, false) => "컨텍스트 인계를 진행하는 중이에요.",
            (Self::InFlight, true) => "A context handoff is already in progress.",
            (Self::ReadOnly, false) => "읽기 전용 대화에서는 컨텍스트를 인계할 수 없어요.",
            (Self::ReadOnly, true) => "Read-only sessions cannot perform context handoff.",
            (Self::SessionArchived, false) => "보관된 대화에서는 컨텍스트를 인계할 수 없어요.",
            (Self::SessionArchived, true) => "Archived sessions cannot perform context handoff.",
            (Self::ProjectArchived, false) => "보관된 프로젝트에서는 컨텍스트를 인계할 수 없어요.",
            (Self::ProjectArchived, true) => "Archived projects cannot perform context handoff.",
            (Self::AfSessionUnsupported, false) => {
                "자동 검증이 관리하는 대화에서는 컨텍스트를 인계할 수 없어요."
            }
            (Self::AfSessionUnsupported, true) => {
                "Managed coding runs do not support in-thread context handoff."
            }
            (Self::TurnRunning, false) => {
                "응답이 진행 중이라 지금 인계할 수 없어요. 응답이 끝난 뒤 다시 시도해 주세요."
            }
            (Self::TurnRunning, true) => {
                "Wait for the active turn to finish before handing off context."
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ContextHandoffGuardInput<'a> {
    pub capabilities: Option<&'a crate::types::Capabilities>,
    pub connected: bool,
    pub is_read_only: bool,
    pub is_session_archived: bool,
    pub is_project_archived: bool,
    pub is_af_run: bool,
    pub status: crate::types::SessionStatus,
    pub in_flight: bool,
}

impl Default for ContextHandoffGuardInput<'_> {
    fn default() -> Self {
        Self {
            capabilities: None,
            connected: false,
            is_read_only: false,
            is_session_archived: false,
            is_project_archived: false,
            is_af_run: false,
            status: crate::types::SessionStatus::Idle,
            in_flight: false,
        }
    }
}

pub fn check_context_handoff_guard(
    input: ContextHandoffGuardInput<'_>,
) -> Result<(), ContextHandoffBlockReason> {
    if !is_session_handoff_available(input.capabilities) {
        return Err(ContextHandoffBlockReason::CapabilityUnavailable);
    }
    if !input.connected {
        return Err(ContextHandoffBlockReason::Offline);
    }
    if input.in_flight {
        return Err(ContextHandoffBlockReason::InFlight);
    }
    if input.is_read_only {
        return Err(ContextHandoffBlockReason::ReadOnly);
    }
    if input.is_session_archived {
        return Err(ContextHandoffBlockReason::SessionArchived);
    }
    if input.is_project_archived {
        return Err(ContextHandoffBlockReason::ProjectArchived);
    }
    if input.is_af_run {
        return Err(ContextHandoffBlockReason::AfSessionUnsupported);
    }
    if is_session_status_blocking_handoff(input.status) {
        return Err(ContextHandoffBlockReason::TurnRunning);
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextHandoffHop {
    #[serde(default)]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_display_name: Option<String>,
    #[serde(default)]
    pub switched_at: String,
}

impl ContextHandoffHop {
    pub fn safe_account_display_name(&self) -> Option<&str> {
        let name = self
            .account_display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        if is_host_default_account_sentinel(name) {
            return None;
        }
        if self
            .account_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|raw| !raw.is_empty() && raw == name)
        {
            return None;
        }
        Some(name)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextHandoff {
    #[serde(default)]
    pub seq_index: u64,
    #[serde(default)]
    pub sources: Vec<ContextHandoffHop>,
    pub target: ContextHandoffHop,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextHandoffNoticeData {
    #[serde(default)]
    pub seq_index: u64,
    #[serde(default)]
    pub sources: Vec<ContextHandoffHop>,
    pub target: ContextHandoffHop,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

pub fn parse_context_handoff_notice(
    notice: &crate::transcript::NoticeItemFields,
) -> Option<SessionContextHandoffNoticeData> {
    if notice.code.as_deref() != Some(CONTEXT_HANDOFF_NOTICE_CODE) {
        return None;
    }
    let data = notice.data.as_ref()?;
    let parsed: SessionContextHandoffNoticeData = serde_json::from_value(data.clone()).ok()?;
    if parsed.sources.is_empty() {
        return None;
    }
    Some(parsed)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextHandoffRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub account_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl SessionContextHandoffRequest {
    pub fn resolve_account_id_field(
        same_provider: bool,
        current_account_id: Option<&str>,
        target_account_id: Option<Option<&str>>,
    ) -> Option<Option<String>> {
        let Some(explicit_target) = target_account_id else {
            return None;
        };
        let normalized_target = normalize_handoff_account_id(explicit_target);
        let normalized_current = normalize_handoff_account_id(current_account_id);
        let explicit_host = explicit_target.is_none()
            || explicit_target.is_some_and(is_host_default_account_sentinel);
        match normalized_target {
            Some(id) => Some(Some(id)),
            None if explicit_host || (same_provider && normalized_current.is_some()) => Some(None),
            None => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextHandoffResponse {
    pub session: crate::types::Session,
    pub context_handoff: SessionContextHandoff,
    #[serde(default)]
    pub item: Option<Value>,
}

pub fn is_session_handoff_available(caps: Option<&crate::types::Capabilities>) -> bool {
    crate::types::is_capability_available(caps, crate::types::CapabilityId::SessionsHandoff)
}

pub fn format_context_handoff_error_ko(err: &crate::error::DeskError) -> String {
    if err.is_unauthorized() {
        return "인증이 만료되었어요. 다시 연결한 뒤 시도해 주세요.".to_string();
    }
    match err.api_error_code().as_deref() {
        Some("handoff_no_change") => {
            "지금 사용 중인 프로바이더·모델·계정과 같아 전환할 내용이 없어요.".to_string()
        }
        Some("secret_detected") => {
            "인계 메모에 비밀 값이 포함되어 저장하지 못했어요. 민감한 내용을 지우고 다시 시도해 주세요."
                .to_string()
        }
        Some("account_provider_mismatch") => {
            "선택한 계정이 대상 프로바이더와 일치하지 않아요.".to_string()
        }
        Some("mobile_account_switch_forbidden") => {
            "모바일·원격 기기에서는 대화 중 계정이나 프로바이더를 바꿀 수 없어요.".to_string()
        }
        Some("session_archived") => "보관된 대화에서는 컨텍스트를 인계할 수 없어요.".to_string(),
        Some("project_archived") => {
            "보관된 프로젝트에서는 컨텍스트를 인계할 수 없어요.".to_string()
        }
        Some("turn_running") => {
            "응답이 진행 중이라 지금 인계할 수 없어요. 응답이 끝난 뒤 다시 시도해 주세요."
                .to_string()
        }
        Some("session_read_only") => {
            "읽기 전용 대화에서는 컨텍스트를 인계할 수 없어요.".to_string()
        }
        Some("af_session_unsupported") => {
            "자동 검증이 관리하는 대화에서는 컨텍스트를 인계할 수 없어요.".to_string()
        }
        Some("provider_disabled") => {
            "선택한 프로바이더가 비활성화되어 있어 인계할 수 없어요.".to_string()
        }
        Some("provider_update_in_progress") => {
            "선택한 프로바이더가 업데이트 중이에요. 잠시 뒤 다시 시도해 주세요.".to_string()
        }
        Some("unknown_provider") => "지원하지 않는 프로바이더예요.".to_string(),
        Some("invalid_request") => {
            "인계 요청 값이 올바르지 않아요. 입력을 확인해 주세요.".to_string()
        }
        Some("provider_account_not_found") => {
            "선택한 계정을 찾지 못했어요. 계정 목록을 새로고침해 주세요.".to_string()
        }
        Some("account_unavailable") => {
            "선택한 계정이 비활성화되었거나 보관되어 사용할 수 없어요.".to_string()
        }
        Some("account_selection_required") => {
            "이 프로바이더에 계정이 여러 개 있어요. 사용할 계정을 직접 골라 주세요.".to_string()
        }
        Some("account_identity_unverified") => {
            "선택한 계정의 신원이 아직 확인되지 않았어요. 설정에서 계정을 확인해 주세요."
                .to_string()
        }
        Some("account_login_required") => "선택한 계정에 다시 로그인이 필요해요.".to_string(),
        Some("account_multi_login_unsupported") => {
            "이 프로바이더는 다중 계정 로그인을 지원하지 않아요.".to_string()
        }
        Some("model_not_allowed") => "정책상 허용되지 않은 모델이에요.".to_string(),
        Some("provider_not_allowed") => "정책상 허용되지 않은 프로바이더예요.".to_string(),
        Some("policy_denied") => {
            "현재 정책에서 허용되지 않은 프로바이더·모델·계정 조합이에요.".to_string()
        }
        Some("capability_unavailable") => {
            "이 서버에서는 컨텍스트 인계 기능을 사용할 수 없어요.".to_string()
        }
        Some("readonly_forbidden" | "forbidden") => {
            "이 대화에서 컨텍스트를 인계할 권한이 없어요.".to_string()
        }
        _ => err.refusal_message().unwrap_or_else(|| err.to_string()),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSessionRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub model: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub effort: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub service_tier: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub account_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_compact_mode: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub auto_compact_threshold_percent: Option<Option<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
}

#[derive(Serialize)]
struct StartSessionInput<'a> {
    text: &'a str,
    attachments: &'a [MessageAttachment],
}

#[derive(Serialize)]
struct StartSessionWorkspace {
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<&'static str>,
}

pub const MAX_PINNED_SKILLS: usize = 24;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartSessionMeta {
    pinned_skills: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartSessionWire<'a> {
    project_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    service_tier: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    autonomy: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    purpose: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    work_key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    issue: Option<&'a StartSessionIssueRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input: Option<StartSessionInput<'a>>,
    workspace: StartSessionWorkspace,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_meta: Option<StartSessionMeta>,
}

impl StartSessionRequest {
    pub(crate) fn wire<'a>(
        &'a self,
        text: Option<&'a str>,
        attachments: &'a [MessageAttachment],
    ) -> impl Serialize + 'a {
        let project_id = self
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let provider = self
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let model = self
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let effort = self
            .effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let service_tier = self
            .service_tier
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let account_id = self
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let autonomy = self
            .autonomy
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let purpose = self
            .purpose
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let title = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let work_key = self
            .work_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let trimmed_text = text.filter(|s| !s.trim().is_empty());
        let input = if trimmed_text.is_some() || !attachments.is_empty() {
            Some(StartSessionInput {
                text: trimmed_text.unwrap_or(""),
                attachments,
            })
        } else {
            None
        };
        let mode = self
            .create_worktree
            .map(|wt| if wt { "worktree" } else { "repo_root" });
        let mut deduped_skills = Vec::new();
        for skill in &self.pinned_skills {
            if deduped_skills.len() >= MAX_PINNED_SKILLS {
                break;
            }
            let trimmed = skill.trim();
            if !trimmed.is_empty()
                && !deduped_skills
                    .iter()
                    .any(|existing: &String| existing == trimmed)
            {
                deduped_skills.push(trimmed.to_string());
            }
        }
        let start_meta = (!deduped_skills.is_empty()).then_some(StartSessionMeta {
            pinned_skills: deduped_skills,
        });

        StartSessionWire {
            project_id,
            provider,
            model,
            effort,
            service_tier,
            account_id,
            autonomy,
            purpose,
            title,
            work_key,
            issue: self.issue.as_ref(),
            input,
            workspace: StartSessionWorkspace { mode },
            start_meta,
        }
    }
}

impl Serialize for StartSessionRequest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.wire(self.text.as_deref(), &self.attachments)
            .serialize(serializer)
    }
}

/// Compact summary of existing conflicting work returned on HTTP `409 Conflict`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkSummary {
    pub kind: String,
    pub id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub scope: Option<Value>,
}

/// Outcome returned by `POST /api/sessions` (covers both HTTP `200` and `409 Conflict`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StartSessionOutcome {
    Started {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default, rename = "automationRunId")]
        automation_run_id: Option<String>,
    },
    Queued {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default)]
        behind: Vec<String>,
    },
    Skipped,
    Joined {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    Conflict {
        #[serde(default)]
        existing: Vec<WorkSummary>,
        #[serde(default, rename = "conflictId")]
        conflict_id: Option<String>,
    },
}

/// Request body for `POST /api/sessions/:id/archive`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveSessionRequest {
    pub force: bool,
}

/// Worktree cleanup status reported when archiving a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeCleanupStatus {
    Removed,
    KeptChanges,
    SkippedExternal,
    None,
    Failed,
    #[serde(other)]
    Unknown,
}

/// Outcome of cleaning up a session's git worktree during archiving.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeCleanupOutcome {
    pub status: WorktreeCleanupStatus,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub unpushed: Option<Value>,
}

/// Response returned by `POST /api/sessions/:id/archive`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveSessionResponse {
    pub session: Session,
    pub worktree: WorktreeCleanupOutcome,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnarchiveSessionResponse {
    pub session: ArchivedSession,
    pub worktree: WorktreeCleanupOutcome,
}

/// Resumable session summary returned by `GET /api/sessions/resumable`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumableSessionEntry {
    pub id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Envelope returned by `GET /api/sessions/resumable`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumableSessionsResponse {
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub sessions: Vec<ResumableSessionEntry>,
}

/// Response returned by `POST /api/sessions/:id/resume-recovery`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeRecoveryResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub already_queued: bool,
    #[serde(default)]
    pub turn_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::UpdateSessionRequest;

    #[test]
    fn update_session_request_serializes_provider_and_account_id() {
        let req = UpdateSessionRequest {
            provider: Some("codex".to_string()),
            model: Some(Some("gpt-6.2-sol".to_string())),
            effort: Some(Some("high".to_string())),
            account_id: Some(Some("codex-primary".to_string())),
            ..Default::default()
        };
        let value = serde_json::to_value(&req).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "provider": "codex",
                "model": "gpt-6.2-sol",
                "effort": "high",
                "accountId": "codex-primary",
            })
        );

        let cleared_account = UpdateSessionRequest {
            provider: Some("agy".to_string()),
            model: Some(None),
            effort: None,
            account_id: Some(None),
            ..Default::default()
        };
        let cleared_val = serde_json::to_value(&cleared_account).unwrap();
        assert_eq!(
            cleared_val,
            serde_json::json!({
                "provider": "agy",
                "model": null,
                "accountId": null,
            })
        );
        let decoded: UpdateSessionRequest = serde_json::from_value(cleared_val).unwrap();
        assert_eq!(decoded, cleared_account);
    }

    #[test]
    fn update_session_request_serializes_auto_compact_modes() {
        let custom = UpdateSessionRequest {
            auto_compact_mode: Some("custom".to_string()),
            auto_compact_threshold_percent: Some(Some(35)),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&custom).unwrap(),
            serde_json::json!({
                "autoCompactMode": "custom",
                "autoCompactThresholdPercent": 35,
            })
        );

        let provider = UpdateSessionRequest {
            auto_compact_mode: Some("provider".to_string()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&UpdateSessionRequest {
                pinned: Some(true),
                ..Default::default()
            })
            .unwrap(),
            serde_json::json!({ "pinned": true })
        );
        let pinned_session: crate::Session = serde_json::from_value(serde_json::json!({
            "id": "s-pin",
            "status": "idle",
            "pinnedAt": "2026-12-28T10:00:00Z",
        }))
        .unwrap();
        assert_eq!(
            pinned_session.pinned_at.as_deref(),
            Some("2026-12-28T10:00:00Z")
        );
        assert_eq!(
            serde_json::to_value(&provider).unwrap(),
            serde_json::json!({
                "autoCompactMode": "provider",
            })
        );

        let inherit = UpdateSessionRequest {
            auto_compact_mode: Some("inherit".to_string()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&inherit).unwrap(),
            serde_json::json!({
                "autoCompactMode": "inherit",
            })
        );
    }
}
