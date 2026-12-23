use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bots::{null_as_default, percent_encode_path_segment};
use crate::client::DeskClient;
use crate::error::DeskError;

const COMMAND_KEYS: &[&str] = &["command", "cmd", "script", "shell_command"];
const PATH_KEYS: &[&str] = &[
    "file_path",
    "filepath",
    "path",
    "target_file",
    "target_path",
    "paths",
];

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolApprovalDecision {
    Approve,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolApproval {
    pub approval_id: String,
    pub session_id: String,
    #[serde(default)]
    pub execution_cwd: Option<String>,
    pub turn_id: String,
    pub provider: String,
    pub request_id: String,
    pub tool_name: String,
    #[serde(default)]
    pub tool_input: Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub risk_level: String,
    pub action_hash: String,
    pub status: ToolApprovalStatus,
    #[serde(default)]
    pub decision_reason: Option<String>,
    pub created_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolInputPart {
    Command,
    Path,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolInputLine {
    pub part: ToolInputPart,
    pub key: String,
    pub text: String,
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) if items.iter().all(Value::is_string) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}

fn input_part(key: &str) -> ToolInputPart {
    if COMMAND_KEYS.contains(&key) {
        ToolInputPart::Command
    } else if PATH_KEYS.contains(&key) {
        ToolInputPart::Path
    } else {
        ToolInputPart::Other
    }
}

impl ToolApproval {
    pub fn is_pending(&self) -> bool {
        self.status == ToolApprovalStatus::Pending
    }

    pub fn input_lines(&self) -> Vec<ToolInputLine> {
        let Value::Object(fields) = &self.tool_input else {
            return if self.tool_input.is_null() {
                Vec::new()
            } else {
                vec![ToolInputLine {
                    part: ToolInputPart::Other,
                    key: String::new(),
                    text: value_text(&self.tool_input),
                }]
            };
        };
        let mut lines: Vec<ToolInputLine> = fields
            .iter()
            .map(|(key, value)| ToolInputLine {
                part: input_part(key),
                key: key.clone(),
                text: value_text(value),
            })
            .collect();
        lines.sort_by_key(|line| match line.part {
            ToolInputPart::Command => 0,
            ToolInputPart::Path => 1,
            ToolInputPart::Other => 2,
        });
        lines
    }
}

#[derive(Deserialize)]
struct ApprovalsEnvelope {
    approvals: Vec<ToolApproval>,
}

#[derive(Deserialize)]
struct ApprovalEnvelope {
    approval: ToolApproval,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DecisionBody<'a> {
    decision: ToolApprovalDecision,
    action_hash: &'a str,
}

fn segment(raw: &str, label: &str) -> Result<String, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || matches!(trimmed, "." | "..") {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must be a non-empty path segment"
        )));
    }
    Ok(percent_encode_path_segment(trimmed))
}

impl DeskClient {
    pub async fn list_session_tool_approvals(
        &self,
        session_id: &str,
    ) -> Result<Vec<ToolApproval>, DeskError> {
        let session = segment(session_id, "session_id")?;
        let listed: ApprovalsEnvelope = self
            .get_json(&format!("api/sessions/{session}/tool-approvals"))
            .await?;
        Ok(listed.approvals)
    }

    pub async fn decide_session_tool_approval(
        &self,
        approval: &ToolApproval,
        decision: ToolApprovalDecision,
    ) -> Result<ToolApproval, DeskError> {
        let session = segment(&approval.session_id, "session_id")?;
        let id = segment(&approval.approval_id, "approval_id")?;
        let url = self.config().http_url(&format!(
            "api/sessions/{session}/tool-approvals/{id}/decision"
        ))?;
        let body = DecisionBody {
            decision,
            action_hash: &approval.action_hash,
        };
        let decided: ApprovalEnvelope = self.bots_send_json(Method::POST, url, Some(&body)).await?;
        Ok(decided.approval)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn record(extra: Value) -> Value {
        let mut base = json!({
            "approvalId": "tapp-1",
            "sessionId": "sess-1",
            "projectId": "proj-1",
            "executionCwd": "/work/desk",
            "turnId": "turn-1",
            "provider": "provider-not-registered",
            "requestId": "req-1",
            "toolName": "Bash",
            "toolInput": { "description": "list", "command": "ls -la" },
            "riskLevel": "high",
            "mobileApprovable": false,
            "actionHash": "a".repeat(64),
            "status": "pending",
            "decision": null,
            "decisionReason": null,
            "decidedBy": null,
            "createdAt": "2026-12-23T00:00:00+00:00",
            "expiresAt": "2026-12-23T00:02:00+00:00",
            "decidedAt": null,
            "consumedAt": null
        });
        let (Value::Object(target), Value::Object(changes)) = (&mut base, extra) else {
            panic!("records are objects");
        };
        target.extend(changes);
        base
    }

    fn parse(extra: Value) -> ToolApproval {
        serde_json::from_value(record(extra)).expect("tool approval")
    }

    #[test]
    fn a_status_the_app_does_not_know_is_kept_and_is_not_pending() {
        assert!(parse(json!({})).is_pending());
        let unknown = parse(json!({ "status": "parked", "riskLevel": "extreme" }));
        assert_eq!(unknown.status, ToolApprovalStatus::Unknown);
        assert_eq!(unknown.risk_level, "extreme");
        assert!(!unknown.is_pending());
    }

    #[test]
    fn every_input_field_is_listed_with_command_and_path_first() {
        let listed = parse(json!({ "toolInput": {
            "description": "why",
            "file_path": "/work/desk/a.rs",
            "command": "cat a.rs",
            "edits": [{ "old_string": "a", "new_string": "b" }],
        } }))
        .input_lines();
        let keys: Vec<_> = listed.iter().map(|line| line.key.as_str()).collect();
        assert_eq!(keys, ["command", "file_path", "description", "edits"]);
        assert_eq!(listed[0].text, "cat a.rs");
        assert!(listed[3].text.contains("\"new_string\": \"b\""));

        let paths = parse(json!({ "toolInput": { "paths": ["/a", "/b"] } })).input_lines();
        assert_eq!(paths[0].text, "/a\n/b");
        let bare = parse(json!({ "toolInput": "raw words" })).input_lines();
        assert_eq!(bare[0].text, "raw words");
        assert!(parse(json!({ "toolInput": null })).input_lines().is_empty());
    }

    #[test]
    fn a_decision_carries_the_hash_the_server_checks() {
        let approval = parse(json!({}));
        let body = serde_json::to_value(DecisionBody {
            decision: ToolApprovalDecision::Deny,
            action_hash: &approval.action_hash,
        })
        .expect("body");
        assert_eq!(
            body,
            json!({ "decision": "deny", "actionHash": "a".repeat(64) })
        );
    }

    #[test]
    fn an_id_cannot_leave_its_path_segment() {
        assert!(segment(" ", "session_id").is_err());
        assert!(segment("..", "session_id").is_err());
        assert!(
            !segment("a/b?c", "session_id")
                .expect("encoded")
                .contains('/')
        );
    }
}
