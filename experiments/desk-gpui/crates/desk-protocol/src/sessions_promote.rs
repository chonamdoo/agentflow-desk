use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bots::percent_encode_path_segment;
use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PromoteSessionTarget {
    Note,
    Prd,
    Project,
}

impl PromoteSessionTarget {
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Prd => "prd",
            Self::Project => "project",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromoteSessionRequest {
    pub target: PromoteSessionTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
}

impl PromoteSessionRequest {
    pub fn for_target(target: PromoteSessionTarget) -> Self {
        Self {
            target,
            filename: None,
            title: None,
            path: None,
            project_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "lowercase")]
pub enum PromoteSessionResponse {
    Note {
        path: String,
        #[serde(rename = "fileName")]
        file_name: String,
        #[serde(default)]
        markdown: String,
    },
    Prd {
        path: String,
        #[serde(rename = "fileName")]
        file_name: String,
        #[serde(default)]
        markdown: String,
    },
    Project {
        #[serde(default)]
        action: String,
        #[serde(default, rename = "projectId")]
        project_id: Option<String>,
        #[serde(default, rename = "projectPath")]
        project_path: Option<String>,
        #[serde(default)]
        title: String,
        #[serde(default, rename = "prdMarkdown")]
        prd_markdown: String,
        #[serde(default, rename = "prdPath")]
        prd_path: String,
        #[serde(default, rename = "afStartDraft")]
        af_start_draft: Option<Value>,
    },
}

impl PromoteSessionResponse {
    pub fn saved_path(&self) -> &str {
        match self {
            Self::Note { path, .. } | Self::Prd { path, .. } => path.as_str(),
            Self::Project { prd_path, .. } => prd_path.as_str(),
        }
    }

    pub fn saved_name(&self) -> &str {
        match self {
            Self::Note { file_name, .. } | Self::Prd { file_name, .. } => file_name.as_str(),
            Self::Project {
                title, prd_path, ..
            } => {
                if title.trim().is_empty() {
                    prd_path.rsplit('/').next().unwrap_or(prd_path.as_str())
                } else {
                    title.as_str()
                }
            }
        }
    }
}

impl DeskClient {
    pub async fn promote_session(
        &self,
        session_id: &str,
        req: &PromoteSessionRequest,
    ) -> Result<PromoteSessionResponse, DeskError> {
        let trimmed = session_id.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty or relative".to_string(),
            ));
        }
        let encoded = percent_encode_path_segment(trimmed);
        let url = self
            .config()
            .http_url(&format!("api/sessions/{encoded}/promote"))?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_promote_note_prd_and_project_responses() {
        let note: PromoteSessionResponse = serde_json::from_value(json!({
            "target": "note",
            "path": "/tmp/notes/a.md",
            "fileName": "a.md",
            "markdown": "# A"
        }))
        .expect("note");
        assert_eq!(note.saved_name(), "a.md");
        assert_eq!(note.saved_path(), "/tmp/notes/a.md");

        let prd: PromoteSessionResponse = serde_json::from_value(json!({
            "target": "prd",
            "path": "/tmp/prds/b.md",
            "fileName": "b.md",
            "markdown": "# B"
        }))
        .expect("prd");
        assert_eq!(prd.saved_name(), "b.md");
        assert_eq!(prd.saved_path(), "/tmp/prds/b.md");

        let project: PromoteSessionResponse = serde_json::from_value(json!({
            "target": "project",
            "action": "draft_card",
            "projectId": null,
            "projectPath": null,
            "title": "New App",
            "prdMarkdown": "# PRD",
            "prdPath": "/tmp/prds/new-app.md",
            "afStartDraft": { "projectId": null, "title": "New App", "brief": "# PRD" }
        }))
        .expect("project");
        assert_eq!(project.saved_name(), "New App");
        assert_eq!(project.saved_path(), "/tmp/prds/new-app.md");
    }

    #[test]
    fn serializes_promote_request_omitting_empty_optionals() {
        let req = PromoteSessionRequest::for_target(PromoteSessionTarget::Prd);
        assert_eq!(
            serde_json::to_value(req).unwrap(),
            json!({ "target": "prd" })
        );
    }
}
