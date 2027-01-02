use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::DeskClient;
use crate::error::DeskError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolApprovalRiskLevel {
    Low,
    Medium,
    High,
    Critical,
    #[serde(other)]
    Unknown,
}

impl ToolApprovalRiskLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
            Self::Unknown => "unknown",
        }
    }

    pub const fn label_ko(self) -> &'static str {
        match self {
            Self::Low => "낮음",
            Self::Medium => "보통",
            Self::High => "높음",
            Self::Critical => "매우 높음",
            Self::Unknown => "확인 필요",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionToolApprovalRecord {
    pub approval_id: String,
    pub session_id: String,
    #[serde(default)]
    pub turn_id: String,
    #[serde(default)]
    pub provider: String,
    pub request_id: String,
    pub tool_name: String,
    #[serde(default)]
    pub tool_input: Value,
    #[serde(default = "unknown_risk_level")]
    pub risk_level: ToolApprovalRiskLevel,
    #[serde(default)]
    pub mobile_approvable: bool,
    pub action_hash: String,
    pub status: ToolApprovalStatus,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub decision_reason: Option<String>,
    #[serde(default)]
    pub decided_by: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub expires_at: String,
    #[serde(default)]
    pub decided_at: Option<String>,
    #[serde(default)]
    pub consumed_at: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub execution_cwd: Option<String>,
    #[serde(default)]
    pub notice: Option<String>,
    #[serde(default)]
    pub security_warning: Option<String>,
}

pub const DEFAULT_SECURITY_WARNING_FALLBACK: &str = "Security warning reported by provider";

impl SessionToolApprovalRecord {
    pub fn security_warning_text(&self) -> Option<&str> {
        self.security_warning.as_deref().map(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                DEFAULT_SECURITY_WARNING_FALLBACK
            } else {
                trimmed
            }
        })
    }

    pub fn has_security_warning(&self) -> bool {
        self.security_warning.is_some()
    }

    pub fn allows_auto_approval(&self) -> bool {
        !self.has_security_warning()
    }
}

const fn unknown_risk_level() -> ToolApprovalRiskLevel {
    ToolApprovalRiskLevel::Unknown
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolApprovalsListResponse {
    #[serde(default)]
    pub approvals: Vec<SessionToolApprovalRecord>,
    #[serde(default)]
    pub items: Vec<SessionToolApprovalRecord>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolApprovalDecisionRequest<'a> {
    pub decision: &'a str,
    pub action_hash: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'a str>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolApprovalDecisionResponse {
    pub approval: SessionToolApprovalRecord,
}

fn validate_path_token<'a>(raw: &'a str, label: &str) -> Result<&'a str, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains(['/', '\\', '?', '#'])
        || trimmed != raw
    {
        return Err(DeskError::InvalidConfig(format!("invalid {label}")));
    }
    Ok(trimmed)
}

