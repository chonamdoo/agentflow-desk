use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use bytes::Bytes;
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::process::Command;
use url::Url;

use crate::config::{contains_forbidden_control_chars, sanitize_secret_text, validate_desk_url};
use crate::probe::ProbedDevice;

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CANCEL_ACK_TRIES: u32 = 4;
const CANCEL_ACK_RETRY_DELAY: Duration = Duration::from_millis(500);

fn is_retryable_cancel_ack_error(err: &ClientError) -> bool {
    match err {
        ClientError::Transport(_) => true,
        ClientError::HttpStatus { status, .. } => *status >= 500 || *status == 429,
        _ => false,
    }
}

#[derive(Debug, Error)]
pub enum ClientError {
    #[error("invalid desk url: {0}")]
    InvalidUrl(String),
    #[error("invalid request parameter: {0}")]
    InvalidParameter(String),
    #[error("transport error: {0}")]
    Transport(String),
    #[error("unauthorized ({code}): {message}")]
    Unauthorized { code: String, message: String },
    #[error("forbidden ({code}): {message}")]
    Forbidden { code: String, message: String },
    #[error("artifact storage full ({artifact_id}, {code}): {message}")]
    ArtifactStorageFull {
        artifact_id: String,
        code: String,
        message: String,
    },
    #[error("artifact conflict ({artifact_id}, {code}): {message}")]
    ArtifactConflict {
        artifact_id: String,
        code: String,
        message: String,
    },
    #[error(
        "artifact sha256 mismatch for {artifact_id}: expected {expected}, server returned {actual}"
    )]
    ArtifactDigestMismatch {
        artifact_id: String,
        expected: String,
        actual: String,
    },
    #[error("http error {status} ({code}): {message}")]
    HttpStatus {
        status: u16,
        code: String,
        message: String,
        cancel_requested: bool,
    },
    #[error("invalid server response: {0}")]
    InvalidResponse(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub host_mode: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairExchangeRequest {
    pub code: String,
    pub scope: String,
    pub node_id: String,
    pub device_name: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub project_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub platforms: Vec<String>,
}

impl fmt::Debug for PairExchangeRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairExchangeRequest")
            .field("code", &"[REDACTED]")
            .field("scope", &self.scope)
            .field("node_id", &self.node_id)
            .field("device_name", &self.device_name)
            .field("project_ids", &self.project_ids)
            .field("platforms", &self.platforms)
            .finish()
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairExchangeResponse {
    pub scope: String,
    pub session_id: String,
    pub session_token: String,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub project_ids: Vec<String>,
    #[serde(default)]
    pub platforms: Vec<String>,
}

impl fmt::Debug for PairExchangeResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairExchangeResponse")
            .field("scope", &self.scope)
            .field("session_id", &self.session_id)
            .field("session_token", &"[REDACTED]")
            .field("node_id", &self.node_id)
            .field("project_ids", &self.project_ids)
            .field("platforms", &self.platforms)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterNodeRequest {
    pub node_id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub platforms: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub project_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub simulators: Vec<ProbedDevice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterNodeResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub online: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimJobRequest {
    pub node_id: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub platforms: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub project_ids: Vec<String>,
    pub lease_ttl_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaimedJob {
    pub request_id: String,
    pub platform: String,
    pub attempt: i64,
    pub lease_id: String,
    #[serde(default)]
    pub node_id: Option<String>,
    pub project_id: String,
    pub af_run: String,
    pub commit_sha: String,
    pub suite_id: String,
    #[serde(default)]
    pub suite_version: String,
    #[serde(default)]
    pub lease_expires_in_ms: Option<u64>,
    #[serde(default)]
    pub expected_artifact_sha256: Option<String>,
    #[serde(default)]
    pub required_test_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LeaseActionResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub cancel_requested: bool,
    #[serde(default)]
    pub cancel: bool,
    #[serde(default)]
    pub lease_expires_in_ms: Option<u64>,
}

impl LeaseActionResponse {
    pub fn should_cancel(&self) -> bool {
        self.cancel_requested || self.cancel
    }

    pub fn confirms_running_lease(&self) -> bool {
        self.ok
            && self.state.as_deref() == Some("running")
            && self.lease_expires_in_ms.is_some_and(|ms| ms > 0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactUploadResponse {
    #[serde(default)]
    pub artifact_id: Option<String>,
    #[serde(default)]
    pub relative_path: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub bytes: Option<i64>,
    #[serde(default)]
    pub idempotent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReportedTestResult {
    pub id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReportAttemptRequest {
    pub lease_id: String,
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub af_run: Option<String>,
    pub verdict: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_commit_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_qa_run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub required_test_ids: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tests: Vec<ReportedTestResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_sha256: Option<String>,
}

pub fn validate_no_control_crlf(field: &str, value: &str) -> Result<(), ClientError> {
    if contains_forbidden_control_chars(value) || value.bytes().any(|b| b.is_ascii_control()) {
        return Err(ClientError::InvalidParameter(format!(
            "{field} contains forbidden control characters"
        )));
    }
    Ok(())
}

pub fn validate_content_type(raw: &str) -> Result<String, ClientError> {
    validate_no_control_crlf("contentType", raw)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(ClientError::InvalidParameter(
            "invalid content type length".to_string(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let Some((major, minor)) = lower.split_once('/') else {
        return Err(ClientError::InvalidParameter(
            "content type missing slash".to_string(),
        ));
    };
    if major.is_empty()
        || minor.is_empty()
        || minor.contains('/')
        || !lower.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'/' | b'-')
        })
    {
        return Err(ClientError::InvalidParameter(
            "content type contains invalid characters".to_string(),
        ));
    }
    Ok(lower)
}

pub fn format_curl_cfg_value(field: &str, value: &str) -> Result<String, ClientError> {
    validate_no_control_crlf(field, value)?;
    Ok(value.replace('\\', "\\\\").replace('"', "\\\""))
}

#[derive(Clone)]
pub struct QaNodeClient {
    base_url: String,
    bearer_token: Option<String>,
    timeout: Duration,
}

impl fmt::Debug for QaNodeClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QaNodeClient")
            .field("base_url", &self.base_url)
            .field(
                "bearer_token",
                &self.bearer_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl QaNodeClient {
    pub fn new(base_url: &str, bearer_token: Option<String>) -> Result<Self, ClientError> {
        let normalized =
            validate_desk_url(base_url).map_err(|err| ClientError::InvalidUrl(err.to_string()))?;
        if let Some(ref tok) = bearer_token {
            validate_no_control_crlf("bearerToken", tok)?;
        }
        Ok(Self {
            base_url: normalized,
            bearer_token,
            timeout: DEFAULT_REQUEST_TIMEOUT,
        })
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub async fn health(&self) -> Result<HealthResponse, ClientError> {
        let (status, raw) = self
            .send_raw("GET", "/api/health", None, Vec::new(), &[])
            .await?;
        let val = self.decode_json_status(status, &raw, &[])?;
        serde_json::from_value(val)
            .map_err(|err| ClientError::InvalidResponse(self.redact_error(&err.to_string(), &[])))
    }

    pub async fn pair_exchange(
        &self,
        req: &PairExchangeRequest,
    ) -> Result<PairExchangeResponse, ClientError> {
        validate_no_control_crlf("code", &req.code)?;
        let body = serde_json::to_vec(req)
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
        let secrets = [req.code.as_str()];
        let (status, raw) = self
            .send_raw(
                "POST",
                "/api/auth/pair/exchange",
                Some("application/json"),
                body,
                &secrets,
            )
            .await?;
        let val = self.decode_json_status(status, &raw, &secrets)?;
        let parsed: PairExchangeResponse = serde_json::from_value(val).map_err(|err| {
            ClientError::InvalidResponse(self.redact_error(&err.to_string(), &secrets))
        })?;
        if parsed.scope != "qa:node" {
            return Err(ClientError::InvalidResponse(format!(
                "unexpected pair exchange scope: {}",
                parsed.scope
            )));
        }
        if parsed.session_token.trim().is_empty()
            || parsed.session_id.trim().is_empty()
            || contains_forbidden_control_chars(&parsed.session_token)
        {
            return Err(ClientError::InvalidResponse(
                "pair exchange response missing or invalid session credentials".to_string(),
            ));
        }
        Ok(parsed)
    }

    pub async fn register(
        &self,
        req: &RegisterNodeRequest,
    ) -> Result<RegisterNodeResponse, ClientError> {
        let body = serde_json::to_vec(req)
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
        let (status, raw) = self
            .send_raw(
                "POST",
                "/api/qa-node/register",
                Some("application/json"),
                body,
                &[],
            )
            .await?;
        let val = self.decode_json_status(status, &raw, &[])?;
        serde_json::from_value(val)
            .map_err(|err| ClientError::InvalidResponse(self.redact_error(&err.to_string(), &[])))
    }

    pub async fn claim(&self, req: &ClaimJobRequest) -> Result<Option<ClaimedJob>, ClientError> {
        let body = serde_json::to_vec(req)
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
        let (status, raw) = self
            .send_raw(
                "POST",
                "/api/qa-node/claim",
                Some("application/json"),
                body,
                &[],
            )
            .await?;
        let val = self.decode_json_status(status, &raw, &[])?;
        let Some(job_val) = val.get("job") else {
            return Ok(None);
        };
        if job_val.is_null() {
            return Ok(None);
        }
        let job: ClaimedJob = serde_json::from_value(job_val.clone()).map_err(|err| {
            ClientError::InvalidResponse(self.redact_error(&err.to_string(), &[]))
        })?;
        if job.lease_id.trim().is_empty() {
            return Err(ClientError::InvalidResponse(
                "claimed job missing leaseId".to_string(),
            ));
        }
        Ok(Some(job))
    }

    pub async fn started(
        &self,
        job: &ClaimedJob,
        node_id: &str,
        device_id: &str,
        lease_ttl_ms: u64,
    ) -> Result<LeaseActionResponse, ClientError> {
        require_non_empty("leaseId", &job.lease_id)?;
        require_non_empty("deviceId", device_id)?;
        let path = job_action_path(&job.request_id, &job.platform, job.attempt, "started")?;
        let payload = json!({
            "leaseId": job.lease_id,
            "nodeId": node_id,
            "deviceId": device_id,
            "leaseTtlMs": lease_ttl_ms,
        });
        let body = serde_json::to_vec(&payload)
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
        let (status, raw) = self
            .send_raw("POST", &path, Some("application/json"), body, &[])
            .await?;
        let val = self.decode_json_status(status, &raw, &[])?;
        serde_json::from_value(val)
            .map_err(|err| ClientError::InvalidResponse(self.redact_error(&err.to_string(), &[])))
    }

    pub async fn heartbeat(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        lease_id: &str,
        node_id: &str,
        lease_ttl_ms: u64,
    ) -> Result<LeaseActionResponse, ClientError> {
        require_non_empty("leaseId", lease_id)?;
        let path = job_action_path(request_id, platform, attempt, "heartbeat")?;
        let payload = json!({
            "leaseId": lease_id,
            "nodeId": node_id,
            "leaseTtlMs": lease_ttl_ms,
        });
        let body = serde_json::to_vec(&payload)
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
        let (status, raw) = self
            .send_raw("POST", &path, Some("application/json"), body, &[])
            .await?;
        let val = self.decode_json_status(status, &raw, &[])?;
        serde_json::from_value(val)
            .map_err(|err| ClientError::InvalidResponse(self.redact_error(&err.to_string(), &[])))
    }

    pub async fn cancel_ack(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        lease_id: &str,
        node_id: &str,
    ) -> Result<Value, ClientError> {
        require_non_empty("leaseId", lease_id)?;
        let path = job_action_path(request_id, platform, attempt, "cancel-ack")?;
        let payload = json!({
            "leaseId": lease_id,
            "nodeId": node_id,
        });
        let body = serde_json::to_vec(&payload)
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
        let mut tries = 1u32;
        loop {
            let result = match self
                .send_raw("POST", &path, Some("application/json"), body.clone(), &[])
                .await
            {
                Ok((status, raw)) => self.decode_json_status(status, &raw, &[]),
                Err(err) => Err(err),
            };
            match result {
                Err(err) if tries < CANCEL_ACK_TRIES && is_retryable_cancel_ack_error(&err) => {
                    tokio::time::sleep(CANCEL_ACK_RETRY_DELAY * tries).await;
                    tries += 1;
                }
                other => return other,
            }
        }
    }

    pub async fn release(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        lease_id: &str,
        node_id: &str,
    ) -> Result<Value, ClientError> {
        require_non_empty("leaseId", lease_id)?;
        let path = job_action_path(request_id, platform, attempt, "release")?;
        let payload = json!({
            "leaseId": lease_id,
            "nodeId": node_id,
        });
        let body = serde_json::to_vec(&payload)
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
        let (status, raw) = self
            .send_raw("POST", &path, Some("application/json"), body, &[])
            .await?;
        self.decode_json_status(status, &raw, &[])
    }

    pub async fn upload_artifact(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        rel_path: &str,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Result<ArtifactUploadResponse, ClientError> {
        validate_url_segment("requestId", request_id)?;
        validate_url_segment("platform", platform)?;
        validate_url_segment("relPath", rel_path)?;
        let safe_ct = validate_content_type(content_type)?;
        if attempt < 1 {
            return Err(ClientError::InvalidParameter(
                "attempt must be >= 1".to_string(),
            ));
        }
        let expected_sha = af_redact::sha256_hex(&bytes);
        let path =
            format!("/api/qa-node/jobs/{request_id}/{platform}/{attempt}/artifacts/{rel_path}");
        let (status, raw) = self
            .send_raw("PUT", &path, Some(&safe_ct), bytes, &[])
            .await?;
        if status == StatusCode::INSUFFICIENT_STORAGE {
            let (code, message) = extract_error_fields(&raw, "insufficient_disk_space");
            return Err(ClientError::ArtifactStorageFull {
                artifact_id: rel_path.to_string(),
                code,
                message: self.redact_error(&message, &[]),
            });
        }
        if status == StatusCode::CONFLICT {
            let (code, message) = extract_error_fields(&raw, "artifact_conflict");
            return Err(ClientError::ArtifactConflict {
                artifact_id: rel_path.to_string(),
                code,
                message: self.redact_error(&message, &[]),
            });
        }
        let val = self.decode_json_status(status, &raw, &[])?;
        let parsed: ArtifactUploadResponse = serde_json::from_value(val).map_err(|err| {
            ClientError::InvalidResponse(self.redact_error(&err.to_string(), &[]))
        })?;
        if let Some(ref server_sha) = parsed.sha256
            && !server_sha.eq_ignore_ascii_case(&expected_sha)
        {
            return Err(ClientError::ArtifactDigestMismatch {
                artifact_id: rel_path.to_string(),
                expected: expected_sha,
                actual: server_sha.clone(),
            });
        }
        Ok(parsed)
    }

    pub async fn report(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        req: &ReportAttemptRequest,
    ) -> Result<Value, ClientError> {
        require_non_empty("leaseId", &req.lease_id)?;
        let path = job_action_path(request_id, platform, attempt, "report")?;
        let body = serde_json::to_vec(req)
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
        let (status, raw) = self
            .send_raw("POST", &path, Some("application/json"), body, &[])
            .await?;
        self.decode_json_status(status, &raw, &[])
    }

    fn redact_error(&self, msg: &str, extra_secrets: &[&str]) -> String {
        let mut secrets = Vec::with_capacity(extra_secrets.len() + 1);
        if let Some(ref tok) = self.bearer_token {
            secrets.push(tok.as_str());
        }
        secrets.extend_from_slice(extra_secrets);
        sanitize_secret_text(msg, &secrets)
    }

    pub(crate) fn decode_json_status(
        &self,
        status: StatusCode,
        raw: &[u8],
        extra_secrets: &[&str],
    ) -> Result<Value, ClientError> {
        if status.is_success() {
            if raw.is_empty() {
                return Ok(Value::Null);
            }
            return serde_json::from_slice(raw).map_err(|err| {
                ClientError::InvalidResponse(self.redact_error(&err.to_string(), extra_secrets))
            });
        }
        let (code, message) = extract_error_fields(raw, "http_error");
        let safe_msg = self.redact_error(&message, extra_secrets);
        if status == StatusCode::UNAUTHORIZED {
            return Err(ClientError::Unauthorized {
                code,
                message: safe_msg,
            });
        }
        if status == StatusCode::FORBIDDEN {
            return Err(ClientError::Forbidden {
                code,
                message: safe_msg,
            });
        }
        Err(ClientError::HttpStatus {
            status: status.as_u16(),
            code,
            message: safe_msg,
            cancel_requested: error_cancel_requested(raw),
        })
    }

    pub(crate) async fn send_raw(
        &self,
        method: &str,
        path: &str,
        content_type: Option<&str>,
        body: Vec<u8>,
        extra_secrets: &[&str],
    ) -> Result<(StatusCode, Vec<u8>), ClientError> {
        let parsed = Url::parse(&format!("{}{}", self.base_url, path)).map_err(|err| {
            ClientError::InvalidUrl(self.redact_error(&err.to_string(), extra_secrets))
        })?;
        if parsed.scheme() == "https" {
            return self
                .send_https_curl(&parsed, method, content_type, body, extra_secrets)
                .await;
        }
        self.send_http_hyper(&parsed, method, content_type, body, extra_secrets)
            .await
    }

    async fn send_http_hyper(
        &self,
        parsed: &Url,
        method: &str,
        content_type: Option<&str>,
        body: Vec<u8>,
        extra_secrets: &[&str],
    ) -> Result<(StatusCode, Vec<u8>), ClientError> {
        let host = parsed
            .host_str()
            .ok_or_else(|| ClientError::InvalidUrl("url missing host".to_string()))?;
        let port = parsed.port_or_known_default().unwrap_or(80);
        let addr = format!("{host}:{port}");
        let host_header = match parsed.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.to_string(),
        };
        let uri_path = match parsed.query() {
            Some(q) => format!("{}?{q}", parsed.path()),
            None => parsed.path().to_string(),
        };

        let request_fut = async {
            let stream = TcpStream::connect(&addr).await.map_err(|err| {
                ClientError::Transport(self.redact_error(&err.to_string(), extra_secrets))
            })?;
            let io = TokioIo::new(stream);
            let (mut sender, conn) =
                hyper::client::conn::http1::handshake(io)
                    .await
                    .map_err(|err| {
                        ClientError::Transport(self.redact_error(&err.to_string(), extra_secrets))
                    })?;
            tokio::spawn(async move {
                let _ = conn.await;
            });
            let mut builder = Request::builder()
                .method(method)
                .uri(uri_path)
                .header("host", host_header);
            if let Some(ref tok) = self.bearer_token {
                builder = builder.header("authorization", format!("Bearer {tok}"));
            }
            if let Some(ct) = content_type {
                builder = builder.header("content-type", ct);
            }
            let req = builder.body(Full::new(Bytes::from(body))).map_err(|err| {
                ClientError::Transport(self.redact_error(&err.to_string(), extra_secrets))
            })?;
            let resp = sender.send_request(req).await.map_err(|err| {
                ClientError::Transport(self.redact_error(&err.to_string(), extra_secrets))
            })?;
            let status = resp.status();
            let raw = resp
                .into_body()
                .collect()
                .await
                .map_err(|err| {
                    ClientError::Transport(self.redact_error(&err.to_string(), extra_secrets))
                })?
                .to_bytes()
                .to_vec();
            Ok((status, raw))
        };

        tokio::time::timeout(self.timeout, request_fut)
            .await
            .map_err(|_| {
                ClientError::Transport(format!(
                    "request timed out after {}ms",
                    self.timeout.as_millis()
                ))
            })?
    }

    async fn send_https_curl(
        &self,
        parsed: &Url,
        method: &str,
        content_type: Option<&str>,
        body: Vec<u8>,
        extra_secrets: &[&str],
    ) -> Result<(StatusCode, Vec<u8>), ClientError> {
        let tmp_dir = std::env::temp_dir();
        let body_tmp = tmp_dir.join(format!("af-qa-node-req-{}.bin", uuid::Uuid::new_v4()));
        let resp_tmp = tmp_dir.join(format!("af-qa-node-resp-{}.bin", uuid::Uuid::new_v4()));

        let write_body = if !body.is_empty() {
            write_private_tmp(&body_tmp, &body).map_err(|err| {
                ClientError::Transport(self.redact_error(&err.to_string(), extra_secrets))
            })?;
            true
        } else {
            false
        };
        write_private_tmp(&resp_tmp, &[]).map_err(|err| {
            let _ = std::fs::remove_file(&body_tmp);
            ClientError::Transport(self.redact_error(&err.to_string(), extra_secrets))
        })?;

        let cfg = build_curl_config(
            parsed.as_str(),
            method,
            self.timeout.as_secs().max(1),
            &resp_tmp,
            self.bearer_token.as_deref(),
            content_type,
            if write_body { Some(&body_tmp) } else { None },
        )
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&body_tmp);
            let _ = std::fs::remove_file(&resp_tmp);
        })?;

        let mut child = Command::new("/usr/bin/curl")
            .args(["-q", "-K", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| {
                let _ = std::fs::remove_file(&body_tmp);
                let _ = std::fs::remove_file(&resp_tmp);
                ClientError::Transport(self.redact_error(&err.to_string(), extra_secrets))
            })?;

        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(cfg.as_bytes()).await;
            let _ = stdin.shutdown().await;
        }

        let out = tokio::time::timeout(
            self.timeout + Duration::from_secs(5),
            child.wait_with_output(),
        )
        .await
        .map_err(|_| {
            let _ = std::fs::remove_file(&body_tmp);
            let _ = std::fs::remove_file(&resp_tmp);
            ClientError::Transport("https request timed out".to_string())
        })?
        .map_err(|err| {
            let _ = std::fs::remove_file(&body_tmp);
            let _ = std::fs::remove_file(&resp_tmp);
            ClientError::Transport(self.redact_error(&err.to_string(), extra_secrets))
        })?;

        let raw = tokio::fs::read(&resp_tmp).await.unwrap_or_default();
        let _ = std::fs::remove_file(&body_tmp);
        let _ = std::fs::remove_file(&resp_tmp);

        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(ClientError::Transport(
                self.redact_error(stderr.trim(), extra_secrets),
            ));
        }
        let code_str = String::from_utf8_lossy(&out.stdout);
        let code_u16 = code_str.trim().parse::<u16>().map_err(|_| {
            ClientError::InvalidResponse("invalid http status from https transport".to_string())
        })?;
        let status = StatusCode::from_u16(code_u16)
            .map_err(|_| ClientError::InvalidResponse("invalid http status code".to_string()))?;
        Ok((status, raw))
    }
}

pub fn build_curl_config(
    url: &str,
    method: &str,
    max_time_secs: u64,
    resp_path: &Path,
    bearer_token: Option<&str>,
    content_type: Option<&str>,
    body_path: Option<&Path>,
) -> Result<String, ClientError> {
    let safe_url = format_curl_cfg_value("url", url)?;
    let safe_method = format_curl_cfg_value("method", method)?;
    let safe_resp = format_curl_cfg_value("output", &resp_path.to_string_lossy())?;
    let mut cfg = format!(
        "url = \"{safe_url}\"\nrequest = \"{safe_method}\"\nmax-time = {max_time_secs}\noutput = \"{safe_resp}\"\nwrite-out = \"%{{http_code}}\"\nsilent\nshow-error\n"
    );
    if let Some(tok) = bearer_token {
        let safe_tok = format_curl_cfg_value("bearerToken", tok)?;
        cfg.push_str(&format!("header = \"Authorization: Bearer {safe_tok}\"\n"));
    }
    if let Some(ct) = content_type {
        let valid_ct = validate_content_type(ct)?;
        let safe_ct = format_curl_cfg_value("contentType", &valid_ct)?;
        cfg.push_str(&format!("header = \"Content-Type: {safe_ct}\"\n"));
    }
    if let Some(bp) = body_path {
        let safe_body = format_curl_cfg_value("bodyPath", &bp.to_string_lossy())?;
        cfg.push_str(&format!("data-binary = \"@{safe_body}\"\n"));
    }
    Ok(cfg)
}

fn write_private_tmp(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(data)?;
    Ok(())
}

fn require_non_empty(field: &str, value: &str) -> Result<(), ClientError> {
    if value.trim().is_empty() {
        return Err(ClientError::InvalidParameter(format!(
            "{field} must not be empty"
        )));
    }
    validate_no_control_crlf(field, value)
}

pub(crate) fn validate_url_segment(field: &str, value: &str) -> Result<(), ClientError> {
    if value.is_empty()
        || value.contains("..")
        || value.contains('/')
        || value.contains('\\')
        || value
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return Err(ClientError::InvalidParameter(format!(
            "invalid {field} segment"
        )));
    }
    Ok(())
}

pub(crate) fn job_action_path(
    request_id: &str,
    platform: &str,
    attempt: i64,
    action: &str,
) -> Result<String, ClientError> {
    validate_url_segment("requestId", request_id)?;
    validate_url_segment("platform", platform)?;
    if attempt < 1 {
        return Err(ClientError::InvalidParameter(
            "attempt must be >= 1".to_string(),
        ));
    }
    Ok(format!(
        "/api/qa-node/jobs/{request_id}/{platform}/{attempt}/{action}"
    ))
}

pub(crate) fn error_cancel_requested(raw: &[u8]) -> bool {
    serde_json::from_slice::<Value>(raw)
        .ok()
        .and_then(|val| val.get("error")?.get("cancelRequested")?.as_bool())
        .unwrap_or(false)
}

pub(crate) fn extract_error_fields(raw: &[u8], default_code: &str) -> (String, String) {
    if let Ok(val) = serde_json::from_slice::<Value>(raw) {
        if let Some(err_obj) = val.get("error").and_then(Value::as_object) {
            let code = err_obj
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or(default_code)
                .to_string();
            let message = err_obj
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("request failed")
                .to_string();
            return (code, message);
        }
        if let Some(msg) = val.get("message").and_then(Value::as_str) {
            return (default_code.to_string(), msg.to_string());
        }
    }
    let text = String::from_utf8_lossy(raw).trim().to_string();
    let msg = if text.is_empty() {
        "request failed".to_string()
    } else {
        text
    };
    (default_code.to_string(), msg)
}
