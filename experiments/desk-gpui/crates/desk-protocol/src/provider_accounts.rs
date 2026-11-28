use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::types::RawEventEnvelope;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderAccountAuthMode {
    SubscriptionCli,
    ApiKey,
    LocalNone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileIsolation {
    HostDefault,
    IsolatedDir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountAuthState {
    Ready,
    NotConnected,
    NeedsLogin,
    MissingKey,
    Expiring,
    Error,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostCompatibility {
    LocalAndCloud,
    LocalOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostDeploymentKind {
    CloudVm,
    LocalMac,
    LocalOther,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccount {
    pub id: String,
    pub provider_kind: String,
    pub label: String,
    pub auth_mode: ProviderAccountAuthMode,
    pub profile_isolation: ProfileIsolation,
    #[serde(default)]
    pub profile_dir: Option<String>,
    #[serde(default)]
    pub vault_secret_ref: Option<String>,
    #[serde(default)]
    pub endpoint_url: Option<String>,
    pub enabled: bool,
    pub priority: u32,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub archived_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitWindow {
    pub provider: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub account_label: Option<String>,
    pub window_id: String,
    pub status: String,
    #[serde(default)]
    pub used_percent: Option<f64>,
    #[serde(default)]
    pub resets_at: Option<String>,
    pub observed_at: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub stale: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitsResponse {
    #[serde(default)]
    pub windows: Vec<RateLimitWindow>,
    #[serde(default)]
    pub warn_percent: Option<f64>,
    #[serde(default)]
    pub billing: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountQuotaSnapshot {
    #[serde(default)]
    pub windows: Vec<RateLimitWindow>,
    #[serde(default)]
    pub worst_remaining_percent: Option<f64>,
    pub status: String,
    #[serde(default)]
    pub resets_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountStatus {
    pub account_id: String,
    pub auth_state: AccountAuthState,
    #[serde(default)]
    pub account_email: Option<String>,
    #[serde(default)]
    pub login_expires_at: Option<String>,
    pub quota_snapshot: AccountQuotaSnapshot,
    #[serde(default)]
    pub cooldown_until: Option<String>,
    #[serde(default)]
    pub last_checked_at: Option<String>,
    pub host_compatibility: HostCompatibility,
    #[serde(default)]
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountWithStatus {
    pub account: ProviderAccount,
    pub status: ProviderAccountStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountsListResponse {
    #[serde(default)]
    pub accounts: Vec<ProviderAccountWithStatus>,
    pub host_kind: HostDeploymentKind,
    #[serde(default)]
    pub is_b_off: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProviderAccountRequest {
    pub provider_kind: String,
    pub label: String,
    pub auth_mode: ProviderAccountAuthMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProviderAccountRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountLoginCommandResponse {
    pub account_id: String,
    pub command: String,
    #[serde(default)]
    pub argv: Vec<String>,
    #[serde(default)]
    pub env_keys: Vec<String>,
    #[serde(default)]
    pub env: std::collections::HashMap<String, String>,
    pub cwd: String,
    pub profile_dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailoverModelRef {
    pub provider: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoFailoverScopes {
    #[serde(default = "default_true")]
    pub roles: bool,
    #[serde(default = "default_true")]
    pub bots: bool,
    #[serde(default = "default_true")]
    pub sessions: bool,
    #[serde(default = "default_true")]
    pub af_pre_start: bool,
}

fn default_true() -> bool {
    true
}

impl Default for AutoFailoverScopes {
    fn default() -> Self {
        Self {
            roles: true,
            bots: true,
            sessions: true,
            af_pre_start: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderFailoverEndpoint {
    pub provider: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub account_label: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderFailoverEvent {
    pub scope: String,
    pub reason: String,
    pub from: ProviderFailoverEndpoint,
    #[serde(default)]
    pub to: Option<ProviderFailoverEndpoint>,
    #[serde(default)]
    pub resets_at: Option<String>,
    pub target_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountEnvelope {
    account: ProviderAccountWithStatus,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountsArrayEnvelope {
    accounts: Vec<ProviderAccountWithStatus>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReorderBody<'a> {
    account_ids: &'a [String],
}

pub fn parse_provider_failover_event(raw: &RawEventEnvelope) -> Option<ProviderFailoverEvent> {
    if raw.event_type != "provider.failover" {
        return None;
    }
    serde_json::from_value(raw.payload.clone()).ok()
}

impl DeskClient {
    fn account_url(&self, account_id: &str, suffix: Option<&str>) -> Result<Url, DeskError> {
        if account_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "account_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config().http_url("api/provider-accounts")?;
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?;
            segs.push(account_id);
            if let Some(tail) = suffix {
                segs.push(tail);
            }
        }
        Ok(url)
    }

    pub async fn list_provider_accounts(&self) -> Result<ProviderAccountsListResponse, DeskError> {
        let url = self.config().http_url("api/provider-accounts")?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn create_provider_account(
        &self,
        req: &CreateProviderAccountRequest,
    ) -> Result<ProviderAccountWithStatus, DeskError> {
        let url = self.config().http_url("api/provider-accounts")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: AccountEnvelope = decode_json_response(response).await?;
        Ok(envelope.account)
    }

    pub async fn update_provider_account(
        &self,
        account_id: &str,
        req: &UpdateProviderAccountRequest,
    ) -> Result<ProviderAccountWithStatus, DeskError> {
        let url = self.account_url(account_id, None)?;
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: AccountEnvelope = decode_json_response(response).await?;
        Ok(envelope.account)
    }

    pub async fn delete_provider_account(&self, account_id: &str) -> Result<(), DeskError> {
        let url = self.account_url(account_id, None)?;
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let _: Value = decode_json_response(response).await?;
        Ok(())
    }

    pub async fn reorder_provider_accounts(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<ProviderAccountWithStatus>, DeskError> {
        let url = self.config().http_url("api/provider-accounts/reorder")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&ReorderBody { account_ids })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: AccountsArrayEnvelope = decode_json_response(response).await?;
        Ok(envelope.accounts)
    }

    pub async fn probe_provider_account(
        &self,
        account_id: &str,
    ) -> Result<ProviderAccountWithStatus, DeskError> {
        let url = self.account_url(account_id, Some("probe"))?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let envelope: AccountEnvelope = decode_json_response(response).await?;
        Ok(envelope.account)
    }

    pub async fn account_login_command(
        &self,
        account_id: &str,
    ) -> Result<AccountLoginCommandResponse, DeskError> {
        let url = self.account_url(account_id, Some("login-command"))?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn get_usage_limits(&self) -> Result<RateLimitsResponse, DeskError> {
        let url = self.config().http_url("api/usage/limits")?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn patch_settings(&self, patch: &Value) -> Result<Value, DeskError> {
        let url = self.config().http_url("api/settings")?;
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(patch)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn provider_accounts_and_failover_event_deserialize_roundtrip() {
        let payload = json!({
            "accounts": [{
                "account": {
                    "id": "acct_1",
                    "providerKind": "claude",
                    "label": "Claude 회사",
                    "authMode": "subscription_cli",
                    "profileIsolation": "isolated_dir",
                    "profileDir": "/tmp/synthetic/acct_1",
                    "vaultSecretRef": null,
                    "endpointUrl": null,
                    "enabled": true,
                    "priority": 0,
                    "defaultModel": null,
                    "defaultEffort": null,
                    "createdAt": "2026-11-27T00:00:00.000Z",
                    "updatedAt": "2026-11-27T00:00:00.000Z",
                    "archivedAt": null
                },
                "status": {
                    "accountId": "acct_1",
                    "authState": "ready",
                    "accountEmail": "work@example.com",
                    "loginExpiresAt": null,
                    "quotaSnapshot": {
                        "windows": [],
                        "worstRemainingPercent": 82.0,
                        "status": "ok",
                        "resetsAt": null
                    },
                    "cooldownUntil": null,
                    "lastCheckedAt": null,
                    "hostCompatibility": "local_only",
                    "errorMessage": null
                }
            }],
            "hostKind": "local_mac",
            "isBOff": false
        });
        let parsed: ProviderAccountsListResponse = serde_json::from_value(payload).unwrap();
        assert_eq!(parsed.accounts.len(), 1);
        assert_eq!(parsed.accounts[0].account.label, "Claude 회사");
        assert_eq!(parsed.host_kind, HostDeploymentKind::LocalMac);

        let not_connected: AccountAuthState = serde_json::from_str("\"not_connected\"").unwrap();
        assert_eq!(not_connected, AccountAuthState::NotConnected);
        assert_eq!(
            serde_json::to_string(&AccountAuthState::NotConnected).unwrap(),
            "\"not_connected\""
        );

        let raw_event = RawEventEnvelope {
            seq: 12,
            session_id: None,
            ts: "2026-11-27T01:00:00.000Z".to_string(),
            event_type: "provider.failover".to_string(),
            payload: json!({
                "scope": "bot",
                "reason": "usage_limit",
                "from": { "provider": "claude", "accountId": "acct_1", "accountLabel": "Claude 개인" },
                "to": { "provider": "codex", "accountId": "acct_2", "accountLabel": "Codex #1" },
                "resetsAt": "2026-11-27T03:00:00.000Z",
                "targetId": "bot:main",
                "projectId": null
            }),
        };
        let parsed_ev = parse_provider_failover_event(&raw_event).unwrap();
        assert_eq!(parsed_ev.scope, "bot");
        assert_eq!(parsed_ev.to.unwrap().provider, "codex");
    }
}