impl DeskClient {
    pub async fn list_tool_approvals(
        &self,
        session_id: Option<&str>,
        status: Option<&str>,
    ) -> Result<Vec<SessionToolApprovalRecord>, DeskError> {
        let mut url: Url = self.config().http_url("api/tool-approvals")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("sessionId", sid);
            }
            if let Some(st) = status.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("status", st);
            }
        }
        let res: ToolApprovalsListResponse = self.get_url_json(url).await?;
        Ok(if !res.approvals.is_empty() {
            res.approvals
        } else {
            res.items
        })
    }

    pub async fn list_session_tool_approvals(
        &self,
        session_id: &str,
        status: Option<&str>,
    ) -> Result<Vec<SessionToolApprovalRecord>, DeskError> {
        let sid = validate_path_token(session_id, "session_id")?;
        let mut url = self.session_url(sid, "tool-approvals")?;
        if let Some(st) = status.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("status", st);
        }
        let res: ToolApprovalsListResponse = self.get_url_json(url).await?;
        Ok(if !res.approvals.is_empty() {
            res.approvals
        } else {
            res.items
        })
    }

    pub async fn decide_session_tool_approval(
        &self,
        session_id: &str,
        approval_id: &str,
        decision: &str,
        action_hash: &str,
        reason: Option<&str>,
    ) -> Result<SessionToolApprovalRecord, DeskError> {
        let sid = validate_path_token(session_id, "session_id")?;
        let aid = validate_path_token(approval_id, "approval_id")?;
        let decision = decision.trim();
        let action_hash = action_hash.trim();
        if !matches!(decision, "approve" | "deny") {
            return Err(DeskError::InvalidConfig(
                "invalid tool approval decision".into(),
            ));
        }
        if action_hash.is_empty() {
            return Err(DeskError::InvalidConfig("empty action_hash".into()));
        }
        let mut url = self.session_url(sid, "tool-approvals")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".into()))?
            .push(aid)
            .push("decision");
        let reason = reason.map(str::trim).filter(|s| !s.is_empty());
        let body = ToolApprovalDecisionRequest {
            decision,
            action_hash,
            reason,
        };
        let res: ToolApprovalDecisionResponse = self.post_url_json(url, &body).await?;
        if res.approval.approval_id != aid {
            return Err(DeskError::Protocol(
                "tool approval decision answered a different request".into(),
            ));
        }
        Ok(res.approval)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::realtime::{RealtimeNotice, classify_realtime_event_notices};
    use crate::types::RawEventEnvelope;

    #[test]
    fn a_server_record_from_an_unknown_provider_is_read() {
        let listed: ToolApprovalsListResponse = serde_json::from_value(json!({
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
                "consumedAt": null,
                "securityWarning": "Untrusted command parameter detected"
            }],
            "items": []
        }))
        .expect("list");
        assert_eq!(listed.approvals.len(), 1);
        assert_eq!(listed.approvals[0].status, ToolApprovalStatus::Pending);
        assert_eq!(
            listed.approvals[0].risk_level,
            ToolApprovalRiskLevel::Medium
        );
        assert_eq!(listed.approvals[0].tool_input["command"], "make check");
        assert_eq!(
            listed.approvals[0].security_warning_text(),
            Some("Untrusted command parameter detected")
        );
        assert!(!listed.approvals[0].allows_auto_approval());
        let mut blank_warn = listed.approvals[0].clone();
        blank_warn.security_warning = Some("   ".to_string());
        assert_eq!(
            blank_warn.security_warning_text(),
            Some(DEFAULT_SECURITY_WARNING_FALLBACK)
        );
        assert!(!blank_warn.allows_auto_approval());
    }

    #[test]
    fn a_new_status_or_risk_level_is_not_mistaken_for_pending() {
        let status: ToolApprovalStatus = serde_json::from_value(json!("on_hold")).expect("status");
        assert_eq!(status, ToolApprovalStatus::Unknown);
        let risk: ToolApprovalRiskLevel =
            serde_json::from_value(json!("extreme")).expect("risk level");
        assert_eq!(risk, ToolApprovalRiskLevel::Unknown);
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
                [RealtimeNotice::SessionToolApprovalUpdated { session_id, approval_id, .. }]
                    if session_id == "session-1" && approval_id.as_deref() == Some("approval-1")
            ));
        }
    }

    #[test]
    fn queue_events_name_the_conversation() {
        for event_type in [
            "session.queue.added",
            "session.queue.updated",
            "session.queue.sent_now",
            "session.queue.deleted",
            "message.queued",
            "message.dequeued",
            "message.edited",
        ] {
            let event = RawEventEnvelope {
                seq: 2,
                session_id: None,
                event_type: event_type.to_string(),
                payload: json!({ "sessionId": "session-2", "messageId": "msg-1" }),
                ts: String::new(),
            };
            assert!(matches!(
                classify_realtime_event_notices(&event).as_slice(),
                [RealtimeNotice::SessionQueueUpdated { session_id, message_id, .. }]
                    if session_id == "session-2" && message_id.as_deref() == Some("msg-1")
            ));
        }
    }
}
