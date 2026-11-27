use std::time::Duration;

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

const AF_PROJECT_ADD_TIMEOUT: Duration = Duration::from_secs(60);
const PROJECT_CLONE_TIMEOUT: Duration = Duration::from_secs(120);

/// Pinned abort target for Model 12 R8.
///
/// Intentionally omits any `Card`/`Origin` variant so UI retry can never accidentally
/// cancel a newer run started on the same card.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AbortTarget {
    Run { project: String, run: String },
    Request { project: String, request_id: String },
}

impl AbortTarget {
    /// Returns a compact human-facing identifier for target badges (`run` or `request_id`).
    pub fn display_target_id(&self) -> &str {
        match self {
            Self::Run { run, .. } => run,
            Self::Request { request_id, .. } => request_id,
        }
    }

    /// Returns the project identifier associated with this target.
    pub fn project(&self) -> &str {
        match self {
            Self::Run { project, .. } | Self::Request { project, .. } => project,
        }
    }
}

/// Project identity returned by `POST /api/af/project-add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfProjectRef {
    pub id: String,
    pub path: String,
}

/// Kit status returned by `POST /api/af/project-add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfKitSummary {
    pub action: String,
    pub version: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// Registration receipt attached to `POST /api/af/project-add` responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfProjectRegistration {
    pub project: AfProjectRef,
    pub added: bool,
    pub kit: AfKitSummary,
}

/// Wire payload returned by `POST /api/projects/clone`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneProjectResponse {
    pub path: String,
}

/// Wire payload returned by Desk's `POST /api/af/:op` routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfOperationResult {
    pub code: i32,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default, alias = "timed_out")]
    pub timed_out: bool,
    #[serde(default)]
    pub requested: Option<String>,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
    #[serde(default)]
    pub registration: Option<AfProjectRegistration>,
}

/// Classified Model 12 outcome of an `af abort` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfAbortOutcome {
    Exit0AlreadyDone,
    Exit0Converged,
    Exit4Durable,
    Exit4PendingDurability,
    Rejected(i32),
    UnknownOutcome,
}

/// Classifies an `af abort` response according to Model 12 (§6.2).
pub fn parse_af_abort_outcome(res: Result<AfOperationResult, DeskError>) -> AfAbortOutcome {
    let Ok(op) = res else {
        return AfAbortOutcome::UnknownOutcome;
    };
    if op.timed_out {
        return AfAbortOutcome::UnknownOutcome;
    }
    match op.code {
        0 => {
            if stdout_json_indicates_already_done(&op.stdout) {
                AfAbortOutcome::Exit0AlreadyDone
            } else {
                AfAbortOutcome::Exit0Converged
            }
        }
        4 => {
            if stdout_json_confirms_durable_exit4(&op.stdout) {
                AfAbortOutcome::Exit4Durable
            } else {
                AfAbortOutcome::Exit4PendingDurability
            }
        }
        1 | 2 | 3 | 78 => AfAbortOutcome::Rejected(op.code),
        _ => AfAbortOutcome::UnknownOutcome,
    }
}

fn parse_stdout_json(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return Some(val);
    }
    for line in trimmed.lines().rev() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(candidate) {
            return Some(val);
        }
    }
    None
}

fn stdout_json_indicates_already_done(stdout: &str) -> bool {
    let Some(val) = parse_stdout_json(stdout) else {
        return false;
    };
    val.get("already")
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("done"))
}

fn stdout_json_confirms_durable_exit4(stdout: &str) -> bool {
    let Some(val) = parse_stdout_json(stdout) else {
        return false;
    };
    let Some(pending) = val.get("pending").and_then(Value::as_array) else {
        return false;
    };
    !pending
        .iter()
        .any(|entry| entry.as_str() == Some("intent_durability"))
}

#[derive(Serialize)]
struct AbortRunBody<'a> {
    project: &'a str,
    run: &'a str,
}

#[derive(Serialize)]
struct AbortRequestBody<'a> {
    project: &'a str,
    request_id: &'a str,
}

#[derive(Serialize)]
struct CloneProjectBody<'a> {
    url: &'a str,
}

#[derive(Serialize)]
struct ProjectAddBody<'a> {
    path: &'a str,
}

