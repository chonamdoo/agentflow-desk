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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpMarketplaceProviderTarget {
    Claude,
    Codex,
    Agy,
    #[serde(other)]
    Unknown,
}

impl McpMarketplaceProviderTarget {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Agy];

    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
            Self::Unknown => "unknown",
        }
    }

    pub fn label(self, registry: &crate::types::ProviderRegistry) -> String {
        registry.display_name(self.id())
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
        #[serde(default)]
        env: Option<BTreeMap<String, String>>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        enabled: Option<bool>,
    },
    #[serde(rename = "http")]
    Http {
        url: String,
        #[serde(default)]
        headers: Option<BTreeMap<String, String>>,
        #[serde(default)]
        enabled: Option<bool>,
    },
    #[serde(rename = "sse")]
    Sse {
        url: String,
        #[serde(default)]
        headers: Option<BTreeMap<String, String>>,
        #[serde(default)]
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
            target_providers: vec![McpMarketplaceProviderTarget::Claude],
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
            target_providers: vec![McpMarketplaceProviderTarget::Claude],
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
        };
        let install_json = serde_json::to_string(&install).expect("serialize install");
        let decoded_install: McpMarketplaceInstallView =
            serde_json::from_str(&install_json).expect("deserialize install");
        assert_eq!(decoded_install, install);
    }

    #[test]
    fn mcp_provider_target_deserializes_unknown_future_provider_as_unknown() {
        let decoded: Vec<McpMarketplaceProviderTarget> =
            serde_json::from_str(r#"["claude","acme","agy"]"#)
                .expect("deserialize provider targets with unknown entry");
        assert_eq!(
            decoded,
            vec![
                McpMarketplaceProviderTarget::Claude,
                McpMarketplaceProviderTarget::Unknown,
                McpMarketplaceProviderTarget::Agy,
            ]
        );
        assert_eq!(McpMarketplaceProviderTarget::Unknown.id(), "unknown");
    }
}
