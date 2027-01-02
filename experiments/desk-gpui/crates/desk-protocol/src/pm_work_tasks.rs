use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::orchestration::swarm_batches::validate_swarm_segment;
use crate::types::{Capabilities, CapabilityId, is_capability_available};

pub const WORK_TASKS_SCHEMA: &str = "desk-work-tasks/1";
pub const WORK_TASK_SESSION_PURPOSE: &str = "work_task";

const BLOCKED_WORK_TASK_REASONS: &[&str] = &["worker_permission", "worker_not_attached"];

const KNOWN_WORK_TASK_REASONS: &[&str] = &[
    "plan_not_approved",
    "dependency",
    "slot",
    "host_hold",
    "result",
    "question",
    "send",
    "send_check",
    "no_result",
    "start_unknown",
    "run_needs_you",
    "run_blocked",
    "user",
    "estop",
    "server_restarted",
    "turn_interrupted",
    "turn_failed",
    "start_failed",
    "run_failed",
    "cancelled",
    "withdrawn",
    "provider_disabled",
    "unknown_provider",
    "unsupported_af_coding_provider",
    "provider_not_selected",
    "provider_mcp_unsupported",
];

pub fn is_blocked_work_task_reason(reason: &str) -> bool {
    BLOCKED_WORK_TASK_REASONS.contains(&reason)
}