/// Validates and trims a local project path before invoking `project-add`.
pub fn validate_project_path(raw: &str) -> Result<String, DeskError> {
    if raw.contains('\0') {
        return Err(DeskError::InvalidConfig(
            "project path must not contain NUL bytes".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(DeskError::InvalidConfig(
            "project path must be non-empty and must not start with '-'".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Validates and trims a Git clone URL or `owner/repo` shorthand before invoking `/api/projects/clone`.
pub fn validate_clone_url(raw: &str) -> Result<String, DeskError> {
    if raw.contains('\0') {
        return Err(DeskError::InvalidConfig(
            "clone url must not contain NUL bytes".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(DeskError::InvalidConfig(
            "clone url must be non-empty, have no whitespace, and not start with '-'".to_string(),
        ));
    }
    if !is_valid_clone_url(trimmed) {
        return Err(DeskError::InvalidConfig(
            "clone url must be https://, http://, ssh://, file://, git@host:path, or owner/repo"
                .to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

fn is_valid_clone_url(value: &str) -> bool {
    if let Some((owner, repo)) = value.split_once('/')
        && !repo.contains('/')
        && is_slug_segment(owner)
        && is_slug_segment(repo)
    {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .or_else(|| lower.strip_prefix("ssh://"))
        .or_else(|| lower.strip_prefix("file://"))
    {
        return has_non_empty_repo_tail(rest);
    }
    if let Some(after_at) = value.strip_prefix("git@")
        && let Some((host, path)) = after_at.split_once(':')
    {
        return !host.is_empty() && !host.contains('/') && has_non_empty_repo_tail(path);
    }
    false
}

fn is_slug_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn has_non_empty_repo_tail(rest: &str) -> bool {
    let trimmed = rest.trim_end_matches('/');
    if trimmed.is_empty() {
        return false;
    }
    let last = trimmed.rsplit(['/', ':']).next().unwrap_or("");
    let repo_name = last.strip_suffix(".git").unwrap_or(last);
    !repo_name.is_empty() && repo_name != "." && repo_name != ".."
}

fn interpret_project_add_result(op: AfOperationResult) -> Result<Option<String>, DeskError> {
    if op.timed_out {
        return Err(DeskError::Protocol(
            "프로젝트 추가 요청 시간이 초과되었습니다.".to_string(),
        ));
    }
    if op.code != 0 {
        let raw_detail = if !op.stderr.trim().is_empty() {
            op.stderr.trim()
        } else {
            op.stdout.trim()
        };
        let detail = raw_detail
            .strip_prefix("af:")
            .map(str::trim_start)
            .unwrap_or(raw_detail);
        if op.code == 78 || detail.contains("kit_upgrade_blocked") {
            return Err(DeskError::Protocol(if detail.is_empty() {
                "미완료 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다 (종료 코드 78)."
                    .to_string()
            } else {
                format!(
                    "미완료 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다 (종료 코드 {}): {detail}",
                    op.code
                )
            }));
        }
        return Err(DeskError::Protocol(if detail.is_empty() {
            format!("프로젝트 추가에 실패했습니다 (종료 코드 {}).", op.code)
        } else {
            format!(
                "프로젝트 추가에 실패했습니다 (종료 코드 {}): {detail}",
                op.code
            )
        }));
    }
    if let Some(reg) = op.registration {
        if reg.kit.action == "blocked" {
            return Err(DeskError::Protocol(
                "미완료 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다.".to_string(),
            ));
        }
        if reg.project.id.trim().is_empty() {
            return Err(DeskError::Protocol(
                "서버가 비어 있는 프로젝트 ID를 반환했습니다.".to_string(),
            ));
        }
        return Ok(Some(reg.project.id));
    }
    if let Some(val) = parse_stdout_json(&op.stdout) {
        if val
            .get("kit")
            .and_then(|k| k.get("action"))
            .and_then(Value::as_str)
            == Some("blocked")
        {
            return Err(DeskError::Protocol(
                "미완료 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다.".to_string(),
            ));
        }
        let project_id = val
            .get("project")
            .and_then(|p| p.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        return Ok(project_id);
    }
    Ok(None)
}

impl DeskClient {
    /// Clones a Git repository via `POST /api/projects/clone` and returns the local folder path.
    pub async fn clone_project(&self, url: &str) -> Result<String, DeskError> {
        let clean_url = validate_clone_url(url)?;
        let endpoint = self.config().http_url("api/projects/clone")?;
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .timeout(PROJECT_CLONE_TIMEOUT)
            .json(&CloneProjectBody { url: &clean_url })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let parsed: CloneProjectResponse = decode_json_response(response).await?;
        let path = parsed.path.trim().to_string();
        if path.is_empty() {
            return Err(DeskError::Protocol(
                "저장소 클론 경로를 받아오지 못했습니다.".to_string(),
            ));
        }
        Ok(path)
    }

    /// Registers a project path via `POST /api/af/project-add` and returns its project id if provided.
    pub async fn add_project_by_path(&self, path: &str) -> Result<Option<String>, DeskError> {
        let clean_path = validate_project_path(path)?;
        let endpoint = self.config().http_url("api/af/project-add")?;
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .json(&ProjectAddBody { path: &clean_path })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let op: AfOperationResult = decode_json_response(response).await?;
        interpret_project_add_result(op)
    }

    /// Sends a pinned abort request (`POST /api/af/abort-run` or `POST /api/af/abort`).
    pub async fn post_af_abort(
        &self,
        target: &AbortTarget,
    ) -> Result<AfOperationResult, DeskError> {
        let (url, request_builder) = match target {
            AbortTarget::Run { project, run } => {
                if project.trim().is_empty() || run.trim().is_empty() {
                    return Err(DeskError::InvalidConfig(
                        "abort run target requires non-empty project and run".to_string(),
                    ));
                }
                let url = self.config().http_url("api/af/abort-run")?;
                let req = self
                    .authorized_request(Method::POST, url.clone())?
                    .json(&AbortRunBody { project, run });
                (url, req)
            }
            AbortTarget::Request {
                project,
                request_id,
            } => {
                if project.trim().is_empty() || request_id.trim().is_empty() {
                    return Err(DeskError::InvalidConfig(
                        "abort request target requires non-empty project and request_id"
                            .to_string(),
                    ));
                }
                let url = self.config().http_url("api/af/abort")?;
                let req = self
                    .authorized_request(Method::POST, url.clone())?
                    .json(&AbortRequestBody {
                        project,
                        request_id,
                    });
                (url, req)
            }
        };
        let _ = url;
        let response = request_builder
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeskConfig;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn op(code: i32, stdout: &str, timed_out: bool) -> AfOperationResult {
        AfOperationResult {
            code,
            stdout: stdout.to_string(),
            stderr: String::new(),
            timed_out,
            requested: None,
            origin: None,
            run: None,
            registration: None,
        }
    }

    #[test]
    fn af_ops_classifies_exit0_already_done_vs_converged() {
        assert_eq!(
            parse_af_abort_outcome(Ok(op(0, r#"{"already":"done"}"#, false))),
            AfAbortOutcome::Exit0AlreadyDone
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(0, r#"{"aborted":true}"#, false))),
            AfAbortOutcome::Exit0Converged
        );
    }

    #[test]
    fn af_ops_classifies_exit4_pending_durability_conservatively() {
        assert_eq!(
            parse_af_abort_outcome(Ok(op(
                4,
                r#"{"pending":["intent_durability","scope_empty"]}"#,
                false
            ))),
            AfAbortOutcome::Exit4PendingDurability
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(4, r#"{"pending":["scope_empty"]}"#, false))),
            AfAbortOutcome::Exit4Durable
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(4, "not-json", false))),
            AfAbortOutcome::Exit4PendingDurability
        );
    }

    #[test]
    fn af_ops_classifies_rejections_and_unknown_outcomes() {
        for code in [1, 2, 3, 78] {
            assert_eq!(
                parse_af_abort_outcome(Ok(op(code, "", false))),
                AfAbortOutcome::Rejected(code)
            );
        }
        assert_eq!(
            parse_af_abort_outcome(Ok(op(75, "", false))),
            AfAbortOutcome::UnknownOutcome
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(0, "", true))),
            AfAbortOutcome::UnknownOutcome
        );
        assert_eq!(
            parse_af_abort_outcome(Err(DeskError::Transport("eof".to_string()))),
            AfAbortOutcome::UnknownOutcome
        );
        assert_eq!(
            parse_af_abort_outcome(Err(DeskError::SessionRevoked)),
            AfAbortOutcome::UnknownOutcome
        );
    }

    #[test]
    fn validates_project_paths_and_clone_urls() {
        assert!(validate_project_path("").is_err());
        assert!(validate_project_path("   ").is_err());
        assert!(validate_project_path("--rebind").is_err());
        assert!(validate_project_path("/tmp/foo\0bar").is_err());
        assert_eq!(
            validate_project_path("  /tmp/af-repos/proj-1  ").unwrap(),
            "/tmp/af-repos/proj-1"
        );

        assert!(validate_clone_url("").is_err());
        assert!(validate_clone_url("-u/evil").is_err());
        assert!(validate_clone_url("https://github.com/a/b c").is_err());
        assert!(validate_clone_url("not-a-repo").is_err());
        assert_eq!(
            validate_clone_url("  https://github.com/owner/repo  ").unwrap(),
            "https://github.com/owner/repo"
        );
        assert_eq!(
            validate_clone_url("git@github.com:owner/repo.git").unwrap(),
            "git@github.com:owner/repo.git"
        );
        assert_eq!(validate_clone_url("owner/repo").unwrap(), "owner/repo");
    }

    #[test]
    fn interprets_project_add_registration_and_failures() {
        let ok_json = serde_json::json!({
            "code": 0,
            "stdout": "",
            "stderr": "",
            "timedOut": false,
            "registration": {
                "project": { "id": "proj-42", "path": "/tmp/proj-42" },
                "added": true,
                "kit": { "action": "installed", "version": "0.2.0", "capabilities": ["afdesk/1"] }
            }
        });
        let parsed: AfOperationResult = serde_json::from_value(ok_json).unwrap();
        assert_eq!(
            interpret_project_add_result(parsed).unwrap().as_deref(),
            Some("proj-42")
        );

        let blocked_json = serde_json::json!({
            "code": 0,
            "stdout": "",
            "stderr": "",
            "timedOut": false,
            "registration": {
                "project": { "id": "proj-42", "path": "/tmp/proj-42" },
                "added": false,
                "kit": { "action": "blocked", "version": "0.1.0", "capabilities": [] }
            }
        });
        let blocked: AfOperationResult = serde_json::from_value(blocked_json).unwrap();
        assert!(interpret_project_add_result(blocked).is_err());

        let mut exit78 = op(78, "", false);
        exit78.stderr = "af: kit_upgrade_blocked: unfinished run exists".to_string();
        let exit78_err = interpret_project_add_result(exit78).unwrap_err().to_string();
        assert!(exit78_err.contains("종료 코드 78"));
        assert!(!exit78_err.contains("af:"));

        let exit2_err = interpret_project_add_result(op(2, "", false))
            .unwrap_err()
            .to_string();
        assert!(exit2_err.contains("프로젝트 추가에 실패했습니다 (종료 코드 2)"));
        assert!(!exit2_err.contains("af "));

        assert!(interpret_project_add_result(op(0, "", true)).is_err());

        let fallback = op(
            0,
            r#"{"project":{"id":"proj-fallback","path":"/tmp/p"},"added":false,"kit":{"action":"current","version":"0.2.0","capabilities":[]}}"#,
            false,
        );
        assert_eq!(
            interpret_project_add_result(fallback).unwrap().as_deref(),
            Some("proj-fallback")
        );
    }

    #[tokio::test]
    async fn clone_project_and_add_project_by_path_round_trip() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for expected_path in ["/api/projects/clone", "/api/af/project-add"] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                assert!(
                    req_text.starts_with(&format!("POST {expected_path} HTTP/1.1")),
                    "unexpected request: {req_text}"
                );
                let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
                let body_json: Value = serde_json::from_str(body_str).unwrap();

                let resp_body = if expected_path == "/api/projects/clone" {
                    assert_eq!(body_json["url"], "https://github.com/agentflow/desk");
                    serde_json::json!({ "path": "/Users/dev/codeden-projects/desk" }).to_string()
                } else {
                    assert_eq!(body_json["path"], "/Users/dev/codeden-projects/desk");
                    serde_json::json!({
                        "code": 0,
                        "stdout": "",
                        "stderr": "",
                        "timedOut": false,
                        "registration": {
                            "project": {
                                "id": "desk-1",
                                "path": "/Users/dev/codeden-projects/desk"
                            },
                            "added": true,
                            "kit": {
                                "action": "installed",
                                "version": "0.2.0",
                                "capabilities": []
                            }
                        }
                    })
                    .to_string()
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

        let cloned_path = client
            .clone_project("https://github.com/agentflow/desk")
            .await
            .unwrap();
        assert_eq!(cloned_path, "/Users/dev/codeden-projects/desk");

        let project_id = client.add_project_by_path(&cloned_path).await.unwrap();
        assert_eq!(project_id.as_deref(), Some("desk-1"));

        server.await.unwrap();
    }
}
