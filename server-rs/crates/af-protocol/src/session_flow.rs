use serde::{Deserialize, Serialize};

pub const MAX_SESSION_FLOW_STEPS: usize = 32;
pub const MAX_SESSION_FLOW_STEP_ID_LEN: usize = 64;
pub const MAX_SESSION_FLOW_STEP_LABEL_LEN: usize = 120;
pub const MAX_SESSION_FLOW_OWNER_NAME_LEN: usize = 64;
pub const MAX_SESSION_FLOW_PROVIDER_ID_LEN: usize = 64;
pub const SESSION_FLOW_EVENT_UPDATED: &str = "session.flow.updated";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionFlowStepStatus {
    Done,
    Active,
    WaitingHuman,
    Failed,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionFlowOwnerKind {
    Provider,
    Human,
    Bot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionFlowStep {
    pub id: String,
    pub label: String,
    pub status: SessionFlowStepStatus,
    pub owner_kind: SessionFlowOwnerKind,
    pub owner_name: String,
    #[serde(default)]
    pub provider_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFlowResponse {
    pub session_id: String,
    pub editable: bool,
    pub steps: Vec<SessionFlowStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchSessionFlowRequest {
    pub steps: Vec<SessionFlowStep>,
}
