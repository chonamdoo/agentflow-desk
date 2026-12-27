use reqwest::Method;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

/// Target mobile platform for a QA job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QaPlatform {
    Android,
    Ios,
}

impl QaPlatform {
    /// Wire path segment for REST routes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
        }
    }

    /// Display label for UI cards.
    pub fn display_label(self) -> &'static str {
        match self {
            Self::Android => "Android",
            Self::Ios => "iOS",
        }
    }
}

/// Lifecycle state of a QA request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QaRequestState {
    Draft,
    Approved,
    Closed,
    #[serde(other)]
    Unknown,
}

/// Lifecycle state of a single `(requestId, platform, attempt)` QA job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QaJobState {
    Queued,
    Leased,
    Running,
    Reported,
    Unknown,
    Cancelled,
}

/// Reported verdict of a QA job. Always decoupled from `af` `run.done`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QaVerdict {
    #[serde(rename = "PASS")]
    Pass,
    #[serde(rename = "FAIL")]
    Fail,
    #[serde(rename = "BLOCKED")]
    Blocked,
    #[serde(rename = "unknown", other)]
    Unknown,
}

impl QaVerdict {
    /// Always `false`: QA verdicts never satisfy or mutate `af` `run.done`.
    pub const fn is_af_run_done(self) -> bool {
        false
    }
}

/// Outcome of a single test case within a QA job report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaTestOutcome {
    pub id: String,
    pub status: QaVerdict,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub message: Option<String>,
}

/// Structured binding and test result payload recorded for a QA attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaJobResult {
    pub status: QaVerdict,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub built_commit_sha: String,
    #[serde(default)]
    pub artifact_sha256: String,
    #[serde(default)]
    pub installed_sha256: String,
    #[serde(default)]
    pub app_qa_run_id: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub os_version: String,
    #[serde(default)]
    pub required_test_ids: Vec<String>,
    #[serde(default)]
    pub tests: Vec<QaTestOutcome>,
    #[serde(default)]
    pub failed_step: Option<String>,
    #[serde(default)]
    pub result_sha256: String,
    #[serde(default)]
    pub is_af_run_done: bool,
}

/// Evidence artifact belonging strictly to a single `(requestId, platform, attempt)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaArtifact {
    pub artifact_id: String,
    pub kind: String,
    #[serde(default)]
    pub rel_path: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub platform: Option<QaPlatform>,
    #[serde(default)]
    pub attempt: Option<u32>,
}

/// Six-link binding chain verifying approved commit through installed binary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaBindingChain {
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub approved_sha: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub checkout_sha: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub built_sha: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub installed_sha: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub run_id: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub matched: bool,
}

/// Single execution attempt for one platform in a QA request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaAttempt {
    pub platform: QaPlatform,
    pub attempt: u32,
    pub state: QaJobState,
    #[serde(default)]
    pub cause: String,
    #[serde(default)]
    pub cancel_requested_at: Option<String>,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default)]
    pub binding_chain: Option<QaBindingChain>,
    #[serde(default)]
    pub result: Option<QaJobResult>,
    #[serde(default)]
    pub artifacts: Vec<QaArtifact>,
}

/// Mobile QA request bound to a specific `af` run and PR commit SHA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaRequest {
    pub request_id: String,
    pub project_id: String,
    pub af_run: String,
    #[serde(default)]
    pub card_key: Option<String>,
    #[serde(default)]
    pub af_request_id: Option<String>,
    pub commit_sha: String,
    pub suite_id: String,
    #[serde(default)]
    pub suite_version: String,
    #[serde(default)]
    pub required_platforms: Vec<QaPlatform>,
    #[serde(default)]
    pub payload_sha256: String,
    pub state: QaRequestState,
    #[serde(default)]
    pub approved_by: Option<String>,
    #[serde(default)]
    pub approved_at: Option<String>,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub participants: Vec<String>,
    #[serde(default)]
    pub requested_by_bot_id: Option<String>,
    #[serde(default)]
    pub bot_note: Option<String>,
    #[serde(default)]
    pub discarded_at: Option<String>,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub node_online: bool,
    #[serde(default)]
    pub attempts: Vec<QaAttempt>,
    #[serde(default)]
    pub is_af_run_done: bool,
}

