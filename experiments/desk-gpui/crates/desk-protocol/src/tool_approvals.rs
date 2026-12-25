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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionToolApprovalRecord {
    pub approval_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub provider: String,
    pub request_id: String,
    pub tool_name: String,
    #[serde(default)]
    pub tool_input: Value,
    pub risk_level: ToolApprovalRiskLevel,
    pub mobile_approvable: bool,
    pub action_hash: String,
    pub status: String,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub decision_reason: Option<String>,
    #[serde(default)]
    pub decided_by: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    #[serde(default)]
    pub decided_at: Option<String>,
    #[serde(default)]
    pub consumed_at: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub execution_cwd: Option<String>,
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
        let mut url = self.config().http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".into()))?
            .push(sid)
            .push("tool-approvals");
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
        let mut url = self.config().http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".into()))?
            .push(sid)
            .push("tool-approvals")
            .push(aid)
            .push("decision");
        let reason = reason.map(str::trim).filter(|s| !s.is_empty());
        let body = ToolApprovalDecisionRequest {
            decision,
            action_hash,
            reason,
        };
        let res: ToolApprovalDecisionResponse = self.post_url_json(url, &body).await?;
        Ok(res.approval)
    }
}
