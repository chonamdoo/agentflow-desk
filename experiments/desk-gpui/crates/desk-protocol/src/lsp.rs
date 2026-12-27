use crate::{DeskClient, DeskError};
pub use af_protocol::feature_discovery::{
    LspInstallMode, LspServerAvailability, LspUnavailableCode,
};
use af_protocol::lsp_document::LspDocumentIdentity;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};
use std::time::Duration;

const MAX_QUERY_BYTES: usize = 1024 * 1024;
pub const LSP_INSTALL_REQUEST_TIMEOUT: Duration = Duration::from_secs(135);
pub const LSP_ACTION_APPROVE: &str = "lsp.install.approve";
pub const LSP_ACTION_DEFER: &str = "lsp.install.defer";
pub const LSP_ACTION_CONTINUE_WITHOUT: &str = "lsp.install.continue_without";
pub const LSP_ACTION_CANCEL: &str = "lsp.install.cancel";
pub const LSP_ACTION_REDISCOVER: &str = "lsp.rediscover";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Definition,
    References,
    Diagnostics,
}

pub fn language_for(path: &str) -> Option<&'static str> {
    let path = Path::new(path);
    if path.to_str()?.contains(['\\', '\0'])
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return None;
    }
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "rs" => Some("rust"),
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some("type_script"),
        "kt" | "kts" => Some("kotlin"),
        "swift" => Some("swift"),
        _ => None,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadQuery<'a> {
    pub worktree_root: &'a str,
    pub operation: Operation,
    pub path: &'a str,
    pub line: u32,
    pub character: u32,
    pub buffer_text: &'a str,
}

