use reqwest::Method;
use serde::Deserialize;
use serde_json::Value;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolApprovalStatus {
    Pending,
    Approved,
    Denied,
    Expired,
    Consumed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionToolApproval {
    pub approval_id: String,
    pub session_id: String,
    pub request_id: String,
    pub tool_name: String,
    #[serde(default)]
    pub tool_input: Value,
    #[serde(default)]
    pub risk_level: String,
    pub action_hash: String,
    pub status: ToolApprovalStatus,
    #[serde(default)]
    pub decision_reason: Option<String>,
    #[serde(default)]
    pub execution_cwd: Option<String>,
}

#[derive(Deserialize)]
struct ListedApprovals {
    approvals: Vec<SessionToolApproval>,
}

#[derive(Deserialize)]
struct DecidedApproval {
    approval: SessionToolApproval,
}

impl DeskClient {
    pub async fn list_session_tool_approvals(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionToolApproval>, DeskError> {
        let url = self.session_url(session_id, "tool-approvals")?;
        let listed: ListedApprovals = self.get_url_json(url).await?;
        Ok(listed.approvals)
    }

    pub async fn decide_session_tool_approval(
        &self,
        approval: &SessionToolApproval,
        approve: bool,
    ) -> Result<SessionToolApproval, DeskError> {
        if approval.approval_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "approval_id must not be empty".to_string(),
            ));
        }
        let mut url = self.session_url(&approval.session_id, "tool-approvals")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(&approval.approval_id)
            .push("decision");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({
                "decision": if approve { "approve" } else { "deny" },
                "actionHash": approval.action_hash,
            }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let decided: DecidedApproval = decode_json_response(response).await?;
        if decided.approval.approval_id != approval.approval_id {
            return Err(DeskError::Protocol(
                "tool approval decision answered a different request".to_string(),
            ));
        }
        Ok(decided.approval)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::realtime::{RawEventEnvelope, RealtimeNotice, classify_realtime_event_notices};

    #[test]
    fn a_server_record_from_an_unknown_provider_is_read() {
        let listed: ListedApprovals = serde_json::from_value(json!({
            "approvals": [{
                "approvalId": "approval-1",
                "sessionId": "session-1",
                "turnId": "turn-1",
                "provider": "never-seen-local",
                "requestId": "req-1",
                "toolName": "local_tool",
                "toolInput": { "command": "make check" },
                "riskLevel": "medium",
                "mobileApprovable": true,
                "actionHash": "a".repeat(64),
                "status": "pending",
                "decision": null,
                "decisionReason": null,
                "decidedBy": null,
                "createdAt": "2026-12-23T10:00:00+00:00",
                "expiresAt": "2026-12-23T10:02:00+00:00",
                "decidedAt": null,
                "consumedAt": null
            }],
            "items": []
        }))
        .expect("list");
        assert_eq!(listed.approvals.len(), 1);
        assert_eq!(listed.approvals[0].status, ToolApprovalStatus::Pending);
        assert_eq!(listed.approvals[0].tool_input["command"], "make check");
    }

    #[test]
    fn a_new_status_is_not_mistaken_for_pending() {
        let status: ToolApprovalStatus = serde_json::from_value(json!("on_hold")).expect("status");
        assert_eq!(status, ToolApprovalStatus::Unknown);
    }

    #[test]
    fn both_approval_events_name_the_conversation() {
        for event_type in [
            "session.tool_approval.requested",
            "session.tool_approval.resolved",
        ] {
            let event = RawEventEnvelope {
                seq: 1,
                session_id: None,
                event_type: event_type.to_string(),
                payload: json!({ "sessionId": "session-1", "approvalId": "approval-1" }),
                ts: String::new(),
            };
            assert!(matches!(
                classify_realtime_event_notices(&event).as_slice(),
                [RealtimeNotice::ToolApprovalsChanged { session_id }] if session_id == "session-1"
            ));
        }
    }
}
