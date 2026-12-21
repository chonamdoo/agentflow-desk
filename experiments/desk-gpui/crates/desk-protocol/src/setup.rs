use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::types::ProviderRegistry;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupSettings {
    #[serde(default)]
    pub completed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupCheckState {
    Ok,
    Warning,
    Missing,
    Error,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupCommand {
    pub kind: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrokenExecutableCode {
    DanglingLink,
    NotExecutable,
    ShimTargetMissing,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokenExecutable {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<BrokenExecutableCode>,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupCheck {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub state: SetupCheckState,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub executable_path: Option<String>,
    #[serde(default)]
    pub logged_in: Option<bool>,
    #[serde(default)]
    pub auth_method: Option<String>,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(default)]
    pub login_expires_at: Option<String>,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default)]
    pub broken: Vec<BrokenExecutable>,
    #[serde(default)]
    pub fix: Option<SetupCommand>,
    #[serde(default)]
    pub login_deferred_to_session: bool,
    #[serde(default)]
    pub duration_ms: u64,
}

impl SetupCheck {
    pub fn is_provider_ready(&self) -> bool {
        if !self.installed {
            return false;
        }
        match self.state {
            SetupCheckState::Ok => self.logged_in != Some(false),
            SetupCheckState::Warning => self.logged_in == Some(true),
            SetupCheckState::Missing | SetupCheckState::Error | SetupCheckState::Unknown => false,
        }
    }

    pub fn is_broken_install(&self) -> bool {
        !self.installed && !self.broken.is_empty()
    }

    pub fn shadowed_broken_count(&self) -> usize {
        if self.installed { self.broken.len() } else { 0 }
    }

    pub fn is_neutral_unverified(&self) -> bool {
        self.installed
            && self.logged_in.is_none()
            && matches!(self.state, SetupCheckState::Unknown | SetupCheckState::Ok)
            && self.login_deferred_to_session
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupWarning {
    pub id: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatusResponse {
    #[serde(default)]
    pub checked_at: Option<String>,
    #[serde(default)]
    pub setup_completed: bool,
    #[serde(default)]
    pub setup: Option<SetupSettings>,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub checks: Vec<SetupCheck>,
    #[serde(default)]
    pub warnings: Vec<SetupWarning>,
}

impl SetupStatusResponse {
    pub fn is_completed(&self) -> bool {
        self.setup_completed || self.setup.as_ref().is_some_and(|s| s.completed)
    }

    pub fn check_by_id(&self, id: &str) -> Option<&SetupCheck> {
        self.checks.iter().find(|check| check.id == id)
    }

    pub fn ready_primary_provider_count(&self, registry: &ProviderRegistry) -> usize {
        registry
            .ids()
            .into_iter()
            .filter(|id| {
                self.check_by_id(id)
                    .is_some_and(|check| check.is_provider_ready())
            })
            .count()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupCompleteResponse {
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub setup_completed: Option<bool>,
    #[serde(default)]
    pub setup: Option<SetupSettings>,
}

impl SetupCompleteResponse {
    pub fn is_completed(&self) -> bool {
        self.setup_completed.unwrap_or(false)
            || self.setup.as_ref().is_some_and(|s| s.completed)
            || self.ok.unwrap_or(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupLoginCommandResponse {
    pub tool: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

impl SetupLoginCommandResponse {
    pub fn full_command_line(&self) -> String {
        let base = self.command.trim();
        if self.args.is_empty() || base.split_whitespace().count() > 1 {
            return base.to_string();
        }
        let mut parts = Vec::with_capacity(1 + self.args.len());
        parts.push(base);
        for arg in &self.args {
            let trimmed = arg.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed);
            }
        }
        parts.join(" ")
    }
}

pub fn is_setup_completed_in_settings(settings: &Value) -> bool {
    let nested = settings
        .get("setup")
        .and_then(|s| s.get("completed"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let flat = settings
        .get("setupCompleted")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    nested || flat
}

fn validate_setup_tool_id(tool: &str) -> Result<&str, DeskError> {
    let clean = tool.trim();
    if clean.is_empty()
        || !clean
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(DeskError::InvalidConfig(format!(
            "setup tool id must be alphanumeric/hyphen/underscore: {clean}"
        )));
    }
    Ok(clean)
}

impl DeskClient {
    fn setup_login_url(&self, tool: &str) -> Result<Url, DeskError> {
        let clean = validate_setup_tool_id(tool)?;
        let mut url = self.config().http_url("api/setup/login")?;
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?;
            segs.push(clean);
        }
        Ok(url)
    }

    pub async fn get_setup_status(&self, refresh: bool) -> Result<SetupStatusResponse, DeskError> {
        self.setup_status_request(refresh, false)
            .await
            .map(|(status, _)| status)
    }

    pub async fn get_scoped_setup_status(
        &self,
        refresh: bool,
    ) -> Result<(SetupStatusResponse, Option<String>), DeskError> {
        self.setup_status_request(refresh, true).await
    }

    async fn setup_status_request(
        &self,
        refresh: bool,
        scoped: bool,
    ) -> Result<(SetupStatusResponse, Option<String>), DeskError> {
        let mut url = self.config().http_url("api/setup/status")?;
        if refresh {
            url.query_pairs_mut().append_pair("refresh", "1");
        }
        if scoped {
            url.query_pairs_mut().append_pair("recovery", "1");
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let raw: Value = decode_json_response(response).await?;
        let scope = raw["setupRecoveryScope"]
            .as_str()
            .filter(|s| {
                scoped
                    && raw["setupCompleted"].is_boolean()
                    && s.len() == 64
                    && s.bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            })
            .map(str::to_owned);
        Ok((serde_json::from_value(raw)?, scope))
    }

    pub async fn complete_setup(&self) -> Result<SetupCompleteResponse, DeskError> {
        self.complete_scoped_setup(None).await
    }

    pub async fn complete_scoped_setup(
        &self,
        scope: Option<&str>,
    ) -> Result<SetupCompleteResponse, DeskError> {
        let url = self.config().http_url("api/setup/complete")?;
        let mut body = json!({});
        if let Some(scope) = scope {
            body["setupRecoveryScope"] = json!(scope);
        }
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn setup_login_command(
        &self,
        tool: &str,
    ) -> Result<SetupLoginCommandResponse, DeskError> {
        let url = self.setup_login_url(tool)?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DeskConfig;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_server(
        expected_method: &'static str,
        expected_path: &'static str,
        response_body: String,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 4096];
            let n = socket.read(&mut buf).await.expect("read");
            let req = String::from_utf8_lossy(&buf[..n]);
            let first_line = req.lines().next().unwrap_or("");
            assert!(
                first_line.starts_with(&format!("{expected_method} {expected_path} ")),
                "unexpected request line: {first_line}"
            );
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            socket.write_all(reply.as_bytes()).await.expect("write");
        });
        (format!("http://127.0.0.1:{}", addr.port()), handle)
    }

    #[tokio::test]
    async fn setup_recovery_accepts_only_explicit_valid_scopes_and_completion_flags() {
        let scope = "a".repeat(64);
        for (payload, expected) in [
            (
                json!({"ready":true,"setupCompleted":false,"setupRecoveryScope":scope}),
                Some(scope.clone()),
            ),
            (json!({"ready":true,"setupCompleted":false}), None),
            (
                json!({"ready":true,"setupCompleted":false,"setupRecoveryScope":scope.to_ascii_uppercase()}),
                None,
            ),
            (json!({"ready":true,"setupRecoveryScope":scope}), None),
            (
                json!({"setupCompleted":false,"setupRecoveryScope":"../invalid"}),
                None,
            ),
        ] {
            let (base_url, handle) =
                spawn_mock_server("GET", "/api/setup/status?recovery=1", payload.to_string()).await;
            let client =
                DeskClient::new(DeskConfig::new(&base_url, "test-token").unwrap()).unwrap();
            let (_, actual) = client.get_scoped_setup_status(false).await.unwrap();
            handle.await.unwrap();
            assert_eq!(actual, expected);
        }
    }

    #[tokio::test]
    async fn setup_recovery_rejects_non_boolean_completion_with_valid_scope() {
        let payload =
            json!({"ready":true,"setupCompleted":"false","setupRecoveryScope":"a".repeat(64)});
        let (base_url, handle) =
            spawn_mock_server("GET", "/api/setup/status?recovery=1", payload.to_string()).await;
        let client = DeskClient::new(DeskConfig::new(&base_url, "test-token").unwrap()).unwrap();
        assert!(matches!(
            client.get_scoped_setup_status(false).await,
            Err(DeskError::Decode(_))
        ));
        handle.await.unwrap();
    }

    #[test]
    fn setup_status_deserializes_full_and_unknown_states() {
        let payload = json!({
            "checkedAt": "2026-12-01T11:00:00Z",
            "setupCompleted": false,
            "ready": false,
            "checks": [
                {
                    "id": "claude",
                    "label": "Claude Code",
                    "state": "missing",
                    "installed": true,
                    "version": "1.0.40",
                    "executablePath": "/usr/local/bin/claude",
                    "loggedIn": false,
                    "authMethod": null,
                    "account": null,
                    "loginExpiresAt": null,
                    "message": "로그인이 필요합니다",
                    "fix": {
                        "kind": "login",
                        "command": "claude",
                        "args": ["login"]
                    },
                    "durationMs": 42
                },
                {
                    "id": "codex",
                    "label": "Codex",
                    "state": "ok",
                    "installed": true,
                    "version": "0.14.0",
                    "executablePath": "/usr/local/bin/codex",
                    "loggedIn": true,
                    "authMethod": "subscription",
                    "account": "dev@example.com",
                    "loginExpiresAt": null,
                    "message": "로그인됨",
                    "fix": null,
                    "durationMs": 31
                },
                {
                    "id": "agy",
                    "label": "Antigravity (agy)",
                    "state": "unknown",
                    "installed": true,
                    "version": "1.5.20",
                    "executablePath": "/usr/local/bin/agy",
                    "loggedIn": null,
                    "authMethod": null,
                    "account": null,
                    "loginExpiresAt": null,
                    "loginDeferredToSession": true,
                    "message": "세션 시작 시 확인",
                    "fix": {
                        "kind": "login",
                        "command": "agy",
                        "args": ["acp", "--login"]
                    },
                    "durationMs": 5
                }
            ],
            "warnings": []
        });

        let registry = ProviderRegistry::new(vec![
            crate::types::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                ..Default::default()
            },
            crate::types::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                ..Default::default()
            },
            crate::types::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                login_deferred_to_session: true,
                ..Default::default()
            },
        ]);

        let parsed: SetupStatusResponse = serde_json::from_value(payload).expect("deserialize");
        assert!(!parsed.is_completed());
        assert_eq!(parsed.checks.len(), 3);
        assert_eq!(parsed.ready_primary_provider_count(&registry), 1);
        assert!(!parsed.checks[0].is_provider_ready());
        assert!(parsed.checks[1].is_provider_ready());
        assert!(!parsed.checks[2].is_provider_ready());
        assert!(parsed.checks[2].is_neutral_unverified());
        assert_eq!(parsed.checks[2].state, SetupCheckState::Unknown);
    }

    #[test]
    fn broken_copies_round_trip_server_bytes_and_tolerate_unknown_codes() {
        let server_bytes = concat!(
            r#"[{"path":"/fake/bin/claude","code":"dangling_link","reason":"없는 파일을 가리킵니다","target":"/fake/bin/../lib/cli.js"},"#,
            r#"{"path":"/fake/bin/codex","code":"not_executable","reason":"실행 권한이 없습니다"},"#,
            r#"{"path":"C:\\npm\\agy.cmd","code":"shim_target_missing","reason":"없는 패키지 파일을 가리킵니다","target":"C:\\npm\\node_modules\\cli.js"}]"#,
        );
        let parsed: Vec<BrokenExecutable> = serde_json::from_str(server_bytes).expect("broken");
        assert_eq!(
            parsed.iter().map(|b| b.code).collect::<Vec<_>>(),
            vec![
                Some(BrokenExecutableCode::DanglingLink),
                Some(BrokenExecutableCode::NotExecutable),
                Some(BrokenExecutableCode::ShimTargetMissing),
            ]
        );
        assert_eq!(parsed[1].target, None);
        assert_eq!(
            serde_json::to_string(&parsed).expect("serialize"),
            server_bytes
        );

        let lenient: Vec<BrokenExecutable> = serde_json::from_value(json!([
            {"path": "/a/claude", "code": "future_code", "reason": "r"},
            {"path": "/b/claude", "reason": "r", "target": null}
        ]))
        .expect("lenient");
        assert_eq!(lenient[0].code, Some(BrokenExecutableCode::Unknown));
        assert_eq!(lenient[1].code, None);
        assert_eq!(lenient[1].target, None);

        let broken_install: SetupCheck = serde_json::from_value(json!({
            "id": "claude",
            "label": "Claude Code",
            "state": "error",
            "installed": false,
            "version": null,
            "executablePath": null,
            "loggedIn": null,
            "authMethod": null,
            "account": null,
            "loginExpiresAt": null,
            "message": "Claude Code가 설치되어 있지만 깨졌습니다",
            "broken": [{"path": "/fake/bin/claude", "code": "dangling_link", "reason": "없는 파일을 가리킵니다"}],
            "fix": {"kind": "install", "command": "npm install -g @anthropic-ai/claude-code"},
            "durationMs": 1
        }))
        .expect("broken install");
        assert!(broken_install.is_broken_install());
        assert_eq!(broken_install.shadowed_broken_count(), 0);
        assert!(!broken_install.is_provider_ready());

        let shadowed = SetupCheck {
            installed: true,
            state: SetupCheckState::Ok,
            logged_in: Some(true),
            ..broken_install.clone()
        };
        assert!(!shadowed.is_broken_install());
        assert_eq!(shadowed.shadowed_broken_count(), 1);

        let missing = SetupCheck {
            broken: Vec::new(),
            state: SetupCheckState::Missing,
            ..broken_install
        };
        assert!(!missing.is_broken_install());
        assert_eq!(missing.shadowed_broken_count(), 0);
    }

    #[test]
    fn setup_completed_compat_reads_both_flat_and_nested_settings() {
        assert!(!is_setup_completed_in_settings(&json!({})));
        assert!(is_setup_completed_in_settings(&json!({
            "setupCompleted": true
        })));
        assert!(is_setup_completed_in_settings(&json!({
            "setup": { "completed": true }
        })));
        assert!(!is_setup_completed_in_settings(&json!({
            "setup": { "completed": false },
            "setupCompleted": false
        })));

        let nested_resp: SetupCompleteResponse = serde_json::from_value(json!({
            "setup": { "completed": true, "completedAt": "2026-12-01T11:00:00Z" }
        }))
        .expect("nested");
        assert!(nested_resp.is_completed());

        let flat_resp: SetupCompleteResponse = serde_json::from_value(json!({
            "setupCompleted": true
        }))
        .expect("flat");
        assert!(flat_resp.is_completed());
    }

    #[test]
    fn setup_login_command_formats_split_and_joined_forms() {
        let joined = SetupLoginCommandResponse {
            tool: "agy".to_string(),
            command: "agy acp --login".to_string(),
            args: Vec::new(),
        };
        assert_eq!(joined.full_command_line(), "agy acp --login");

        let split = SetupLoginCommandResponse {
            tool: "agy".to_string(),
            command: "agy".to_string(),
            args: vec!["acp".to_string(), "--login".to_string()],
        };
        assert_eq!(split.full_command_line(), "agy acp --login");

        let redundant = SetupLoginCommandResponse {
            tool: "claude".to_string(),
            command: "claude login".to_string(),
            args: vec!["login".to_string()],
        };
        assert_eq!(redundant.full_command_line(), "claude login");
    }

    #[tokio::test]
    async fn client_setup_endpoints_send_expected_requests() {
        let status_body = json!({
            "checkedAt": "2026-12-01T11:00:00Z",
            "setupCompleted": false,
            "ready": false,
            "checks": [],
            "warnings": []
        })
        .to_string();
        let (base_url, handle) =
            spawn_mock_server("GET", "/api/setup/status?refresh=1", status_body).await;
        let cfg = DeskConfig::new(&base_url, "test-token").expect("config");
        let client = DeskClient::new(cfg).expect("client");
        let res = client.get_setup_status(true).await.expect("status");
        handle.await.expect("join");
        assert!(!res.is_completed());

        let complete_body = json!({
            "setupCompleted": true,
            "setup": { "completed": true }
        })
        .to_string();
        let (base_url, handle) =
            spawn_mock_server("POST", "/api/setup/complete", complete_body).await;
        let cfg = DeskConfig::new(&base_url, "test-token").expect("config");
        let client = DeskClient::new(cfg).expect("client");
        let res = client.complete_setup().await.expect("complete");
        handle.await.expect("join");
        assert!(res.is_completed());

        let login_body = json!({
            "tool": "claude",
            "command": "claude login",
            "args": ["login"]
        })
        .to_string();
        let (base_url, handle) =
            spawn_mock_server("POST", "/api/setup/login/claude", login_body).await;
        let cfg = DeskConfig::new(&base_url, "test-token").expect("config");
        let client = DeskClient::new(cfg).expect("client");
        let res = client.setup_login_command("claude").await.expect("login");
        handle.await.expect("join");
        assert_eq!(res.full_command_line(), "claude login");

        let invalid = client.setup_login_command("../etc").await;
        assert!(invalid.is_err());
    }
}
