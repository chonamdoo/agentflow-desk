use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::types::{ArchivedSession, Session};

/// Source of bytes for an image attachment on a session message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImageAttachmentSource {
    Base64 {
        data: String,
    },
    Path {
        path: String,
    },
    Artifact {
        #[serde(rename = "artifactId")]
        artifact_id: String,
    },
}

/// Source of bytes for an uploaded file attachment on a session message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FileAttachmentSource {
    Base64 {
        data: String,
    },
    Artifact {
        #[serde(rename = "artifactId")]
        artifact_id: String,
    },
}

/// Image or file attachment sent with a session message or start request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageAttachment {
    Image {
        #[serde(rename = "mediaType")]
        media_type: String,
        source: ImageAttachmentSource,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    File {
        path: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "mediaType", skip_serializing_if = "Option::is_none")]
        media_type: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        source: Option<FileAttachmentSource>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessageModelSelection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub service_tier: Option<Option<String>>,
    pub account_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartSessionIssueRef {
    pub number: i64,
    pub url: String,
    pub title: String,
}

/// Request parameters for `POST /api/sessions`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartSessionRequest {
    pub project_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<String>,
    pub account_id: Option<String>,
    pub autonomy: Option<String>,
    pub purpose: Option<String>,
    pub title: Option<String>,
    pub text: Option<String>,
    pub attachments: Vec<MessageAttachment>,
    pub create_worktree: Option<bool>,
    pub work_key: Option<String>,
    pub issue: Option<StartSessionIssueRef>,
    pub pinned_skills: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSessionRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub model: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub effort: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub service_tier: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub account_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_compact_mode: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::bots::deserialize_double_option"
    )]
    pub auto_compact_threshold_percent: Option<Option<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
}

#[derive(Serialize)]
struct StartSessionInput<'a> {
    text: &'a str,
    attachments: &'a [MessageAttachment],
}

#[derive(Serialize)]
struct StartSessionWorkspace {
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<&'static str>,
}

pub const MAX_PINNED_SKILLS: usize = 24;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartSessionMeta {
    pinned_skills: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartSessionWire<'a> {
    project_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    service_tier: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    autonomy: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    purpose: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    work_key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    issue: Option<&'a StartSessionIssueRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input: Option<StartSessionInput<'a>>,
    workspace: StartSessionWorkspace,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_meta: Option<StartSessionMeta>,
}

impl StartSessionRequest {
    pub(crate) fn wire<'a>(
        &'a self,
        text: Option<&'a str>,
        attachments: &'a [MessageAttachment],
    ) -> impl Serialize + 'a {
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
        let model = self
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let effort = self
            .effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let service_tier = self
            .service_tier
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let account_id = self
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let autonomy = self
            .autonomy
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
        let work_key = self
            .work_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let trimmed_text = text.filter(|s| !s.trim().is_empty());
        let input = if trimmed_text.is_some() || !attachments.is_empty() {
            Some(StartSessionInput {
                text: trimmed_text.unwrap_or(""),
                attachments,
            })
        } else {
            None
        };
        let mode = self
            .create_worktree
            .map(|wt| if wt { "worktree" } else { "repo_root" });
        let mut deduped_skills = Vec::new();
        for skill in &self.pinned_skills {
            if deduped_skills.len() >= MAX_PINNED_SKILLS {
                break;
            }
            let trimmed = skill.trim();
            if !trimmed.is_empty()
                && !deduped_skills
                    .iter()
                    .any(|existing: &String| existing == trimmed)
            {
                deduped_skills.push(trimmed.to_string());
            }
        }
        let start_meta = (!deduped_skills.is_empty()).then_some(StartSessionMeta {
            pinned_skills: deduped_skills,
        });

        StartSessionWire {
            project_id,
            provider,
            model,
            effort,
            service_tier,
            account_id,
            autonomy,
            purpose,
            title,
            work_key,
            issue: self.issue.as_ref(),
            input,
            workspace: StartSessionWorkspace { mode },
            start_meta,
        }
    }
}

impl Serialize for StartSessionRequest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.wire(self.text.as_deref(), &self.attachments)
            .serialize(serializer)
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
    SkippedExternal,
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
    pub reason: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnarchiveSessionResponse {
    pub session: ArchivedSession,
    pub worktree: WorktreeCleanupOutcome,
}

/// Resumable session summary returned by `GET /api/sessions/resumable`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumableSessionEntry {
    pub id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Envelope returned by `GET /api/sessions/resumable`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumableSessionsResponse {
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub sessions: Vec<ResumableSessionEntry>,
}

/// Response returned by `POST /api/sessions/:id/resume-recovery`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeRecoveryResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub already_queued: bool,
    #[serde(default)]
    pub turn_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::UpdateSessionRequest;

    #[test]
    fn update_session_request_serializes_provider_and_account_id() {
        let req = UpdateSessionRequest {
            provider: Some("codex".to_string()),
            model: Some(Some("gpt-6.2-sol".to_string())),
            effort: Some(Some("high".to_string())),
            account_id: Some(Some("codex-primary".to_string())),
            ..Default::default()
        };
        let value = serde_json::to_value(&req).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "provider": "codex",
                "model": "gpt-6.2-sol",
                "effort": "high",
                "accountId": "codex-primary",
            })
        );

        let cleared_account = UpdateSessionRequest {
            provider: Some("agy".to_string()),
            model: Some(None),
            effort: None,
            account_id: Some(None),
            ..Default::default()
        };
        let cleared_val = serde_json::to_value(&cleared_account).unwrap();
        assert_eq!(
            cleared_val,
            serde_json::json!({
                "provider": "agy",
                "model": null,
                "accountId": null,
            })
        );
        let decoded: UpdateSessionRequest = serde_json::from_value(cleared_val).unwrap();
        assert_eq!(decoded, cleared_account);
    }

    #[test]
    fn update_session_request_serializes_auto_compact_modes() {
        let custom = UpdateSessionRequest {
            auto_compact_mode: Some("custom".to_string()),
            auto_compact_threshold_percent: Some(Some(35)),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&custom).unwrap(),
            serde_json::json!({
                "autoCompactMode": "custom",
                "autoCompactThresholdPercent": 35,
            })
        );

        let provider = UpdateSessionRequest {
            auto_compact_mode: Some("provider".to_string()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&UpdateSessionRequest {
                pinned: Some(true),
                ..Default::default()
            })
            .unwrap(),
            serde_json::json!({ "pinned": true })
        );
        let pinned_session: crate::Session = serde_json::from_value(serde_json::json!({
            "id": "s-pin",
            "status": "idle",
            "pinnedAt": "2026-12-28T10:00:00Z",
        }))
        .unwrap();
        assert_eq!(
            pinned_session.pinned_at.as_deref(),
            Some("2026-12-28T10:00:00Z")
        );
        assert_eq!(
            serde_json::to_value(&provider).unwrap(),
            serde_json::json!({
                "autoCompactMode": "provider",
            })
        );

        let inherit = UpdateSessionRequest {
            auto_compact_mode: Some("inherit".to_string()),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&inherit).unwrap(),
            serde_json::json!({
                "autoCompactMode": "inherit",
            })
        );
    }
}
