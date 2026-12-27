use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::af_ops::AfAttachRetryRequest;

pub const AF_INBOX_READ_ONLY_CODE: &str = "af_inbox_read_only";

/// Classification of an [`InboxItem`] (`@codeden/contracts` `InboxItemKind`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboxItemKind {
    Question,
    Approval,
    PrReview,
    RunFailed,
    Triage,
    AutomationResult,
    Message,
    Conflict,
    CleanupFailed,
    SpecApproval,
    SpotCheck,
    SetupChange,
    AttachFailed,
    AttachStalled,
    Other(String),
}

impl InboxItemKind {
    /// Canonical wire string for this inbox item kind.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Question => "question",
            Self::Approval => "approval",
            Self::PrReview => "pr_review",
            Self::RunFailed => "run_failed",
            Self::Triage => "triage",
            Self::AutomationResult => "automation_result",
            Self::Message => "message",
            Self::Conflict => "conflict",
            Self::CleanupFailed => "cleanup_failed",
            Self::SpecApproval => "spec_approval",
            Self::SpotCheck => "spot_check",
            Self::SetupChange => "setup_change",
            Self::AttachFailed => "attach_failed",
            Self::AttachStalled => "attach_stalled",
            Self::Other(raw) => raw.as_str(),
        }
    }
}

impl fmt::Display for InboxItemKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for InboxItemKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for InboxItemKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Ok(match raw.as_str() {
            "question" => Self::Question,
            "approval" => Self::Approval,
            "pr_review" => Self::PrReview,
            "run_failed" => Self::RunFailed,
            "triage" => Self::Triage,
            "automation_result" => Self::AutomationResult,
            "message" => Self::Message,
            "conflict" => Self::Conflict,
            "cleanup_failed" => Self::CleanupFailed,
            "spec_approval" => Self::SpecApproval,
            "spot_check" => Self::SpotCheck,
            "setup_change" => Self::SetupChange,
            "attach_failed" => Self::AttachFailed,
            "attach_stalled" => Self::AttachStalled,
            _ => Self::Other(raw),
        })
    }
}

/// Lifecycle status of an [`InboxItem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxItemStatus {
    Open,
    Resolved,
    Dismissed,
    #[serde(other)]
    Unknown,
}

/// Priority level of an [`InboxItem`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxPriority {
    Low,
    #[default]
    Normal,
    High,
    #[serde(other)]
    Unknown,
}

/// Notification category of an [`InboxItem`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxNotify {
    #[default]
    NeedsYou,
    Failure,
    Factory,
    Automation,
    #[serde(other)]
    Unknown,
}

/// Inbox item mirrored from `Snapshot.inbox`, `GET /api/inbox`, and WS `inbox` frames.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxItem {
    pub id: String,
    pub kind: InboxItemKind,
    pub status: InboxItemStatus,
    #[serde(default)]
    pub priority: InboxPriority,
    #[serde(default)]
    pub notify: InboxNotify,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub item_id: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub issue: Option<Value>,
    #[serde(default)]
    pub pr: Option<Value>,
    #[serde(default)]
    pub automation_run_id: Option<String>,
    #[serde(default)]
    pub attempts: Option<u64>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub resolved_at: Option<String>,
    #[serde(default)]
    pub resolution: Option<Value>,
    #[serde(default)]
    pub questions: Vec<crate::session_question::UserQuestionPrompt>,
}

impl InboxItem {
    /// Returns `true` for server-computed `af:` items governed by `af` verbs (read-only in Desk).
    pub fn is_af_managed(&self) -> bool {
        self.id.starts_with("af:")
    }

    pub fn factory_inbox_kind(&self) -> Option<&str> {
        self.resolution
            .as_ref()?
            .get("factoryInboxKind")?
            .get("kind")?
            .as_str()
    }

    pub fn is_factory_paused_notice(&self) -> bool {
        self.kind == InboxItemKind::Message && self.factory_inbox_kind() == Some("loop_paused")
    }

    pub fn attach_retry_target(&self) -> Option<AfAttachRetryRequest> {
        if !self.is_af_managed() {
            return None;
        }
        if !matches!(
            self.kind,
            InboxItemKind::AttachStalled | InboxItemKind::AttachFailed
        ) {
            return None;
        }
        let af_obj = self.resolution.as_ref()?.get("af")?.as_object()?;
        let project = af_obj
            .get("project")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let card = af_obj
            .get("cardKey")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        Some(AfAttachRetryRequest {
            project: project.to_string(),
            card: card.to_string(),
        })
    }
}

/// Approval decision sent inside [`RuntimeResponse::Approval`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    AllowOnce,
    AllowSession,
    Deny,
}

/// Actor who decided an approval request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecider {
    User,
    Policy,
    Pm,
}

/// Payload for `POST /api/sessions/:id/respond` (`@codeden/contracts` `RuntimeResponse`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RuntimeResponse {
    Approval {
        decision: ApprovalDecision,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, rename = "decidedBy", skip_serializing_if = "Option::is_none")]
        decided_by: Option<ApprovalDecider>,
    },
    Answer {
        answers: BTreeMap<String, Vec<String>>,
    },
    Cancel,
}

/// Response from `POST /api/inbox/dismiss`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DismissInboxResponse {
    pub updated: u64,
    #[serde(default)]
    pub ids: Vec<String>,
    #[serde(default)]
    pub kept: u64,
    #[serde(default)]
    pub skipped_af_ids: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sample_inbox_item(kind: &str, resolution: Option<Value>) -> InboxItem {
        serde_json::from_value(json!({
            "id": "factory:p1:item-1",
            "kind": kind,
            "status": "open",
            "title": "병합 뒤 CI 실패",
            "resolution": resolution,
        }))
        .expect("deserialize inbox item")
    }

    #[test]
    fn detects_only_factory_loop_paused_messages() {
        let paused = sample_inbox_item(
            "message",
            Some(json!({
                "factoryInboxKind": { "kind": "loop_paused", "reason": "regression" }
            })),
        );
        assert!(paused.is_factory_paused_notice());

        let worker_notice = sample_inbox_item(
            "message",
            Some(json!({
                "factoryInboxKind": { "kind": "worker_notice" }
            })),
        );
        assert!(!worker_notice.is_factory_paused_notice());

        let plain_message = sample_inbox_item("message", None);
        assert!(!plain_message.is_factory_paused_notice());

        let padded_kind = sample_inbox_item(
            "message",
            Some(json!({
                "factoryInboxKind": { "kind": " loop_paused ", "reason": "regression" }
            })),
        );
        assert!(!padded_kind.is_factory_paused_notice());

        let pr_review = sample_inbox_item(
            "pr_review",
            Some(json!({
                "factoryInboxKind": { "kind": "loop_paused", "reason": "regression" }
            })),
        );
        assert!(!pr_review.is_factory_paused_notice());
    }
}