pub fn is_pm_work_tasks_available(caps: Option<&Capabilities>) -> bool {
    is_capability_available(caps, CapabilityId::SessionsPmWorkTasks)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkTaskStatus {
    NotStarted,
    Waiting,
    Running,
    NeedsReview,
    Paused,
    Failed,
    Done,
}

impl WorkTaskStatus {
    pub fn from_wire(status: &str, reason: Option<&str>) -> Self {
        let parsed = match status {
            "not_started" => Self::NotStarted,
            "waiting" => Self::Waiting,
            "running" => Self::Running,
            "needs_review" => Self::NeedsReview,
            "paused" => Self::Paused,
            "failed" => Self::Failed,
            "done" => Self::Done,
            _ => return Self::NeedsReview,
        };
        if let Some(reason) = reason
            && !KNOWN_WORK_TASK_REASONS.contains(&reason)
            && !is_blocked_work_task_reason(reason)
        {
            return Self::NeedsReview;
        }
        parsed
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskOption {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskRequestSummary {
    pub id: String,
    #[serde(rename = "type")]
    pub request_type: String,
    #[serde(default)]
    pub session_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub options: Vec<WorkTaskOption>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskSendContent {
    pub connector_id: String,
    pub kind: String,
    pub account_label: String,
    pub bot_id: String,
    pub recipients: Vec<String>,
    #[serde(default)]
    pub subject: Option<String>,
    pub body: String,
    #[serde(default)]
    pub thread_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskRequestDetail {
    pub id: String,
    #[serde(rename = "type")]
    pub request_type: String,
    #[serde(default)]
    pub session_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub options: Vec<WorkTaskOption>,
    pub created_at: String,
    pub content: Value,
}

impl WorkTaskRequestDetail {
    pub fn send_content(&self) -> Option<WorkTaskSendContent> {
        if !matches!(self.request_type.as_str(), "send" | "send_check") {
            return None;
        }
        serde_json::from_value(self.content.clone()).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskResult {
    #[serde(rename = "type")]
    pub result_type: String,
    pub title: String,
    pub content: Value,
    #[serde(default)]
    pub choice: Option<WorkTaskOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskTodo {
    pub done: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskWaitTarget {
    #[serde(rename = "ref")]
    pub slice_ref: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskChildCounts {
    #[serde(default)]
    pub running: u64,
    #[serde(default)]
    pub waiting: u64,
    #[serde(default)]
    pub blocked: u64,
    #[serde(default)]
    pub done: u64,
    #[serde(default)]
    pub failed: u64,
    #[serde(default)]
    pub cancelled: u64,
    #[serde(default)]
    pub unconfirmed: u64,
}

impl WorkTaskChildCounts {
    pub fn total(&self) -> u64 {
        self.running
            + self.waiting
            + self.blocked
            + self.done
            + self.failed
            + self.cancelled
            + self.unconfirmed
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskTeamSummary {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub used_tokens: u64,
    #[serde(default)]
    pub limit_tokens: u64,
    #[serde(default)]
    pub usage_complete: bool,
    #[serde(default)]
    pub stop_reason: Option<String>,
}

impl WorkTaskTeamSummary {
    pub fn is_budget_limit_reached(&self) -> bool {
        self.state == "stopped"
            && matches!(
                self.stop_reason.as_deref(),
                Some("budget" | "budget_limit" | "token_limit" | "limit" | "usage_limit")
            )
    }

    pub fn is_timeout_stopped(&self) -> bool {
        self.state == "stopped" && self.stop_reason.as_deref() == Some("timeout")
    }

    pub fn needs_single_continue(&self) -> bool {
        self.is_budget_limit_reached() || self.is_timeout_stopped()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskChildItem {
    pub id: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub waiting: Option<String>,
    #[serde(default)]
    pub unconfirmed: bool,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub total_tokens: Option<u64>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskSkillEvidenceItem {
    pub skill_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub body_status: Option<String>,
    #[serde(default)]
    pub reference_status: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub approval_version: Option<u64>,
    #[serde(default)]
    pub body_bytes: Option<u64>,
    #[serde(default)]
    pub body_sha256: Option<String>,
    #[serde(default)]
    pub reference_bytes: Option<u64>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub delivery_channel: Option<String>,
    #[serde(default)]
    pub host_read: bool,
    #[serde(default)]
    pub body_delivered_to_worker: bool,
    #[serde(default)]
    pub worker_read_confirmed: bool,
    #[serde(default)]
    pub worker_read_status: Option<String>,
    #[serde(default)]
    pub missing: bool,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub unobservable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskSkillEvidence {
    #[serde(default)]
    pub schema: u64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub skill_transport: String,
    #[serde(default)]
    pub resumed: bool,
    #[serde(default)]
    pub compacted: bool,
    #[serde(default)]
    pub prompt_dispatched: bool,
    #[serde(default)]
    pub inline_bodies_sent: bool,
    #[serde(default)]
    pub prompt_truncated: bool,
    #[serde(default)]
    pub catalog_attached: bool,
    #[serde(default)]
    pub catalog_unobservable: bool,
    #[serde(default)]
    pub events_truncated: bool,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub revoked_with_pending_reads: bool,
    #[serde(default)]
    pub snapshot_sha256: Option<String>,
    #[serde(default)]
    pub project_approval_version: Option<u64>,
    #[serde(default)]
    pub worker_read_confirmed: bool,
    #[serde(default)]
    pub worker_read_status: Option<String>,
    #[serde(default)]
    pub skills: Vec<WorkTaskSkillEvidenceItem>,
}

impl WorkTaskSkillEvidence {
    pub fn is_selective_unsupported(&self) -> bool {
        matches!(
            self.reason.as_deref(),
            Some("skill_transport_unsupported" | "skill_mcp_v2_unsupported")
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskAttempt {
    pub attempt: u32,
    #[serde(default)]
    pub session_id: Option<String>,
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub skill_evidence: Option<WorkTaskSkillEvidence>,
}

impl WorkTaskAttempt {
    pub fn effective_status(&self) -> WorkTaskStatus {
        WorkTaskStatus::from_wire(&self.status, self.reason.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskItem {
    pub id: String,
    #[serde(rename = "ref")]
    pub slice_ref: String,
    pub batch_id: String,
    #[serde(default)]
    pub kind: Option<String>,
    pub title: String,
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub activity: Option<String>,
    pub completion: String,
    #[serde(default)]
    pub waiting_for: Vec<WorkTaskWaitTarget>,
    #[serde(default)]
    pub todo: Option<WorkTaskTodo>,
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    pub attempt: u32,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub changed_files: Option<i64>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub elapsed_ms: Option<i64>,
    pub can_pause: bool,
    pub can_resume: bool,
    #[serde(default)]
    pub unblock: Option<String>,
    #[serde(default)]
    pub request: Option<WorkTaskRequestSummary>,
    #[serde(default)]
    pub children: Option<WorkTaskChildCounts>,
    #[serde(default)]
    pub team: Option<WorkTaskTeamSummary>,
    #[serde(default)]
    pub unobserved: Vec<String>,
    #[serde(default)]
    pub skill_evidence: Option<WorkTaskSkillEvidence>,
}

impl WorkTaskItem {
    pub fn effective_status(&self) -> WorkTaskStatus {
        WorkTaskStatus::from_wire(&self.status, self.reason.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskPmSummary {
    pub answer_count: u64,
    #[serde(default)]
    pub latest_answer_at: Option<String>,
    #[serde(default)]
    pub children: Option<WorkTaskChildCounts>,
    #[serde(default)]
    pub team: Option<WorkTaskTeamSummary>,
    #[serde(default)]
    pub unobserved: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskListResponse {
    pub schema: String,
    pub session_id: String,
    pub project_id: String,
    pub revision: String,
    pub pm: WorkTaskPmSummary,
    pub tasks: Vec<WorkTaskItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskDetailResponse {
    pub task: WorkTaskItem,
    #[serde(default)]
    pub request: Option<WorkTaskRequestDetail>,
    #[serde(default)]
    pub result: Option<WorkTaskResult>,
    #[serde(default)]
    pub attempts: Vec<WorkTaskAttempt>,
    #[serde(default)]
    pub child_items: Vec<WorkTaskChildItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTaskMutationResponse {
    pub task: WorkTaskItem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTasksRealtimeEvent {
    pub action: String,
    pub project_id: String,
    pub session_id: String,
    pub revision: String,
    pub at: String,
}

impl WorkTasksRealtimeEvent {
    pub fn parse_trusted(
        action: &str,
        project_id: &str,
        session_id: &str,
        revision: &str,
        at: &str,
    ) -> Option<Self> {
        let clean_action = action.trim();
        if clean_action != "updated" {
            return None;
        }
        let clean_project = validate_work_task_segment(project_id, "project_id").ok()?;
        let clean_session = validate_work_task_segment(session_id, "session_id").ok()?;
        let clean_revision = revision.trim();
        if clean_revision.is_empty()
            || clean_revision != revision
            || clean_revision.chars().any(char::is_control)
        {
            return None;
        }
        Some(Self {
            action: clean_action.to_string(),
            project_id: clean_project.to_string(),
            session_id: clean_session.to_string(),
            revision: clean_revision.to_string(),
            at: at.trim().to_string(),
        })
    }
}

fn validate_work_task_segment<'a>(raw: &'a str, label: &str) -> Result<&'a str, DeskError> {
    let clean = validate_swarm_segment(raw, label)?;
    if raw != clean || clean.chars().any(char::is_control) {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must be a valid single path segment"
        )));
    }
    Ok(clean)
}

impl DeskClient {
    pub async fn get_pm_work_tasks(
        &self,
        session_id: &str,
    ) -> Result<WorkTaskListResponse, DeskError> {
        let clean_session = validate_work_task_segment(session_id, "session_id")?;
        let url = self.session_url(clean_session, "work-tasks")?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let list: WorkTaskListResponse = decode_json_response(response).await?;
        if list.schema != WORK_TASKS_SCHEMA {
            return Err(DeskError::Protocol(format!(
                "unexpected work tasks schema '{}'",
                list.schema
            )));
        }
        Ok(list)
    }

    pub async fn get_pm_work_task_detail(
        &self,
        session_id: &str,
        task_id: &str,
    ) -> Result<WorkTaskDetailResponse, DeskError> {
        let clean_session = validate_work_task_segment(session_id, "session_id")?;
        let clean_task = validate_work_task_segment(task_id, "task_id")?;
        let mut url = self.session_url(clean_session, "work-tasks")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_task);
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn pause_pm_work_task(
        &self,
        session_id: &str,
        task_id: &str,
    ) -> Result<WorkTaskMutationResponse, DeskError> {
        self.mutate_pm_work_task(session_id, task_id, "pause").await
    }

    pub async fn resume_pm_work_task(
        &self,
        session_id: &str,
        task_id: &str,
    ) -> Result<WorkTaskMutationResponse, DeskError> {
        self.mutate_pm_work_task(session_id, task_id, "resume")
            .await
    }

    async fn mutate_pm_work_task(
        &self,
        session_id: &str,
        task_id: &str,
        action: &str,
    ) -> Result<WorkTaskMutationResponse, DeskError> {
        let clean_session = validate_work_task_segment(session_id, "session_id")?;
        let clean_task = validate_work_task_segment(task_id, "task_id")?;
        let mut url = self.session_url(clean_session, "work-tasks")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_task)
            .push(action);
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::config::DeskConfig;
    use crate::types::{
        CAPABILITIES_SCHEMA, CapabilityState, CapabilityUnavailableReason, WsServerMessage,
    };

    const FIXTURE: &str =
        include_str!("../../../../../design/fixtures/pm-work-tasks/responses.json");

    fn fixture_doc() -> Value {
        serde_json::from_str(FIXTURE).expect("fixture json")
    }

    async fn serve_sequence(
        responses: Vec<(&'static str, String)>,
    ) -> (DeskClient, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let mut seen = Vec::with_capacity(responses.len());
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().await.expect("accept");
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.expect("read");
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or_default().to_string();
                seen.push(first_line);
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(reply.as_bytes()).await.expect("write");
            }
            seen
        });
        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").expect("config");
        let client = DeskClient::new(cfg).expect("client");
        (client, handle)
    }

    #[test]
    fn parses_list_all_details_and_legacy_missing_attempts_from_fixture() {
        let doc = fixture_doc();
        let list: WorkTaskListResponse =
            serde_json::from_value(doc["list"].clone()).expect("list parse");
        assert_eq!(list.schema, WORK_TASKS_SCHEMA);
        assert_eq!(list.session_id, "session-pm");
        assert_eq!(list.project_id, "project-1");
        assert_eq!(list.revision, "0123456789abcdef");
        assert_eq!(list.pm.answer_count, 0);
        let pm_team = list.pm.team.as_ref().expect("pm team summary");
        assert_eq!(pm_team.state, "running");
        assert_eq!(pm_team.limit_tokens, 1_000_000);
        assert!(!pm_team.usage_complete);
        let pm_children = list.pm.children.as_ref().expect("pm child counts");
        assert_eq!(pm_children.done, 1);
        assert_eq!(pm_children.running, 1);
        assert_eq!(list.tasks.len(), 6);
        assert_eq!(
            list.tasks[0].effective_status(),
            WorkTaskStatus::NeedsReview
        );
        assert_eq!(
            list.tasks[2].children.as_ref().map(|c| c.unconfirmed),
            Some(1)
        );
        assert_eq!(list.tasks[5].effective_status(), WorkTaskStatus::Waiting);
        assert_eq!(list.tasks[5].waiting_for.len(), 2);

        let details = doc["details"].as_object().expect("details object");
        assert_eq!(details.len(), 10);
        for (name, raw) in details {
            let detail: WorkTaskDetailResponse =
                serde_json::from_value(raw.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
            match name.as_str() {
                "sendOpen" => {
                    let req = detail.request.expect("send request");
                    let send = req.send_content().expect("send content");
                    assert_eq!(send.connector_id, "team-mail");
                    assert_eq!(send.kind, "gmail");
                    assert_eq!(send.account_label, "홍보 메일");
                    assert_eq!(send.bot_id, "publisher");
                    assert_eq!(
                        send.recipients,
                        vec!["press@example.com", "partner@example.com"]
                    );
                    assert_eq!(send.subject.as_deref(), Some("신청 안내"));
                    assert_eq!(send.body, "내일 10시에 신청을 엽니다.");
                    assert_eq!(send.thread_id.as_deref(), Some("thread-1"));
                }
                "sendCheckOpen" => {
                    let req = detail.request.expect("send check request");
                    let send = req.send_content().expect("send check content");
                    assert_eq!(send.connector_id, "team-channel");
                    assert_eq!(send.kind, "slack");
                    assert_eq!(send.recipients, vec!["#launch"]);
                    assert!(send.subject.is_none());
                    assert!(send.thread_id.is_none());
                }
                "retriedDone" => {
                    assert_eq!(detail.attempts.len(), 2);
                    assert_eq!(
                        detail.attempts[0].session_id.as_deref(),
                        Some("session-copy-1")
                    );
                    assert!(detail.attempts[1].session_id.is_none());
                    assert_eq!(
                        detail.attempts[0].effective_status(),
                        WorkTaskStatus::Failed
                    );
                }
                "approvalOpen" | "choiceOpen" | "questionOpen" => {
                    let req = detail.request.expect("open request");
                    assert!(req.send_content().is_none(), "{name}");
                    if name == "questionOpen" {
                        assert_eq!(detail.child_items.len(), 8);
                        assert!(detail.child_items.iter().any(|c| c.unconfirmed));
                        assert!(
                            detail
                                .child_items
                                .iter()
                                .any(|c| c.waiting.as_deref() == Some("usage_limit"))
                        );
                    }
                }
                _ => {}
            }
        }

        let mut legacy = doc["details"]["approvalDone"].clone();
        legacy.as_object_mut().expect("obj").remove("attempts");
        let parsed_legacy: WorkTaskDetailResponse =
            serde_json::from_value(legacy).expect("legacy detail parse");
        assert!(parsed_legacy.attempts.is_empty());

        let mut bad_send = doc["details"]["sendOpen"].clone();
        bad_send["request"]["content"]
            .as_object_mut()
            .expect("content obj")
            .remove("recipients");
        let parsed_bad_send: WorkTaskDetailResponse =
            serde_json::from_value(bad_send).expect("detail parse");
        assert!(
            parsed_bad_send
                .request
                .expect("req")
                .send_content()
                .is_none()
        );

        let null_title_child: WorkTaskChildItem = serde_json::from_value(serde_json::json!({
            "id": "child-null-title",
            "parentId": null,
            "title": null,
            "role": "researcher",
            "status": "running",
            "unconfirmed": false
        }))
        .expect("child item with null title parses");
        assert_eq!(null_title_child.title, None);

        let budget_stopped = WorkTaskTeamSummary {
            state: "stopped".to_string(),
            used_tokens: 1_000_000,
            limit_tokens: 1_000_000,
            usage_complete: true,
            stop_reason: Some("budget".to_string()),
        };
        assert!(budget_stopped.is_budget_limit_reached());
        assert!(budget_stopped.needs_single_continue());

        for (state, reason) in [
            ("stopping", Some("budget")),
            ("running", Some("budget")),
            ("finished", Some("budget")),
            ("stopped", Some("estop")),
            ("stopped", Some("user")),
            ("stopped", Some("denied")),
            ("stopped", None),
            ("stopping", Some("timeout")),
        ] {
            let team = WorkTaskTeamSummary {
                state: state.to_string(),
                used_tokens: 1_000_000,
                limit_tokens: 1_000_000,
                usage_complete: true,
                stop_reason: reason.map(str::to_string),
            };
            assert!(
                !team.needs_single_continue(),
                "must not offer continue for state={state} reason={reason:?}"
            );
        }
    }

    #[test]
    fn parses_work_tasks_ws_event_and_rejects_invalid_frames() {
        let doc = fixture_doc();
        let ws: WsServerMessage =
            serde_json::from_value(doc["event"].clone()).expect("ws frame parse");
        let WsServerMessage::WorkTasks {
            action,
            project_id,
            session_id,
            revision,
            at,
        } = ws
        else {
            panic!("expected WorkTasks frame");
        };
        let ev = WorkTasksRealtimeEvent::parse_trusted(
            &action,
            &project_id,
            &session_id,
            &revision,
            &at,
        )
        .expect("trusted event");
        assert_eq!(ev.action, "updated");
        assert_eq!(ev.project_id, "project-1");
        assert_eq!(ev.session_id, "session-pm");
        assert_eq!(ev.revision, "0123456789abcdef");

        assert!(
            WorkTasksRealtimeEvent::parse_trusted(
                "deleted",
                "project-1",
                "session-pm",
                "0123456789abcdef",
                "2026-12-23T05:00:00Z",
            )
            .is_none()
        );
        assert!(
            WorkTasksRealtimeEvent::parse_trusted(
                "updated",
                "../bad",
                "session-pm",
                "0123456789abcdef",
                "2026-12-23T05:00:00Z",
            )
            .is_none()
        );
        assert!(
            WorkTasksRealtimeEvent::parse_trusted(
                "updated",
                "project-1",
                "session/pm",
                "0123456789abcdef",
                "2026-12-23T05:00:00Z",
            )
            .is_none()
        );
        assert!(
            WorkTasksRealtimeEvent::parse_trusted(
                "updated",
                "project-1",
                "session-pm",
                " rev ",
                "2026-12-23T05:00:00Z",
            )
            .is_none()
        );
        assert!(
            WorkTasksRealtimeEvent::parse_trusted(
                "updated",
                "project-1",
                "session-pm",
                "",
                "2026-12-23T05:00:00Z",
            )
            .is_none()
        );
    }

    #[test]
    fn capability_and_unknown_status_fail_closed() {
        assert!(!is_pm_work_tasks_available(None));

        let make_caps = |schema: u32, state: CapabilityState| Capabilities {
            schema,
            items: BTreeMap::from([(CapabilityId::SessionsPmWorkTasks.id().to_string(), state)]),
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        };
        assert!(!is_pm_work_tasks_available(Some(&make_caps(
            CAPABILITIES_SCHEMA + 1,
            CapabilityState::Available,
        ))));
        assert!(!is_pm_work_tasks_available(Some(&make_caps(
            CAPABILITIES_SCHEMA,
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            },
        ))));
        assert!(!is_pm_work_tasks_available(Some(&make_caps(
            CAPABILITIES_SCHEMA,
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::NotBuilt,
            },
        ))));
        assert!(is_pm_work_tasks_available(Some(&make_caps(
            CAPABILITIES_SCHEMA,
            CapabilityState::Available,
        ))));

        assert_eq!(
            WorkTaskStatus::from_wire("future_status", None),
            WorkTaskStatus::NeedsReview
        );
        assert_eq!(
            WorkTaskStatus::from_wire("paused", Some("future_reason")),
            WorkTaskStatus::NeedsReview
        );
        assert_eq!(
            WorkTaskStatus::from_wire("paused", Some("user")),
            WorkTaskStatus::Paused
        );
    }

    #[tokio::test]
    async fn client_work_task_endpoints_use_fixture_and_preserve_server_errors() {
        let doc = fixture_doc();
        let list_body = doc["list"].to_string();
        let detail_body = doc["details"]["sendOpen"].to_string();
        let paused_task = {
            let mut task = doc["details"]["approvalOpen"]["task"].clone();
            task["status"] = json!("paused");
            task["reason"] = json!("user");
            task["canPause"] = json!(false);
            task["canResume"] = json!(true);
            json!({ "task": task }).to_string()
        };
        let resumed_task = {
            let mut task = doc["details"]["approvalOpen"]["task"].clone();
            task["status"] = json!("running");
            task["reason"] = Value::Null;
            task["canPause"] = json!(true);
            task["canResume"] = json!(false);
            json!({ "task": task }).to_string()
        };
        let mut wrong_schema = doc["list"].clone();
        wrong_schema["schema"] = json!("desk-work-tasks/99");

        let (client, server) = serve_sequence(vec![
            ("200 OK", list_body),
            ("200 OK", detail_body),
            ("200 OK", paused_task),
            ("200 OK", resumed_task),
            ("200 OK", wrong_schema.to_string()),
            (
                "503 Service Unavailable",
                json!({ "error": { "code": "capability_unavailable", "message": "disabled" } })
                    .to_string(),
            ),
            (
                "403 Forbidden",
                json!({ "error": { "code": "forbidden", "message": "This endpoint is not permitted for this mobile session." } })
                    .to_string(),
            ),
            (
                "409 Conflict",
                json!({ "error": { "code": "estop_active", "message": "Emergency stop is active" } })
                    .to_string(),
            ),
        ])
        .await;

        assert!(client.get_pm_work_tasks("").await.is_err());
        assert!(client.get_pm_work_tasks("sess/bad").await.is_err());
        assert!(client.get_pm_work_tasks(" sess-1 ").await.is_err());
        assert!(
            client
                .get_pm_work_task_detail("session-pm", "..")
                .await
                .is_err()
        );
        assert!(
            client
                .pause_pm_work_task("session-pm", "a/b")
                .await
                .is_err()
        );
        assert!(
            client
                .resume_pm_work_task("session-pm", "a?b")
                .await
                .is_err()
        );

        let list = client.get_pm_work_tasks("session-pm").await.expect("list");
        assert_eq!(list.tasks.len(), 6);

        let detail = client
            .get_pm_work_task_detail("session-pm", "slice-mail")
            .await
            .expect("detail");
        assert_eq!(detail.task.id, "slice-mail");

        let paused = client
            .pause_pm_work_task("session-pm", "slice-copy")
            .await
            .expect("pause");
        assert_eq!(paused.task.effective_status(), WorkTaskStatus::Paused);
        assert!(paused.task.can_resume);

        let resumed = client
            .resume_pm_work_task("session-pm", "slice-copy")
            .await
            .expect("resume");
        assert_eq!(resumed.task.effective_status(), WorkTaskStatus::Running);
        assert!(resumed.task.can_pause);

        let schema_err = client.get_pm_work_tasks("session-pm").await.unwrap_err();
        assert!(matches!(schema_err, DeskError::Protocol(_)));

        let disabled_err = client.get_pm_work_tasks("session-pm").await.unwrap_err();
        assert!(matches!(
            disabled_err,
            DeskError::HttpStatus { status: 503, .. }
        ));
        assert_eq!(
            disabled_err.api_error_code().as_deref(),
            Some("capability_unavailable")
        );

        let ro_err = client
            .pause_pm_work_task("session-pm", "slice-copy")
            .await
            .unwrap_err();
        assert!(ro_err.is_read_only_device());

        let estop_err = client
            .resume_pm_work_task("session-pm", "slice-copy")
            .await
            .unwrap_err();
        assert!(matches!(
            estop_err,
            DeskError::HttpStatus { status: 409, .. }
        ));
        assert_eq!(estop_err.api_error_code().as_deref(), Some("estop_active"));

        let seen = server.await.expect("server");
        assert_eq!(
            seen,
            vec![
                "GET /api/sessions/session-pm/work-tasks HTTP/1.1",
                "GET /api/sessions/session-pm/work-tasks/slice-mail HTTP/1.1",
                "POST /api/sessions/session-pm/work-tasks/slice-copy/pause HTTP/1.1",
                "POST /api/sessions/session-pm/work-tasks/slice-copy/resume HTTP/1.1",
                "GET /api/sessions/session-pm/work-tasks HTTP/1.1",
                "GET /api/sessions/session-pm/work-tasks HTTP/1.1",
                "POST /api/sessions/session-pm/work-tasks/slice-copy/pause HTTP/1.1",
                "POST /api/sessions/session-pm/work-tasks/slice-copy/resume HTTP/1.1",
            ]
        );
    }
}
