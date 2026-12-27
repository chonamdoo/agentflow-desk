use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpMarketplaceTrustTier {
    VerifiedOfficial,
    VerifiedPartner,
    CommunityPinned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpMarketplaceCategory {
    DevCode,
    DocsKnowledge,
    CollabMessenger,
    DataDb,
    BrowserQa,
    CloudInfra,
}

impl McpMarketplaceCategory {
    pub const ALL: [Self; 6] = [
        Self::DevCode,
        Self::DocsKnowledge,
        Self::CollabMessenger,
        Self::DataDb,
        Self::BrowserQa,
        Self::CloudInfra,
    ];

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::DevCode => "개발·코드",
            Self::DocsKnowledge => "문서·지식",
            Self::CollabMessenger => "협업·메신저",
            Self::DataDb => "데이터·DB",
            Self::BrowserQa => "브라우저·QA",
            Self::CloudInfra => "클라우드·인프라",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpMarketplaceTransport {
    #[serde(rename = "stdio")]
    Stdio,
    #[serde(rename = "streamable-http")]
    StreamableHttp,
    #[serde(rename = "sse")]
    Sse,
}

impl McpMarketplaceTransport {
    pub fn pill_label(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::StreamableHttp => "http",
            Self::Sse => "sse",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpMarketplaceHostCompat {
    LocalMac,
    CloudVm,
    Both,
}

impl McpMarketplaceHostCompat {
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::LocalMac => "로컬 맥북",
            Self::CloudVm => "클라우드 VM",
            Self::Both => "공용",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpMarketplaceRiskTier {
    ReadOnly,
    MutatingRequiresApproval,
}

impl McpMarketplaceRiskTier {
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::ReadOnly => "읽기 전용",
            Self::MutatingRequiresApproval => "외부 변경 포함 · 승인 필요",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpOAuthAuthStatus {
    Connected,
    Expiring,
    Expired,
    NeedsReauth,
    #[serde(other)]
    Unknown,
}

impl McpOAuthAuthStatus {
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Connected => "OAuth 연결됨",
            Self::Expiring => "OAuth 만료 임박",
            Self::Expired => "OAuth 만료됨",
            Self::NeedsReauth => "OAuth 재인증 필요",
            Self::Unknown => "OAuth 상태 미상",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthMetadata {
    pub auth_status: McpOAuthAuthStatus,
    #[serde(default)]
    pub has_refresh_token: bool,
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub token_endpoint: Option<String>,
    #[serde(default)]
    pub last_refreshed_at: Option<u64>,
    #[serde(default)]
    pub last_refresh_error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpVaultWarning {
    pub code: String,
    pub message: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthTokenPayload {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
}

impl std::fmt::Debug for McpOAuthTokenPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpOAuthTokenPayload")
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("token_endpoint", &self.token_endpoint)
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_in", &self.expires_in)
            .field("expires_at", &self.expires_at)
            .field("scope", &self.scope)
            .field("token_type", &self.token_type)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthSaveTokenRequest {
    pub confirmed_by_owner: bool,
    pub oauth: McpOAuthTokenPayload,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remember_secrets: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthTokenEnvelope {
    pub install: McpMarketplaceInstallView,
    #[serde(default)]
    pub oauth: Option<McpOAuthMetadata>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vault_warnings: Vec<McpVaultWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthRefreshEnvelope {
    pub install: McpMarketplaceInstallView,
    #[serde(default)]
    pub oauth: Option<McpOAuthMetadata>,
    #[serde(default)]
    pub refreshed: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCustomPreviewTestRequest {
    pub catalog_id: String,
    pub transport: McpMarketplaceTransport,
    pub spec: McpServerSpec,
    pub secrets: BTreeMap<String, String>,
    pub confirmed_by_owner: bool,
}

impl std::fmt::Debug for McpCustomPreviewTestRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpCustomPreviewTestRequest")
            .field("catalog_id", &self.catalog_id)
            .field("transport", &self.transport)
            .field("spec", &self.spec)
            .field("secrets_count", &self.secrets.len())
            .field("confirmed_by_owner", &self.confirmed_by_owner)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCustomInstallRequest {
    pub catalog_id: String,
    pub install_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_ko: Option<String>,
    pub transport: McpMarketplaceTransport,
    pub pinned_version: String,
    pub spec_without_secrets: McpServerSpec,
    pub secrets: BTreeMap<String, String>,
    pub confirmed_by_owner: bool,
    pub target_providers: Vec<McpMarketplaceProviderTarget>,
    #[serde(default)]
    pub target_bot_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remember_secrets: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<McpOAuthTokenPayload>,
}

impl std::fmt::Debug for McpCustomInstallRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpCustomInstallRequest")
            .field("catalog_id", &self.catalog_id)
            .field("install_id", &self.install_id)
            .field("name", &self.name)
            .field("title_ko", &self.title_ko)
            .field("transport", &self.transport)
            .field("pinned_version", &self.pinned_version)
            .field("spec_without_secrets", &self.spec_without_secrets)
            .field("secrets_count", &self.secrets.len())
            .field("confirmed_by_owner", &self.confirmed_by_owner)
            .field("target_providers", &self.target_providers)
            .field("target_bot_ids", &self.target_bot_ids)
            .field("remember_secrets", &self.remember_secrets)
            .field("oauth", &self.oauth)
            .finish()
    }
}

pub fn is_valid_mcp_install_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < 2 || bytes.len() > 63 {
        return false;
    }
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

pub fn is_valid_mcp_secret_key(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 100 {
        return false;
    }
    (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct McpMarketplaceProviderTarget(pub String);

impl<'de> Deserialize<'de> for McpMarketplaceProviderTarget {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::new(raw))
    }
}

impl McpMarketplaceProviderTarget {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into().trim().to_ascii_lowercase())
    }

    pub fn id(&self) -> &str {
        self.0.as_str()
    }

    pub fn label(&self, registry: &crate::types::ProviderRegistry) -> String {
        registry.display_name(self.id())
    }

    pub fn from_registry(registry: &crate::types::ProviderRegistry) -> Vec<Self> {
        registry
            .descriptors()
            .iter()
            .map(|descriptor| Self::new(&descriptor.id))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpMarketplaceHostKind {
    CloudVm,
    #[default]
    #[serde(other)]
    LocalMac,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplacePinnedPackage {
    pub registry: String,
    pub name: String,
    pub exact_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integrity_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceRequiredSecret {
    pub env_or_header: String,
    pub label_ko: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_name: Option<String>,
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceConfigField {
    pub key: String,
    pub label_ko: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    pub required: bool,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceCommandTemplate {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCatalogEntry {
    pub id: String,
    pub name: String,
    pub title_ko: String,
    pub summary_ko: String,
    pub publisher: String,
    pub trust_tier: McpMarketplaceTrustTier,
    pub category: McpMarketplaceCategory,
    pub transport: McpMarketplaceTransport,
    pub host_compat: McpMarketplaceHostCompat,
    pub risk_tier: McpMarketplaceRiskTier,
    #[serde(default)]
    pub default_action_classes: Vec<String>,
    #[serde(default)]
    pub pinned_package: Option<McpMarketplacePinnedPackage>,
    #[serde(default)]
    pub command_template: Option<McpMarketplaceCommandTemplate>,
    #[serde(default)]
    pub url_template: Option<String>,
    #[serde(default)]
    pub required_secrets: Vec<McpMarketplaceRequiredSecret>,
    #[serde(default)]
    pub config_fields: Vec<McpMarketplaceConfigField>,
    #[serde(default)]
    pub expected_tools_preview: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceCatalogResponse {
    #[serde(default, alias = "catalog")]
    pub entries: Vec<McpCatalogEntry>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub current_host_kind: McpMarketplaceHostKind,
    #[serde(default)]
    pub remote_updated_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum McpServerSpec {
    #[serde(rename = "stdio")]
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<BTreeMap<String, String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
    },
    #[serde(rename = "http")]
    Http {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        headers: Option<BTreeMap<String, String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
    },
    #[serde(rename = "sse")]
    Sse {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        headers: Option<BTreeMap<String, String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
    },
}

impl McpServerSpec {
    pub fn command_preview(&self) -> String {
        match self {
            Self::Stdio { command, args, .. } => {
                if args.is_empty() {
                    command.clone()
                } else {
                    format!("{command} {}", args.join(" "))
                }
            }
            Self::Http { url, .. } | Self::Sse { url, .. } => url.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTestTool {
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplacePreviewRequest {
    pub catalog_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_id: Option<String>,
    pub config_values: BTreeMap<String, String>,
    pub target_providers: Vec<McpMarketplaceProviderTarget>,
    pub target_bot_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplacePreviewResponse {
    pub intent_id: String,
    pub intent_hash: String,
    pub expires_at: u64,
    pub catalog_id: String,
    pub install_id: String,
    pub pinned_version: String,
    pub transport: McpMarketplaceTransport,
    pub host_compat: McpMarketplaceHostCompat,
    pub current_host_kind: McpMarketplaceHostKind,
    pub host_compatible: bool,
    pub risk_tier: McpMarketplaceRiskTier,
    pub default_action_classes: Vec<String>,
    pub resolved_spec_without_secrets: McpServerSpec,
    pub required_secrets: Vec<McpMarketplaceRequiredSecret>,
    pub target_providers: Vec<McpMarketplaceProviderTarget>,
    pub target_bot_ids: Vec<String>,
    pub policy_epoch: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplacePreviewTestRequest {
    pub catalog_id: String,
    pub config_values: BTreeMap<String, String>,
    pub secrets: BTreeMap<String, String>,
    pub confirmed_by_owner: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceInstallRequest {
    pub intent_id: String,
    pub expected_intent_hash: String,
    pub confirmed_by_owner: bool,
    pub secrets: BTreeMap<String, String>,
    pub sync_native_files: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_providers: Option<Vec<McpMarketplaceProviderTarget>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_bot_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_values: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceInstallView {
    pub install_id: String,
    pub catalog_id: String,
    pub name: String,
    pub title_ko: String,
    pub publisher: String,
    pub trust_tier: McpMarketplaceTrustTier,
    pub category: McpMarketplaceCategory,
    pub transport: McpMarketplaceTransport,
    pub risk_tier: McpMarketplaceRiskTier,
    pub pinned_version: String,
    pub enabled: bool,
    pub spec_without_secrets: McpServerSpec,
    pub vault_refs: BTreeMap<String, String>,
    pub target_providers: Vec<McpMarketplaceProviderTarget>,
    pub target_bot_ids: Vec<String>,
    pub tool_manifest_sha256: Option<String>,
    pub last_test_ok: Option<bool>,
    pub last_test_error: Option<String>,
    pub last_tool_count: Option<u64>,
    #[serde(default)]
    pub discovered_tools: Vec<McpTestTool>,
    pub installed_at: u64,
    pub updated_at: u64,
    #[serde(default, alias = "owner_confirmed")]
    pub owner_confirmed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<McpOAuthMetadata>,
}

impl McpMarketplaceInstallView {
    pub fn is_custom(&self) -> bool {
        self.catalog_id == "custom"
    }

    pub fn supports_oauth(&self) -> bool {
        self.transport != McpMarketplaceTransport::Stdio
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceInstallsResponse {
    #[serde(default)]
    pub installs: Vec<McpMarketplaceInstallView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceInstallEnvelope {
    pub install: McpMarketplaceInstallView,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vault_warnings: Vec<McpVaultWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceToggleRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_providers: Option<Vec<McpMarketplaceProviderTarget>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_bot_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceTestServerInfo {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum McpServerTestResult {
    Ok {
        ok: bool,
        #[serde(rename = "durationMs")]
        duration_ms: u64,
        server: McpMarketplaceTestServerInfo,
        #[serde(rename = "protocolVersion")]
        protocol_version: Option<String>,
        #[serde(rename = "toolCount")]
        tool_count: u64,
        #[serde(rename = "morePages")]
        more_pages: bool,
        tools: Vec<McpTestTool>,
    },
    Err {
        ok: bool,
        #[serde(rename = "durationMs")]
        duration_ms: u64,
        stage: String,
        error: String,
        #[serde(rename = "timedOut")]
        timed_out: bool,
        #[serde(rename = "stderrTail", default)]
        stderr_tail: Option<String>,
        #[serde(default)]
        note: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpMarketplaceTestInstallResponse {
    pub install: McpMarketplaceInstallView,
    pub result: McpServerTestResult,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_marketplace_dtos_round_trip_camel_case_json() {
        let preview = McpMarketplacePreviewResponse {
            intent_id: "mcpi_1".to_string(),
            intent_hash: "a".repeat(64),
            expires_at: 1_700_000_000,
            catalog_id: "github".to_string(),
            install_id: "github".to_string(),
            pinned_version: "npm:@modelcontextprotocol/server-github@2025.4.8".to_string(),
            transport: McpMarketplaceTransport::StreamableHttp,
            host_compat: McpMarketplaceHostCompat::Both,
            current_host_kind: McpMarketplaceHostKind::LocalMac,
            host_compatible: true,
            risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
            default_action_classes: vec!["read_remote_verified".to_string()],
            resolved_spec_without_secrets: McpServerSpec::Http {
                url: "https://api.githubcopilot.com/mcp/".to_string(),
                headers: None,
                enabled: None,
            },
            required_secrets: vec![McpMarketplaceRequiredSecret {
                env_or_header: "GITHUB_PERSONAL_ACCESS_TOKEN".to_string(),
                label_ko: "GitHub 개인 액세스 토큰".to_string(),
                kind: "bearer".to_string(),
                header_name: Some("Authorization".to_string()),
                required: true,
                help_url: Some("https://github.com/settings/tokens".to_string()),
            }],
            target_providers: vec![McpMarketplaceProviderTarget::new("claude")],
            target_bot_ids: vec!["bot-1".to_string()],
            policy_epoch: 1,
        };

        let json = serde_json::to_string(&preview).expect("serialize preview");
        assert!(json.contains("\"intentHash\""));
        assert!(json.contains("\"resolvedSpecWithoutSecrets\""));
        let decoded: McpMarketplacePreviewResponse =
            serde_json::from_str(&json).expect("deserialize preview");
        assert_eq!(decoded, preview);

        let install = McpMarketplaceInstallView {
            install_id: "github".to_string(),
            catalog_id: "github".to_string(),
            name: "github".to_string(),
            title_ko: "GitHub".to_string(),
            publisher: "GitHub".to_string(),
            trust_tier: McpMarketplaceTrustTier::VerifiedOfficial,
            category: McpMarketplaceCategory::DevCode,
            transport: McpMarketplaceTransport::StreamableHttp,
            risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
            pinned_version: "npm:@modelcontextprotocol/server-github@2025.4.8".to_string(),
            enabled: true,
            spec_without_secrets: preview.resolved_spec_without_secrets.clone(),
            vault_refs: BTreeMap::from([(
                "GITHUB_PERSONAL_ACCESS_TOKEN".to_string(),
                "vault:mcp.github.GITHUB_PERSONAL_ACCESS_TOKEN".to_string(),
            )]),
            target_providers: vec![McpMarketplaceProviderTarget::new("claude")],
            target_bot_ids: vec![],
            tool_manifest_sha256: Some("b".repeat(64)),
            last_test_ok: Some(true),
            last_test_error: None,
            last_tool_count: Some(4),
            discovered_tools: vec![McpTestTool {
                name: "get_issue".to_string(),
                title: None,
                description: Some("Read issue".to_string()),
            }],
            installed_at: 100,
            updated_at: 200,
            owner_confirmed: true,
            oauth: Some(McpOAuthMetadata {
                auth_status: McpOAuthAuthStatus::Connected,
                has_refresh_token: true,
                expires_at: Some(1_800_000_000_000),
                token_type: Some("Bearer".to_string()),
                scope: Some("read write".to_string()),
                client_id: Some("client-1".to_string()),
                token_endpoint: Some("https://auth.example.com/oauth/token".to_string()),
                last_refreshed_at: None,
                last_refresh_error_code: None,
            }),
        };
        let install_json = serde_json::to_string(&install).expect("serialize install");
        assert!(install_json.contains("\"ownerConfirmed\":true"));
        let decoded_install: McpMarketplaceInstallView =
            serde_json::from_str(&install_json).expect("deserialize install");
        assert_eq!(decoded_install, install);
    }

    #[test]
    fn custom_mcp_and_oauth_payloads_redact_secrets_and_round_trip() {
        let mut secrets = BTreeMap::new();
        secrets.insert("API_KEY".to_string(), "sk-super-secret-value".to_string());
        let oauth = McpOAuthTokenPayload {
            access_token: "acc-very-secret-token".to_string(),
            refresh_token: Some("ref-very-secret-token".to_string()),
            token_endpoint: Some("https://auth.example.com/token".to_string()),
            client_id: Some("cid-1".to_string()),
            client_secret: Some("cs-very-secret".to_string()),
            expires_in: Some(3600),
            expires_at: None,
            scope: Some("mcp:read".to_string()),
            token_type: Some("Bearer".to_string()),
        };
        let req = McpCustomInstallRequest {
            catalog_id: "custom".to_string(),
            install_id: "my-custom-mcp".to_string(),
            name: "My Custom".to_string(),
            title_ko: Some("내 커스텀".to_string()),
            transport: McpMarketplaceTransport::StreamableHttp,
            pinned_version: "custom".to_string(),
            spec_without_secrets: McpServerSpec::Http {
                url: "https://mcp.example.com/v1".to_string(),
                headers: None,
                enabled: None,
            },
            secrets,
            confirmed_by_owner: true,
            target_providers: vec![McpMarketplaceProviderTarget::new("claude")],
            target_bot_ids: Vec::new(),
            remember_secrets: Some(true),
            oauth: Some(oauth.clone()),
        };

        let dbg = format!("{req:?}");
        assert!(!dbg.contains("sk-super-secret-value"));
        assert!(!dbg.contains("acc-very-secret-token"));
        assert!(!dbg.contains("ref-very-secret-token"));
        assert!(!dbg.contains("cs-very-secret"));

        let wire = serde_json::to_string(&req).expect("serialize custom req");
        assert!(wire.contains("\"catalogId\":\"custom\""));
        assert!(wire.contains("\"confirmedByOwner\":true"));
        assert!(wire.contains("\"transport\":\"streamable-http\""));
        assert!(wire.contains("\"type\":\"http\""));
        assert!(wire.contains("\"rememberSecrets\":true"));
        let decoded: McpCustomInstallRequest =
            serde_json::from_str(&wire).expect("deserialize custom req");
        assert_eq!(decoded, req);

        let snake_install = r#"{
            "installId": "custom-1",
            "catalogId": "custom",
            "name": "Custom 1",
            "titleKo": "Custom 1",
            "publisher": "custom",
            "trustTier": "community_pinned",
            "category": "dev_code",
            "transport": "sse",
            "riskTier": "mutating_requires_approval",
            "pinnedVersion": "custom",
            "enabled": true,
            "specWithoutSecrets": { "type": "sse", "url": "https://example.com/sse" },
            "vaultRefs": {},
            "targetProviders": ["claude"],
            "targetBotIds": [],
            "toolManifestSha256": null,
            "lastTestOk": null,
            "lastTestError": null,
            "lastToolCount": null,
            "discoveredTools": [],
            "installedAt": 1,
            "updatedAt": 2,
            "owner_confirmed": true,
            "oauth": { "authStatus": "needs_reauth", "hasRefreshToken": false }
        }"#;
        let parsed: McpMarketplaceInstallView =
            serde_json::from_str(snake_install).expect("parse snake owner_confirmed");
        assert!(parsed.owner_confirmed);
        assert!(parsed.is_custom());
        assert!(parsed.supports_oauth());
        assert_eq!(
            parsed.oauth.as_ref().map(|o| o.auth_status),
            Some(McpOAuthAuthStatus::NeedsReauth)
        );

        assert!(is_valid_mcp_install_id("my-custom-mcp-1"));
        assert!(!is_valid_mcp_install_id("A"));
        assert!(!is_valid_mcp_install_id("Bad_Id"));
        assert!(!is_valid_mcp_install_id("-leading-dash"));
        assert!(is_valid_mcp_secret_key("X-API-Key"));
        assert!(is_valid_mcp_secret_key("GITHUB_TOKEN"));
        assert!(!is_valid_mcp_secret_key("1BAD"));
        assert!(!is_valid_mcp_secret_key("bad key"));
    }

    #[test]
    fn mcp_provider_target_preserves_unknown_future_provider_ids() {
        let decoded: Vec<McpMarketplaceProviderTarget> =
            serde_json::from_str(r#"["claude","acme-ai","agy"]"#)
                .expect("deserialize provider targets with unknown entry");
        assert_eq!(
            decoded,
            vec![
                McpMarketplaceProviderTarget::new("claude"),
                McpMarketplaceProviderTarget::new("acme-ai"),
                McpMarketplaceProviderTarget::new("agy"),
            ]
        );
        assert_eq!(decoded[1].id(), "acme-ai");
        let wire = serde_json::to_string(&decoded).expect("serialize provider targets");
        assert_eq!(wire, r#"["claude","acme-ai","agy"]"#);

        let normalized: McpMarketplaceProviderTarget =
            serde_json::from_str(r#""  Acme-AI  ""#).expect("normalize provider target");
        assert_eq!(normalized, McpMarketplaceProviderTarget::new("acme-ai"));
        assert_eq!(normalized.id(), "acme-ai");

        let registry =
            crate::types::ProviderRegistry::new(vec![crate::types::ProviderDescriptorDto {
                id: "acme-ai".to_string(),
                display_name: "Acme AI".to_string(),
                enabled: true,
                ..Default::default()
            }]);
        let from_reg = McpMarketplaceProviderTarget::from_registry(&registry);
        assert_eq!(from_reg, vec![McpMarketplaceProviderTarget::new("acme-ai")]);
        assert_eq!(from_reg[0].label(&registry), "Acme AI");
    }
}