pub struct HeldDocument<'a> {
    pub worktree_root: &'a str,
    pub path: &'a str,
    pub pid: u32,
    pub version: i64,
    pub content_sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub path: String,
    pub range: Position,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub start_line: u32,
    pub start_character: u32,
    pub encoding: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    #[serde(flatten)]
    pub location: Location,
    pub message: String,
    pub generation: u64,
    pub document_version: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadResult {
    source: String,
    worktree_root: String,
    operation: Operation,
    language: String,
    pub supported: bool,
    pub pid: u32,
    pub locations: Vec<Location>,
    pub diagnostics: Vec<Diagnostic>,
    pub document_version: Option<i64>,
    pub diagnostics_generation: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    NotInstalled,
    PendingApproval,
    Installing,
    Installed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalOrigin {
    Owner,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualInstallGuide {
    #[serde(default)]
    pub official_url: String,
    #[serde(default)]
    pub recommended_command: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub rediscover_endpoint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatus {
    pub language: String,
    #[serde(default)]
    pub server_name: String,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub compatibility: String,
    #[serde(default)]
    pub compatibility_reason: Option<String>,
    #[serde(default)]
    pub detected_version: Option<String>,
    #[serde(default)]
    pub required_runtime: Option<String>,
    #[serde(default)]
    pub runtime_available: bool,
    #[serde(default)]
    pub direct_install_supported: bool,
    #[serde(default)]
    pub platform_supported: Option<bool>,
    #[serde(default)]
    pub query_available: Option<bool>,
    #[serde(default)]
    pub direct_download_enabled: Option<bool>,
    #[serde(default)]
    pub install_mode: Option<LspInstallMode>,
    #[serde(default)]
    pub unavailable_code: Option<LspUnavailableCode>,
    #[serde(default)]
    pub manual_guide: Option<ManualInstallGuide>,
    pub install_state: InstallState,
    #[serde(default)]
    pub last_install_error: Option<String>,
    #[serde(default)]
    pub pending_proposal: Option<InstallPreviewResponse>,
}

impl ServerStatus {
    pub fn availability(&self) -> LspServerAvailability {
        let platform_supported = self
            .platform_supported
            .unwrap_or_else(|| self.compatibility != "unsupported_platform");
        let direct_download_enabled = self.direct_download_enabled.unwrap_or(false);
        let install_mode = if !platform_supported {
            LspInstallMode::Unsupported
        } else {
            match self.install_mode {
                Some(LspInstallMode::Direct)
                    if direct_download_enabled && self.direct_install_supported =>
                {
                    LspInstallMode::Direct
                }
                Some(LspInstallMode::Direct) => LspInstallMode::Manual,
                Some(mode) => mode,
                None => LspInstallMode::Manual,
            }
        };
        let query_available = platform_supported
            && self.query_available.unwrap_or(
                self.installed
                    && self.compatibility == "compatible"
                    && !matches!(
                        self.install_state,
                        InstallState::Installing | InstallState::PendingApproval
                    ),
            );
        LspServerAvailability {
            platform_supported,
            query_available,
            direct_download_enabled,
            install_mode,
            unavailable_code: self.unavailable_code,
        }
    }

    pub fn display_name(&self) -> &str {
        if self.server_name.trim().is_empty() {
            match self.language.as_str() {
                "rust" => "rust-analyzer",
                "type_script" => "typescript-language-server",
                "kotlin" => "kotlin-lsp",
                "swift" => "sourcekit-lsp",
                other => other,
            }
        } else {
            self.server_name.as_str()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallSourceSpec {
    pub official_provider: String,
    pub https_url: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequiredPermissions {
    pub outbound_domain: String,
    pub write_dir: String,
    pub executable_mode: String,
    pub toolchain_invocation: bool,
    pub read_scope: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPreviewInput {
    pub language: String,
    pub version: String,
    pub source: InstallSourceSpec,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingInstallIntent {
    pub approval_id: String,
    pub intent_hash: String,
    pub owner: String,
    pub host: String,
    pub root: String,
    pub policy_generation: u64,
    pub language: String,
    pub server_name: String,
    pub version: String,
    pub source: InstallSourceSpec,
    pub target_path: String,
    pub required_permissions: RequiredPermissions,
    pub expires_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProposalCardRef {
    pub template_id: String,
    pub surface_id: String,
    pub version: String,
    pub catalog_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPreviewResponse {
    pub proposal: PendingInstallIntent,
    pub proposal_card: InstallProposalCardRef,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallApprovalRequest {
    pub approval_id: String,
    pub intent_hash: String,
    pub origin: ApprovalOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallExecutionResult {
    pub server_name: String,
    pub version: String,
    pub installed_path: String,
    pub verified_sha256: String,
    pub verified_bytes: u64,
    pub state: InstallState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallActionRequest {
    pub action: String,
    pub surface_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<ApprovalOrigin>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallActionResponse {
    pub action: String,
    #[serde(default)]
    pub deferred: Option<bool>,
    #[serde(default)]
    pub cancelled: Option<bool>,
    #[serde(default)]
    pub continue_without_lsp: Option<bool>,
    #[serde(default)]
    pub installed: Option<bool>,
    #[serde(default)]
    pub state: Option<InstallState>,
    #[serde(default)]
    pub outcome: Option<InstallExecutionResult>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelInstallResponse {
    pub cancelled: bool,
    pub state: InstallState,
}

#[derive(Deserialize)]
struct StatusEnvelope {
    enabled: bool,
    servers: Vec<ServerStatus>,
}

impl DeskClient {
    pub async fn lsp_status(&self, path: &str) -> Result<ServerStatus, DeskError> {
        let language = self.local_language(path)?;
        let status: StatusEnvelope = self.get_json("api/lsp/status").await?;
        status
            .servers
            .into_iter()
            .find(|server| status.enabled && server.language == language)
            .ok_or_else(|| DeskError::Protocol("language server unavailable".into()))
    }

    pub async fn lsp_status_for_root(
        &self,
        worktree_root: &str,
        path: &str,
    ) -> Result<(bool, ServerStatus), DeskError> {
        let language = self.local_language(path)?;
        let mut url = self.config().http_url("api/lsp/status")?;
        if !worktree_root.trim().is_empty() {
            url.query_pairs_mut()
                .append_pair("worktreeRoot", worktree_root);
        }
        let status: StatusEnvelope = self.get_url_json(url).await?;
        let server = status
            .servers
            .into_iter()
            .find(|server| server.language == language)
            .ok_or_else(|| DeskError::Protocol("language server unavailable".into()))?;
        Ok((status.enabled, server))
    }

    pub async fn rediscover_lsp(
        &self,
        worktree_root: &str,
        path: &str,
    ) -> Result<(bool, ServerStatus), DeskError> {
        let language = self.local_language(path)?;
        let mut url = self.config().http_url("api/lsp/rediscover")?;
        if !worktree_root.trim().is_empty() {
            url.query_pairs_mut()
                .append_pair("worktreeRoot", worktree_root);
        }
        let status: StatusEnvelope = self.post_url_json(url, &serde_json::json!({})).await?;
        let server = status
            .servers
            .into_iter()
            .find(|server| server.language == language)
            .ok_or_else(|| DeskError::Protocol("language server unavailable".into()))?;
        Ok((status.enabled, server))
    }

    pub async fn preview_lsp_install(
        &self,
        input: &InstallPreviewInput,
    ) -> Result<InstallPreviewResponse, DeskError> {
        if self.config().is_remote_attach() {
            return Err(DeskError::InvalidConfig("local project required".into()));
        }
        let url = self.config().http_url("api/lsp/install/preview")?;
        self.post_url_json(url, input).await
    }

    pub async fn perform_lsp_install_action(
        &self,
        request: &InstallActionRequest,
    ) -> Result<InstallActionResponse, DeskError> {
        if self.config().is_remote_attach() {
            return Err(DeskError::InvalidConfig("local project required".into()));
        }
        if request.action == LSP_ACTION_APPROVE && request.origin != Some(ApprovalOrigin::Owner) {
            return Err(DeskError::InvalidConfig("owner approval required".into()));
        }
        let url = self.config().http_url("api/lsp/install/action")?;
        if request.action == LSP_ACTION_APPROVE {
            self.post_url_json_with_timeout(url, request, LSP_INSTALL_REQUEST_TIMEOUT)
                .await
        } else {
            self.post_url_json(url, request).await
        }
    }

    pub async fn approve_lsp_install(
        &self,
        approval_id: &str,
        intent_hash: &str,
    ) -> Result<InstallExecutionResult, DeskError> {
        if self.config().is_remote_attach() {
            return Err(DeskError::InvalidConfig("local project required".into()));
        }
        let url = self.config().http_url("api/lsp/install/approve")?;
        let req = InstallApprovalRequest {
            approval_id: approval_id.to_owned(),
            intent_hash: intent_hash.to_owned(),
            origin: ApprovalOrigin::Owner,
        };
        self.post_url_json_with_timeout(url, &req, LSP_INSTALL_REQUEST_TIMEOUT)
            .await
    }

    pub async fn cancel_lsp_install(
        &self,
        approval_id: &str,
    ) -> Result<CancelInstallResponse, DeskError> {
        if self.config().is_remote_attach() {
            return Err(DeskError::InvalidConfig("local project required".into()));
        }
        let url = self.config().http_url("api/lsp/install/cancel")?;
        let body = serde_json::json!({ "approvalId": approval_id });
        self.post_url_json(url, &body).await
    }

    pub async fn query_lsp(&self, request: ReadQuery<'_>) -> Result<ReadResult, DeskError> {
        #[derive(Serialize)]
        struct Body<'a> {
            language: &'static str,
            #[serde(flatten)]
            query: &'a ReadQuery<'a>,
        }
        let language = self.local_language(request.path)?;
        if !Path::new(request.worktree_root).is_absolute() {
            return Err(DeskError::InvalidConfig("local project required".into()));
        }
        let body = Body {
            language,
            query: &request,
        };
        if serde_json::to_vec(&body)?.len() > MAX_QUERY_BYTES {
            return Err(DeskError::InvalidConfig(
                "document exceeds query limit".into(),
            ));
        }
        let url = self.config().http_url("api/lsp/query")?;
        let result: ReadResult = self.post_url_json(url, &body).await?;
        result.check_response(&request, language)?;
        Ok(result)
    }

    pub async fn verify_lsp_document(&self, document: HeldDocument<'_>) -> Result<(), DeskError> {
        let expected = LspDocumentIdentity {
            language: self.local_language(document.path)?.to_owned(),
            worktree_root: document.worktree_root.to_owned(),
            path: document.path.to_owned(),
            pid: document.pid,
            document_version: document.version,
            content_sha256: document.content_sha256,
        };
        if !expected.is_well_formed() || !Path::new(document.worktree_root).is_absolute() {
            return Err(DeskError::InvalidConfig("document proof required".into()));
        }
        let url = self.config().http_url("api/lsp/document/verify")?;
        let held: LspDocumentIdentity = self.post_url_json(url, &expected).await?;
        if held == expected {
            Ok(())
        } else {
            Err(DeskError::Protocol("unverified document".into()))
        }
    }

    fn local_language(&self, path: &str) -> Result<&'static str, DeskError> {
        if self.config().is_remote_attach() {
            return Err(DeskError::InvalidConfig("local project required".into()));
        }
        language_for(path).ok_or_else(|| DeskError::InvalidConfig("unsupported file".into()))
    }
}

impl ReadResult {
    fn check_response(&self, request: &ReadQuery<'_>, language: &str) -> Result<(), DeskError> {
        let same_request = self.source == "afdesk_lsp_manager"
            && self.worktree_root == request.worktree_root
            && self.operation == request.operation
            && self.language == language
            && self.pid != 0;
        let needs_revision = self.supported && request.operation == Operation::Diagnostics;
        let has_revision = self.document_version.is_some_and(|version| version >= 1)
            && self
                .diagnostics_generation
                .is_some_and(|generation| generation >= 1);
        let same_revision = self.diagnostics.iter().all(|item| {
            item.location.path == request.path
                && item.document_version == self.document_version
                && Some(item.generation) == self.diagnostics_generation
        });
        if same_request && same_revision && (has_revision || !needs_revision) {
            Ok(())
        } else {
            Err(DeskError::Protocol("stale language server result".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const REQUEST: ReadQuery<'static> = ReadQuery {
        worktree_root: "/project",
        operation: Operation::Diagnostics,
        path: "src/lib.rs",
        line: 0,
        character: 0,
        buffer_text: "fn main() {}",
    };

    fn accepted(patch: Value) -> bool {
        let mut reply = json!({
            "source":"afdesk_lsp_manager","worktreeRoot":"/project","operation":"diagnostics",
            "language":"rust","supported":true,"pid":42,"locations":[],
            "documentVersion":2,"diagnosticsGeneration":3,
            "diagnostics":[{"path":"src/lib.rs","message":"m","generation":3,"documentVersion":2,
                "range":{"startLine":0,"startCharacter":0,"encoding":"utf-8"}}]
        });
        for (key, value) in patch.as_object().unwrap() {
            reply[key] = value.clone();
        }
        serde_json::from_value::<ReadResult>(reply)
            .unwrap()
            .check_response(&REQUEST, "rust")
            .is_ok()
    }

    #[test]
    fn lsp_response_must_match_request_and_server_revision() {
        assert!(accepted(json!({})));
        for patch in [
            json!({"worktreeRoot":"/other"}),
            json!({"operation":"definition"}),
            json!({"language":"swift"}),
            json!({"pid":0}),
            json!({"documentVersion":3}),
            json!({"diagnosticsGeneration":4}),
            json!({"diagnostics":[],"documentVersion":null}),
            json!({"diagnostics":[],"documentVersion":0}),
            json!({"diagnostics":[],"diagnosticsGeneration":null}),
            json!({"diagnostics":[],"diagnosticsGeneration":0}),
        ] {
            assert!(!accepted(patch.clone()), "{patch}");
        }
    }

    #[test]
    fn lsp_unsupported_diagnostics_need_no_revision() {
        assert!(accepted(json!({
            "supported":false,"diagnostics":[],
            "documentVersion":null,"diagnosticsGeneration":null
        })));
        assert!(accepted(json!({
            "supported":false,"diagnostics":[],
            "documentVersion":1,"diagnosticsGeneration":0
        })));
    }

    #[test]
    fn lsp_language_rejects_paths_outside_project() {
        assert_eq!(language_for("src/a.tsx"), Some("type_script"));
        for path in ["../secret.rs", "/tmp/x.rs", "src\\x.rs", "README.md"] {
            assert_eq!(language_for(path), None, "{path}");
        }
    }

    #[test]
    fn lsp_server_status_and_install_action_guard() {
        let status: ServerStatus = serde_json::from_value(json!({
            "language": "type_script",
            "serverName": "typescript-language-server",
            "installed": false,
            "compatibility": "not_installed",
            "requiredRuntime": "node",
            "runtimeAvailable": true,
            "directInstallSupported": true,
            "platformSupported": true,
            "queryAvailable": false,
            "directDownloadEnabled": false,
            "installMode": "direct",
            "unavailableCode": "network_download_not_configured",
            "installState": "not_installed",
            "lastInstallError": null
        }))
        .unwrap();
        let avail = status.availability();
        assert!(avail.platform_supported);
        assert!(!avail.query_available);
        assert_eq!(avail.install_mode, LspInstallMode::Manual);
        assert_eq!(
            avail.unavailable_code,
            Some(LspUnavailableCode::NetworkDownloadNotConfigured)
        );
        assert_eq!(status.display_name(), "typescript-language-server");

        let client = DeskClient::new(
            crate::DeskConfig::new("http://127.0.0.1:1", "test-owner-token").unwrap(),
        )
        .unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let err = rt
            .block_on(client.perform_lsp_install_action(&InstallActionRequest {
                action: LSP_ACTION_APPROVE.to_owned(),
                surface_id: "surface-1".to_owned(),
                approval_id: Some("appr-1".to_owned()),
                intent_hash: Some("hash-1".to_owned()),
                language: Some("rust".to_owned()),
                origin: None,
            }))
            .unwrap_err();
        assert!(matches!(err, DeskError::InvalidConfig(_)));

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stall_server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            loop {
                match listener.accept() {
                    Ok((_stream, _)) => {
                        std::thread::sleep(Duration::from_millis(250));
                        break;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        if std::time::Instant::now() >= deadline {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        let stall_client = DeskClient::new(
            crate::DeskConfig::new(format!("http://{addr}"), "test-owner-token").unwrap(),
        )
        .unwrap();
        let url = stall_client
            .config()
            .http_url("api/lsp/install/action")
            .unwrap();
        let start = std::time::Instant::now();
        let timeout_err = rt
            .block_on(
                stall_client.post_url_json_with_timeout::<_, serde_json::Value>(
                    url,
                    &json!({"action": LSP_ACTION_APPROVE}),
                    Duration::from_millis(50),
                ),
            )
            .unwrap_err();
        let elapsed = start.elapsed();
        let _ = stall_server.join();
        assert!(
            matches!(timeout_err, DeskError::Transport(ref msg) if msg.contains("timed out")),
            "expected timeout transport error, got {timeout_err:?}"
        );
        assert!(elapsed < Duration::from_millis(240), "elapsed={elapsed:?}");

        let with_pending: ServerStatus = serde_json::from_value(json!({
            "language": "rust",
            "serverName": "rust-analyzer",
            "installed": false,
            "installState": "pending_approval",
            "pendingProposal": {
                "proposal": {
                    "approvalId": "appr-1",
                    "intentHash": "hash-1",
                    "owner": "local-owner",
                    "host": "127.0.0.1",
                    "root": "/var/lib/nara-data",
                    "policyGeneration": 1,
                    "language": "rust",
                    "serverName": "rust-analyzer",
                    "version": "2026-12-01",
                    "source": {
                        "officialProvider": "github-rust-lang",
                        "httpsUrl": "https://github.com/rust-lang/rust-analyzer/releases/download/2026-12-01/rust-analyzer",
                        "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                        "sizeBytes": 100
                    },
                    "targetPath": "/var/lib/nara-data/lsp/rust-analyzer",
                    "requiredPermissions": {
                        "outboundDomain": "github.com",
                        "writeDir": "/var/lib/nara-data/lsp",
                        "executableMode": "0755",
                        "toolchainInvocation": true,
                        "readScope": "worktree_only"
                    },
                    "expiresAtMs": 9999999999999u64
                },
                "proposalCard": {
                    "templateId": "af.lsp.install_proposal",
                    "surfaceId": "surface-1",
                    "version": "1",
                    "catalogId": "default"
                }
            }
        }))
        .unwrap();
        assert_eq!(
            with_pending
                .pending_proposal
                .as_ref()
                .map(|p| p.proposal.approval_id.as_str()),
            Some("appr-1")
        );
    }
}
