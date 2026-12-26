use serde::{Deserialize, Serialize};

pub const WORK_ITEM_STATUS_OPEN: &str = "open";
pub const WORK_ITEM_STATUS_IN_PROGRESS: &str = "in_progress";
pub const WORK_ITEM_STATUS_BLOCKED: &str = "blocked";
pub const WORK_ITEM_STATUS_VERIFIED_DONE: &str = "verified_done";
pub const WORK_ITEM_STATUS_DROPPED_BY_USER: &str = "dropped_by_user";

fn default_work_item_revision() -> i64 {
    1
}

pub fn is_terminal_work_item_status(status: &str) -> bool {
    matches!(
        status,
        WORK_ITEM_STATUS_VERIFIED_DONE | WORK_ITEM_STATUS_DROPPED_BY_USER
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItemDoneReport {
    pub evidence: String,
    pub reported_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkItemRecord {
    pub id: String,
    pub session_id: String,
    pub project_id: Option<String>,
    pub origin_turn_seq: i64,
    pub title: String,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub verbatim_constraint: Option<String>,
    pub status: String,
    pub evidence_ref: Option<String>,
    #[serde(default)]
    pub done_report: Option<SessionWorkItemDoneReport>,
    #[serde(default = "default_work_item_revision")]
    pub revision: i64,
    pub created_at: String,
    pub updated_at: String,
}

impl SessionWorkItemRecord {
    pub fn is_open_for_reinjection(&self) -> bool {
        matches!(
            self.status.as_str(),
            WORK_ITEM_STATUS_OPEN | WORK_ITEM_STATUS_IN_PROGRESS | WORK_ITEM_STATUS_BLOCKED
        )
    }

    pub fn is_terminal(&self) -> bool {
        is_terminal_work_item_status(&self.status)
    }
}
