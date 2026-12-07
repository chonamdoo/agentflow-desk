use std::time::Duration;

use http::header::{AUTHORIZATION, COOKIE, HOST, ORIGIN};
use reqwest::{Client, Method, RequestBuilder};
use serde::{Deserialize, Serialize};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::Request;
use url::Url;

use crate::config::{
    AuthCredential, DeskConfig, SessionGate, host_header_for_url, parse_loopback_http_url,
};
use crate::error::DeskError;
use crate::inbox::{DismissInboxResponse, InboxItem, RuntimeResponse};
use crate::mcp::McpPreviewResponse;
use crate::mcp_marketplace::{
    McpMarketplaceCatalogResponse, McpMarketplaceInstallEnvelope, McpMarketplaceInstallRequest,
    McpMarketplaceInstallsResponse, McpMarketplacePreviewRequest, McpMarketplacePreviewResponse,
    McpMarketplacePreviewTestRequest, McpMarketplaceTestInstallResponse,
    McpMarketplaceToggleRequest, McpServerTestResult,
};
use crate::provider_accounts::ProviderAccountsListResponse;
use crate::search::{TranscriptSearchQuery, TranscriptSearchResponse};
use crate::sessions::{
    ArchiveSessionRequest, ArchiveSessionResponse, MessageAttachment, ResumableSessionEntry,
    ResumableSessionsResponse, ResumeRecoveryResponse, SendMessageModelSelection,
    StartSessionOutcome, StartSessionRequest, UpdateSessionRequest,
};
use crate::transcript::{SendMessageResponse, SessionSnapshot, WhenBusy};
use crate::types::{
    DiffResult, DiffScope, HealthResponse, HostResumeResponse, HostStatusResponse, Session,
    SessionFileContentResponse, SessionFileListResponse, SessionGitStatusResponse, Snapshot,
};

#[derive(Serialize)]
struct SendMessageInput<'a> {
    text: &'a str,
    attachments: &'a [MessageAttachment],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SendMessageBody<'a> {
    input: SendMessageInput<'a>,
    when_busy: WhenBusy,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_selection: Option<&'a SendMessageModelSelection>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RespondBody<'a> {
    request_id: &'a str,
    response: &'a RuntimeResponse,
}

#[derive(Serialize)]
struct DismissInboxBody {
    ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

#[derive(Deserialize)]
struct RoleSessionIdRef {
    id: String,
}

#[derive(Deserialize)]
struct RoleSessionIdEnvelope {
    #[serde(default)]
    session: Option<RoleSessionIdRef>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartFreshRoleBody<'a> {
    session_id: &'a str,
}

fn validate_provider_path_segment(provider_id: &str) -> Result<&str, DeskError> {
    let clean_id = provider_id.trim();
    if clean_id.is_empty()
        || clean_id.contains('\0')
        || clean_id.contains('/')
        || clean_id.contains('\\')
        || clean_id.contains('?')
        || clean_id.contains('#')
        || matches!(clean_id, "." | "..")
    {
        return Err(DeskError::InvalidConfig(format!(
            "provider_id must be a single non-empty path segment: {clean_id}"
        )));
    }
    Ok(clean_id)
}

fn validate_orchestration_project_id(project_id: &str) -> Result<&str, DeskError> {
    let clean_id = project_id.trim();
    if clean_id.is_empty()
        || clean_id.contains('\0')
        || clean_id.contains('/')
        || clean_id.contains('\\')
        || matches!(clean_id, "." | "..")
    {
        return Err(DeskError::InvalidConfig(
            "project_id must be a valid non-empty identifier".to_string(),
        ));
    }
    Ok(clean_id)
}

/// Global Dark Factory pipeline controls returned under `settings.factory`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactorySettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub lessons_auto_inject: bool,
    #[serde(default)]
    pub kill_switch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kill_switch_revision: Option<u64>,
}

#[derive(Deserialize)]
struct SettingsFactoryEnvelope {
    #[serde(default)]
    factory: Option<FactorySettings>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FactorySettingsPatchFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lessons_auto_inject: Option<bool>,
}

#[derive(Serialize)]
struct FactorySettingsPatchBody {
    factory: FactorySettingsPatchFields,
}

fn build_factory_settings_patch(
    enabled: Option<bool>,
    lessons_auto_inject: Option<bool>,
) -> FactorySettingsPatchBody {
    FactorySettingsPatchBody {
        factory: FactorySettingsPatchFields {
            enabled,
            lessons_auto_inject,
        },
    }
}

fn default_proposal_mode() -> String {
    "draft_only".to_string()
}

fn default_max_allowed_stage() -> String {
    "proposed".to_string()
}

fn default_g7_blocked() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub capture_review_lessons: bool,
    #[serde(default = "default_proposal_mode")]
    pub proposal_mode: String,
}

