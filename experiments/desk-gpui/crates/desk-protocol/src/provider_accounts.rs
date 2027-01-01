use std::collections::BTreeMap;
use std::fmt;

pub use af_protocol::provider_login::{
    ProviderAccountCapabilities, ProviderLoginAttemptState, ProviderLoginCommandRequest,
    ProviderLoginInteraction, ProviderLoginSessionResponse, ProviderLoginVerificationState,
};
pub use af_protocol::{QuotaOrigin, QuotaScope};
use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize};

fn deserialize_optional_quota_origin<'de, D>(
    deserializer: D,
) -> Result<Option<QuotaOrigin>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    Ok(raw.as_deref().map(|value| match value {
        "measured" => QuotaOrigin::Measured,
        "shared" => QuotaOrigin::Shared,
        "stale" => QuotaOrigin::Stale,
        "zero" => QuotaOrigin::Zero,
        _ => QuotaOrigin::Unknown,
    }))
}

fn deserialize_optional_quota_scope<'de, D>(deserializer: D) -> Result<Option<QuotaScope>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    Ok(raw.as_deref().map(|value| match value {
        "account" => QuotaScope::Account,
        "shared_host" => QuotaScope::SharedHost,
        "shared_account_pool" => QuotaScope::SharedAccountPool,
        _ => QuotaScope::Unknown,
    }))
}
use serde_json::Value;
use url::Url;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::types::RawEventEnvelope;

