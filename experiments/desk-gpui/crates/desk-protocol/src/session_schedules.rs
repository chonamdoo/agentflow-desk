use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::DeskClient;
use crate::error::DeskError;
use crate::types::{Capabilities, CapabilityId, is_capability_available};

pub const SESSION_SCHEDULES_SCHEMA: &str = "desk-session-schedules/1";

pub fn is_session_schedules_available(caps: Option<&Capabilities>) -> bool {
    is_capability_available(caps, CapabilityId::SessionsSchedules)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionScheduleAccess {
    #[serde(default)]
    pub can_manage: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionScheduleQuestion {
    #[serde(default)]
    pub field: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionScheduleDraft {
    pub id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub source_message_id: Option<String>,
    #[serde(default)]
    pub proposed_by: String,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub prompt_md: String,
    #[serde(default)]
    pub next_runs_ms: Vec<i64>,
    #[serde(default)]
    pub schedule: Option<Value>,
    #[serde(default)]
    pub questions: Vec<SessionScheduleQuestion>,
    #[serde(default)]
    pub autonomy: Option<String>,
    #[serde(default)]
    pub schedule_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionScheduleRun {
    pub id: String,
    #[serde(default)]
    pub schedule_id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub run_key: String,
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub slot_ms: Option<i64>,
    #[serde(default)]
    pub decision: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub missed_count: usize,
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub resumed_turn_id: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub error: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionScheduleItem {
    pub id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub pause_reason: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub prompt_md: String,
    #[serde(default)]
    pub schedule: Option<Value>,
    #[serde(default)]
    pub autonomy: String,
    #[serde(default)]
    pub next_runs_ms: Vec<i64>,
    #[serde(default)]
    pub last_run: Option<SessionScheduleRun>,
    #[serde(default)]
    pub active_run: Option<SessionScheduleRun>,
    #[serde(default)]
    pub allowed_actions: Vec<String>,
}

impl SessionScheduleItem {
    pub fn allows(&self, action: &str) -> bool {
        self.allowed_actions.iter().any(|item| item == action)
    }

    pub fn is_active(&self) -> bool {
        self.state == "active"
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionScheduleListResponse {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub schedules_revision: String,
    #[serde(default)]
    pub automations_enabled: bool,
    #[serde(default)]
    pub access: SessionScheduleAccess,
    #[serde(default)]
    pub drafts: Vec<SessionScheduleDraft>,
    #[serde(default)]
    pub schedules: Vec<SessionScheduleItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionScheduleDraftRequest {
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub prompt_md: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmSessionScheduleDraftRequest {
    pub request_id: String,
    pub expected_revision: String,
    pub confirmed_next_runs_ms: Vec<i64>,
    pub confirmed_autonomy: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionScheduleActionRequest {
    pub request_id: String,
    pub expected_revision: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionScheduleMutationResponse {
    #[serde(default)]
    pub idempotent_replay: bool,
    #[serde(default)]
    pub draft: Option<SessionScheduleDraft>,
    #[serde(default)]
    pub schedule: Option<SessionScheduleItem>,
    #[serde(default)]
    pub deleted_schedule_id: Option<String>,
    #[serde(default)]
    pub run: Option<SessionScheduleRun>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSchedulesRealtimeEvent {
    pub action: String,
    pub project_id: Option<String>,
    pub session_id: String,
    pub revision: String,
    pub at: String,
}

impl SessionSchedulesRealtimeEvent {
    pub fn parse_trusted(
        action: &str,
        project_id: Option<&str>,
        session_id: &str,
        revision: &str,
        at: &str,
    ) -> Option<Self> {
        let action = action.trim();
        let session_id = session_id.trim();
        if action.is_empty() || session_id.is_empty() {
            return None;
        }
        Some(Self {
            action: action.to_string(),
            project_id: project_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            session_id: session_id.to_string(),
            revision: revision.trim().to_string(),
            at: at.trim().to_string(),
        })
    }
}

fn encoded_segment(raw: &str, field: &str) -> Result<String, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(DeskError::InvalidConfig(format!("invalid {field}")));
    }
    Ok(trimmed.to_string())
}

impl DeskClient {
    pub async fn list_session_schedules(
        &self,
        session_id: &str,
    ) -> Result<SessionScheduleListResponse, DeskError> {
        let sid = encoded_segment(session_id, "sessionId")?;
        let path = format!("api/sessions/{sid}/schedules");
        self.get_json(&path).await
    }

    pub async fn create_session_schedule_draft(
        &self,
        session_id: &str,
        req: &CreateSessionScheduleDraftRequest,
    ) -> Result<SessionScheduleMutationResponse, DeskError> {
        let sid = encoded_segment(session_id, "sessionId")?;
        let path = format!("api/sessions/{sid}/schedule-drafts");
        self.send_json_path(Method::POST, &path, Some(req)).await
    }

    pub async fn confirm_session_schedule_draft(
        &self,
        session_id: &str,
        draft_id: &str,
        req: &ConfirmSessionScheduleDraftRequest,
    ) -> Result<SessionScheduleMutationResponse, DeskError> {
        let sid = encoded_segment(session_id, "sessionId")?;
        let did = encoded_segment(draft_id, "draftId")?;
        let path = format!("api/sessions/{sid}/schedule-drafts/{did}/confirm");
        self.send_json_path(Method::POST, &path, Some(req)).await
    }

    pub async fn cancel_session_schedule_draft(
        &self,
        session_id: &str,
        draft_id: &str,
        req: &SessionScheduleActionRequest,
    ) -> Result<SessionScheduleMutationResponse, DeskError> {
        let sid = encoded_segment(session_id, "sessionId")?;
        let did = encoded_segment(draft_id, "draftId")?;
        let path = format!("api/sessions/{sid}/schedule-drafts/{did}");
        self.send_json_path(Method::DELETE, &path, Some(req)).await
    }

    pub async fn pause_session_schedule(
        &self,
        session_id: &str,
        schedule_id: &str,
        req: &SessionScheduleActionRequest,
    ) -> Result<SessionScheduleMutationResponse, DeskError> {
        let sid = encoded_segment(session_id, "sessionId")?;
        let scid = encoded_segment(schedule_id, "scheduleId")?;
        let path = format!("api/sessions/{sid}/schedules/{scid}/pause");
        self.send_json_path(Method::POST, &path, Some(req)).await
    }

    pub async fn resume_session_schedule(
        &self,
        session_id: &str,
        schedule_id: &str,
        req: &SessionScheduleActionRequest,
    ) -> Result<SessionScheduleMutationResponse, DeskError> {
        let sid = encoded_segment(session_id, "sessionId")?;
        let scid = encoded_segment(schedule_id, "scheduleId")?;
        let path = format!("api/sessions/{sid}/schedules/{scid}/resume");
        self.send_json_path(Method::POST, &path, Some(req)).await
    }

    pub async fn run_session_schedule_now(
        &self,
        session_id: &str,
        schedule_id: &str,
        req: &SessionScheduleActionRequest,
    ) -> Result<SessionScheduleMutationResponse, DeskError> {
        let sid = encoded_segment(session_id, "sessionId")?;
        let scid = encoded_segment(schedule_id, "scheduleId")?;
        let path = format!("api/sessions/{sid}/schedules/{scid}/run");
        self.send_json_path(Method::POST, &path, Some(req)).await
    }

    pub async fn delete_session_schedule(
        &self,
        session_id: &str,
        schedule_id: &str,
        req: &SessionScheduleActionRequest,
    ) -> Result<SessionScheduleMutationResponse, DeskError> {
        let sid = encoded_segment(session_id, "sessionId")?;
        let scid = encoded_segment(schedule_id, "scheduleId")?;
        let path = format!("api/sessions/{sid}/schedules/{scid}");
        self.send_json_path(Method::DELETE, &path, Some(req)).await
    }
}