impl Default for SelfImprovementSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            capture_review_lessons: false,
            proposal_mode: default_proposal_mode(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsSelfImprovementEnvelope {
    #[serde(default)]
    self_improvement: Option<SelfImprovementSettings>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelfImprovementSettingsPatchFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    capture_review_lessons: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SelfImprovementSettingsPatchBody {
    self_improvement: SelfImprovementSettingsPatchFields,
}

fn build_self_improvement_settings_patch(
    enabled: Option<bool>,
    capture_review_lessons: Option<bool>,
) -> SelfImprovementSettingsPatchBody {
    SelfImprovementSettingsPatchBody {
        self_improvement: SelfImprovementSettingsPatchFields {
            enabled,
            capture_review_lessons,
        },
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementProposal {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub device_class: String,
    #[serde(default)]
    pub status: String,
    #[serde(default = "default_max_allowed_stage")]
    pub max_allowed_stage: String,
    #[serde(default)]
    pub cue: String,
    #[serde(default)]
    pub lesson: String,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub remove_when: String,
    #[serde(default)]
    pub model_observed: Option<String>,
    #[serde(default)]
    pub review_status: String,
    #[serde(default)]
    pub target_path: Option<String>,
    #[serde(default)]
    pub suggested_command: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementLesson {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub source_ref: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub last_seen_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementProjectState {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub settings: SelfImprovementSettings,
    #[serde(default = "default_g7_blocked")]
    pub g7_promotion_blocked: bool,
    #[serde(default = "default_max_allowed_stage")]
    pub max_allowed_stage: String,
    #[serde(default)]
    pub proposals: Vec<SelfImprovementProposal>,
    #[serde(default)]
    pub lessons: Vec<SelfImprovementLesson>,
}

impl Default for SelfImprovementProjectState {
    fn default() -> Self {
        Self {
            project_id: String::new(),
            settings: SelfImprovementSettings::default(),
            g7_promotion_blocked: true,
            max_allowed_stage: default_max_allowed_stage(),
            proposals: Vec::new(),
            lessons: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementProposalExport {
    #[serde(default)]
    pub proposal_id: String,
    #[serde(default)]
    pub target_path: String,
    #[serde(default)]
    pub markdown: String,
    #[serde(default)]
    pub suggested_human_command: Option<String>,
    #[serde(default = "default_g7_blocked")]
    pub g7_promotion_blocked: bool,
}

#[derive(Deserialize)]
struct SelfImprovementProposalEnvelope {
    proposal: SelfImprovementProposal,
}

#[derive(Deserialize)]
struct SelfImprovementDeleteLessonEnvelope {
    #[serde(default)]
    forgotten: bool,
}

fn validate_safe_path_segment<'a>(raw: &'a str, label: &str) -> Result<&'a str, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(DeskError::InvalidConfig(format!("invalid {label}")));
    }
    Ok(trimmed)
}

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const HEALTH_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Authenticated loopback HTTP and WebSocket client for AgentFlow Desk.
#[derive(Debug, Clone)]
pub struct DeskClient {
    config: DeskConfig,
    http: Client,
    gate: SessionGate,
}

impl DeskClient {
    /// Creates a new client bound to a validated loopback [`DeskConfig`].
    pub fn new(config: DeskConfig) -> Result<Self, DeskError> {
        Self::new_with_gate(config, SessionGate::open())
    }

    /// Creates a new client paired with an explicit [`SessionGate`] kill-switch.
    pub fn new_with_gate(config: DeskConfig, gate: SessionGate) -> Result<Self, DeskError> {
        let http = build_loopback_http_client()?;
        Ok(Self { config, http, gate })
    }

    /// Probes `GET /api/health` on a loopback URL without reading or sending credentials.
    pub async fn probe_health(base_url: &str) -> Result<HealthResponse, DeskError> {
        let base = parse_loopback_http_url(base_url)?;
        let url = base
            .join("api/health")
            .map_err(|err| DeskError::InvalidConfig(format!("invalid health path: {err}")))?;
        let host = host_header_for_url(&base)?;
        let http =
            build_loopback_http_client_with_timeout(HEALTH_PROBE_TIMEOUT, HEALTH_PROBE_TIMEOUT)?;
        get_unauthenticated_json(&http, url, &host).await
    }

    /// Returns the validated configuration.
    pub fn config(&self) -> &DeskConfig {
        &self.config
    }

    /// Returns the [`SessionGate`] controlling this client.
    pub fn gate(&self) -> &SessionGate {
        &self.gate
    }

    pub(crate) fn authorized_request(
        &self,
        method: Method,
        url: Url,
    ) -> Result<RequestBuilder, DeskError> {
        if self.gate.is_revoked() {
            return Err(DeskError::SessionRevoked);
        }
        let host = self.config.host_header_value()?;
        let builder = self.http.request(method, url).header(HOST, host);
        let builder = match self.config.credential() {
            AuthCredential::InstallToken(_) => {
                builder.header(AUTHORIZATION, self.config.bearer_header_value())
            }
            AuthCredential::AttachSessionCookie {
                cookie_header,
                origin,
            } => builder.header(COOKIE, cookie_header).header(ORIGIN, origin),
        };
        Ok(builder)
    }

    pub(crate) fn authorized_stream_request(
        &self,
        method: Method,
        url: Url,
    ) -> Result<RequestBuilder, DeskError> {
        if self.gate.is_revoked() {
            return Err(DeskError::SessionRevoked);
        }
        let stream_http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
            .build()
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let host = self.config.host_header_value()?;
        let builder = stream_http
            .request(method, url)
            .header(HOST, host)
            .header(http::header::ACCEPT, "text/event-stream");
        let builder = match self.config.credential() {
            AuthCredential::InstallToken(_) => {
                builder.header(AUTHORIZATION, self.config.bearer_header_value())
            }
            AuthCredential::AttachSessionCookie {
                cookie_header,
                origin,
            } => builder.header(COOKIE, cookie_header).header(ORIGIN, origin),
        };
        Ok(builder)
    }

    /// Calls `GET /api/health` on the configured server without sending credentials.
    pub async fn health(&self) -> Result<HealthResponse, DeskError> {
        if self.gate.is_revoked() {
            return Err(DeskError::SessionRevoked);
        }
        let url = self.config.http_url("api/health")?;
        let host = self.config.host_header_value()?;
        get_unauthenticated_json(&self.http, url, &host).await
    }

    /// Calls `GET /api/host/status`.
    pub async fn get_host_status(&self) -> Result<HostStatusResponse, DeskError> {
        self.get_json("api/host/status").await
    }

    pub async fn get_bot_skill_health_summary(
        &self,
        days: u32,
    ) -> Result<crate::BotSkillHealthSummaryDto, DeskError> {
        let clamped = days.clamp(1, 90);
        self.get_json(&format!("api/bots/health-summary?days={clamped}"))
            .await
    }

    pub async fn get_oncall_repro_runs(
        &self,
        limit: usize,
    ) -> Result<crate::OncallReproRunsResponseDto, DeskError> {
        let clamped = limit.clamp(1, 100);
        self.get_json(&format!("api/oncall/repro-runs?limit={clamped}"))
            .await
    }

    pub async fn create_oncall_repro_plan(
        &self,
        req: &crate::CreateOncallReproPlanRequest,
    ) -> Result<crate::OncallReproPlanDto, DeskError> {
        let url = self.config.http_url("api/oncall/repro-plan")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: crate::OncallReproPlanEnvelope = decode_json_response(response).await?;
        Ok(envelope.plan)
    }

    pub async fn decide_oncall_repro_run(
        &self,
        plan_id: &str,
        decision: &str,
        reason: Option<&str>,
    ) -> Result<crate::OncallReproPlanDto, DeskError> {
        if plan_id.is_empty()
            || plan_id.len() > 64
            || !plan_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(DeskError::InvalidConfig(
                "invalid on-call repro plan identifier".to_string(),
            ));
        }
        let url = self
            .config
            .http_url(&format!("api/oncall/repro-runs/{plan_id}/decision"))?;
        let mut payload = serde_json::json!({ "decision": decision });
        if let Some(r) = reason.map(str::trim).filter(|s| !s.is_empty()) {
            payload["reason"] = serde_json::json!(r);
        }
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&payload)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: crate::OncallReproPlanEnvelope = decode_json_response(response).await?;
        Ok(envelope.plan)
    }

    pub async fn get_hill_climb_runs(
        &self,
        limit: usize,
    ) -> Result<crate::HillClimbRunsResponseDto, DeskError> {
        let clamped = limit.clamp(1, 50);
        self.get_json(&format!("api/bots/hill-climb-runs?limit={clamped}"))
            .await
    }

    /// Calls `POST /api/host/resume` to transition a `boot-hold` host back to `normal`.
    pub async fn resume_host(&self) -> Result<HostResumeResponse, DeskError> {
        let url = self.config.http_url("api/host/resume")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `GET /api/settings` and extracts `.factory`, defaulting cleanly when omitted.
    pub async fn get_factory_settings(&self) -> Result<FactorySettings, DeskError> {
        let envelope: SettingsFactoryEnvelope = self.get_json("api/settings").await?;
        Ok(envelope.factory.unwrap_or_default())
    }

    /// Calls `PATCH /api/settings` with `{ "factory": { ... } }` and returns the updated `.factory`.
    pub async fn patch_factory_settings(
        &self,
        enabled: Option<bool>,
        lessons_auto_inject: Option<bool>,
    ) -> Result<FactorySettings, DeskError> {
        let url = self.config.http_url("api/settings")?;
        let body = build_factory_settings_patch(enabled, lessons_auto_inject);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: SettingsFactoryEnvelope = decode_json_response(response).await?;
        Ok(envelope.factory.unwrap_or_default())
    }

    pub async fn get_self_improvement_settings(
        &self,
    ) -> Result<SelfImprovementSettings, DeskError> {
        let envelope: SettingsSelfImprovementEnvelope = self.get_json("api/settings").await?;
        Ok(envelope.self_improvement.unwrap_or_default())
    }

    pub async fn update_self_improvement_settings(
        &self,
        enabled: Option<bool>,
        capture_review_lessons: Option<bool>,
    ) -> Result<SelfImprovementSettings, DeskError> {
        let url = self.config.http_url("api/settings")?;
        let body = build_self_improvement_settings_patch(enabled, capture_review_lessons);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: SettingsSelfImprovementEnvelope = decode_json_response(response).await?;
        Ok(envelope.self_improvement.unwrap_or_default())
    }

    pub async fn get_self_improvement_state(
        &self,
        project_id: &str,
    ) -> Result<SelfImprovementProjectState, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement");
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn refresh_self_improvement(
        &self,
        project_id: &str,
    ) -> Result<SelfImprovementProjectState, DeskError> {
        self.refresh_self_improvement_with_mode(project_id, "auto")
            .await
    }

    pub async fn refresh_self_improvement_with_mode(
        &self,
        project_id: &str,
        mode: &str,
    ) -> Result<SelfImprovementProjectState, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement")
            .push("refresh");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({ "mode": mode }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn dismiss_self_improvement_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
    ) -> Result<SelfImprovementProposal, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let prop_id = validate_safe_path_segment(proposal_id, "proposal_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement")
            .push("proposals")
            .push(prop_id);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&serde_json::json!({ "status": "dismissed" }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: SelfImprovementProposalEnvelope = decode_json_response(response).await?;
        Ok(envelope.proposal)
    }

    pub async fn export_self_improvement_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
    ) -> Result<SelfImprovementProposalExport, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let prop_id = validate_safe_path_segment(proposal_id, "proposal_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement")
            .push("proposals")
            .push(prop_id)
            .push("export");
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn add_self_improvement_lesson(
        &self,
        project_id: &str,
        text: &str,
        source_ref: Option<&str>,
    ) -> Result<serde_json::Value, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement")
            .push("lessons");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({ "text": text, "sourceRef": source_ref }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn delete_self_improvement_lesson(
        &self,
        project_id: &str,
        lesson_id: &str,
    ) -> Result<bool, DeskError> {
        let pid = validate_safe_path_segment(project_id, "project_id")?;
        let lid = validate_safe_path_segment(lesson_id, "lesson_id")?;
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pid)
            .push("self-improvement")
            .push("lessons")
            .push(lid);
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: SelfImprovementDeleteLessonEnvelope = decode_json_response(response).await?;
        Ok(envelope.forgotten)
    }

    /// Calls `PATCH /api/providers/:id` with `{ "enabled": enabled }`.
    pub async fn set_provider_enabled(
        &self,
        provider_id: &str,
        enabled: bool,
    ) -> Result<serde_json::Value, DeskError> {
        let clean_id = validate_provider_path_segment(provider_id)?;
        let mut url = self.config.http_url("api/providers")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&serde_json::json!({ "enabled": enabled }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `POST /api/providers/:id/refresh-models` with an empty JSON body.
    pub async fn refresh_provider_models(
        &self,
        provider_id: &str,
    ) -> Result<serde_json::Value, DeskError> {
        let clean_id = provider_id.trim();
        if clean_id.is_empty()
            || clean_id == "."
            || clean_id == ".."
            || clean_id.contains('/')
            || clean_id.contains('\\')
        {
            return Err(DeskError::InvalidConfig(
                "provider_id must be a single non-empty path segment".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/providers")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id)
            .push("refresh-models");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `GET /api/snapshot` with the active credential.
    pub async fn get_snapshot(&self) -> Result<Snapshot, DeskError> {
        self.get_json("api/snapshot").await
    }

    /// Calls `POST /api/sessions/:id/diff` in read-only mode for the given scope.
    pub async fn post_session_diff(
        &self,
        session_id: &str,
        scope: &DiffScope,
    ) -> Result<DiffResult, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push("diff");

        let response = self
            .authorized_request(Method::POST, url)?
            .json(scope)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    pub async fn list_session_files(
        &self,
        session_id: &str,
    ) -> Result<SessionFileListResponse, DeskError> {
        let url = self.session_url(session_id, "files")?;
        self.get_url_json(url).await
    }

    pub async fn read_session_file(
        &self,
        session_id: &str,
        path: &str,
    ) -> Result<SessionFileContentResponse, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        if path.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "path must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push("files")
            .push("content");
        url.query_pairs_mut().append_pair("path", path);
        self.get_url_json(url).await
    }

    pub async fn get_session_git_status(
        &self,
        session_id: &str,
    ) -> Result<SessionGitStatusResponse, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push("git")
            .push("status");
        self.get_url_json(url).await
    }

    /// Calls `GET /api/sessions/:id/snapshot` with optional `?turns=N`.
    pub async fn get_session_snapshot(
        &self,
        session_id: &str,
        turns: Option<u32>,
    ) -> Result<SessionSnapshot, DeskError> {
        let mut url = self.session_url(session_id, "snapshot")?;
        if let Some(count) = turns {
            url.query_pairs_mut()
                .append_pair("turns", &count.to_string());
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `GET /api/sessions/:id/work-items` to fetch the persistent work-item ledger.
    pub async fn get_session_work_items(
        &self,
        session_id: &str,
    ) -> Result<crate::transcript::SessionWorkItemsResponse, DeskError> {
        let url = self.session_url(session_id, "work-items")?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let value: serde_json::Value = decode_json_response(response).await?;
        parse_work_items_response(value)
    }

    /// Calls `PATCH /api/sessions/:id/work-items/:item_id` to transition status and optional completion evidence.
    pub async fn transition_session_work_item(
        &self,
        session_id: &str,
        item_id: &str,
        status: &str,
        evidence_ref: Option<&str>,
    ) -> Result<crate::transcript::SessionWorkItemsResponse, DeskError> {
        let mut url = self.session_url(session_id, "work-items")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base URL cannot be a base".to_string()))?
            .push(item_id);
        let body = match evidence_ref {
            Some(evidence) => serde_json::json!({
                "status": status,
                "evidenceRef": evidence,
            }),
            None => serde_json::json!({
                "status": status,
            }),
        };
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let value: serde_json::Value = decode_json_response(response).await?;
        parse_work_items_response(value)
    }

    /// Calls `POST /api/sessions/:id/messages` to send, queue, or steer a user message.
    pub async fn send_session_message(
        &self,
        session_id: &str,
        text: &str,
        when_busy: WhenBusy,
    ) -> Result<SendMessageResponse, DeskError> {
        self.send_session_message_with_attachments(session_id, text, &[], when_busy)
            .await
    }

    /// Calls `POST /api/sessions/:id/messages` with optional image or file attachments.
    pub async fn send_session_message_with_attachments(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[MessageAttachment],
        when_busy: WhenBusy,
    ) -> Result<SendMessageResponse, DeskError> {
        self.send_session_message_with_options(session_id, text, attachments, when_busy, None)
            .await
    }

    pub async fn send_session_message_with_options(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[MessageAttachment],
        when_busy: WhenBusy,
        model_selection: Option<&SendMessageModelSelection>,
    ) -> Result<SendMessageResponse, DeskError> {
        let url = self.session_url(session_id, "messages")?;
        let body = SendMessageBody {
            input: SendMessageInput { text, attachments },
            when_busy,
            model_selection,
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `POST /api/sessions/:id/interrupt` to interrupt an active turn.
    pub async fn interrupt_session(&self, session_id: &str) -> Result<(), DeskError> {
        let url = self.session_url(session_id, "interrupt")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `GET /api/inbox` to fetch open inbox items.
    pub async fn list_inbox(&self) -> Result<Vec<InboxItem>, DeskError> {
        self.get_json("api/inbox").await
    }

    /// Calls `POST /api/sessions/:id/respond` to answer an approval request or user question.
    pub async fn respond_session_request(
        &self,
        session_id: &str,
        request_id: &str,
        response_payload: RuntimeResponse,
    ) -> Result<(), DeskError> {
        if request_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "request_id must not be empty".to_string(),
            ));
        }
        let url = self.session_url(session_id, "respond")?;
        let body = RespondBody {
            request_id,
            response: &response_payload,
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `POST /api/inbox/:id/resolve`, preserving exact server errors (e.g. `af:` guard).
    pub async fn resolve_inbox_item(
        &self,
        item_id: &str,
        resolution: serde_json::Value,
    ) -> Result<InboxItem, DeskError> {
        if item_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "item_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/inbox")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(item_id)
            .push("resolve");

        let response = self
            .authorized_request(Method::POST, url)?
            .json(&resolution)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `POST /api/inbox/dismiss` for one or more non-`af:` inbox item ids.
    pub async fn dismiss_inbox_items(
        &self,
        ids: Vec<String>,
        note: Option<String>,
    ) -> Result<DismissInboxResponse, DeskError> {
        if ids.is_empty() {
            return Err(DeskError::InvalidConfig(
                "ids must contain at least one inbox item id".to_string(),
            ));
        }
        let url = self.config.http_url("api/inbox/dismiss")?;
        let body = DismissInboxBody { ids, note };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `POST /api/sessions` and handles both `200` and `409 Conflict` outcomes.
    pub async fn start_session(
        &self,
        req: &StartSessionRequest,
    ) -> Result<StartSessionOutcome, DeskError> {
        self.start_session_with_input(req, req.text.as_deref(), &req.attachments)
            .await
    }

    pub async fn start_session_with_input(
        &self,
        options: &StartSessionRequest,
        text: Option<&str>,
        attachments: &[MessageAttachment],
    ) -> Result<StartSessionOutcome, DeskError> {
        let url = self.config.http_url("api/sessions")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&options.wire(text, attachments))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        if status.is_success() {
            return Ok(serde_json::from_slice(&bytes)?);
        }
        if status.as_u16() == 409 {
            let body_text = String::from_utf8_lossy(&bytes);
            if body_text.contains("host_boot_hold") {
                return Err(DeskError::HttpStatus {
                    status: 409,
                    message: body_text.into_owned(),
                });
            }
            return Ok(serde_json::from_slice(&bytes)?);
        }
        Err(DeskError::HttpStatus {
            status: status.as_u16(),
            message: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }

    pub async fn update_session(
        &self,
        session_id: &str,
        req: &UpdateSessionRequest,
    ) -> Result<Session, DeskError> {
        let clean_sid = session_id.trim();
        if clean_sid.is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_sid);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `POST /api/sessions/:id/stop` to stop a running session.
    pub async fn stop_session(&self, session_id: &str) -> Result<(), DeskError> {
        let url = self.session_url(session_id, "stop")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `POST /api/sessions/:id/archive` to archive a session and optionally force-remove its worktree.
    pub async fn archive_session(
        &self,
        session_id: &str,
        force: bool,
    ) -> Result<ArchiveSessionResponse, DeskError> {
        let url = self.session_url(session_id, "archive")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&ArchiveSessionRequest { force })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `GET /api/sessions/resumable` to list interrupted sessions eligible for restart recovery.
    pub async fn list_resumable_sessions(&self) -> Result<Vec<ResumableSessionEntry>, DeskError> {
        let env: ResumableSessionsResponse = self.get_json("api/sessions/resumable").await?;
        Ok(env.sessions)
    }

    /// Calls `POST /api/sessions/:id/resume-recovery` to idempotently queue a single recovery turn.
    pub async fn resume_session_recovery(
        &self,
        session_id: &str,
    ) -> Result<ResumeRecoveryResponse, DeskError> {
        let url = self.session_url(session_id, "resume-recovery")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `GET /api/mcp/preview?projectId=...&botId=...` for pre-send MCP server status pills.
    pub async fn preview_mcp_servers(
        &self,
        project_id: Option<&str>,
        bot_id: Option<&str>,
    ) -> Result<McpPreviewResponse, DeskError> {
        let mut url = self.config.http_url("api/mcp/preview")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("projectId", pid);
            }
            if let Some(bid) = bot_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("botId", bid);
            }
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `DELETE /api/projects/:id` to remove a non-`af` project from the project list.
    pub async fn delete_project(&self, project_id: &str) -> Result<(), DeskError> {
        let clean_id = project_id.trim();
        if clean_id.is_empty() {
            return Err(DeskError::InvalidConfig(
                "project_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id);
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `POST /api/orchestration/orchestrator` to ensure the Home orchestrator session.
    pub async fn ensure_orchestrator(&self) -> Result<Option<String>, DeskError> {
        let url = self.config.http_url("api/orchestration/orchestrator")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: RoleSessionIdEnvelope = decode_json_response(response).await?;
        Ok(envelope.session.map(|s| s.id))
    }

    /// Calls `POST /api/orchestration/orchestrator/start-fresh` to archive and reset the Home orchestrator session.
    pub async fn start_fresh_orchestrator(&self) -> Result<Option<String>, DeskError> {
        let url = self
            .config
            .http_url("api/orchestration/orchestrator/start-fresh")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: RoleSessionIdEnvelope = decode_json_response(response).await?;
        Ok(envelope.session.map(|s| s.id))
    }

    /// Calls `POST /api/orchestration/projects/:projectId/pm` to ensure the project's PM session.
    pub async fn ensure_project_pm(&self, project_id: &str) -> Result<(), DeskError> {
        let clean_id = validate_orchestration_project_id(project_id)?;
        let mut url = self.config.http_url("api/orchestration/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id)
            .push("pm");
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `POST /api/orchestration/projects/:projectId/pm/start-fresh` to archive and reset the PM session.
    pub async fn start_fresh_project_pm(
        &self,
        project_id: &str,
        session_id: &str,
    ) -> Result<Option<String>, DeskError> {
        let clean_id = validate_orchestration_project_id(project_id)?;
        let clean_sid = session_id.trim();
        if clean_sid.is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/orchestration/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id)
            .push("pm")
            .push("start-fresh");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&StartFreshRoleBody {
                session_id: clean_sid,
            })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: RoleSessionIdEnvelope = decode_json_response(response).await?;
        Ok(envelope.session.map(|s| s.id))
    }

    /// Calls `GET /api/search/transcripts` with validated search filters.
    pub async fn search_transcripts(
        &self,
        query: &TranscriptSearchQuery,
    ) -> Result<TranscriptSearchResponse, DeskError> {
        let mut url = self.config.http_url("api/search/transcripts")?;
        query.write_query_pairs(&mut url)?;
        self.get_url_json(url).await
    }

    fn session_url(&self, session_id: &str, suffix: &str) -> Result<Url, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push(suffix);
        Ok(url)
    }

    /// Builds an authenticated WebSocket upgrade request for a relative path and query.
    pub fn build_ws_request(&self, path_and_query: &str) -> Result<Request<()>, DeskError> {
        if self.gate.is_revoked() {
            return Err(DeskError::SessionRevoked);
        }
        let relative = path_and_query.trim_start_matches('/');
        let ws_url = self.config.ws_url(relative)?;
        let mut request = ws_url
            .as_str()
            .into_client_request()
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let host = self
            .config
            .host_header_value()?
            .parse()
            .map_err(|err| DeskError::InvalidConfig(format!("invalid host header: {err}")))?;
        request.headers_mut().insert(HOST, host);

        match self.config.credential() {
            AuthCredential::InstallToken(_) => {
                let bearer = self.config.bearer_header_value().parse().map_err(|err| {
                    DeskError::InvalidConfig(format!("invalid bearer header: {err}"))
                })?;
                request.headers_mut().insert(AUTHORIZATION, bearer);
            }
            AuthCredential::AttachSessionCookie {
                cookie_header,
                origin,
            } => {
                let cookie_val = cookie_header.parse().map_err(|err| {
                    DeskError::InvalidConfig(format!("invalid cookie header: {err}"))
                })?;
                let origin_val = origin.parse().map_err(|err| {
                    DeskError::InvalidConfig(format!("invalid origin header: {err}"))
                })?;
                request.headers_mut().insert(COOKIE, cookie_val);
                request.headers_mut().insert(ORIGIN, origin_val);
            }
        }
        Ok(request)
    }

    pub async fn get_mcp_marketplace_catalog(
        &self,
    ) -> Result<McpMarketplaceCatalogResponse, DeskError> {
        self.get_json("api/mcp-marketplace/catalog").await
    }

    pub async fn list_mcp_marketplace_installs(
        &self,
    ) -> Result<McpMarketplaceInstallsResponse, DeskError> {
        self.get_json("api/mcp-marketplace/installs").await
    }

    pub async fn preview_mcp_marketplace(
        &self,
        req: &McpMarketplacePreviewRequest,
    ) -> Result<McpMarketplacePreviewResponse, DeskError> {
        self.post_json("api/mcp-marketplace/preview", req).await
    }

    pub async fn preview_test_mcp_marketplace(
        &self,
        req: &McpMarketplacePreviewTestRequest,
    ) -> Result<McpServerTestResult, DeskError> {
        self.post_json("api/mcp-marketplace/preview-test", req)
            .await
    }

    pub async fn install_mcp_marketplace(
        &self,
        req: &McpMarketplaceInstallRequest,
    ) -> Result<McpMarketplaceInstallEnvelope, DeskError> {
        self.post_json("api/mcp-marketplace/install", req).await
    }

    pub async fn test_mcp_marketplace_install(
        &self,
        install_id: &str,
    ) -> Result<McpMarketplaceTestInstallResponse, DeskError> {
        if install_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "install_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/mcp-marketplace/installs")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(install_id)
            .push("test");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn toggle_mcp_marketplace_install(
        &self,
        install_id: &str,
        req: &McpMarketplaceToggleRequest,
    ) -> Result<McpMarketplaceInstallEnvelope, DeskError> {
        if install_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "install_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/mcp-marketplace/installs")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(install_id);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn uninstall_mcp_marketplace(&self, install_id: &str) -> Result<(), DeskError> {
        if install_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "install_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/mcp-marketplace/installs")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(install_id);
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    pub async fn probe_all_provider_accounts(
        &self,
        registry: &crate::types::ProviderRegistry,
    ) -> Result<ProviderAccountsListResponse, DeskError> {
        let url = self.config.http_url("api/provider-accounts/probe-all")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        match decode_json_response::<ProviderAccountsListResponse>(response).await {
            Ok(list) => Ok(list),
            Err(DeskError::HttpStatus {
                status: 404 | 405 | 501,
                ..
            }) => {
                let list = self.list_provider_accounts().await?;
                let mut probed_any = false;
                for item in &list.accounts {
                    if item.account.enabled
                        && item.account.archived_at.is_none()
                        && !crate::provider_accounts::is_manual_refresh_only_provider(
                            registry,
                            &item.account.provider_kind,
                            &item.account.id,
                        )
                        && self.probe_provider_account(&item.account.id).await.is_ok()
                    {
                        probed_any = true;
                    }
                }
                if probed_any {
                    self.list_provider_accounts().await
                } else {
                    Ok(list)
                }
            }
            Err(err) => Err(err),
        }
    }

    async fn post_json<B: serde::Serialize + ?Sized, T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, DeskError> {
        self.post_url_json(self.config.http_url(path)?, body).await
    }

    pub(crate) async fn post_url_json<B: Serialize + ?Sized, T: serde::de::DeserializeOwned>(
        &self,
        url: Url,
        body: &B,
    ) -> Result<T, DeskError> {
        let response = self
            .authorized_request(Method::POST, url)?
            .json(body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub(crate) async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
    ) -> Result<T, DeskError> {
        let url = self.config.http_url(path)?;
        self.get_url_json(url).await
    }

    /// Fetches a binary response through the authenticated Desk connection.
    pub async fn get_bytes(&self, path: &str) -> Result<Vec<u8>, DeskError> {
        let url = self.config.http_url(path)?;
        let response = self
            .authorized_request(Method::GET, url)?
            .header(reqwest::header::ACCEPT, "image/png")
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let bytes = response_bytes(response).await?;
        Ok(bytes.as_ref().to_vec())
    }

    pub(crate) async fn get_url_json<T: serde::de::DeserializeOwned>(
        &self,
        url: Url,
    ) -> Result<T, DeskError> {
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }
}

pub(crate) fn build_loopback_http_client() -> Result<Client, DeskError> {
    build_loopback_http_client_with_timeout(DEFAULT_CONNECT_TIMEOUT, DEFAULT_REQUEST_TIMEOUT)
}

fn build_loopback_http_client_with_timeout(
    connect_timeout: Duration,
    request_timeout: Duration,
) -> Result<Client, DeskError> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect_timeout)
        .timeout(request_timeout)
        .build()
        .map_err(|err| DeskError::Transport(err.to_string()))
}

async fn get_unauthenticated_json<T: serde::de::DeserializeOwned>(
    http: &Client,
    url: Url,
    host: &str,
) -> Result<T, DeskError> {
    let response = http
        .get(url)
        .header(HOST, host)
        .send()
        .await
        .map_err(|err| DeskError::Transport(err.to_string()))?;

    decode_json_response(response).await
}

pub(crate) async fn decode_json_response<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, DeskError> {
    Ok(serde_json::from_slice(
        response_bytes(response).await?.as_ref(),
    )?)
}

async fn response_bytes(response: reqwest::Response) -> Result<impl AsRef<[u8]>, DeskError> {
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|err| DeskError::Transport(err.to_string()))?;
    if !status.is_success() {
        let message = String::from_utf8_lossy(&bytes).into_owned();
        return Err(DeskError::HttpStatus {
            status: status.as_u16(),
            message,
        });
    }
    Ok(bytes)
}

fn parse_work_items_response(
    value: serde_json::Value,
) -> Result<crate::transcript::SessionWorkItemsResponse, DeskError> {
    let items_val = value.get("workItems").ok_or_else(|| {
        DeskError::Protocol("work-items response missing required 'workItems' array".to_string())
    })?;
    if !items_val.is_array() {
        return Err(DeskError::Protocol(
            "work-items response 'workItems' field must be an array".to_string(),
        ));
    }
    let work_items = serde_json::from_value(items_val.clone()).map_err(DeskError::Decode)?;
    let seq = match value.get("seq") {
        None | Some(serde_json::Value::Null) => None,
        Some(raw) => Some(raw.as_u64().ok_or_else(|| {
            DeskError::Protocol("work-items response 'seq' must be an unsigned integer".to_string())
        })?),
    };
    Ok(crate::transcript::SessionWorkItemsResponse { work_items, seq })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn factory_settings_deserializes_full_and_missing_fields() {
        let full: FactorySettings = serde_json::from_value(json!({
            "enabled": true,
            "lessonsAutoInject": true,
            "killSwitch": false,
            "killSwitchRevision": 2
        }))
        .expect("full factory settings");
        assert_eq!(
            full,
            FactorySettings {
                enabled: true,
                lessons_auto_inject: true,
                kill_switch: false,
                kill_switch_revision: Some(2),
            }
        );

        let partial: FactorySettings =
            serde_json::from_value(json!({ "enabled": true })).expect("partial factory settings");
        assert_eq!(
            partial,
            FactorySettings {
                enabled: true,
                lessons_auto_inject: false,
                kill_switch: false,
                kill_switch_revision: None,
            }
        );

        let envelope_missing: SettingsFactoryEnvelope =
            serde_json::from_value(json!({})).expect("older server settings without factory");
        assert_eq!(
            envelope_missing.factory.unwrap_or_default(),
            FactorySettings::default()
        );

        let envelope_null: SettingsFactoryEnvelope =
            serde_json::from_value(json!({ "factory": null })).expect("null factory");
        assert_eq!(
            envelope_null.factory.unwrap_or_default(),
            FactorySettings::default()
        );
    }

    #[test]
    fn factory_settings_roundtrip_uses_camel_case() {
        let settings = FactorySettings {
            enabled: true,
            lessons_auto_inject: true,
            kill_switch: true,
            kill_switch_revision: Some(4),
        };
        let encoded = serde_json::to_value(&settings).expect("serialize");
        assert_eq!(
            encoded,
            json!({
                "enabled": true,
                "lessonsAutoInject": true,
                "killSwitch": true,
                "killSwitchRevision": 4,
            })
        );
        let decoded: FactorySettings = serde_json::from_value(encoded).expect("roundtrip");
        assert_eq!(decoded, settings);
    }

    #[test]
    fn factory_settings_patch_omits_none_fields() {
        let toggle_enabled = serde_json::to_value(build_factory_settings_patch(Some(true), None))
            .expect("serialize enabled patch");
        assert_eq!(toggle_enabled, json!({ "factory": { "enabled": true } }));

        let toggle_lessons = serde_json::to_value(build_factory_settings_patch(None, Some(false)))
            .expect("serialize lessons patch");
        assert_eq!(
            toggle_lessons,
            json!({ "factory": { "lessonsAutoInject": false } })
        );

        let toggle_all =
            serde_json::to_value(build_factory_settings_patch(Some(false), Some(true)))
                .expect("serialize full patch");
        assert_eq!(
            toggle_all,
            json!({
                "factory": {
                    "enabled": false,
                    "lessonsAutoInject": true,
                }
            })
        );
    }

    #[test]
    fn self_improvement_settings_deserializes_and_builds_camel_case_patch() {
        let full: SelfImprovementSettings = serde_json::from_value(json!({
            "enabled": true,
            "captureReviewLessons": true,
            "proposalMode": "draft_only"
        }))
        .expect("full self improvement settings");
        assert_eq!(
            full,
            SelfImprovementSettings {
                enabled: true,
                capture_review_lessons: true,
                proposal_mode: "draft_only".to_string(),
            }
        );

        let missing_envelope: SettingsSelfImprovementEnvelope =
            serde_json::from_value(json!({})).expect("older server envelope");
        assert_eq!(
            missing_envelope.self_improvement.unwrap_or_default(),
            SelfImprovementSettings::default()
        );

        let patch_enabled =
            serde_json::to_value(build_self_improvement_settings_patch(Some(true), None))
                .expect("serialize enabled patch");
        assert_eq!(
            patch_enabled,
            json!({ "selfImprovement": { "enabled": true } })
        );

        let patch_capture =
            serde_json::to_value(build_self_improvement_settings_patch(None, Some(true)))
                .expect("serialize capture patch");
        assert_eq!(
            patch_capture,
            json!({ "selfImprovement": { "captureReviewLessons": true } })
        );

        assert!(validate_safe_path_segment("../escape", "project_id").is_err());
        assert_eq!(
            validate_safe_path_segment("proj-1", "project_id").expect("valid id"),
            "proj-1"
        );
    }

    #[tokio::test]
    async fn refresh_self_improvement_sends_explicit_auto_mode_and_decodes_state() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(
                req_text.starts_with("POST /api/projects/proj-1/self-improvement/refresh HTTP/1.1"),
                "unexpected refresh request: {req_text}"
            );
            let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
            let body_json: serde_json::Value = serde_json::from_str(body_str).unwrap();
            assert_eq!(body_json, json!({ "mode": "auto" }));
            let refresh_resp = json!({
                "projectId": "proj-1",
                "settings": {
                    "enabled": true,
                    "captureReviewLessons": true,
                    "proposalMode": "draft_only"
                },
                "g7PromotionBlocked": true,
                "maxAllowedStage": "proposed",
                "proposals": [],
                "lessons": []
            })
            .to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                refresh_resp.len(),
                refresh_resp
            );
            stream.write_all(http_resp.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let state = client.refresh_self_improvement("proj-1").await.unwrap();
        assert_eq!(state.project_id, "proj-1");
        assert!(state.settings.enabled);
        assert!(state.settings.capture_review_lessons);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn archive_session_and_delete_project_wire_requests_match_contracts() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(
                req_text.starts_with("POST /api/sessions/sess-1/archive HTTP/1.1"),
                "unexpected archive request: {req_text}"
            );
            let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
            let body_json: serde_json::Value = serde_json::from_str(body_str).unwrap();
            assert_eq!(body_json, json!({ "force": false }));
            let archive_resp = json!({
                "session": {
                    "id": "sess-1",
                    "projectId": "proj-1",
                    "purpose": "test",
                    "status": "stopped",
                    "archivedAt": "2026-11-27T07:50:00.000Z"
                },
                "worktree": {
                    "status": "none",
                    "message": null
                }
            })
            .to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                archive_resp.len(),
                archive_resp
            );
            stream.write_all(http_resp.as_bytes()).await.unwrap();

            let (mut stream2, _) = listener.accept().await.unwrap();
            let mut buf2 = vec![0u8; 4096];
            let n2 = stream2.read(&mut buf2).await.unwrap();
            let req_text2 = String::from_utf8_lossy(&buf2[..n2]).into_owned();
            assert!(
                req_text2.starts_with("DELETE /api/projects/proj-legacy HTTP/1.1"),
                "unexpected delete project request: {req_text2}"
            );
            let del_resp = json!({ "ok": true }).to_string();
            let http_resp2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                del_resp.len(),
                del_resp
            );
            stream2.write_all(http_resp2.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(client.archive_session("  ", false).await.is_err());
        assert!(client.delete_project("  ").await.is_err());

        let archived = client.archive_session("sess-1", false).await.unwrap();
        assert_eq!(archived.session.id, "sess-1");
        assert!(archived.session.archived_at.is_some());

        client.delete_project("proj-legacy").await.unwrap();

        server.await.unwrap();
    }

    #[tokio::test]
    async fn ensure_project_pm_posts_expected_path_and_validates_id() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for expected_path in [
                "/api/orchestration/projects/ai_bot_trading/pm",
                "/api/orchestration/projects/proj%20with%20space/pm",
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                let expected_line = format!("POST {expected_path} HTTP/1.1");
                assert!(
                    req_text.starts_with(&expected_line),
                    "unexpected ensure_project_pm request: {req_text}"
                );
                let body = json!({ "session": null }).to_string();
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(client.ensure_project_pm("").await.is_err());
        assert!(client.ensure_project_pm("   ").await.is_err());
        assert!(client.ensure_project_pm("proj/bad").await.is_err());
        assert!(client.ensure_project_pm("..").await.is_err());

        client.ensure_project_pm("ai_bot_trading").await.unwrap();
        client.ensure_project_pm("proj with space").await.unwrap();

        server.await.unwrap();
    }

    #[tokio::test]
    async fn ensure_orchestrator_posts_expected_path_and_parses_session_id() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for body in [
                json!({ "session": { "id": "orch-1" } }).to_string(),
                json!({ "session": null }).to_string(),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                assert!(
                    req_text.starts_with("POST /api/orchestration/orchestrator HTTP/1.1"),
                    "unexpected ensure_orchestrator request: {req_text}"
                );
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert_eq!(
            client.ensure_orchestrator().await.unwrap().as_deref(),
            Some("orch-1")
        );
        assert_eq!(client.ensure_orchestrator().await.unwrap(), None);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn start_fresh_project_pm_posts_expected_path_body_and_validates_inputs() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for (expected_path, expected_sid, returned_sid) in [
                (
                    "/api/orchestration/projects/ai_bot_trading/pm/start-fresh",
                    "sess-pm-1",
                    "sess-pm-2",
                ),
                (
                    "/api/orchestration/projects/proj%20with%20space/pm/start-fresh",
                    "sess-pm-3",
                    "sess-pm-4",
                ),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                let expected_line = format!("POST {expected_path} HTTP/1.1");
                assert!(
                    req_text.starts_with(&expected_line),
                    "unexpected start_fresh_project_pm request: {req_text}"
                );
                let req_body = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
                let req_json: serde_json::Value = serde_json::from_str(req_body).unwrap();
                assert_eq!(req_json, json!({ "sessionId": expected_sid }));

                let resp_body = json!({
                    "session": { "id": returned_sid },
                    "archivedSessionId": expected_sid
                })
                .to_string();
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(client.start_fresh_project_pm("", "sess-1").await.is_err());
        assert!(
            client
                .start_fresh_project_pm("proj/bad", "sess-1")
                .await
                .is_err()
        );
        assert!(
            client
                .start_fresh_project_pm("proj-1", "   ")
                .await
                .is_err()
        );

        assert_eq!(
            client
                .start_fresh_project_pm("ai_bot_trading", "sess-pm-1")
                .await
                .unwrap()
                .as_deref(),
            Some("sess-pm-2")
        );
        assert_eq!(
            client
                .start_fresh_project_pm("proj with space", "sess-pm-3")
                .await
                .unwrap()
                .as_deref(),
            Some("sess-pm-4")
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn start_session_and_update_session_send_model_and_effort() {
        use crate::{StartSessionOutcome, StartSessionRequest, UpdateSessionRequest};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream1, _) = listener.accept().await.unwrap();
            let mut buf1 = vec![0u8; 4096];
            let n1 = stream1.read(&mut buf1).await.unwrap();
            let req1 = String::from_utf8_lossy(&buf1[..n1]).into_owned();
            assert!(
                req1.starts_with("POST /api/sessions HTTP/1.1"),
                "unexpected start_session request: {req1}"
            );
            let body1: serde_json::Value =
                serde_json::from_str(req1.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap();
            assert_eq!(body1["provider"], "claude");
            assert_eq!(body1["model"], "opus");
            assert_eq!(body1["effort"], "medium");
            let resp1 = json!({
                "status": "started",
                "sessionId": "sess-model-1"
            })
            .to_string();
            let http1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp1.len(),
                resp1
            );
            stream1.write_all(http1.as_bytes()).await.unwrap();

            let (mut stream2, _) = listener.accept().await.unwrap();
            let mut buf2 = vec![0u8; 4096];
            let n2 = stream2.read(&mut buf2).await.unwrap();
            let req2 = String::from_utf8_lossy(&buf2[..n2]).into_owned();
            assert!(
                req2.starts_with("PATCH /api/sessions/sess-model-1 HTTP/1.1"),
                "unexpected update_session request: {req2}"
            );
            let body2: serde_json::Value =
                serde_json::from_str(req2.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap();
            assert_eq!(body2, json!({ "model": "opus", "effort": "high" }));
            let resp2 = json!({
                "id": "sess-model-1",
                "role": "orchestrator",
                "provider": "claude",
                "model": "opus",
                "effort": "high",
                "status": "idle",
                "createdAt": "2026-11-27T00:00:00Z",
                "updatedAt": "2026-11-27T00:00:01Z"
            })
            .to_string();
            let http2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp2.len(),
                resp2
            );
            stream2.write_all(http2.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let started = client
            .start_session(&StartSessionRequest {
                project_id: None,
                provider: Some("claude".to_string()),
                model: Some("opus".to_string()),
                effort: Some("medium".to_string()),
                account_id: None,
                purpose: None,
                title: None,
                text: Some("hello".to_string()),
                attachments: Vec::new(),
                create_worktree: Some(false),
            })
            .await
            .unwrap();
        match started {
            StartSessionOutcome::Started { session_id, .. } => {
                assert_eq!(session_id, "sess-model-1");
            }
            other => panic!("expected Started, got {other:?}"),
        }

        let updated = client
            .update_session(
                "sess-model-1",
                &UpdateSessionRequest {
                    provider: None,
                    model: Some(Some("opus".to_string())),
                    effort: Some(Some("high".to_string())),
                    account_id: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.provider, "claude");
        assert_eq!(updated.model.as_deref(), Some("opus"));
        assert_eq!(updated.effort.as_deref(), Some("high"));

        server.await.unwrap();
    }

    #[tokio::test]
    async fn probe_all_provider_accounts_posts_probe_all_and_falls_back_on_404() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let list_payload = json!({
                "accounts": [],
                "hostKind": "local_mac",
                "isBOff": false
            })
            .to_string();

            let (mut s1, _) = listener.accept().await.unwrap();
            let mut b1 = vec![0u8; 4096];
            let n1 = s1.read(&mut b1).await.unwrap();
            let req1 = String::from_utf8_lossy(&b1[..n1]).into_owned();
            assert!(req1.starts_with("POST /api/provider-accounts/probe-all HTTP/1.1"));
            let resp1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                list_payload.len(),
                list_payload
            );
            s1.write_all(resp1.as_bytes()).await.unwrap();

            let (mut s2, _) = listener.accept().await.unwrap();
            let mut b2 = vec![0u8; 4096];
            let n2 = s2.read(&mut b2).await.unwrap();
            let req2 = String::from_utf8_lossy(&b2[..n2]).into_owned();
            assert!(req2.starts_with("POST /api/provider-accounts/probe-all HTTP/1.1"));
            let not_found = "not found";
            let resp2 = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                not_found.len(),
                not_found
            );
            s2.write_all(resp2.as_bytes()).await.unwrap();

            let (mut s3, _) = listener.accept().await.unwrap();
            let mut b3 = vec![0u8; 4096];
            let n3 = s3.read(&mut b3).await.unwrap();
            let req3 = String::from_utf8_lossy(&b3[..n3]).into_owned();
            assert!(req3.starts_with("GET /api/provider-accounts HTTP/1.1"));
            let resp3 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                list_payload.len(),
                list_payload
            );
            s3.write_all(resp3.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let empty_registry = crate::types::ProviderRegistry::default();
        let direct = client
            .probe_all_provider_accounts(&empty_registry)
            .await
            .unwrap();
        assert!(direct.accounts.is_empty());

        let fallback = client
            .probe_all_provider_accounts(&empty_registry)
            .await
            .unwrap();
        assert!(fallback.accounts.is_empty());

        server.await.unwrap();
    }

    #[tokio::test]
    async fn probe_all_provider_accounts_fallback_skips_agy_manual_only_accounts() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let list_payload = json!({
                "accounts": [
                    {
                        "account": {
                            "id": "default:agy",
                            "providerKind": "agy",
                            "label": "Antigravity (기본)",
                            "authMode": "subscription_cli",
                            "profileIsolation": "host_default",
                            "enabled": true,
                            "priority": 0,
                            "createdAt": "2026-12-01T00:00:00Z",
                            "updatedAt": "2026-12-01T00:00:00Z"
                        },
                        "status": {
                            "accountId": "default:agy",
                            "authState": "ready"
                        }
                    },
                    {
                        "account": {
                            "id": "default:codex",
                            "providerKind": "codex",
                            "label": "Codex (기본)",
                            "authMode": "subscription_cli",
                            "profileIsolation": "host_default",
                            "enabled": true,
                            "priority": 1,
                            "createdAt": "2026-12-01T00:00:00Z",
                            "updatedAt": "2026-12-01T00:00:00Z"
                        },
                        "status": {
                            "accountId": "default:codex",
                            "authState": "ready"
                        }
                    }
                ],
                "hostKind": "local_mac",
                "isBOff": false
            })
            .to_string();

            let (mut s1, _) = listener.accept().await.unwrap();
            let mut b1 = vec![0u8; 4096];
            let n1 = s1.read(&mut b1).await.unwrap();
            assert!(
                String::from_utf8_lossy(&b1[..n1])
                    .starts_with("POST /api/provider-accounts/probe-all HTTP/1.1")
            );
            s1.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
            )
            .await
            .unwrap();

            let (mut s2, _) = listener.accept().await.unwrap();
            let mut b2 = vec![0u8; 4096];
            let n2 = s2.read(&mut b2).await.unwrap();
            assert!(
                String::from_utf8_lossy(&b2[..n2])
                    .starts_with("GET /api/provider-accounts HTTP/1.1")
            );
            let resp2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list_payload}",
                list_payload.len()
            );
            s2.write_all(resp2.as_bytes()).await.unwrap();

            let (mut s3, _) = listener.accept().await.unwrap();
            let mut b3 = vec![0u8; 4096];
            let n3 = s3.read(&mut b3).await.unwrap();
            let req3 = String::from_utf8_lossy(&b3[..n3]).into_owned();
            assert!(
                req3.starts_with("POST /api/provider-accounts/default:codex/probe HTTP/1.1"),
                "only codex should be probed, got: {req3}"
            );
            let codex_resp = json!({
                "account": {
                    "id": "default:codex",
                    "providerKind": "codex",
                    "label": "Codex (기본)",
                    "authMode": "subscription_cli",
                    "profileIsolation": "host_default",
                    "enabled": true,
                    "priority": 1,
                    "createdAt": "2026-12-01T00:00:00Z",
                    "updatedAt": "2026-12-01T00:00:00Z"
                },
                "status": {
                    "accountId": "default:codex",
                    "authState": "ready"
                }
            })
            .to_string();
            let resp3 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{codex_resp}",
                codex_resp.len()
            );
            s3.write_all(resp3.as_bytes()).await.unwrap();

            let (mut s4, _) = listener.accept().await.unwrap();
            let mut b4 = vec![0u8; 4096];
            let n4 = s4.read(&mut b4).await.unwrap();
            assert!(
                String::from_utf8_lossy(&b4[..n4])
                    .starts_with("GET /api/provider-accounts HTTP/1.1")
            );
            s4.write_all(resp2.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let registry = crate::types::ProviderRegistry::new(vec![
            crate::types::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                manual_refresh_only: true,
                ..Default::default()
            },
            crate::types::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                manual_refresh_only: false,
                ..Default::default()
            },
        ]);
        let res = client.probe_all_provider_accounts(&registry).await.unwrap();
        assert_eq!(res.accounts.len(), 2);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn session_files_content_and_git_status_wire_requests_match_contracts() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut s1, _) = listener.accept().await.unwrap();
            let mut b1 = vec![0u8; 4096];
            let n1 = s1.read(&mut b1).await.unwrap();
            let req1 = String::from_utf8_lossy(&b1[..n1]).into_owned();
            assert!(req1.starts_with("GET /api/sessions/sess-1/files HTTP/1.1"));
            let files_resp = json!({
                "root": "/tmp/repo",
                "entries": [
                    { "path": "src", "kind": "dir" },
                    { "path": "src/main.rs", "kind": "file", "sizeBytes": 128 }
                ],
                "truncated": false
            })
            .to_string();
            let http1 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                files_resp.len(),
                files_resp
            );
            s1.write_all(http1.as_bytes()).await.unwrap();

            let (mut s2, _) = listener.accept().await.unwrap();
            let mut b2 = vec![0u8; 4096];
            let n2 = s2.read(&mut b2).await.unwrap();
            let req2 = String::from_utf8_lossy(&b2[..n2]).into_owned();
            assert!(req2.starts_with(
                "GET /api/sessions/sess-1/files/content?path=docs%2Fread+me.md HTTP/1.1"
            ));
            let content_resp = json!({
                "path": "docs/read me.md",
                "content": "# Hello\n",
                "sizeBytes": 8,
                "binary": false,
                "truncated": false
            })
            .to_string();
            let http2 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                content_resp.len(),
                content_resp
            );
            s2.write_all(http2.as_bytes()).await.unwrap();

            let (mut s3, _) = listener.accept().await.unwrap();
            let mut b3 = vec![0u8; 4096];
            let n3 = s3.read(&mut b3).await.unwrap();
            let req3 = String::from_utf8_lossy(&b3[..n3]).into_owned();
            assert!(req3.starts_with("GET /api/sessions/sess-1/git/status HTTP/1.1"));
            let git_resp = json!({
                "branch": "main",
                "baseBranch": "origin/main",
                "ahead": 2,
                "behind": 1,
                "files": [{ "path": "src/main.rs", "status": "M" }]
            })
            .to_string();
            let http3 = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                git_resp.len(),
                git_resp
            );
            s3.write_all(http3.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(client.list_session_files("  ").await.is_err());
        assert!(client.read_session_file("  ", "a.rs").await.is_err());
        assert!(client.read_session_file("sess-1", "  ").await.is_err());
        assert!(client.get_session_git_status("  ").await.is_err());

        let files = client.list_session_files("sess-1").await.unwrap();
        assert_eq!(files.root, "/tmp/repo");
        assert_eq!(files.entries.len(), 2);
        assert_eq!(files.entries[1].size_bytes, Some(128));

        let file = client
            .read_session_file("sess-1", "docs/read me.md")
            .await
            .unwrap();
        assert_eq!(file.path, "docs/read me.md");
        assert_eq!(file.content, "# Hello\n");
        assert_eq!(file.size_bytes, 8);
        assert!(!file.binary);

        let git = client.get_session_git_status("sess-1").await.unwrap();
        assert_eq!(git.branch.as_deref(), Some("main"));
        assert_eq!(git.base_branch.as_deref(), Some("origin/main"));
        assert_eq!(git.ahead, 2);
        assert_eq!(git.behind, 1);
        assert_eq!(git.files.len(), 1);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn set_provider_enabled_validates_known_ids_and_patches_server() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for (idx, (expected_path, expected_enabled)) in [
                ("/api/providers/unknown", false),
                ("/api/providers/codex", false),
                ("/api/providers/codex", true),
            ]
            .into_iter()
            .enumerate()
            {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let expected_line = format!("PATCH {expected_path} HTTP/1.1");
                assert!(
                    req.starts_with(&expected_line),
                    "unexpected set_provider_enabled request: {req}"
                );
                let body_json: serde_json::Value =
                    serde_json::from_str(req.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap();
                assert_eq!(body_json, json!({ "enabled": expected_enabled }));
                let (status_line, resp_body) = if idx == 0 {
                    (
                        "400 Bad Request",
                        json!({
                            "error": "unknown_provider",
                            "message": "Unknown provider: unknown"
                        })
                        .to_string(),
                    )
                } else {
                    let disabled_list = if expected_enabled {
                        json!([])
                    } else {
                        json!(["codex"])
                    };
                    (
                        "200 OK",
                        json!({
                            "id": "codex",
                            "enabled": expected_enabled,
                            "disabled": disabled_list,
                        })
                        .to_string(),
                    )
                };
                let http_resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        for bad_id in [
            "",
            "   ",
            ".",
            "..",
            "../claude",
            "claude/sub",
            "claude?x=1",
            "claude#x",
        ] {
            assert!(
                matches!(
                    client.set_provider_enabled(bad_id, false).await,
                    Err(DeskError::InvalidConfig(_))
                ),
                "expected InvalidConfig for '{bad_id}'"
            );
        }

        assert!(matches!(
            client.set_provider_enabled("unknown", false).await,
            Err(DeskError::HttpStatus { status: 400, .. })
        ));

        let disabled_resp = client.set_provider_enabled("codex", false).await.unwrap();
        assert_eq!(disabled_resp["id"], "codex");
        assert_eq!(disabled_resp["enabled"], false);
        assert_eq!(disabled_resp["disabled"], json!(["codex"]));

        let enabled_resp = client.set_provider_enabled(" codex ", true).await.unwrap();
        assert_eq!(enabled_resp["id"], "codex");
        assert_eq!(enabled_resp["enabled"], true);
        assert_eq!(enabled_resp["disabled"], json!([]));

        server.await.unwrap();
    }

    #[tokio::test]
    async fn resumable_sessions_and_mcp_preview_roundtrip_contracts() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for idx in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                    .await
                    .unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp_body =
                    match idx {
                        0 => {
                            assert!(req.starts_with("GET /api/sessions/resumable HTTP/1.1"));
                            json!({
                                "sessions": [{
                                    "id": "sess-int-1",
                                    "projectId": "proj-1",
                                    "title": "중단된 작업",
                                    "role": "worker",
                                    "status": "interrupted",
                                    "provider": "agy",
                                    "accountId": "acct-agy-1",
                                    "updatedAt": "2026-11-29T00:00:00Z",
                                    "reason": "server_restart"
                                }]
                            })
                            .to_string()
                        }
                        1 => {
                            assert!(req.starts_with(
                                "POST /api/sessions/sess-int-1/resume-recovery HTTP/1.1"
                            ));
                            json!({
                                "ok": true,
                                "sessionId": "sess-int-1",
                                "alreadyQueued": false,
                                "turnId": "turn-rec-1"
                            })
                            .to_string()
                        }
                        _ => {
                            assert!(req.starts_with(
                                "GET /api/mcp/preview?projectId=proj-1&botId=bot-1 HTTP/1.1"
                            ));
                            json!({
                                "servers": [{
                                    "id": "mcp-gh",
                                    "name": "GitHub",
                                    "transport": "http",
                                    "status": "connect_on_send",
                                    "scope": "project"
                                }]
                            })
                            .to_string()
                        }
                    };
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                tokio::io::AsyncWriteExt::write_all(&mut stream, http_resp.as_bytes())
                    .await
                    .unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let resumable = client.list_resumable_sessions().await.unwrap();
        assert_eq!(resumable.len(), 1);
        assert_eq!(resumable[0].id, "sess-int-1");
        assert_eq!(resumable[0].account_id.as_deref(), Some("acct-agy-1"));

        let recovery = client.resume_session_recovery("sess-int-1").await.unwrap();
        assert!(recovery.ok);
        assert!(!recovery.already_queued);
        assert_eq!(recovery.turn_id.as_deref(), Some("turn-rec-1"));

        let preview = client
            .preview_mcp_servers(Some("proj-1"), Some("bot-1"))
            .await
            .unwrap();
        assert_eq!(preview.servers.len(), 1);
        assert_eq!(
            preview.servers[0].status,
            crate::mcp::McpPreviewStatus::ConnectOnSend
        );
        assert_eq!(preview.servers[0].status.label_ko(), "전송 시 연결");

        server.await.unwrap();
    }

    #[tokio::test]
    async fn refresh_provider_models_posts_empty_json_to_encoded_endpoint() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                .await
                .unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.starts_with("POST /api/providers/agy/refresh-models HTTP/1.1"));
            assert!(req.ends_with("{}"));
            let resp_body = json!({ "provider": "agy", "models": [] }).to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            tokio::io::AsyncWriteExt::write_all(&mut stream, http_resp.as_bytes())
                .await
                .unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        assert!(matches!(
            client.refresh_provider_models("../bad").await,
            Err(DeskError::InvalidConfig(_))
        ));
        let resp = client.refresh_provider_models(" agy ").await.unwrap();
        assert_eq!(resp["provider"], "agy");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn work_items_endpoints_fail_fast_when_work_items_array_missing_and_parse_seq() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for step in 0..4 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                    .await
                    .unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp_body = match step {
                    0 => {
                        assert!(req.starts_with("GET /api/sessions/s-wi/work-items HTTP/1.1"));
                        json!({ "sessionId": "s-wi" }).to_string()
                    }
                    1 => {
                        assert!(req.starts_with("GET /api/sessions/s-wi/work-items HTTP/1.1"));
                        json!({
                            "sessionId": "s-wi",
                            "workItems": [{
                                "id": "wi-1",
                                "sessionId": "s-wi",
                                "originTurnSeq": 1,
                                "title": "작업 확인",
                                "status": "open"
                            }],
                            "seq": 12
                        })
                        .to_string()
                    }
                    2 => {
                        assert!(
                            req.starts_with("PATCH /api/sessions/s-wi/work-items/wi-1 HTTP/1.1")
                        );
                        json!({ "sessionId": "s-wi", "workItems": "invalid" }).to_string()
                    }
                    _ => {
                        assert!(
                            req.starts_with("PATCH /api/sessions/s-wi/work-items/wi-1 HTTP/1.1")
                        );
                        json!({
                            "sessionId": "s-wi",
                            "workItems": [{
                                "id": "wi-1",
                                "sessionId": "s-wi",
                                "originTurnSeq": 1,
                                "title": "작업 확인",
                                "status": "verified_done",
                                "evidenceRef": "user_confirmed"
                            }],
                            "seq": 13
                        })
                        .to_string()
                    }
                };
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                tokio::io::AsyncWriteExt::write_all(&mut stream, http_resp.as_bytes())
                    .await
                    .unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let missing_err = client.get_session_work_items("s-wi").await.unwrap_err();
        assert!(matches!(missing_err, DeskError::Protocol(_)));

        let loaded = client.get_session_work_items("s-wi").await.unwrap();
        assert_eq!(loaded.work_items.len(), 1);
        assert_eq!(loaded.work_items[0].id, "wi-1");
        assert_eq!(loaded.seq, Some(12));

        let non_array_err = client
            .transition_session_work_item("s-wi", "wi-1", "verified_done", Some("user_confirmed"))
            .await
            .unwrap_err();
        assert!(matches!(non_array_err, DeskError::Protocol(_)));

        let transitioned = client
            .transition_session_work_item("s-wi", "wi-1", "verified_done", Some("user_confirmed"))
            .await
            .unwrap();
        assert_eq!(transitioned.work_items.len(), 1);
        assert_eq!(transitioned.work_items[0].status, "verified_done");
        assert_eq!(transitioned.seq, Some(13));

        server.await.unwrap();
    }
}