const LOGIN_ID_MAX_LEN: usize = 128;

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountAuthState {
    Ready,
    NotConnected,
    NeedsLogin,
    MissingKey,
    Expiring,
    Error,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostCompatibility {
    #[default]
    LocalAndCloud,
    LocalOnly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostDeploymentKind {
    CloudVm,
    LocalMac,
    #[default]
    #[serde(other)]
    LocalOther,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountVerificationState {
    Verified,
    NeedsLogin,
    Unsupported,
    #[default]
    #[serde(other)]
    Unverified,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountIsolationStatus {
    IsolatedVerified,
    HostShared,
    Unsupported,
    #[default]
    #[serde(other)]
    Unverified,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountIdentitySource {
    CliStatus,
    OfficialCli,
    AcpSession,
    #[default]
    #[serde(other)]
    None,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountUsageMeta {
    #[serde(default)]
    pub data_source: String,
    #[serde(default)]
    pub fetched_at: Option<String>,
    #[serde(default)]
    pub next_fetch_allowed_at: Option<String>,
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub validity: String,
    #[serde(default)]
    pub unavailable_reason: Option<String>,
    #[serde(default)]
    pub min_interval_seconds: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountImpactProject {
    pub project_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountImpactScheduledJob {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub bot_id: Option<String>,
    #[serde(default)]
    pub schedule: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountImpactAutomation {
    pub id: String,
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountImpactBlockingWork {
    #[serde(default)]
    pub running_turns: u64,
    #[serde(default)]
    pub pending_approvals: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountImpactPreservedRecords {
    #[serde(default)]
    pub session_count: u64,
    #[serde(default)]
    pub usage_record_count: Option<u64>,
    #[serde(default = "default_true")]
    pub usage_records_preserved: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountImpactCapabilities {
    #[serde(default)]
    pub individual_logout_supported: bool,
    #[serde(default = "default_true")]
    pub disconnect_supported: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountImpactResponse {
    pub account_id: String,
    pub provider: String,
    #[serde(default)]
    pub affected_projects: Vec<ProviderAccountImpactProject>,
    #[serde(default)]
    pub affected_scheduled_jobs: Vec<ProviderAccountImpactScheduledJob>,
    #[serde(default)]
    pub affected_automations: Vec<ProviderAccountImpactAutomation>,
    #[serde(default)]
    pub blocking_work: ProviderAccountImpactBlockingWork,
    #[serde(default)]
    pub preserved_records: ProviderAccountImpactPreservedRecords,
    #[serde(default)]
    pub capabilities: ProviderAccountImpactCapabilities,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountLogoutResponse {
    pub ok: bool,
    pub account_id: String,
    #[serde(default)]
    pub auth_generation: Option<i64>,
    #[serde(default)]
    pub verification_state: Option<AccountVerificationState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccount {
    pub id: String,
    pub provider_kind: String,
    pub label: String,
    #[serde(default)]
    pub default_display_number: Option<i64>,
    #[serde(default)]
    pub display_alias: Option<String>,
    #[serde(default)]
    pub auth_generation: Option<i64>,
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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitWindow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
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
    pub used_percent_at: Option<String>,
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub window_minutes: Option<i64>,
    pub observed_at: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub stale: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_quota_origin"
    )]
    pub quota_origin: Option<QuotaOrigin>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_quota_scope"
    )]
    pub quota_scope: Option<QuotaScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_pool_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_is_zero: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionSummary {
    pub refresh_after_seconds: u64,
    pub entries: Vec<SubscriptionEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    pub provider: String,
    pub account_id: String,
    pub display_name: String,
    pub account_label: Option<String>,
    pub source: String,
    pub state: String,
    pub remaining_percent: Option<u8>,
    pub observed_at: Option<String>,
    pub resets_at: Option<String>,
    pub window_id: Option<String>,
    #[serde(default)]
    pub unavailable_reason: Option<String>,
    #[serde(default)]
    pub validity: Option<String>,
    #[serde(default)]
    pub next_fetch_allowed_at: Option<String>,
    #[serde(default)]
    pub manual_refresh_allowed: Option<bool>,
    #[serde(default)]
    pub min_interval_seconds: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_quota_origin"
    )]
    pub quota_origin: Option<QuotaOrigin>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_quota_scope"
    )]
    pub quota_scope: Option<QuotaScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_pool_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_account_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_is_zero: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitsResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<SubscriptionSummary>,
    #[serde(default)]
    pub windows: Vec<RateLimitWindow>,
    #[serde(default)]
    pub warn_percent: Option<f64>,
    #[serde(default)]
    pub billing: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountQuotaSnapshot {
    #[serde(default)]
    pub windows: Vec<RateLimitWindow>,
    #[serde(default)]
    pub worst_remaining_percent: Option<f64>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub resets_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountStatus {
    pub account_id: String,
    #[serde(default)]
    pub auth_state: AccountAuthState,
    #[serde(default)]
    pub verification_state: Option<AccountVerificationState>,
    #[serde(default)]
    pub isolation_status: Option<AccountIsolationStatus>,
    #[serde(default)]
    pub identity_source: Option<AccountIdentitySource>,
    #[serde(default)]
    pub identity_subject: Option<String>,
    #[serde(default)]
    pub identity_org: Option<String>,
    #[serde(default)]
    pub auth_generation: Option<i64>,
    #[serde(default)]
    pub failure_class: Option<String>,
    #[serde(default)]
    pub usage: Option<AccountUsageMeta>,
    #[serde(default)]
    pub account_email: Option<String>,
    #[serde(default)]
    pub login_expires_at: Option<String>,
    #[serde(default)]
    pub quota_snapshot: AccountQuotaSnapshot,
    #[serde(default)]
    pub cooldown_until: Option<String>,
    #[serde(default)]
    pub last_checked_at: Option<String>,
    #[serde(default)]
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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountsListResponse {
    #[serde(default)]
    pub accounts: Vec<ProviderAccountWithStatus>,
    #[serde(default)]
    pub account_capabilities_by_provider: BTreeMap<String, ProviderAccountCapabilities>,
    #[serde(default)]
    pub host_kind: HostDeploymentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_session_supported: Option<bool>,
    #[serde(default)]
    pub is_b_off: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProviderAccountRequest {
    pub provider_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_alias: Option<String>,
    pub auth_mode: ProviderAccountAuthMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_isolation: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_alias: Option<Option<String>>,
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

pub fn format_login_session_summary(resp: &ProviderLoginSessionResponse) -> String {
    format!(
        "attempt_id={} account_id={} state={} interaction={} verification_state={} auth_generation={:?} reason_code={:?} has_auth_url={} has_device_code={} has_device_url={}",
        resp.attempt_id,
        resp.account_id,
        resp.state.as_str(),
        resp.interaction.as_str(),
        resp.verification_state.as_str(),
        resp.auth_generation,
        resp.reason_code,
        resp.authorization_url.is_some(),
        resp.device_user_code.is_some(),
        resp.device_verification_url.is_some(),
    )
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderLoginCallbackRelayRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    callback_url: Option<String>,
}

impl ProviderLoginCallbackRelayRequest {
    pub fn from_callback_url(callback_url: impl Into<String>) -> Result<Self, DeskError> {
        let value = validate_relay_field(callback_url.into(), "callback_url")?;
        Ok(Self {
            callback_url: Some(value),
        })
    }
}

impl fmt::Debug for ProviderLoginCallbackRelayRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderLoginCallbackRelayRequest")
            .field(
                "callback_url",
                &self.callback_url.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLoginCallbackRelayResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub attempt_id: String,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub forwarded_status: Option<u16>,
    #[serde(default)]
    pub message: Option<String>,
}

fn validate_opaque_login_id(raw: &str, field: &str) -> Result<String, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > LOGIN_ID_MAX_LEN {
        return Err(DeskError::InvalidConfig(format!(
            "{field} must be a non-empty identifier up to {LOGIN_ID_MAX_LEN} characters"
        )));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(DeskError::InvalidConfig(format!(
            "{field} contains invalid characters"
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_relay_field(raw: String, field: &str) -> Result<String, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c == '\0') {
        return Err(DeskError::InvalidConfig(format!("{field} is invalid")));
    }
    Ok(trimmed.to_string())
}

fn sanitize_login_error_text(raw: &str) -> String {
    if raw.chars().any(|c| c.is_control() || c == '\x1b') {
        return "sensitive detail redacted".to_string();
    }
    let lower = raw.to_ascii_lowercase();
    if [
        "http://", "https://", "code=", "state=", "token=", "secret=", "bearer ", "sk-", "gho_",
        "ghp_",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return "sensitive detail redacted".to_string();
    }
    raw.to_string()
}

async fn decode_login_response<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, DeskError> {
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|_| DeskError::Transport("provider login request transport failed".to_string()))?;
    if !status.is_success() {
        let message = if let Ok(body) = serde_json::from_slice::<Value>(&bytes) {
            let code = body
                .pointer("/error/code")
                .and_then(Value::as_str)
                .map(sanitize_login_error_text);
            let detail = body
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map(sanitize_login_error_text);
            serde_json::json!({
                "error": {
                    "code": code.unwrap_or_else(|| "request_failed".to_string()),
                    "message": detail.unwrap_or_else(|| "request failed".to_string()),
                }
            })
            .to_string()
        } else {
            "request failed".to_string()
        };
        return Err(DeskError::HttpStatus {
            status: status.as_u16(),
            message,
        });
    }
    Ok(serde_json::from_slice(&bytes)?)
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

pub const BILLING_INACTIVE_FAILURE_CLASS: &str = "billing_inactive";

pub fn is_billing_inactive_failure_class(failure_class: Option<&str>) -> bool {
    failure_class
        .map(str::trim)
        .is_some_and(|fc| fc.eq_ignore_ascii_case(BILLING_INACTIVE_FAILURE_CLASS))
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

impl ProviderFailoverEndpoint {
    pub fn display_label(&self) -> &str {
        self.account_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.account_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                let prov = self.provider.trim();
                (!prov.is_empty()).then_some(prov)
            })
            .unwrap_or("계정")
    }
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

impl ProviderFailoverEvent {
    pub fn session_target_id(&self) -> Option<&str> {
        (self.scope.trim() == "session")
            .then_some(self.target_id.trim())
            .filter(|id| !id.is_empty())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountsArrayEnvelope {
    accounts: Vec<ProviderAccountWithStatus>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReorderBody<'a> {
    #[serde(rename = "orderedIds")]
    ordered_ids: &'a [String],
}

#[derive(Serialize)]
struct ProbeRefreshBody<'a> {
    refresh: &'a str,
}

pub fn is_manual_refresh_only_provider(
    registry: &crate::types::ProviderRegistry,
    provider_kind: &str,
    account_id: &str,
) -> bool {
    registry.is_manual_refresh_only(provider_kind, account_id)
}

fn sanitize_failover_label(label: &mut Option<String>) {
    *label = label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
}

fn sanitize_failover_resets_at(resets_at: &mut Option<String>) {
    *resets_at = resets_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && chrono::DateTime::parse_from_rfc3339(s).is_ok())
        .map(ToString::to_string);
}

pub fn parse_provider_failover_event(raw: &RawEventEnvelope) -> Option<ProviderFailoverEvent> {
    if raw.event_type != "provider.failover" {
        return None;
    }
    let mut event: ProviderFailoverEvent = serde_json::from_value(raw.payload.clone()).ok()?;
    sanitize_failover_label(&mut event.from.account_label);
    if let Some(to) = event.to.as_mut() {
        sanitize_failover_label(&mut to.account_label);
    }
    sanitize_failover_resets_at(&mut event.resets_at);
    Some(event)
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
        self.create_provider_account_with_id(req, None).await
    }

    pub async fn create_provider_account_with_id(
        &self,
        req: &CreateProviderAccountRequest,
        id: Option<&str>,
    ) -> Result<ProviderAccountWithStatus, DeskError> {
        #[derive(Serialize)]
        struct Create<'a> {
            #[serde(flatten)]
            account: &'a CreateProviderAccountRequest,
            #[serde(skip_serializing_if = "Option::is_none")]
            id: Option<&'a str>,
        }

        let url = self.config().http_url("api/provider-accounts")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&Create { account: req, id })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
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
        decode_json_response(response).await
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
        ordered_ids: &[String],
    ) -> Result<Vec<ProviderAccountWithStatus>, DeskError> {
        let url = self.config().http_url("api/provider-accounts/reorder")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&ReorderBody { ordered_ids })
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
        decode_json_response(response).await
    }

    pub async fn probe_provider_account_manual(
        &self,
        account_id: &str,
    ) -> Result<ProviderAccountWithStatus, DeskError> {
        let mut url = self.account_url(account_id, Some("probe"))?;
        url.query_pairs_mut().append_pair("refresh", "manual");
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&ProbeRefreshBody { refresh: "manual" })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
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

    pub async fn start_provider_login_session(
        &self,
        account_id: &str,
        request_id: &str,
        rebind: bool,
    ) -> Result<ProviderLoginSessionResponse, DeskError> {
        let clean_request_id = validate_opaque_login_id(request_id, "request_id")?;
        let url = self.account_url(account_id, Some("login-command"))?;
        let body = ProviderLoginCommandRequest::Start {
            request_id: clean_request_id,
            rebind: Some(rebind),
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|_| DeskError::Transport("provider login start request failed".to_string()))?;
        decode_login_response(response).await
    }

    pub async fn get_provider_login_session_status(
        &self,
        account_id: &str,
        attempt_id: &str,
    ) -> Result<ProviderLoginSessionResponse, DeskError> {
        let clean_attempt_id = validate_opaque_login_id(attempt_id, "attempt_id")?;
        let url = self.account_url(account_id, Some("login-command"))?;
        let body = ProviderLoginCommandRequest::Status {
            attempt_id: clean_attempt_id,
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|_| {
                DeskError::Transport("provider login status request failed".to_string())
            })?;
        decode_login_response(response).await
    }

    pub async fn cancel_provider_login_session(
        &self,
        account_id: &str,
        attempt_id: &str,
    ) -> Result<ProviderLoginSessionResponse, DeskError> {
        let clean_attempt_id = validate_opaque_login_id(attempt_id, "attempt_id")?;
        let url = self.account_url(account_id, Some("login-command"))?;
        let body = ProviderLoginCommandRequest::Cancel {
            attempt_id: clean_attempt_id,
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|_| {
                DeskError::Transport("provider login cancel request failed".to_string())
            })?;
        decode_login_response(response).await
    }

    pub async fn relay_provider_login_callback(
        &self,
        attempt_id: &str,
        callback_url: &str,
    ) -> Result<ProviderLoginCallbackRelayResponse, DeskError> {
        let clean_attempt_id = validate_opaque_login_id(attempt_id, "attempt_id")?;
        let payload = ProviderLoginCallbackRelayRequest::from_callback_url(callback_url)?;
        let mut url = self
            .config()
            .http_url("api/provider-accounts/login-sessions")?;
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?;
            segs.push(&clean_attempt_id);
            segs.push("callback");
        }
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&payload)
            .send()
            .await
            .map_err(|_| {
                DeskError::Transport("provider login callback relay failed".to_string())
            })?;
        decode_login_response(response).await
    }

    pub async fn get_provider_account_impact(
        &self,
        account_id: &str,
    ) -> Result<ProviderAccountImpactResponse, DeskError> {
        let url = self.account_url(account_id, Some("impact"))?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn logout_provider_account(
        &self,
        account_id: &str,
    ) -> Result<ProviderAccountLogoutResponse, DeskError> {
        let url = self.account_url(account_id, Some("logout"))?;
        let response = self
            .authorized_request(Method::POST, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn set_project_default_accounts(
        &self,
        project_id: &str,
        default_accounts: &std::collections::BTreeMap<String, Option<String>>,
    ) -> Result<Value, DeskError> {
        if project_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "project_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config().http_url("api/projects")?;
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?;
            segs.push(project_id);
        }
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(&serde_json::json!({ "defaultAccounts": default_accounts }))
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

    fn sample_account_with_status(
        id: &str,
        provider_kind: &str,
        label: &str,
        enabled: bool,
        priority: u32,
    ) -> Value {
        serde_json::json!({
            "account": {
                "id": id,
                "providerKind": provider_kind,
                "label": label,
                "authMode": "subscription_cli",
                "profileIsolation": "host_default",
                "profileDir": null,
                "vaultSecretRef": null,
                "endpointUrl": null,
                "enabled": enabled,
                "priority": priority,
                "defaultModel": null,
                "defaultEffort": null,
                "createdAt": "2026-11-28T00:00:00.000Z",
                "updatedAt": "2026-11-28T00:00:00.000Z",
                "archivedAt": null
            },
            "status": {
                "accountId": id,
                "authState": "ready",
                "accountEmail": "user@example.com",
                "loginExpiresAt": null,
                "quotaSnapshot": {
                    "windows": [],
                    "worstRemainingPercent": 90.0,
                    "status": "ok",
                    "resetsAt": null
                },
                "cooldownUntil": null,
                "lastCheckedAt": "2026-11-28T00:00:00.000Z",
                "hostCompatibility": "local_only",
                "errorMessage": null
            }
        })
    }

    async fn read_http_request(stream: &mut tokio::net::TcpStream) -> (String, String) {
        use tokio::io::AsyncReadExt;

        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut chunk).await.unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP request");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                if name.eq_ignore_ascii_case("content-length") {
                    value.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        let body_start = header_end + 4;
        while buf.len() < body_start + content_length {
            let n = stream.read(&mut chunk).await.unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP body");
            buf.extend_from_slice(&chunk[..n]);
        }
        let body =
            String::from_utf8_lossy(&buf[body_start..body_start + content_length]).into_owned();
        (headers, body)
    }

    #[tokio::test]
    async fn provider_account_mutations_and_probe_round_trip() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let expected = [
                "POST /api/provider-accounts/default:agy/probe HTTP/1.1",
                "POST /api/provider-accounts HTTP/1.1",
                "PATCH /api/provider-accounts/acct_1 HTTP/1.1",
                "POST /api/provider-accounts/reorder HTTP/1.1",
            ];
            for (idx, expected_line) in expected.iter().enumerate() {
                let (mut stream, _) = listener.accept().await.unwrap();
                let (headers, body) = read_http_request(&mut stream).await;
                let request_line = headers.lines().next().unwrap_or("");
                assert_eq!(request_line, *expected_line);

                let (status_line, resp_body) = match idx {
                    0 => (
                        "200 OK",
                        sample_account_with_status("default:agy", "agy", "AGY Default", true, 0)
                            .to_string(),
                    ),
                    1 => {
                        let req_json: Value = serde_json::from_str(&body).unwrap();
                        assert_eq!(req_json["providerKind"], "agy");
                        assert_eq!(req_json["label"], "AGY Work");
                        assert_eq!(req_json["authMode"], "subscription_cli");
                        assert_eq!(req_json["profileIsolation"], "isolated_dir");
                        (
                            "201 Created",
                            sample_account_with_status("acct_1", "agy", "AGY Work", true, 1)
                                .to_string(),
                        )
                    }
                    2 => {
                        let req_json: Value = serde_json::from_str(&body).unwrap();
                        assert_eq!(req_json["label"], "AGY Renamed");
                        assert_eq!(req_json["enabled"], false);
                        (
                            "200 OK",
                            sample_account_with_status("acct_1", "agy", "AGY Renamed", false, 1)
                                .to_string(),
                        )
                    }
                    3 => {
                        let req_json: Value = serde_json::from_str(&body).unwrap();
                        assert_eq!(req_json["orderedIds"], json!(["acct_1", "default:agy"]));
                        assert!(req_json.get("accountIds").is_none());
                        (
                            "200 OK",
                            json!({
                                "accounts": [
                                    sample_account_with_status("acct_1", "agy", "AGY Renamed", false, 0),
                                    sample_account_with_status("default:agy", "agy", "AGY Default", true, 1),
                                ],
                                "hostKind": "local_mac",
                                "isBOff": false
                            })
                            .to_string(),
                        )
                    }
                    _ => unreachable!(),
                };

                let http_resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = crate::DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let probed = client.probe_provider_account("default:agy").await.unwrap();
        assert_eq!(probed.account.id, "default:agy");
        assert_eq!(probed.status.account_id, "default:agy");
        assert_eq!(probed.status.auth_state, AccountAuthState::Ready);

        let created = client
            .create_provider_account(&CreateProviderAccountRequest {
                provider_kind: "agy".to_string(),
                label: Some("AGY Work".to_string()),
                display_alias: None,
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: Some("isolated_dir".to_string()),
                api_key: None,
                endpoint_url: None,
                default_model: None,
                default_effort: None,
            })
            .await
            .unwrap();
        assert_eq!(created.account.id, "acct_1");
        assert_eq!(created.account.label, "AGY Work");

        let updated = client
            .update_provider_account(
                "acct_1",
                &UpdateProviderAccountRequest {
                    label: Some("AGY Renamed".to_string()),
                    enabled: Some(false),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.account.id, "acct_1");
        assert_eq!(updated.account.label, "AGY Renamed");
        assert!(!updated.account.enabled);

        let reordered = client
            .reorder_provider_accounts(&["acct_1".to_string(), "default:agy".to_string()])
            .await
            .unwrap();
        assert_eq!(reordered.len(), 2);
        assert_eq!(reordered[0].account.id, "acct_1");
        assert_eq!(reordered[1].account.id, "default:agy");

        server.await.unwrap();
    }

    #[tokio::test]
    async fn probe_provider_account_manual_sends_query_and_json_body() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let (headers, body) = read_http_request(&mut stream).await;
            let request_line = headers.lines().next().unwrap_or("");
            assert_eq!(
                request_line,
                "POST /api/provider-accounts/default:agy/probe?refresh=manual HTTP/1.1"
            );
            let req_json: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(req_json, json!({ "refresh": "manual" }));
            let resp_body =
                sample_account_with_status("default:agy", "agy", "AGY Default", true, 0)
                    .to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                resp_body.len()
            );
            stream.write_all(http_resp.as_bytes()).await.unwrap();
        });

        let cfg = crate::DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let probed = client
            .probe_provider_account_manual("default:agy")
            .await
            .unwrap();
        assert_eq!(probed.account.id, "default:agy");

        server.await.unwrap();
    }

    #[test]
    fn create_provider_account_request_serializes_profile_isolation_only_when_present() {
        let isolated = CreateProviderAccountRequest {
            provider_kind: "codex".to_string(),
            label: Some("Codex Isolated".to_string()),
            display_alias: None,
            auth_mode: ProviderAccountAuthMode::SubscriptionCli,
            profile_isolation: Some("isolated_dir".to_string()),
            api_key: None,
            endpoint_url: None,
            default_model: None,
            default_effort: None,
        };
        let isolated_json = serde_json::to_value(&isolated).unwrap();
        assert_eq!(isolated_json["profileIsolation"], "isolated_dir");
        let parsed_isolated: CreateProviderAccountRequest =
            serde_json::from_value(isolated_json).unwrap();
        assert_eq!(parsed_isolated, isolated);

        let api_key = CreateProviderAccountRequest {
            provider_kind: "claude".to_string(),
            label: Some("Claude Key".to_string()),
            display_alias: None,
            auth_mode: ProviderAccountAuthMode::ApiKey,
            profile_isolation: None,
            api_key: Some("sk-ant-synthetic-g17".to_string()),
            endpoint_url: None,
            default_model: None,
            default_effort: None,
        };
        let api_key_json = serde_json::to_value(&api_key).unwrap();
        assert!(api_key_json.get("profileIsolation").is_none());
        let parsed_api_key: CreateProviderAccountRequest =
            serde_json::from_value(api_key_json).unwrap();
        assert_eq!(parsed_api_key, api_key);
    }

    #[test]
    fn provider_failover_event_sanitizes_labels_resets_at_and_session_scope() {
        assert!(is_billing_inactive_failure_class(Some("billing_inactive")));
        assert!(is_billing_inactive_failure_class(Some(
            " Billing_Inactive "
        )));
        assert!(!is_billing_inactive_failure_class(Some(
            "subscription_limit_exhausted"
        )));
        assert!(!is_billing_inactive_failure_class(None));

        let raw = RawEventEnvelope {
            seq: 42,
            session_id: Some("sess-1".to_string()),
            ts: "2026-12-27T01:00:00Z".to_string(),
            event_type: "provider.failover".to_string(),
            payload: json!({
                "scope": "session",
                "reason": "usage_limit_reached",
                "from": { "provider": "fourth_cli", "accountId": "a1", "accountLabel": "   " },
                "to": { "provider": "fourth_cli", "accountId": null, "accountLabel": "" },
                "resetsAt": "not-a-timestamp",
                "targetId": "sess-1",
                "projectId": "p1",
                "title": "ignored",
                "body": "ignored"
            }),
        };
        let parsed = parse_provider_failover_event(&raw).unwrap();
        assert_eq!(parsed.session_target_id(), Some("sess-1"));
        assert_eq!(parsed.from.account_label, None);
        assert_eq!(parsed.from.display_label(), "a1");
        assert_eq!(parsed.to.as_ref().unwrap().display_label(), "fourth_cli");
        assert_eq!(parsed.resets_at, None);

        let valid_reset = RawEventEnvelope {
            payload: json!({
                "scope": "bot",
                "reason": "usage_limit",
                "from": { "provider": "claude", "accountLabel": "계정 A" },
                "to": { "provider": "claude", "accountLabel": "계정 B" },
                "resetsAt": "2026-12-27T03:00:00Z",
                "targetId": "bot:main"
            }),
            ..raw
        };
        let parsed_bot = parse_provider_failover_event(&valid_reset).unwrap();
        assert_eq!(parsed_bot.session_target_id(), None);
        assert_eq!(
            parsed_bot.resets_at.as_deref(),
            Some("2026-12-27T03:00:00Z")
        );
    }

    #[test]
    fn provider_accounts_list_decodes_account_capabilities_by_provider() {
        let parsed: ProviderAccountsListResponse = serde_json::from_value(json!({
            "accounts": [],
            "accountCapabilitiesByProvider": {
                "claude": {
                    "officialLogin": true,
                    "identityVerification": true,
                    "isolatedMultiProfile": true
                },
                "agy": {
                    "officialLogin": true,
                    "identityVerification": false,
                    "isolatedMultiProfile": false
                }
            },
            "hostKind": "local_mac",
            "isBOff": false
        }))
        .unwrap();
        let claude = parsed
            .account_capabilities_by_provider
            .get("claude")
            .unwrap();
        assert!(
            claude.official_login && claude.identity_verification && claude.isolated_multi_profile
        );
        let agy = parsed.account_capabilities_by_provider.get("agy").unwrap();
        assert!(agy.official_login && !agy.identity_verification && !agy.isolated_multi_profile);
    }

    #[test]
    fn login_session_and_relay_types_redact_debug_and_support_backward_compat() {
        let list_payload = json!({
            "accounts": [],
            "hostKind": "cloud_vm",
            "loginSessionSupported": true,
            "isBOff": false
        });
        let list: ProviderAccountsListResponse = serde_json::from_value(list_payload).unwrap();
        assert_eq!(list.login_session_supported, Some(true));

        let legacy_list: ProviderAccountsListResponse =
            serde_json::from_value(json!({ "accounts": [], "hostKind": "local_mac" })).unwrap();
        assert_eq!(legacy_list.login_session_supported, None);

        let session_payload = json!({
            "attemptId": "att-1",
            "accountId": "acct-1",
            "state": "awaiting_user",
            "interaction": "device_code",
            "expiresAt": "2026-12-27T15:00:00Z",
            "verificationState": "needs_login",
            "requestId": "req-1",
            "authGeneration": 3,
            "deviceUserCode": "ABCD-EFGH",
            "deviceVerificationUrl": "https://verify.example.com/device?code=SECRET_DEV",
            "authorizationUrl": "https://auth.example.com/authorize?redirect_uri=http://127.0.0.1:41234/cb&state=SECRET_STATE",
            "message": "https://auth.example.com/authorize?token=SECRET_MSG"
        });
        let session: ProviderLoginSessionResponse =
            serde_json::from_value(session_payload).unwrap();
        assert!(session.matches_auth_generation(3));
        assert!(!session.matches_auth_generation(2));
        assert!(session.has_valid_verification_pair());
        let summary = format_login_session_summary(&session);
        assert!(!summary.contains("ABCD-EFGH"));
        assert!(!summary.contains("SECRET_DEV"));
        assert!(!summary.contains("SECRET_STATE"));
        assert!(!summary.contains("SECRET_MSG"));
        assert!(summary.contains("has_auth_url=true"));
        assert!(summary.contains("has_device_code=true"));
        assert!(summary.contains("has_device_url=true"));

        let relay_url = ProviderLoginCallbackRelayRequest::from_callback_url(
            "http://127.0.0.1:41234/auth/callback?code=SECRET_CODE&state=SECRET_STATE",
        )
        .unwrap();
        let relay_dbg = format!("{relay_url:?}");
        assert!(!relay_dbg.contains("SECRET_CODE"));
        assert!(!relay_dbg.contains("SECRET_STATE"));
        assert_eq!(
            serde_json::to_value(&relay_url).unwrap(),
            json!({ "callbackUrl": "http://127.0.0.1:41234/auth/callback?code=SECRET_CODE&state=SECRET_STATE" })
        );
        assert!(
            serde_json::from_value::<ProviderLoginCallbackRelayRequest>(json!({
                "callbackUrl": "http://127.0.0.1:41234/auth/callback",
                "extra": true
            }))
            .is_err()
        );

        for secret_text in [
            "Authorization: Bearer tok_123",
            "key sk-proj-12345",
            "gho_abcdef123",
            "ghp_abcdef123",
            "escape \x1b[31mred\x1b[0m",
            "https://example.com?code=1",
        ] {
            assert_eq!(
                sanitize_login_error_text(secret_text),
                "sensitive detail redacted"
            );
        }
        assert_eq!(
            sanitize_login_error_text("invalid callback input"),
            "invalid callback input"
        );
    }

    #[tokio::test]
    async fn provider_login_session_and_relay_client_roundtrip_and_redacts_errors() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let expected = [
                "POST /api/provider-accounts/acct_1/login-command HTTP/1.1",
                "POST /api/provider-accounts/acct_1/login-command HTTP/1.1",
                "POST /api/provider-accounts/acct_1/login-command HTTP/1.1",
                "POST /api/provider-accounts/login-sessions/att-1/callback HTTP/1.1",
                "POST /api/provider-accounts/login-sessions/att-1/callback HTTP/1.1",
            ];
            for (idx, expected_line) in expected.iter().enumerate() {
                let (mut stream, _) = listener.accept().await.unwrap();
                let (headers, body) = read_http_request(&mut stream).await;
                assert_eq!(headers.lines().next().unwrap_or(""), *expected_line);
                let req_json: Value = serde_json::from_str(&body).unwrap();
                let (status_line, resp_body) = match idx {
                    0 => {
                        assert_eq!(
                            req_json,
                            json!({ "action": "start", "requestId": "req-1", "rebind": true })
                        );
                        (
                            "200 OK",
                            json!({
                                "attemptId": "att-1",
                                "accountId": "acct_1",
                                "state": "awaiting_user",
                                "interaction": "host_browser",
                                "expiresAt": "2026-12-27T15:00:00Z",
                                "verificationState": "needs_login",
                                "authorizationUrl": "https://auth.example.com/authorize?redirect_uri=http://127.0.0.1:41234/auth/callback"
                            })
                            .to_string(),
                        )
                    }
                    1 => {
                        assert_eq!(
                            req_json,
                            json!({ "action": "status", "attemptId": "att-1" })
                        );
                        (
                            "200 OK",
                            json!({
                                "attemptId": "att-1",
                                "accountId": "acct_1",
                                "state": "succeeded",
                                "interaction": "host_browser",
                                "expiresAt": "2026-12-27T15:00:00Z",
                                "verificationState": "verified",
                                "authGeneration": 2
                            })
                            .to_string(),
                        )
                    }
                    2 => {
                        assert_eq!(
                            req_json,
                            json!({ "action": "cancel", "attemptId": "att-1" })
                        );
                        (
                            "200 OK",
                            json!({
                                "attemptId": "att-1",
                                "accountId": "acct_1",
                                "state": "cancelled",
                                "interaction": "host_browser",
                                "expiresAt": "2026-12-27T15:00:00Z",
                                "verificationState": "needs_login"
                            })
                            .to_string(),
                        )
                    }
                    3 => {
                        assert_eq!(
                            req_json,
                            json!({ "callbackUrl": "http://127.0.0.1:41234/auth/callback?code=CB_CODE" })
                        );
                        (
                            "200 OK",
                            json!({
                                "ok": true,
                                "attemptId": "att-1",
                                "outcome": "relayed",
                                "forwardedStatus": 200
                            })
                            .to_string(),
                        )
                    }
                    4 => (
                        "400 Bad Request",
                        json!({
                            "error": {
                                "code": "invalid_callback_input",
                                "message": "Rejected http://127.0.0.1:41234/auth/callback?code=LEAK_ME"
                            }
                        })
                        .to_string(),
                    ),
                    _ => unreachable!(),
                };
                let http_resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = crate::DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let started = client
            .start_provider_login_session("acct_1", "req-1", true)
            .await
            .unwrap();
        assert_eq!(started.attempt_id, "att-1");
        assert_eq!(started.state, ProviderLoginAttemptState::AwaitingUser);

        let polled = client
            .get_provider_login_session_status("acct_1", "att-1")
            .await
            .unwrap();
        assert_eq!(polled.state, ProviderLoginAttemptState::Succeeded);
        assert_eq!(
            polled.verification_state,
            ProviderLoginVerificationState::Verified
        );

        let cancelled = client
            .cancel_provider_login_session("acct_1", "att-1")
            .await
            .unwrap();
        assert_eq!(cancelled.state, ProviderLoginAttemptState::Cancelled);

        let relayed = client
            .relay_provider_login_callback(
                "att-1",
                "http://127.0.0.1:41234/auth/callback?code=CB_CODE",
            )
            .await
            .unwrap();
        assert!(relayed.ok);
        assert_eq!(relayed.outcome.as_deref(), Some("relayed"));

        let err = client
            .relay_provider_login_callback(
                "att-1",
                "http://127.0.0.1:41234/auth/callback?code=LEAK_ME",
            )
            .await
            .unwrap_err();
        assert!(!err.to_string().contains("LEAK_ME"));

        let bad_id = client
            .relay_provider_login_callback("../escape", "http://127.0.0.1:41234/auth/callback")
            .await
            .unwrap_err();
        assert!(matches!(bad_id, DeskError::InvalidConfig(_)));

        server.await.unwrap();
    }
}
