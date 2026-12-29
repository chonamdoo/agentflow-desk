use std::fmt;

pub use af_protocol::{
    PairedBotAvailability, PairedBotGrantType, PairedBotToolPolicy, PairedBotWriteMode,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::client::DeskClient;
use crate::error::DeskError;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelCapabilities {
    pub id: String,
    #[serde(default)]
    pub can_receive: bool,
    #[serde(default)]
    pub can_draft: bool,
    #[serde(default)]
    pub can_send_after_approval: bool,
    #[serde(default)]
    pub supports_smtp: bool,
    #[serde(default)]
    pub read_only_mode: bool,
    #[serde(default = "default_true")]
    pub requires_desktop_setup: bool,
    #[serde(default)]
    pub supports_auto_ingest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectionsCapabilities {
    #[serde(default)]
    pub scope_modes: Vec<String>,
    #[serde(default = "default_true")]
    pub desktop_only_install: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalBotCapabilityCatalogEntry {
    pub id: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalBotsCapabilities {
    pub pairing_supported: bool,
    #[serde(default = "default_true")]
    pub opt_in_default_off: bool,
    #[serde(default)]
    pub fixed_security_locks: Vec<String>,
    pub one_click_revoke: bool,
    #[serde(default)]
    pub catalog: Vec<ExternalBotCapabilityCatalogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionsCapabilitiesResponse {
    #[serde(default)]
    pub channels: Vec<ChannelCapabilities>,
    pub mcp: McpConnectionsCapabilities,
    pub external_bots: ExternalBotsCapabilities,
}

impl ConnectionsCapabilitiesResponse {
    pub fn channel(&self, channel_id: &str) -> Option<&ChannelCapabilities> {
        self.channels.iter().find(|entry| entry.id == channel_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalBotSecurityLocks {
    #[serde(default = "default_true")]
    pub read_only: bool,
    #[serde(default = "default_true")]
    pub no_tools: bool,
    #[serde(default = "default_true")]
    pub no_host_access: bool,
    #[serde(default)]
    pub write_mode: PairedBotWriteMode,
    #[serde(default)]
    pub tool_policy: PairedBotToolPolicy,
    #[serde(default)]
    pub host_access: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalPairedBotView {
    pub bot_id: String,
    pub display_name: String,
    pub role: String,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub provider_id: String,
    #[serde(default)]
    pub endpoint_url: Option<String>,
    #[serde(default)]
    pub allowed_room_ids: Vec<String>,
    #[serde(default)]
    pub pairing_epoch: u64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub removed: bool,
    pub availability: PairedBotAvailability,
    #[serde(default)]
    pub status_code: String,
    #[serde(default)]
    pub status_label_ko: String,
    #[serde(default)]
    pub retry_after_ms: Option<u64>,
    #[serde(default)]
    pub resets_at_ms: Option<u64>,
    #[serde(default)]
    pub revoked_at_ms: Option<u64>,
    #[serde(default)]
    pub created_at_ms: Option<u64>,
    #[serde(default)]
    pub updated_at_ms: Option<u64>,
    #[serde(default)]
    pub write_mode: PairedBotWriteMode,
    #[serde(default)]
    pub tool_policy: PairedBotToolPolicy,
    #[serde(default)]
    pub host_access: String,
    pub security_locks: ExternalBotSecurityLocks,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalPairedBotsResponse {
    #[serde(default)]
    pub bots: Vec<ExternalPairedBotView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueExternalBotPairingCodeRequest {
    #[serde(default)]
    pub allowed_room_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_challenge_s256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_ms: Option<u64>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssuedExternalBotPairingCodeResponse {
    pub code_id: String,
    pub code: String,
    pub grant_type: PairedBotGrantType,
    #[serde(default)]
    pub target_bot_id: Option<String>,
    #[serde(default)]
    pub code_challenge_s256: Option<String>,
    #[serde(default)]
    pub allowed_room_ids: Vec<String>,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
}

impl fmt::Debug for IssuedExternalBotPairingCodeResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IssuedExternalBotPairingCodeResponse")
            .field("code_id", &self.code_id)
            .field("code", &"[REDACTED]")
            .field("grant_type", &self.grant_type)
            .field("target_bot_id", &self.target_bot_id)
            .field("code_challenge_s256", &self.code_challenge_s256)
            .field("allowed_room_ids", &self.allowed_room_ids)
            .field("issued_at_ms", &self.issued_at_ms)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairExternalBotRequest {
    pub grant_type: PairedBotGrantType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    pub bot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_verifier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_challenge_s256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
}

impl fmt::Debug for PairExternalBotRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairExternalBotRequest")
            .field("grant_type", &self.grant_type)
            .field("code", &self.code.as_ref().map(|_| "[REDACTED]"))
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("bot_id", &self.bot_id)
            .field("display_name", &self.display_name)
            .field("role", &self.role)
            .field("avatar", &self.avatar)
            .field("color", &self.color)
            .field(
                "code_verifier",
                &self.code_verifier.as_ref().map(|_| "[REDACTED]"),
            )
            .field("code_challenge_s256", &self.code_challenge_s256)
            .field("provider_id", &self.provider_id)
            .field("endpoint_url", &self.endpoint_url)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalBotTokenPairResponse {
    pub bot_id: String,
    pub pairing_epoch: u64,
    pub token_family_id: String,
    pub access_token: String,
    pub access_expires_at_ms: u64,
    pub refresh_token: String,
    pub refresh_expires_at_ms: u64,
    #[serde(default)]
    pub write_mode: PairedBotWriteMode,
    #[serde(default)]
    pub tool_policy: PairedBotToolPolicy,
    #[serde(default)]
    pub host_access: String,
    pub security_locks: ExternalBotSecurityLocks,
}

impl fmt::Debug for ExternalBotTokenPairResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExternalBotTokenPairResponse")
            .field("bot_id", &self.bot_id)
            .field("pairing_epoch", &self.pairing_epoch)
            .field("token_family_id", &self.token_family_id)
            .field("access_token", &"[REDACTED]")
            .field("access_expires_at_ms", &self.access_expires_at_ms)
            .field("refresh_token", &"[REDACTED]")
            .field("refresh_expires_at_ms", &self.refresh_expires_at_ms)
            .field("write_mode", &self.write_mode)
            .field("tool_policy", &self.tool_policy)
            .field("host_access", &self.host_access)
            .field("security_locks", &self.security_locks)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevokeExternalBotResponse {
    pub bot: ExternalPairedBotView,
}

impl DeskClient {
    pub async fn get_connections_capabilities(
        &self,
    ) -> Result<ConnectionsCapabilitiesResponse, DeskError> {
        self.get_json("api/connections/capabilities").await
    }

    pub async fn list_external_paired_bots(&self) -> Result<Vec<ExternalPairedBotView>, DeskError> {
        let resp: ExternalPairedBotsResponse = self.get_json("api/external-bots").await?;
        Ok(resp.bots)
    }

    pub async fn issue_external_bot_pairing_code(
        &self,
        req: &IssueExternalBotPairingCodeRequest,
    ) -> Result<IssuedExternalBotPairingCodeResponse, DeskError> {
        self.send_json_path(Method::POST, "api/external-bots/pairing-codes", Some(req))
            .await
    }

    pub async fn pair_external_bot(
        &self,
        req: &PairExternalBotRequest,
    ) -> Result<ExternalBotTokenPairResponse, DeskError> {
        self.send_json_path(Method::POST, "api/external-bots/pair", Some(req))
            .await
    }

    pub async fn revoke_external_paired_bot(
        &self,
        bot_id: &str,
    ) -> Result<ExternalPairedBotView, DeskError> {
        let trimmed = bot_id.trim();
        if trimmed.is_empty() {
            return Err(DeskError::InvalidConfig(
                "external paired bot_id must not be empty".to_string(),
            ));
        }
        let path = format!(
            "api/external-bots/{}/revoke",
            crate::bots::percent_encode_path_segment(trimmed)
        );
        let empty = json!({});
        let resp: RevokeExternalBotResponse = self
            .send_json_path(Method::POST, &path, Some(&empty))
            .await?;
        Ok(resp.bot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::config::DeskConfig;

    #[test]
    fn connections_capabilities_decodes_exact_server_fixture() {
        let raw = json!({
            "channels": [
                {
                    "id": "gmail",
                    "canReceive": true,
                    "canDraft": true,
                    "canSendAfterApproval": true,
                    "supportsSmtp": false,
                    "readOnlyMode": false,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": true
                },
                {
                    "id": "imap",
                    "canReceive": true,
                    "canDraft": false,
                    "canSendAfterApproval": false,
                    "supportsSmtp": false,
                    "readOnlyMode": true,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": false
                },
                {
                    "id": "threads",
                    "canReceive": true,
                    "canDraft": false,
                    "canSendAfterApproval": true,
                    "supportsSmtp": false,
                    "readOnlyMode": false,
                    "requiresDesktopSetup": true,
                    "supportsAutoIngest": false
                }
            ],
            "mcp": {
                "scopeModes": ["all_allowed_bots", "selected_bots_only"],
                "desktopOnlyInstall": true
            },
            "externalBots": {
                "pairingSupported": false,
                "optInDefaultOff": true,
                "fixedSecurityLocks": ["read_only", "no_tools", "no_host_access"],
                "oneClickRevoke": true,
                "catalog": [
                    { "id": "muse_ai", "status": "planned" },
                    { "id": "pickle", "status": "planned" }
                ]
            }
        });
        let parsed: ConnectionsCapabilitiesResponse = serde_json::from_value(raw).unwrap();
        assert_eq!(parsed.channels.len(), 3);
        let gmail = parsed.channel("gmail").unwrap();
        assert!(gmail.can_receive && gmail.can_draft && gmail.can_send_after_approval);
        let imap = parsed.channel("imap").unwrap();
        assert!(imap.read_only_mode && !imap.can_send_after_approval && !imap.supports_smtp);
        assert_eq!(
            parsed.mcp.scope_modes,
            vec!["all_allowed_bots", "selected_bots_only"]
        );
        assert!(parsed.mcp.desktop_only_install);
        assert!(!parsed.external_bots.pairing_supported);
        assert!(parsed.external_bots.opt_in_default_off);
        assert_eq!(
            parsed.external_bots.fixed_security_locks,
            vec!["read_only", "no_tools", "no_host_access"]
        );
        assert!(parsed.external_bots.one_click_revoke);
        assert_eq!(parsed.external_bots.catalog.len(), 2);
        assert_eq!(parsed.external_bots.catalog[0].id, "muse_ai");
        assert_eq!(parsed.external_bots.catalog[0].status, "planned");
    }

    #[test]
    fn external_bot_list_decodes_exact_server_fixtures_for_all_fault_states() {
        let raw = json!({
            "bots": [
                {
                    "botId": "muse-ai",
                    "displayName": "Muse External",
                    "role": "reviewer",
                    "avatar": "muse",
                    "color": "#3B82F6",
                    "providerId": "external_paired",
                    "endpointUrl": "https://external.example.invalid/muse",
                    "allowedRoomIds": ["room-1"],
                    "pairingEpoch": 1,
                    "status": "active",
                    "removed": false,
                    "availability": { "status": "ready" },
                    "statusCode": "ready",
                    "statusLabelKo": "연결됨",
                    "retryAfterMs": null,
                    "resetsAtMs": null,
                    "revokedAtMs": null,
                    "createdAtMs": 1700000000000_u64,
                    "updatedAtMs": 1700000001000_u64,
                    "writeMode": "read_only",
                    "toolPolicy": "no_tools",
                    "hostAccess": "no_host_access",
                    "securityLocks": {
                        "readOnly": true,
                        "noTools": true,
                        "noHostAccess": true,
                        "writeMode": "read_only",
                        "toolPolicy": "no_tools",
                        "hostAccess": "no_host_access"
                    }
                },
                {
                    "botId": "quota-bot",
                    "displayName": "Quota Bot",
                    "role": "helper",
                    "avatar": null,
                    "color": null,
                    "providerId": "external_paired",
                    "endpointUrl": null,
                    "allowedRoomIds": [],
                    "pairingEpoch": 2,
                    "status": "active",
                    "removed": false,
                    "availability": { "status": "quota_cooldown", "resetsAtMs": 1700000180000_u64 },
                    "statusCode": "quota_cooldown",
                    "statusLabelKo": "사용 한도에 도달했어요.",
                    "retryAfterMs": 180000_u64,
                    "resetsAtMs": 1700000180000_u64,
                    "revokedAtMs": null,
                    "writeMode": "read_only",
                    "toolPolicy": "no_tools",
                    "hostAccess": "no_host_access",
                    "securityLocks": {
                        "readOnly": true,
                        "noTools": true,
                        "noHostAccess": true,
                        "writeMode": "read_only",
                        "toolPolicy": "no_tools",
                        "hostAccess": "no_host_access"
                    }
                },
                {
                    "botId": "suspended-bot",
                    "displayName": "Suspended Bot",
                    "role": "helper",
                    "avatar": null,
                    "color": null,
                    "providerId": "external_paired",
                    "endpointUrl": null,
                    "allowedRoomIds": [],
                    "pairingEpoch": 1,
                    "status": "active",
                    "removed": false,
                    "availability": { "status": "subscription_suspended", "reason": "billing_inactive" },
                    "statusCode": "subscription_suspended",
                    "statusLabelKo": "이 계정에서 사용할 수 있는 이용권이 없어요.",
                    "retryAfterMs": null,
                    "resetsAtMs": null,
                    "revokedAtMs": null,
                    "writeMode": "read_only",
                    "toolPolicy": "no_tools",
                    "hostAccess": "no_host_access",
                    "securityLocks": {
                        "readOnly": true,
                        "noTools": true,
                        "noHostAccess": true,
                        "writeMode": "read_only",
                        "toolPolicy": "no_tools",
                        "hostAccess": "no_host_access"
                    }
                },
                {
                    "botId": "auth-bot",
                    "displayName": "Auth Bot",
                    "role": "helper",
                    "avatar": null,
                    "color": null,
                    "providerId": "external_paired",
                    "endpointUrl": null,
                    "allowedRoomIds": [],
                    "pairingEpoch": 1,
                    "status": "active",
                    "removed": false,
                    "availability": { "status": "auth_expired" },
                    "statusCode": "auth_expired",
                    "statusLabelKo": "로그인이 만료됐어요.",
                    "retryAfterMs": null,
                    "resetsAtMs": null,
                    "revokedAtMs": null,
                    "writeMode": "read_only",
                    "toolPolicy": "no_tools",
                    "hostAccess": "no_host_access",
                    "securityLocks": {
                        "readOnly": true,
                        "noTools": true,
                        "noHostAccess": true,
                        "writeMode": "read_only",
                        "toolPolicy": "no_tools",
                        "hostAccess": "no_host_access"
                    }
                },
                {
                    "botId": "revoked-bot",
                    "displayName": "Revoked Bot",
                    "role": "helper",
                    "avatar": null,
                    "color": null,
                    "providerId": "external_paired",
                    "endpointUrl": null,
                    "allowedRoomIds": [],
                    "pairingEpoch": 3,
                    "status": "revoked",
                    "removed": true,
                    "availability": { "status": "revoked" },
                    "statusCode": "revoked",
                    "statusLabelKo": "외부 봇 연결이 해제됐어요.",
                    "retryAfterMs": null,
                    "resetsAtMs": null,
                    "revokedAtMs": 1700000200000_u64,
                    "writeMode": "read_only",
                    "toolPolicy": "no_tools",
                    "hostAccess": "no_host_access",
                    "securityLocks": {
                        "readOnly": true,
                        "noTools": true,
                        "noHostAccess": true,
                        "writeMode": "read_only",
                        "toolPolicy": "no_tools",
                        "hostAccess": "no_host_access"
                    }
                }
            ]
        });
        let parsed: ExternalPairedBotsResponse = serde_json::from_value(raw).unwrap();
        assert_eq!(parsed.bots.len(), 5);
        assert_eq!(parsed.bots[0].availability, PairedBotAvailability::Ready);
        assert_eq!(parsed.bots[0].write_mode, PairedBotWriteMode::ReadOnly);
        assert_eq!(parsed.bots[0].tool_policy, PairedBotToolPolicy::NoTools);
        assert!(parsed.bots[0].security_locks.no_host_access);
        assert_eq!(
            parsed.bots[1].availability,
            PairedBotAvailability::QuotaCooldown {
                resets_at_ms: Some(1_700_000_180_000)
            }
        );
        assert_eq!(parsed.bots[1].retry_after_ms, Some(180_000));
        assert_eq!(
            parsed.bots[2].availability,
            PairedBotAvailability::SubscriptionSuspended {
                reason: "billing_inactive".to_string()
            }
        );
        assert_eq!(
            parsed.bots[3].availability,
            PairedBotAvailability::AuthExpired
        );
        assert!(parsed.bots[4].removed);
        assert_eq!(parsed.bots[4].availability, PairedBotAvailability::Revoked);
    }

    #[test]
    fn external_bot_pairing_code_and_pair_dtos_redact_secrets_in_debug() {
        let issued: IssuedExternalBotPairingCodeResponse = serde_json::from_value(json!({
            "codeId": "code-0123456789abcdef",
            "code": "pb_code_super_secret",
            "grantType": "urn:nara:bot-pairing",
            "targetBotId": null,
            "codeChallengeS256": null,
            "allowedRoomIds": ["room-1"],
            "issuedAtMs": 1700000000000_u64,
            "expiresAtMs": 1700000300000_u64
        }))
        .unwrap();
        assert_eq!(issued.grant_type, PairedBotGrantType::Pairing);
        assert!(!format!("{issued:?}").contains("pb_code_super_secret"));

        let req = PairExternalBotRequest {
            grant_type: PairedBotGrantType::Pairing,
            code: Some("pb_code_req_secret".to_string()),
            refresh_token: None,
            bot_id: "muse-ai".to_string(),
            display_name: Some("Muse External".to_string()),
            role: Some("reviewer".to_string()),
            avatar: Some("muse".to_string()),
            color: Some("#3B82F6".to_string()),
            code_verifier: Some("verifier_secret".to_string()),
            code_challenge_s256: None,
            provider_id: Some("external_paired".to_string()),
            endpoint_url: Some("https://external.example.invalid/muse".to_string()),
        };
        let encoded = serde_json::to_value(&req).unwrap();
        assert_eq!(encoded["grantType"], "urn:nara:bot-pairing");
        assert_eq!(encoded["botId"], "muse-ai");
        assert!(encoded.get("refreshToken").is_none());
        let debug_req = format!("{req:?}");
        assert!(!debug_req.contains("pb_code_req_secret"));
        assert!(!debug_req.contains("verifier_secret"));

        let pair_resp: ExternalBotTokenPairResponse = serde_json::from_value(json!({
            "botId": "muse-ai",
            "pairingEpoch": 1,
            "tokenFamilyId": "fam-1",
            "accessToken": "pb_at_secret",
            "accessExpiresAtMs": 1700003600000_u64,
            "refreshToken": "pb_rt_secret",
            "refreshExpiresAtMs": 1700086400000_u64,
            "writeMode": "read_only",
            "toolPolicy": "no_tools",
            "hostAccess": "no_host_access",
            "securityLocks": {
                "readOnly": true,
                "noTools": true,
                "noHostAccess": true,
                "writeMode": "read_only",
                "toolPolicy": "no_tools",
                "hostAccess": "no_host_access"
            }
        }))
        .unwrap();
        let debug_resp = format!("{pair_resp:?}");
        assert!(!debug_resp.contains("pb_at_secret"));
        assert!(!debug_resp.contains("pb_rt_secret"));
        assert_eq!(pair_resp.write_mode, PairedBotWriteMode::ReadOnly);
        assert_eq!(pair_resp.tool_policy, PairedBotToolPolicy::NoTools);

        let revoked: RevokeExternalBotResponse = serde_json::from_value(json!({
            "bot": {
                "botId": "muse-ai",
                "displayName": "Muse External",
                "role": "reviewer",
                "avatar": null,
                "color": null,
                "providerId": "external_paired",
                "endpointUrl": null,
                "allowedRoomIds": ["room-1"],
                "pairingEpoch": 2,
                "status": "revoked",
                "removed": true,
                "availability": { "status": "revoked" },
                "statusCode": "revoked",
                "statusLabelKo": "외부 봇 연결이 해제됐어요.",
                "retryAfterMs": null,
                "resetsAtMs": null,
                "revokedAtMs": 1700000400000_u64,
                "writeMode": "read_only",
                "toolPolicy": "no_tools",
                "hostAccess": "no_host_access",
                "securityLocks": {
                    "readOnly": true,
                    "noTools": true,
                    "noHostAccess": true,
                    "writeMode": "read_only",
                    "toolPolicy": "no_tools",
                    "hostAccess": "no_host_access"
                }
            }
        }))
        .unwrap();
        assert_eq!(revoked.bot.pairing_epoch, 2);
        assert!(revoked.bot.removed);
    }

    async fn serve_sequence(
        responses: Vec<(&'static str, &'static str, &'static str, String)>,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let mut seen = Vec::new();
            for (expected_prefix, status_line, content_type, body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
                assert!(
                    req_text.starts_with(expected_prefix),
                    "expected prefix {expected_prefix}, got {req_text}"
                );
                seen.push(req_text);
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
            }
            seen
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn connections_and_external_bot_client_methods_hit_exact_routes() {
        let caps_body = json!({
            "channels": [],
            "mcp": { "scopeModes": ["all_allowed_bots", "selected_bots_only"], "desktopOnlyInstall": true },
            "externalBots": {
                "pairingSupported": false,
                "optInDefaultOff": true,
                "fixedSecurityLocks": ["read_only", "no_tools", "no_host_access"],
                "oneClickRevoke": true,
                "catalog": [{ "id": "muse_ai", "status": "planned" }]
            }
        })
        .to_string();
        let bots_body = json!({ "bots": [] }).to_string();
        let code_body = json!({
            "codeId": "code-1",
            "code": "pb_code_live",
            "grantType": "urn:nara:bot-pairing",
            "targetBotId": null,
            "codeChallengeS256": null,
            "allowedRoomIds": ["room-1"],
            "issuedAtMs": 1_u64,
            "expiresAtMs": 2_u64
        })
        .to_string();
        let pair_body = json!({
            "botId": "muse-ai",
            "pairingEpoch": 1,
            "tokenFamilyId": "fam-1",
            "accessToken": "pb_at_live",
            "accessExpiresAtMs": 3_u64,
            "refreshToken": "pb_rt_live",
            "refreshExpiresAtMs": 4_u64,
            "writeMode": "read_only",
            "toolPolicy": "no_tools",
            "hostAccess": "no_host_access",
            "securityLocks": {
                "readOnly": true,
                "noTools": true,
                "noHostAccess": true,
                "writeMode": "read_only",
                "toolPolicy": "no_tools",
                "hostAccess": "no_host_access"
            }
        })
        .to_string();
        let revoke_body = json!({
            "bot": {
                "botId": "muse-ai",
                "displayName": "Muse External",
                "role": "reviewer",
                "avatar": null,
                "color": null,
                "providerId": "external_paired",
                "endpointUrl": null,
                "allowedRoomIds": ["room-1"],
                "pairingEpoch": 2,
                "status": "revoked",
                "removed": true,
                "availability": { "status": "revoked" },
                "statusCode": "revoked",
                "statusLabelKo": "외부 봇 연결이 해제됐어요.",
                "retryAfterMs": null,
                "resetsAtMs": null,
                "revokedAtMs": 5_u64,
                "writeMode": "read_only",
                "toolPolicy": "no_tools",
                "hostAccess": "no_host_access",
                "securityLocks": {
                    "readOnly": true,
                    "noTools": true,
                    "noHostAccess": true,
                    "writeMode": "read_only",
                    "toolPolicy": "no_tools",
                    "hostAccess": "no_host_access"
                }
            }
        })
        .to_string();

        let (base_url, handle) = serve_sequence(vec![
            (
                "GET /api/connections/capabilities ",
                "200 OK",
                "application/json",
                caps_body,
            ),
            (
                "GET /api/external-bots ",
                "200 OK",
                "application/json",
                bots_body,
            ),
            (
                "POST /api/external-bots/pairing-codes ",
                "201 Created",
                "application/json",
                code_body,
            ),
            (
                "POST /api/external-bots/pair ",
                "200 OK",
                "application/json",
                pair_body,
            ),
            (
                "POST /api/external-bots/muse-ai/revoke ",
                "200 OK",
                "application/json",
                revoke_body,
            ),
        ])
        .await;

        let config = DeskConfig::new(&base_url, "test-token").unwrap();
        let client = DeskClient::new(config).unwrap();

        let caps = client.get_connections_capabilities().await.unwrap();
        assert_eq!(caps.external_bots.catalog.len(), 1);
        assert!(client.list_external_paired_bots().await.unwrap().is_empty());
        let issued = client
            .issue_external_bot_pairing_code(&IssueExternalBotPairingCodeRequest {
                allowed_room_ids: vec!["room-1".to_string()],
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(issued.code, "pb_code_live");
        let paired = client
            .pair_external_bot(&PairExternalBotRequest {
                grant_type: PairedBotGrantType::Pairing,
                code: Some("pb_code_live".to_string()),
                refresh_token: None,
                bot_id: "muse-ai".to_string(),
                display_name: Some("Muse External".to_string()),
                role: Some("reviewer".to_string()),
                avatar: None,
                color: None,
                code_verifier: None,
                code_challenge_s256: None,
                provider_id: None,
                endpoint_url: None,
            })
            .await
            .unwrap();
        assert_eq!(paired.pairing_epoch, 1);
        let revoked = client.revoke_external_paired_bot("muse-ai").await.unwrap();
        assert!(revoked.removed);
        assert_eq!(revoked.pairing_epoch, 2);

        let seen = handle.await.unwrap();
        assert_eq!(seen.len(), 5);
    }

    #[test]
    fn external_bots_capabilities_requires_pairing_and_revoke_flags() {
        let missing_pairing = json!({
            "channels": [],
            "mcp": { "scopeModes": [], "desktopOnlyInstall": true },
            "externalBots": {
                "optInDefaultOff": true,
                "fixedSecurityLocks": ["read_only"],
                "oneClickRevoke": true,
                "catalog": []
            }
        });
        assert!(
            serde_json::from_value::<ConnectionsCapabilitiesResponse>(missing_pairing).is_err()
        );

        let missing_revoke = json!({
            "channels": [],
            "mcp": { "scopeModes": [], "desktopOnlyInstall": true },
            "externalBots": {
                "pairingSupported": false,
                "optInDefaultOff": true,
                "fixedSecurityLocks": ["read_only"],
                "catalog": []
            }
        });
        assert!(serde_json::from_value::<ConnectionsCapabilitiesResponse>(missing_revoke).is_err());
    }

    #[tokio::test]
    async fn revoke_external_paired_bot_rejects_blank_and_percent_encodes_spaces() {
        let (base_url, handle) = serve_sequence(vec![(
            "POST /api/external-bots/bot%20with%20space/revoke ",
            "200 OK",
            "application/json",
            json!({
                "bot": {
                    "botId": "bot with space",
                    "displayName": "Space Bot",
                    "role": "reviewer",
                    "avatar": null,
                    "color": null,
                    "providerId": "external_paired",
                    "endpointUrl": null,
                    "allowedRoomIds": ["room-1"],
                    "pairingEpoch": 2,
                    "status": "revoked",
                    "removed": true,
                    "availability": { "status": "revoked" },
                    "statusCode": "revoked",
                    "statusLabelKo": "외부 봇 연결이 해제됐어요.",
                    "retryAfterMs": null,
                    "resetsAtMs": null,
                    "revokedAtMs": 5_u64,
                    "writeMode": "read_only",
                    "toolPolicy": "no_tools",
                    "hostAccess": "no_host_access",
                    "securityLocks": {
                        "readOnly": true,
                        "noTools": true,
                        "noHostAccess": true,
                        "writeMode": "read_only",
                        "toolPolicy": "no_tools",
                        "hostAccess": "no_host_access"
                    }
                }
            })
            .to_string(),
        )])
        .await;

        let config = DeskConfig::new(&base_url, "test-token").unwrap();
        let client = DeskClient::new(config).unwrap();

        assert!(matches!(
            client.revoke_external_paired_bot("").await,
            Err(DeskError::InvalidConfig(_))
        ));
        assert!(matches!(
            client.revoke_external_paired_bot("   \t  ").await,
            Err(DeskError::InvalidConfig(_))
        ));

        let revoked = client
            .revoke_external_paired_bot("bot with space")
            .await
            .unwrap();
        assert!(revoked.removed);
        let seen = handle.await.unwrap();
        assert_eq!(seen.len(), 1);
    }
}
