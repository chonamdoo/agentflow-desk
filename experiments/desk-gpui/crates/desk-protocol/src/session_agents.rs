use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::orchestration::swarm_batches::validate_swarm_segment;
use crate::types::{CAPABILITIES_SCHEMA, Capabilities, CapabilityState};

pub const SESSION_AGENTS_SCHEMA: &str = "desk-session-agents/1";
pub const SESSIONS_AGENTS_CAPABILITY_ID: &str = "sessions.agents";
pub const AGENTS_CURSOR_STALE_CODE: &str = "agents_cursor_stale";
pub const INVALID_CURSOR_CODE: &str = "invalid_cursor";

pub fn is_session_agents_available(caps: Option<&Capabilities>) -> bool {
    let Some(caps) = caps else {
        return false;
    };
    caps.schema == CAPABILITIES_SCHEMA
        && matches!(
            caps.items.get(SESSIONS_AGENTS_CAPABILITY_ID),
            Some(CapabilityState::Available)
        )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionAgentsScope {
    #[default]
    Active,
    Past,
}

impl SessionAgentsScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Past => "past",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionAgentsObservation {
    Observed,
    Unsupported,
    Unobservable,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAgentsCounts {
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
    #[serde(default)]
    pub active: u64,
    #[serde(default)]
    pub past: u64,
    #[serde(default)]
    pub total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAgentTarget {
    #[serde(default, rename = "type")]
    pub target_type: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub item_id: Option<String>,
}

impl SessionAgentTarget {
    pub fn is_navigable(&self) -> bool {
        match self.target_type.as_str() {
            "session" => self
                .session_id
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            "task" => {
                self.session_id
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
                    && self
                        .task_id
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
            }
            "teammate" => {
                self.session_id
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
                    && self
                        .thread_id
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
            }
            _ => false,
        }
    }
}

pub fn format_agent_reason_label(reason: Option<&str>, is_en: bool) -> Option<&'static str> {
    let raw = reason.map(str::trim).filter(|s| !s.is_empty())?;
    let pair = match raw {
        "superseded" => ("새 시도로 대체됨", "Superseded"),
        "turn" => ("차례 대기", "Waiting for turn"),
        "approval" => ("승인 대기", "Waiting for approval"),
        "usage_limit" => ("사용량 한도", "Usage limit"),
        "declined" => ("거절됨", "Declined"),
        "question" => ("질문 대기", "Waiting for answer"),
        "result" => ("결과 확인 대기", "Review result"),
        "dependency" => ("선행 작업 대기", "Waiting on dependency"),
        "slot" => ("실행 자리 대기", "Waiting for slot"),
        "host_hold" => ("실행 대기", "Host hold"),
        "turn_failed" => ("실행 실패", "Turn failed"),
        "start_unknown" => ("시작 미확인", "Start unconfirmed"),
        "estop" => ("긴급 중지", "Emergency stopped"),
        "user" => ("사용자 일시 정지", "Paused by user"),
        "server_restarted" => ("서버 재시작", "Server restarted"),
        "turn_interrupted" => ("실행 중단됨", "Turn interrupted"),
        "no_result" => ("제출된 결과 없음", "No submitted result"),
        "run_needs_you" => ("사용자 확인 필요", "Needs attention"),
        "run_blocked" => ("실행 막힘", "Run blocked"),
        "start_failed" => ("시작 실패", "Failed to start"),
        "run_failed" => ("작업 실패", "Run failed"),
        "cancelled" => ("취소됨", "Cancelled"),
        "send" => ("전달 실패", "Send failed"),
        "send_check" => ("전달 확인 필요", "Check delivery"),
        "provider_mcp_unsupported" => ("도구 연결 미지원", "MCP unsupported"),
        "worker_permission" => ("작업자 권한 필요", "Worker permission required"),
        "worker_not_attached" => ("작업자 연결 끊김", "Worker not attached"),
        "provider_disabled" => ("프로바이더 비활성화", "Provider disabled"),
        "unknown_provider" => ("알 수 없는 프로바이더", "Unknown provider"),
        "unsupported_af_coding_provider" => ("코딩 실행기 미지원", "Coding runner unsupported"),
        "provider_not_selected" => ("프로바이더 미선택", "Provider not selected"),
        "withdrawn" => ("철회됨", "Withdrawn"),
        _ => ("확인 필요", "Needs review"),
    };
    Some(if is_en { pair.1 } else { pair.0 })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAgentItem {
    pub key: String,
    #[serde(default)]
    pub parent_key: Option<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub attempt: Option<u32>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub unobserved: Vec<String>,
    #[serde(default)]
    pub target: Option<SessionAgentTarget>,
    #[serde(default)]
    pub account_label: Option<String>,
}

impl SessionAgentItem {
    pub fn display_title(&self, is_en: bool) -> String {
        if let Some(title) = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return title.to_string();
        }
        if let Some(role) = self
            .role
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return role.to_string();
        }
        if self.kind.eq_ignore_ascii_case("task") {
            if is_en { "Task" } else { "작업" }.to_string()
        } else {
            if is_en { "Teammate" } else { "팀원" }.to_string()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAgentsResponse {
    pub schema: String,
    pub session_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub scope: SessionAgentsScope,
    #[serde(default)]
    pub revision: String,
    #[serde(default)]
    pub observation: SessionAgentsObservation,
    #[serde(default)]
    pub unobserved: Vec<String>,
    #[serde(default)]
    pub counts: Option<SessionAgentsCounts>,
    #[serde(default)]
    pub task_counts: Option<SessionAgentsCounts>,
    #[serde(default)]
    pub items: Vec<SessionAgentItem>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

impl SessionAgentsResponse {
    pub fn is_counts_unobservable(&self) -> bool {
        self.counts.is_none()
            || matches!(
                self.observation,
                SessionAgentsObservation::Unsupported | SessionAgentsObservation::Unobservable
            )
    }

    pub fn has_more(&self) -> bool {
        self.next_cursor
            .as_deref()
            .is_some_and(|c| !c.trim().is_empty())
    }

    pub fn format_summary_badge(&self, is_en: bool) -> String {
        let loaded = self.items.len();
        if self.is_counts_unobservable() {
            let base = if is_en {
                "Unconfirmed"
            } else {
                "확인할 수 없음"
            };
            if self.has_more() && loaded > 0 {
                return format!("{base} · {loaded}+");
            }
            return base.to_string();
        }
        let Some(counts) = self.counts.as_ref() else {
            return if is_en {
                "Unconfirmed".to_string()
            } else {
                "확인할 수 없음".to_string()
            };
        };
        if self.has_more() && loaded > 0 {
            return match self.scope {
                SessionAgentsScope::Active => {
                    if counts.past > 0 {
                        if is_en {
                            format!("Active {loaded}+ · Past {}", counts.past)
                        } else {
                            format!("작업 중 {loaded}+ · 이전 {}", counts.past)
                        }
                    } else if is_en {
                        format!("Active {loaded}+")
                    } else {
                        format!("작업 중 {loaded}+")
                    }
                }
                SessionAgentsScope::Past => {
                    if counts.active > 0 {
                        if is_en {
                            format!("Active {} · Past {loaded}+", counts.active)
                        } else {
                            format!("작업 중 {} · 이전 {loaded}+", counts.active)
                        }
                    } else if is_en {
                        format!("Past {loaded}+")
                    } else {
                        format!("이전 {loaded}+")
                    }
                }
            };
        }
        if counts.total == 0 {
            return if is_en { "None" } else { "없음" }.to_string();
        }
        if counts.active > 0 && counts.past > 0 {
            if is_en {
                format!("Active {} · Past {}", counts.active, counts.past)
            } else {
                format!("작업 중 {} · 이전 {}", counts.active, counts.past)
            }
        } else if counts.active > 0 {
            if is_en {
                format!("Active {}", counts.active)
            } else {
                format!("작업 중 {}", counts.active)
            }
        } else if is_en {
            format!("Past {}", counts.past)
        } else {
            format!("이전 {}", counts.past)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAgentsRealtimeEvent {
    pub action: String,
    #[serde(default)]
    pub project_id: Option<String>,
    pub session_id: String,
    pub revision: String,
    pub at: String,
}

impl SessionAgentsRealtimeEvent {
    pub fn parse_trusted(
        action: &str,
        project_id: Option<&str>,
        session_id: &str,
        revision: &str,
        at: &str,
    ) -> Option<Self> {
        let clean_action = action.trim();
        if clean_action != "updated" {
            return None;
        }
        let clean_project = match project_id {
            Some(raw) if !raw.trim().is_empty() => {
                Some(validate_segment(raw, "project_id").ok()?.to_string())
            }
            _ => None,
        };
        let clean_session = validate_segment(session_id, "session_id").ok()?;
        let clean_revision = revision.trim();
        if clean_revision.is_empty()
            || clean_revision != revision
            || clean_revision.chars().any(char::is_control)
        {
            return None;
        }
        Some(Self {
            action: clean_action.to_string(),
            project_id: clean_project,
            session_id: clean_session.to_string(),
            revision: clean_revision.to_string(),
            at: at.trim().to_string(),
        })
    }
}

fn validate_segment<'a>(raw: &'a str, label: &str) -> Result<&'a str, DeskError> {
    let clean = validate_swarm_segment(raw, label)?;
    if raw != clean || clean.chars().any(char::is_control) {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must be a valid single path segment"
        )));
    }
    Ok(clean)
}

impl DeskClient {
    pub async fn list_session_agents(
        &self,
        session_id: &str,
        scope: SessionAgentsScope,
        limit: Option<u32>,
        cursor: Option<&str>,
    ) -> Result<SessionAgentsResponse, DeskError> {
        let clean_session = validate_segment(session_id, "session_id")?;
        let mut url = self.session_url(clean_session, "agents")?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("scope", scope.as_str());
            if let Some(lim) = limit {
                let clamped = lim.clamp(1, 100);
                pairs.append_pair("limit", &clamped.to_string());
            }
            if let Some(cur) = cursor.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("cursor", cur);
            }
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let parsed: SessionAgentsResponse = decode_json_response(response).await?;
        if parsed.schema != SESSION_AGENTS_SCHEMA {
            return Err(DeskError::Protocol(format!(
                "unexpected session agents schema '{}'",
                parsed.schema
            )));
        }
        Ok(parsed)
    }
}
