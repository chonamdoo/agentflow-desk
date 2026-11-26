use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::types::Session;

/// Request parameters for `POST /api/sessions`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartSessionRequest {
    pub project_id: Option<String>,
    pub provider: Option<String>,
    pub account_id: Option<String>,
    pub purpose: Option<String>,
    pub title: Option<String>,
    pub text: Option<String>,
    pub create_worktree: Option<bool>,
}

#[derive(Serialize)]
struct StartSessionInput<'a> {
    text: &'a str,
    attachments: [(); 0],
}

#[derive(Serialize)]
struct StartSessionWorkspace {
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartSessionWire<'a> {
    project_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    purpose: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input: Option<StartSessionInput<'a>>,
    workspace: StartSessionWorkspace,
}

impl Serialize for StartSessionRequest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let project_id = self
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let provider = self
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let account_id = self
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let purpose = self
            .purpose
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let title = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let input = self
            .text
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|text| StartSessionInput {
                text,
                attachments: [],
            });
        let mode = self.create_worktree.map(|wt| {
            if wt {
                "worktree"
            } else {
                "repo_root"
            }
        });

        let wire = StartSessionWire {
            project_id,
            provider,
            account_id,
            purpose,
            title,
            input,
            workspace: StartSessionWorkspace { mode },
        };
        wire.serialize(serializer)
    }
}

/// Compact summary of existing conflicting work returned on HTTP `409 Conflict`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkSummary {
    pub kind: String,
    pub id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub scope: Option<Value>,
}

/// Outcome returned by `POST /api/sessions` (covers both HTTP `200` and `409 Conflict`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StartSessionOutcome {
    Started {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default, rename = "automationRunId")]
        automation_run_id: Option<String>,
    },
    Queued {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default)]
        behind: Vec<String>,
    },
    Skipped,
    Joined {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    Conflict {
        #[serde(default)]
        existing: Vec<WorkSummary>,
        #[serde(default, rename = "conflictId")]
        conflict_id: Option<String>,
    },
}

/// Request body for `POST /api/sessions/:id/archive`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveSessionRequest {
    pub force: bool,
}

/// Worktree cleanup status reported when archiving a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeCleanupStatus {
    Removed,
    KeptChanges,
    None,
    Failed,
    #[serde(other)]
    Unknown,
}

/// Outcome of cleaning up a session's git worktree during archiving.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeCleanupOutcome {
    pub status: WorktreeCleanupStatus,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub unpushed: Option<Value>,
}

/// Response returned by `POST /api/sessions/:id/archive`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveSessionResponse {
    pub session: Session,
    pub worktree: WorktreeCleanupOutcome,
}