pub fn is_valid_qa_commit_sha(raw: &str) -> bool {
    let trimmed = raw.trim();
    (7..=64).contains(&trimmed.len())
        && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
        && !trimmed.bytes().all(|b| b == b'0')
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QaArtifactDownload {
    pub artifact_id: String,
    pub content_type: String,
    pub sha256: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateQaRequestBody {
    pub request_id: String,
    pub project_id: String,
    pub af_run: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    pub suite_id: String,
    pub required_platforms: Vec<QaPlatform>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ApproveQaRequestBody<'a> {
    expected_payload_sha256: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QaRequestsEnvelope {
    requests: Vec<QaRequest>,
}

/// Discovered simulator or AVD descriptor reported by `GET /api/qa/nodes`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaNodeSimulator {
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub platform: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub udid_or_avd: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub state: String,
}

impl QaNodeSimulator {
    /// Display-friendly platform label.
    pub fn platform_label(&self) -> &str {
        match self.platform.trim().to_ascii_lowercase().as_str() {
            "ios" => "iOS",
            "android" => "Android",
            other if !other.is_empty() => self.platform.trim(),
            _ => "기기",
        }
    }
}

/// Registered mobile QA node descriptor returned by `GET /api/qa/nodes`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaNodeRecord {
    pub node_id: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub session_id: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub label: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub platforms: Vec<QaPlatform>,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub project_ids: Vec<String>,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub state: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub online: bool,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub created_at: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub updated_at: String,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub simulators: Vec<QaNodeSimulator>,
}

/// Response returned by `GET /api/qa/nodes`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaNodesResponse {
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub nodes: Vec<QaNodeRecord>,
    #[serde(default, deserialize_with = "crate::bots::null_as_default")]
    pub any_online: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum QaRequestOrEnvelope {
    Wrapped { request: QaRequest },
    Direct(QaRequest),
}

impl QaRequestOrEnvelope {
    fn into_request(self) -> QaRequest {
        match self {
            Self::Wrapped { request } => request,
            Self::Direct(request) => request,
        }
    }
}

impl DeskClient {
    /// Calls `GET /api/qa/nodes` to inspect online QA nodes and their discovered simulators.
    pub async fn list_qa_nodes(&self) -> Result<QaNodesResponse, DeskError> {
        self.get_json("api/qa/nodes").await
    }

    /// Calls `GET /api/qa/requests` with optional `projectId` and `afRun` filters.
    pub async fn list_qa_requests(
        &self,
        project_id: Option<&str>,
        af_run: Option<&str>,
    ) -> Result<Vec<QaRequest>, DeskError> {
        let mut url = self.config().http_url("api/qa/requests")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("projectId", pid);
            }
            if let Some(run) = af_run.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("afRun", run);
            }
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let env: QaRequestsEnvelope = decode_json_response(response).await?;
        Ok(env.requests)
    }

    /// Calls `GET /api/qa/requests/:requestId`.
    pub async fn get_qa_request(&self, request_id: &str) -> Result<QaRequest, DeskError> {
        let url = self.qa_request_url(request_id, &[])?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn create_qa_request(
        &self,
        body: &CreateQaRequestBody,
    ) -> Result<QaRequest, DeskError> {
        if body.request_id.trim().is_empty()
            || body.project_id.trim().is_empty()
            || body.af_run.trim().is_empty()
            || body.suite_id.trim().is_empty()
            || !body
                .commit_sha
                .as_deref()
                .is_none_or(is_valid_qa_commit_sha)
        {
            return Err(DeskError::InvalidConfig(
                "create_qa_request requires non-empty request_id, project_id, af_run, suite_id, and optional valid non-zero commit_sha"
                    .to_string(),
            ));
        }
        let url = self.config().http_url("api/qa/requests")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let parsed: QaRequestOrEnvelope = decode_json_response(response).await?;
        Ok(parsed.into_request())
    }

    /// Calls `POST /api/qa/requests/:requestId/discard` to discard a draft request.
    pub async fn discard_qa_request(&self, request_id: &str) -> Result<QaRequest, DeskError> {
        let url = self.qa_request_url(request_id, &["discard"])?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let parsed: QaRequestOrEnvelope = decode_json_response(response).await?;
        Ok(parsed.into_request())
    }

    /// Calls `POST /api/qa/requests/:requestId/approve` with expected `payloadSha256`.
    pub async fn approve_qa_request(
        &self,
        request_id: &str,
        expected_payload_sha256: &str,
    ) -> Result<QaRequest, DeskError> {
        if expected_payload_sha256.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "expected_payload_sha256 must not be empty".to_string(),
            ));
        }
        let url = self.qa_request_url(request_id, &["approve"])?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&ApproveQaRequestBody {
                expected_payload_sha256,
            })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `POST /api/qa/requests/:requestId/jobs/:platform/:attempt/cancel`.
    pub async fn cancel_qa_job(
        &self,
        request_id: &str,
        platform: QaPlatform,
        attempt: u32,
    ) -> Result<QaAttempt, DeskError> {
        let attempt_str = attempt.to_string();
        let url = self.qa_request_url(
            request_id,
            &["jobs", platform.as_str(), &attempt_str, "cancel"],
        )?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `POST /api/qa/requests/:requestId/jobs/:platform/rerun`.
    pub async fn rerun_qa_job(
        &self,
        request_id: &str,
        platform: QaPlatform,
    ) -> Result<QaAttempt, DeskError> {
        let url = self.qa_request_url(request_id, &["jobs", platform.as_str(), "rerun"])?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn download_qa_artifact(
        &self,
        request_id: &str,
        platform: QaPlatform,
        attempt: u32,
        artifact_id: &str,
    ) -> Result<QaArtifactDownload, DeskError> {
        if attempt == 0 {
            return Err(DeskError::InvalidConfig(
                "attempt must be a positive integer".to_string(),
            ));
        }
        let trimmed_aid = artifact_id.trim();
        if trimmed_aid.is_empty()
            || trimmed_aid == "."
            || trimmed_aid == ".."
            || trimmed_aid.contains('/')
            || trimmed_aid.contains('\\')
        {
            return Err(DeskError::InvalidConfig(
                "artifact_id must be a non-empty single path segment".to_string(),
            ));
        }
        let attempt_str = attempt.to_string();
        let url = self.qa_request_url(
            request_id,
            &[
                "jobs",
                platform.as_str(),
                &attempt_str,
                "artifacts",
                trimmed_aid,
            ],
        )?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("application/octet-stream")
            .to_string();
        let bytes = response
            .bytes()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        if !status.is_success() {
            return Err(DeskError::HttpStatus {
                status: status.as_u16(),
                message: String::from_utf8_lossy(&bytes).into_owned(),
            });
        }
        let payload = bytes.to_vec();
        let sha256 = crate::digest::sha256_hex(&payload);
        Ok(QaArtifactDownload {
            artifact_id: trimmed_aid.to_string(),
            content_type,
            sha256,
            bytes: payload,
        })
    }

    fn qa_request_url(&self, request_id: &str, tail: &[&str]) -> Result<Url, DeskError> {
        let trimmed = request_id.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed.contains('/') {
            return Err(DeskError::InvalidConfig(
                "request_id must be a non-empty single path segment".to_string(),
            ));
        }
        let mut url = self.config().http_url("api/qa/requests")?;
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?;
            segs.push(trimmed);
            for part in tail {
                segs.push(part);
            }
        }
        Ok(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qa_wire_types_roundtrip_and_never_claim_af_run_done() {
        let raw = r#"{
            "requestId": "qa-req-1",
            "projectId": "proj-1",
            "afRun": "run-91c4",
            "cardKey": "card:142",
            "commitSha": "7c1e4d9",
            "suiteId": "af-mobile-smoke",
            "suiteVersion": "v4",
            "requiredPlatforms": ["android", "ios"],
            "payloadSha256": "c81b7f20ae44",
            "state": "approved",
            "approvedBy": "desktop_owner",
            "attempts": [{
                "platform": "android",
                "attempt": 1,
                "state": "reported",
                "cause": "initial",
                "result": {
                    "status": "PASS",
                    "builtCommitSha": "7c1e4d9",
                    "artifactSha256": "aaa111",
                    "installedSha256": "aaa111",
                    "appQaRunId": "dq-qa-req-1-android-1",
                    "deviceId": "pixel7_api34_afqa",
                    "deviceName": "Pixel 7",
                    "osVersion": "Android 14",
                    "requiredTestIds": ["smoke.launch"],
                    "tests": [{"id": "smoke.launch", "status": "PASS"}],
                    "resultSha256": "res-sha"
                },
                "artifacts": [{
                    "artifactId": "art-1",
                    "kind": "summary_json",
                    "relPath": "requests/qa-req-1/android/1/summary.json",
                    "sha256": "art-sha",
                    "bytes": 1024
                }]
            }]
        }"#;
        let parsed: QaRequest = serde_json::from_str(raw).expect("parse qa request");
        assert_eq!(parsed.state, QaRequestState::Approved);
        assert_eq!(
            parsed.required_platforms,
            vec![QaPlatform::Android, QaPlatform::Ios]
        );
        assert!(!parsed.is_af_run_done);
        let attempt = &parsed.attempts[0];
        assert_eq!(attempt.state, QaJobState::Reported);
        let result = attempt.result.as_ref().expect("result");
        assert_eq!(result.status, QaVerdict::Pass);
        assert!(!result.status.is_af_run_done());
        assert!(!result.is_af_run_done);
    }

    #[test]
    fn qa_binding_chain_and_extended_fields_deserialize_with_null_defaults() {
        let raw = r#"{
            "requestId": "qa-req-2",
            "projectId": "proj-1",
            "afRun": "run-91c4",
            "commitSha": "7c1e4d9",
            "suiteId": "af-mobile-smoke",
            "state": "draft",
            "participants": ["bot-chief", "bot-coder"],
            "requestedByBotId": "bot-chief",
            "botNote": "페어링 재연결 확인",
            "discardedAt": null,
            "nodeOnline": true,
            "attempts": [{
                "platform": "ios",
                "attempt": 1,
                "state": "reported",
                "reasonCode": "binding_mismatch",
                "bindingChain": {
                    "approvedSha": "7c1e4d9",
                    "checkoutSha": "7c1e4d9",
                    "builtSha": "90fe12a8",
                    "installedSha": "4b17ce09",
                    "runId": "dq-7f31-ios-1",
                    "matched": false
                }
            }]
        }"#;
        let parsed: QaRequest = serde_json::from_str(raw).expect("parse extended qa request");
        assert_eq!(parsed.participants, vec!["bot-chief", "bot-coder"]);
        assert_eq!(parsed.requested_by_bot_id.as_deref(), Some("bot-chief"));
        assert_eq!(parsed.bot_note.as_deref(), Some("페어링 재연결 확인"));
        assert!(parsed.discarded_at.is_none());
        assert!(parsed.node_online);
        let att = &parsed.attempts[0];
        assert_eq!(att.reason_code.as_deref(), Some("binding_mismatch"));
        let chain = att.binding_chain.as_ref().expect("binding chain");
        assert_eq!(chain.approved_sha, "7c1e4d9");
        assert_eq!(chain.installed_sha, "4b17ce09");
        assert!(!chain.matched);

        let wrapped = format!(r#"{{"request": {raw}, "grouped": true}}"#);
        let unwrapped: QaRequestOrEnvelope = serde_json::from_str(&wrapped).expect("wrapped");
        assert_eq!(unwrapped.into_request().request_id, "qa-req-2");
    }

    #[test]
    fn qa_nodes_response_decodes_additive_simulators_and_defaults() {
        let raw = r#"{
            "nodes": [
                {
                    "nodeId": "node-mac-1",
                    "sessionId": "sess-node-1",
                    "label": "MacBook QA",
                    "platforms": ["ios", "android"],
                    "projectIds": ["proj-1"],
                    "state": "active",
                    "online": true,
                    "simulators": [
                        {
                            "name": "iPhone 18 Pro",
                            "platform": "ios",
                            "udidOrAvd": "19AF7BC2-8C14-4D0D-B748-EE4A40D85366",
                            "state": "Booted"
                        },
                        {
                            "name": "Medium_Phone_API_35",
                            "platform": "android",
                            "udidOrAvd": "Medium_Phone",
                            "state": "online"
                        }
                    ]
                },
                {
                    "nodeId": "node-legacy",
                    "online": false
                }
            ],
            "anyOnline": true
        }"#;
        let parsed: QaNodesResponse = serde_json::from_str(raw).expect("parse qa nodes");
        assert!(parsed.any_online);
        assert_eq!(parsed.nodes.len(), 2);
        assert_eq!(parsed.nodes[0].simulators.len(), 2);
        assert_eq!(parsed.nodes[0].simulators[0].platform_label(), "iOS");
        assert_eq!(parsed.nodes[0].simulators[1].platform_label(), "Android");
        assert!(parsed.nodes[1].simulators.is_empty());
    }

    #[test]
    fn qa_commit_sha_validator_rejects_blank_zeros_and_non_hex() {
        assert!(!is_valid_qa_commit_sha(""));
        assert!(!is_valid_qa_commit_sha("   "));
        assert!(!is_valid_qa_commit_sha("abc123"));
        assert!(!is_valid_qa_commit_sha("0000000"));
        assert!(!is_valid_qa_commit_sha(&"0".repeat(40)));
        assert!(!is_valid_qa_commit_sha("zzzzzzz"));
        assert!(is_valid_qa_commit_sha("7c1e4d9"));
        assert!(is_valid_qa_commit_sha(
            "  d18341d852a089ee64869699d37f3fdfccfa4b8e "
        ));
    }

    #[tokio::test]
    async fn create_qa_request_and_download_qa_artifact_validate_and_hit_real_routes() {
        use crate::DeskConfig;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server_task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 4096];
            let n = socket.read(&mut buf).await.expect("read");
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let payload = br#"{"ok":true,"check":"evidence"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                payload.len()
            );
            socket.write_all(resp.as_bytes()).await.expect("write head");
            socket.write_all(payload).await.expect("write body");
            req
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "local-tok").expect("cfg");
        let client = DeskClient::new(cfg).expect("client");

        let invalid_err = client
            .create_qa_request(&CreateQaRequestBody {
                request_id: "req-1".to_string(),
                project_id: "proj-1".to_string(),
                af_run: "run-1".to_string(),
                commit_sha: Some("0000000".to_string()),
                suite_id: "af-mobile-smoke".to_string(),
                required_platforms: vec![QaPlatform::Android],
            })
            .await
            .expect_err("zero sha must be rejected client-side");
        assert!(matches!(invalid_err, DeskError::InvalidConfig(_)));

        let bad_aid = client
            .download_qa_artifact("req-1", QaPlatform::Android, 1, "../secret")
            .await
            .expect_err("path traversal artifact id must fail");
        assert!(matches!(bad_aid, DeskError::InvalidConfig(_)));

        let downloaded = client
            .download_qa_artifact("req-1", QaPlatform::Android, 2, "summary.json")
            .await
            .expect("download artifact");
        assert_eq!(downloaded.artifact_id, "summary.json");
        assert_eq!(downloaded.content_type, "application/octet-stream");
        assert_eq!(downloaded.bytes, br#"{"ok":true,"check":"evidence"}"#);
        assert_eq!(
            downloaded.sha256,
            crate::digest::sha256_hex(br#"{"ok":true,"check":"evidence"}"#)
        );

        let raw_req = server_task.await.expect("server task");
        assert!(
            raw_req
                .starts_with("GET /api/qa/requests/req-1/jobs/android/2/artifacts/summary.json ")
        );
    }
}
