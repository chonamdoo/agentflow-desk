use reqwest::Method;
use serde::{Deserialize, Serialize};

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveComputerSessionDto {
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub takeover_state: String,
    #[serde(default)]
    pub arbiter_owner: String,
    #[serde(default)]
    pub active_app: Option<String>,
    #[serde(default)]
    pub last_action_summary: Option<String>,
    #[serde(default)]
    pub updated_at: String,
}

impl ActiveComputerSessionDto {
    pub fn is_active(&self) -> bool {
        let owner = self.arbiter_owner.trim();
        let state = self.takeover_state.trim();
        if state.eq_ignore_ascii_case("estopped")
            && (owner.is_empty() || owner.eq_ignore_ascii_case("none"))
        {
            return false;
        }
        owner.eq_ignore_ascii_case("bot")
            || owner.eq_ignore_ascii_case("user")
            || (!state.is_empty()
                && !state.eq_ignore_ascii_case("idle")
                && !state.eq_ignore_ascii_case("estopped"))
    }

    pub fn is_user_takeover(&self) -> bool {
        self.arbiter_owner.trim().eq_ignore_ascii_case("user")
            || self
                .takeover_state
                .trim()
                .eq_ignore_ascii_case("user_takeover")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotComputerStreamEvent {
    #[serde(rename = "type", default)]
    pub event_type: String,
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub computer_state: String,
    #[serde(default)]
    pub takeover_state: String,
    #[serde(default)]
    pub arbiter_owner: String,
    #[serde(default)]
    pub active_app: Option<String>,
    #[serde(default)]
    pub helper_available: Option<bool>,
    #[serde(default)]
    pub last_action_summary: Option<String>,
    #[serde(default)]
    pub estop: bool,
    #[serde(default)]
    pub estopped: bool,
}

impl BotComputerStreamEvent {
    pub fn is_status_snapshot(&self) -> bool {
        self.event_type.trim().eq_ignore_ascii_case("status")
            && !self.bot_id.trim().is_empty()
            && (!self.takeover_state.trim().is_empty()
                || !self.arbiter_owner.trim().is_empty()
                || self.estop
                || self.estopped)
    }

    pub fn to_session(&self) -> ActiveComputerSessionDto {
        let estopped = self.estop || self.estopped;
        ActiveComputerSessionDto {
            bot_id: self.bot_id.clone(),
            takeover_state: if estopped {
                "estopped".to_string()
            } else {
                self.takeover_state.clone()
            },
            arbiter_owner: if estopped {
                "none".to_string()
            } else {
                self.arbiter_owner.clone()
            },
            active_app: if estopped {
                None
            } else {
                self.active_app.clone()
            },
            last_action_summary: self.last_action_summary.clone(),
            updated_at: String::new(),
        }
    }
}

pub struct BotComputerEventStream {
    response: reqwest::Response,
    buffer: Vec<u8>,
    eof: bool,
}

impl BotComputerEventStream {
    pub async fn next_event(&mut self) -> Result<Option<BotComputerStreamEvent>, DeskError> {
        loop {
            if let Some(frame_bytes) = take_sse_frame(&mut self.buffer) {
                let frame = String::from_utf8_lossy(&frame_bytes);
                if let Some(event) = parse_sse_computer_frame(&frame)
                    && event.is_status_snapshot()
                {
                    return Ok(Some(event));
                }
                continue;
            }
            if self.eof {
                if !self.buffer.is_empty() {
                    let trailing_bytes = std::mem::take(&mut self.buffer);
                    let trailing = String::from_utf8_lossy(&trailing_bytes);
                    if !trailing.trim().is_empty()
                        && let Some(event) = parse_sse_computer_frame(&trailing)
                        && event.is_status_snapshot()
                    {
                        return Ok(Some(event));
                    }
                }
                return Ok(None);
            }
            match self
                .response
                .chunk()
                .await
                .map_err(|err| DeskError::Transport(err.to_string()))?
            {
                Some(chunk) => {
                    self.buffer.extend_from_slice(&chunk);
                }
                None => {
                    self.eof = true;
                }
            }
        }
    }
}

fn find_sse_frame_delimiter(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'\n' && bytes[i + 1] == b'\n' {
            return Some((i, 2));
        }
        if i + 3 < bytes.len()
            && bytes[i] == b'\r'
            && bytes[i + 1] == b'\n'
            && bytes[i + 2] == b'\r'
            && bytes[i + 3] == b'\n'
        {
            return Some((i, 4));
        }
        i += 1;
    }
    None
}

fn take_sse_frame(buffer: &mut Vec<u8>) -> Option<Vec<u8>> {
    let (idx, delim_len) = find_sse_frame_delimiter(buffer)?;
    let frame = buffer[..idx].to_vec();
    buffer.drain(..idx + delim_len);
    Some(frame)
}

fn parse_sse_computer_frame(frame: &str) -> Option<BotComputerStreamEvent> {
    let mut data_lines: Vec<&str> = Vec::new();
    for line in frame.lines() {
        if line.starts_with(':') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            data_lines.push(rest.trim_start());
        }
    }
    if data_lines.is_empty() {
        return None;
    }
    let payload = data_lines.join("\n");
    serde_json::from_str::<BotComputerStreamEvent>(&payload).ok()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionProbeState {
    Granted,
    Denied,
    #[default]
    Unverifiable,
}

impl PermissionProbeState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::Denied => "denied",
            Self::Unverifiable => "unverifiable",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerStatusDto {
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub helper_available: bool,
    #[serde(default)]
    pub helper_path: Option<String>,
    #[serde(default)]
    pub accessibility_granted: bool,
    #[serde(default)]
    pub screen_recording_granted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions_verified: Option<bool>,
    #[serde(default)]
    pub accessibility_state: PermissionProbeState,
    #[serde(default)]
    pub screen_recording_state: PermissionProbeState,
    #[serde(default)]
    pub session_locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing: Option<ComputerHelperSigning>,
    #[serde(default)]
    pub active_sessions: Vec<ActiveComputerSessionDto>,
    #[serde(default)]
    pub estop_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerHelperSigning {
    Adhoc,
    DeveloperId,
    #[serde(other)]
    Unknown,
}

impl ComputerStatusDto {
    pub fn shows_adhoc_signing_notice(&self) -> bool {
        self.helper_available && self.signing == Some(ComputerHelperSigning::Adhoc)
    }

    pub fn effective_permissions_verified(&self) -> bool {
        self.helper_available && self.permissions_verified == Some(true)
    }

    pub fn effective_accessibility_state(&self) -> PermissionProbeState {
        if !self.helper_available {
            return PermissionProbeState::Unverifiable;
        }
        match self.permissions_verified {
            Some(true) => self.accessibility_state,
            Some(false) => PermissionProbeState::Unverifiable,
            None => {
                if self.accessibility_granted {
                    PermissionProbeState::Granted
                } else {
                    PermissionProbeState::Unverifiable
                }
            }
        }
    }

    pub fn effective_screen_recording_state(&self) -> PermissionProbeState {
        if !self.helper_available {
            return PermissionProbeState::Unverifiable;
        }
        match self.permissions_verified {
            Some(true) => self.screen_recording_state,
            Some(false) => PermissionProbeState::Unverifiable,
            None => {
                if self.screen_recording_granted {
                    PermissionProbeState::Granted
                } else {
                    PermissionProbeState::Unverifiable
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenComputerPermissionsRequest {
    pub pane: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenComputerPermissionsResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub pane: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResetComputerPermissionsRequest {
    pub scope: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResetComputerPermissionsResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerTakeoverRequest {
    pub mode: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerTakeoverResponse {
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub takeover_state: String,
    #[serde(default)]
    pub arbiter_owner: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerStopResponse {
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub stopped: bool,
    #[serde(default)]
    pub takeover_state: String,
    #[serde(default)]
    pub arbiter_owner: String,
}

fn validate_computer_bot_id(bot_id: &str) -> Result<&str, DeskError> {
    let trimmed = bot_id.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || matches!(trimmed, "." | "..")
    {
        return Err(DeskError::InvalidConfig(
            "bot_id must be a single non-empty path segment".to_string(),
        ));
    }
    Ok(trimmed)
}

impl DeskClient {
    pub async fn get_computer_status(&self) -> Result<ComputerStatusDto, DeskError> {
        self.get_json("api/computer/status").await
    }

    pub async fn open_computer_permissions(
        &self,
        pane: &str,
    ) -> Result<OpenComputerPermissionsResponse, DeskError> {
        let url = self.config().http_url("api/computer/permissions/open")?;
        let body = OpenComputerPermissionsRequest {
            pane: pane.to_string(),
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn reset_computer_permissions(
        &self,
        scope: &str,
    ) -> Result<ResetComputerPermissionsResponse, DeskError> {
        let url = self.config().http_url("api/computer/permissions/reset")?;
        let body = ResetComputerPermissionsRequest {
            scope: scope.to_string(),
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn set_bot_computer_takeover(
        &self,
        bot_id: &str,
        mode: &str,
    ) -> Result<ComputerTakeoverResponse, DeskError> {
        let clean_id = validate_computer_bot_id(bot_id)?;
        let mut url = self.config().http_url("api/bots")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id)
            .push("computer")
            .push("takeover");
        let body = ComputerTakeoverRequest {
            mode: mode.to_string(),
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn stop_bot_computer(&self, bot_id: &str) -> Result<ComputerStopResponse, DeskError> {
        let clean_id = validate_computer_bot_id(bot_id)?;
        let mut url = self.config().http_url("api/bots")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id)
            .push("computer")
            .push("stop");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn open_bot_computer_stream(
        &self,
        bot_id: &str,
    ) -> Result<BotComputerEventStream, DeskError> {
        let clean_id = validate_computer_bot_id(bot_id)?;
        let mut url = self.config().http_url("api/bots")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id)
            .push("computer")
            .push("stream");
        let response = self
            .authorized_stream_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let status = response.status();
        if !status.is_success() {
            let message = response.text().await.unwrap_or_else(|_| status.to_string());
            return Err(DeskError::HttpStatus {
                status: status.as_u16(),
                message,
            });
        }
        Ok(BotComputerEventStream {
            response,
            buffer: Vec::new(),
            eof: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::config::DeskConfig;

    #[test]
    fn computer_dtos_roundtrip_exact_camel_case_contract() {
        let status_json = json!({
            "platform": "macos",
            "helperAvailable": true,
            "helperPath": "/Applications/AgentFlow.app/Contents/Helpers/AgentFlowComputerUse.app",
            "accessibilityGranted": true,
            "screenRecordingGranted": false,
            "permissionsVerified": true,
            "accessibilityState": "granted",
            "screenRecordingState": "denied",
            "sessionLocked": true,
            "activeSessions": [{
                "botId": "bot-1",
                "takeoverState": "bot_active",
                "arbiterOwner": "bot",
                "activeApp": "Safari",
                "lastActionSummary": "검색 결과 화면을 확인했습니다.",
                "updatedAt": "2026-12-02T12:00:00Z"
            }],
            "estopActive": false
        });
        let status: ComputerStatusDto = serde_json::from_value(status_json.clone()).unwrap();
        assert_eq!(status.platform, "macos");
        assert!(status.helper_available);
        assert!(status.accessibility_granted);
        assert!(!status.screen_recording_granted);
        assert_eq!(status.permissions_verified, Some(true));
        assert_eq!(status.accessibility_state, PermissionProbeState::Granted);
        assert_eq!(status.screen_recording_state, PermissionProbeState::Denied);
        assert!(status.effective_permissions_verified());
        assert_eq!(
            status.effective_accessibility_state(),
            PermissionProbeState::Granted
        );
        assert_eq!(
            status.effective_screen_recording_state(),
            PermissionProbeState::Denied
        );
        assert!(status.session_locked);
        assert_eq!(status.active_sessions.len(), 1);
        assert!(status.active_sessions[0].is_active());
        assert!(!status.active_sessions[0].is_user_takeover());
        assert_eq!(serde_json::to_value(&status).unwrap(), status_json);

        let user_session = ActiveComputerSessionDto {
            bot_id: "bot-1".to_string(),
            takeover_state: "user_takeover".to_string(),
            arbiter_owner: "user".to_string(),
            active_app: Some("Notes".to_string()),
            last_action_summary: None,
            updated_at: "2026-12-02T12:01:00Z".to_string(),
        };
        assert!(user_session.is_active());
        assert!(user_session.is_user_takeover());

        let idle_session = ActiveComputerSessionDto {
            bot_id: "bot-2".to_string(),
            takeover_state: "idle".to_string(),
            arbiter_owner: "none".to_string(),
            active_app: None,
            last_action_summary: None,
            updated_at: "2026-12-02T12:01:00Z".to_string(),
        };
        assert!(!idle_session.is_active());
        assert!(!idle_session.is_user_takeover());

        let open_req = OpenComputerPermissionsRequest {
            pane: "accessibility".to_string(),
        };
        assert_eq!(
            serde_json::to_value(&open_req).unwrap(),
            json!({ "pane": "accessibility" })
        );

        let reset_req = ResetComputerPermissionsRequest {
            scope: "all".to_string(),
        };
        assert_eq!(
            serde_json::to_value(&reset_req).unwrap(),
            json!({ "scope": "all" })
        );

        let takeover_req = ComputerTakeoverRequest {
            mode: "user_takeover".to_string(),
        };
        assert_eq!(
            serde_json::to_value(&takeover_req).unwrap(),
            json!({ "mode": "user_takeover" })
        );

        let takeover_resp: ComputerTakeoverResponse = serde_json::from_value(json!({
            "botId": "bot-1",
            "takeoverState": "user_takeover",
            "arbiterOwner": "user"
        }))
        .unwrap();
        assert_eq!(takeover_resp.bot_id, "bot-1");
        assert_eq!(takeover_resp.takeover_state, "user_takeover");
        assert_eq!(takeover_resp.arbiter_owner, "user");

        let stop_resp: ComputerStopResponse = serde_json::from_value(json!({
            "botId": "bot-1",
            "stopped": true,
            "takeoverState": "idle",
            "arbiterOwner": "none"
        }))
        .unwrap();
        assert!(stop_resp.stopped);
        assert_eq!(stop_resp.takeover_state, "idle");
        assert_eq!(stop_resp.arbiter_owner, "none");
    }

    #[tokio::test]
    async fn desk_client_computer_endpoints_match_http_contract() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for idx in 0..5 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let body_text = req.split("\r\n\r\n").nth(1).unwrap_or("");
                let resp_body = match idx {
                    0 => {
                        assert!(req.starts_with("GET /api/computer/status HTTP/1.1"));
                        json!({
                            "platform": "macos",
                            "helperAvailable": true,
                            "helperPath": "/tmp/helper",
                            "accessibilityGranted": true,
                            "screenRecordingGranted": true,
                            "sessionLocked": false,
                            "activeSessions": [{
                                "botId": "bot-9",
                                "takeoverState": "bot_active",
                                "arbiterOwner": "bot",
                                "activeApp": "Finder",
                                "lastActionSummary": "파일 목록 확인",
                                "updatedAt": "2026-12-02T12:00:00Z"
                            }],
                            "estopActive": false
                        })
                        .to_string()
                    }
                    1 => {
                        assert!(req.starts_with("POST /api/computer/permissions/open HTTP/1.1"));
                        assert_eq!(
                            serde_json::from_str::<serde_json::Value>(body_text).unwrap(),
                            json!({ "pane": "screen_recording" })
                        );
                        json!({ "ok": true, "pane": "screen_recording" }).to_string()
                    }
                    2 => {
                        assert!(req.starts_with("POST /api/computer/permissions/reset HTTP/1.1"));
                        assert_eq!(
                            serde_json::from_str::<serde_json::Value>(body_text).unwrap(),
                            json!({ "scope": "all" })
                        );
                        json!({
                            "ok": true,
                            "commands": ["tccutil reset Accessibility com.agentflow.desk.computer-use"]
                        })
                        .to_string()
                    }
                    3 => {
                        assert!(req.starts_with("POST /api/bots/bot-9/computer/takeover HTTP/1.1"));
                        assert_eq!(
                            serde_json::from_str::<serde_json::Value>(body_text).unwrap(),
                            json!({ "mode": "user_takeover" })
                        );
                        json!({
                            "botId": "bot-9",
                            "takeoverState": "user_takeover",
                            "arbiterOwner": "user"
                        })
                        .to_string()
                    }
                    _ => {
                        assert!(req.starts_with("POST /api/bots/bot-9/computer/stop HTTP/1.1"));
                        assert_eq!(
                            serde_json::from_str::<serde_json::Value>(body_text).unwrap(),
                            json!({})
                        );
                        json!({
                            "botId": "bot-9",
                            "stopped": true,
                            "takeoverState": "idle",
                            "arbiterOwner": "none"
                        })
                        .to_string()
                    }
                };
                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(matches!(
            client.set_bot_computer_takeover("../bad", "stop").await,
            Err(DeskError::InvalidConfig(_))
        ));
        assert!(matches!(
            client.stop_bot_computer("a/b").await,
            Err(DeskError::InvalidConfig(_))
        ));

        let status = client.get_computer_status().await.unwrap();
        assert_eq!(status.platform, "macos");
        assert_eq!(status.active_sessions.len(), 1);
        assert_eq!(status.active_sessions[0].bot_id, "bot-9");

        let opened = client
            .open_computer_permissions("screen_recording")
            .await
            .unwrap();
        assert!(opened.ok);
        assert_eq!(opened.pane, "screen_recording");

        let reset = client.reset_computer_permissions("all").await.unwrap();
        assert!(reset.ok);
        assert_eq!(reset.commands.len(), 1);

        let takeover = client
            .set_bot_computer_takeover("bot-9", "user_takeover")
            .await
            .unwrap();
        assert_eq!(takeover.arbiter_owner, "user");
        assert_eq!(takeover.takeover_state, "user_takeover");

        let stopped = client.stop_bot_computer("bot-9").await.unwrap();
        assert!(stopped.stopped);
        assert_eq!(stopped.takeover_state, "idle");
        assert_eq!(stopped.arbiter_owner, "none");

        server.await.unwrap();
    }

    #[test]
    fn computer_status_signing_parses_optional_field_and_drives_adhoc_notice() {
        let base = json!({
            "platform": "macos",
            "helperAvailable": true,
            "accessibilityGranted": false,
            "screenRecordingGranted": true,
            "sessionLocked": false,
            "activeSessions": [],
            "estopActive": false
        });

        let legacy: ComputerStatusDto = serde_json::from_value(base.clone()).unwrap();
        assert_eq!(legacy.signing, None);
        assert!(!legacy.shows_adhoc_signing_notice());
        assert!(
            serde_json::to_value(&legacy)
                .unwrap()
                .get("signing")
                .is_none()
        );

        for (wire, expected) in [
            ("adhoc", ComputerHelperSigning::Adhoc),
            ("developer_id", ComputerHelperSigning::DeveloperId),
            ("unknown", ComputerHelperSigning::Unknown),
            ("notarized", ComputerHelperSigning::Unknown),
        ] {
            let mut value = base.clone();
            value["signing"] = json!(wire);
            let status: ComputerStatusDto = serde_json::from_value(value).unwrap();
            assert_eq!(status.signing, Some(expected), "{wire}");
            assert_eq!(
                status.shows_adhoc_signing_notice(),
                expected == ComputerHelperSigning::Adhoc,
                "{wire}"
            );
        }

        let mut adhoc_granted: ComputerStatusDto = serde_json::from_value(base.clone()).unwrap();
        adhoc_granted.signing = Some(ComputerHelperSigning::Adhoc);
        adhoc_granted.accessibility_granted = true;
        assert!(adhoc_granted.shows_adhoc_signing_notice());
        adhoc_granted.helper_available = false;
        assert!(!adhoc_granted.shows_adhoc_signing_notice());
        assert_eq!(
            serde_json::to_value(&adhoc_granted).unwrap()["signing"],
            json!("adhoc")
        );
    }

    #[test]
    fn estopped_with_none_owner_is_not_active() {
        let estopped = ActiveComputerSessionDto {
            bot_id: "bot-1".to_string(),
            takeover_state: "estopped".to_string(),
            arbiter_owner: "none".to_string(),
            active_app: None,
            last_action_summary: Some("긴급 정지".to_string()),
            updated_at: String::new(),
        };
        assert!(!estopped.is_active());
    }

    #[tokio::test]
    async fn bot_computer_sse_stream_decodes_status_events() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.starts_with("GET /api/bots/bot-7/computer/stream HTTP/1.1"));
            assert!(
                req.contains("authorization: Bearer test-token")
                    || req.contains("Authorization: Bearer test-token")
            );

            let payload = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n",
                "Connection: close\r\n\r\n",
                ": heartbeat\n\n",
                "event: status\n",
                "data: {\"type\":\"status\",\"botId\":\"bot-7\",\"takeoverState\":\"bot_active\",\"arbiterOwner\":\"bot\",\"activeApp\":\"Safari\",\"lastActionSummary\":\"화면 확인\",\"estop\":false,\"estopped\":false}\n\n",
                "event: status\n",
                "data: {\"type\":\"status\",\"botId\":\"bot-7\",\"takeoverState\":\"estopped\",\"arbiterOwner\":\"none\",\"activeApp\":null,\"estop\":true,\"estopped\":true}\n\n"
            );
            stream.write_all(payload.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let mut sse = client.open_bot_computer_stream("bot-7").await.unwrap();

        let first = sse.next_event().await.unwrap().expect("first status event");
        let first_session = first.to_session();
        assert!(first_session.is_active());
        assert_eq!(first_session.active_app.as_deref(), Some("Safari"));

        let second = sse
            .next_event()
            .await
            .unwrap()
            .expect("second status event");
        let second_session = second.to_session();
        assert!(!second_session.is_active());
        assert_eq!(second_session.takeover_state, "estopped");

        assert!(sse.next_event().await.unwrap().is_none());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn sse_byte_buffer_preserves_multibyte_korean_across_split_chunks() {
        let summary = "검색 결과 화면을 확인했습니다.";
        let raw_frame = format!(
            "event: status\r\ndata: {{\"type\":\"status\",\"botId\":\"bot-ko\",\"takeoverState\":\"bot_active\",\"arbiterOwner\":\"bot\",\"activeApp\":\"Safari\",\"lastActionSummary\":\"{summary}\",\"estop\":false,\"estopped\":false}}\r\n\r\n"
        );
        let raw_bytes = raw_frame.as_bytes();
        let korean_pos = raw_frame.find("화면").unwrap();
        let split_at = korean_pos + 1;
        assert!(std::str::from_utf8(&raw_bytes[..split_at]).is_err());

        let mut buf = Vec::new();
        buf.extend_from_slice(&raw_bytes[..split_at]);
        assert!(take_sse_frame(&mut buf).is_none());
        buf.extend_from_slice(&raw_bytes[split_at..]);
        let frame_bytes = take_sse_frame(&mut buf).expect("complete frame");
        let parsed = parse_sse_computer_frame(&String::from_utf8_lossy(&frame_bytes))
            .expect("valid json event");
        assert_eq!(parsed.last_action_summary.as_deref(), Some(summary));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let part1 = raw_bytes[..split_at].to_vec();
        let part2 = raw_bytes[split_at..].to_vec();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut req_buf = [0u8; 4096];
            let _ = stream.read(&mut req_buf).await.unwrap();
            let headers =
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            stream.write_all(headers.as_bytes()).await.unwrap();
            stream.write_all(&part1).await.unwrap();
            stream.flush().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            stream.write_all(&part2).await.unwrap();
            stream.flush().await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let mut sse = client.open_bot_computer_stream("bot-ko").await.unwrap();
        let ev = sse.next_event().await.unwrap().expect("decoded event");
        assert_eq!(ev.last_action_summary.as_deref(), Some(summary));
        assert!(
            !ev.last_action_summary
                .as_deref()
                .unwrap()
                .contains('\u{FFFD}')
        );
        assert!(sse.next_event().await.unwrap().is_none());
        server.await.unwrap();
    }

    #[test]
    fn permission_probe_state_distinguishes_unverifiable_from_denied() {
        let legacy: ComputerStatusDto = serde_json::from_value(serde_json::json!({
            "platform": "macos",
            "helperAvailable": false,
            "accessibilityGranted": false,
            "screenRecordingGranted": false,
            "sessionLocked": false,
            "activeSessions": [],
            "estopActive": false
        }))
        .unwrap();
        assert_eq!(
            legacy.effective_accessibility_state(),
            PermissionProbeState::Unverifiable
        );
        assert_eq!(
            legacy.effective_screen_recording_state(),
            PermissionProbeState::Unverifiable
        );

        let legacy_granted_json = serde_json::json!({
            "platform": "macos",
            "helperAvailable": true,
            "accessibilityGranted": true,
            "screenRecordingGranted": false,
            "sessionLocked": false,
            "activeSessions": [],
            "estopActive": false
        });
        let legacy_granted: ComputerStatusDto =
            serde_json::from_value(legacy_granted_json.clone()).unwrap();
        assert_eq!(legacy_granted.permissions_verified, None);
        assert_eq!(
            legacy_granted.accessibility_state,
            PermissionProbeState::Unverifiable
        );
        assert_eq!(
            legacy_granted.screen_recording_state,
            PermissionProbeState::Unverifiable
        );
        assert!(!legacy_granted.effective_permissions_verified());
        assert_eq!(
            legacy_granted.effective_accessibility_state(),
            PermissionProbeState::Granted
        );
        assert_eq!(
            legacy_granted.effective_screen_recording_state(),
            PermissionProbeState::Unverifiable
        );
        let mut expected_legacy_wire = legacy_granted_json;
        expected_legacy_wire["helperPath"] = serde_json::Value::Null;
        expected_legacy_wire["accessibilityState"] = serde_json::json!("unverifiable");
        expected_legacy_wire["screenRecordingState"] = serde_json::json!("unverifiable");
        assert_eq!(
            serde_json::to_value(&legacy_granted).unwrap(),
            expected_legacy_wire
        );

        let unverified_json = serde_json::json!({
            "platform": "macos",
            "helperAvailable": true,
            "helperPath": null,
            "accessibilityGranted": false,
            "screenRecordingGranted": false,
            "permissionsVerified": false,
            "accessibilityState": "unverifiable",
            "screenRecordingState": "unverifiable",
            "sessionLocked": false,
            "activeSessions": [],
            "estopActive": false
        });
        let unverified: ComputerStatusDto =
            serde_json::from_value(unverified_json.clone()).unwrap();
        assert_eq!(unverified.permissions_verified, Some(false));
        assert!(!unverified.effective_permissions_verified());
        assert_eq!(
            unverified.effective_accessibility_state(),
            PermissionProbeState::Unverifiable
        );
        assert_eq!(
            unverified.effective_screen_recording_state(),
            PermissionProbeState::Unverifiable
        );
        assert_eq!(serde_json::to_value(&unverified).unwrap(), unverified_json);

        let verified: ComputerStatusDto = serde_json::from_value(serde_json::json!({
            "platform": "macos",
            "helperAvailable": true,
            "accessibilityGranted": false,
            "screenRecordingGranted": true,
            "permissionsVerified": true,
            "accessibilityState": "denied",
            "screenRecordingState": "granted",
            "sessionLocked": false,
            "activeSessions": [],
            "estopActive": false
        }))
        .unwrap();
        assert_eq!(
            verified.effective_accessibility_state(),
            PermissionProbeState::Denied
        );
        assert_eq!(
            verified.effective_screen_recording_state(),
            PermissionProbeState::Granted
        );

        let stale_missing_helper = ComputerStatusDto {
            helper_available: false,
            ..verified
        };
        assert_eq!(
            stale_missing_helper.effective_accessibility_state(),
            PermissionProbeState::Unverifiable
        );
        assert_eq!(
            stale_missing_helper.effective_screen_recording_state(),
            PermissionProbeState::Unverifiable
        );
    }
}
