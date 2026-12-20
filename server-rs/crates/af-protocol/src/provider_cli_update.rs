use serde::{Deserialize, Deserializer, Serialize};

fn deserialize_null_as_empty_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateOutcome {
    Updated,
    Unchanged,
    Failed,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateState {
    #[default]
    Idle,
    Updating,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateTrigger {
    Manual,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateCheckStatus {
    UpToDate,
    UpdateAvailable,
    UnsupportedInstallMethod,
    #[serde(other)]
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateOutcomeDetail {
    Upgraded,
    Unchanged,
    Downgraded,
    BinaryPathChanged,
    AuthOrSourceError,
    TransientNetwork,
    Timeout,
    EstopActive,
    ServerRestarted,
    NonzeroExit,
    VersionUnparseable,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateFailureClass {
    Transient,
    Permanent,
    Uncertain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliPostUpdateCheckStatus {
    Passed,
    Degraded,
    #[serde(other)]
    Unverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateDeferReason {
    AfRunActive,
    ProviderTurnRunning,
    ApprovalPending,
    AuthInProgress,
    StateUnknown,
    ReleaseSoakPending,
    RetryBackoff,
    HostBootHold,
    EstopActive,
    ProviderDisabled,
    NotInstalled,
    UnsupportedInstallMethod,
    UpdateInProgress,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCliAutoUpdateStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub effective_enabled: bool,
    #[serde(default)]
    pub eligible: bool,
    #[serde(default)]
    pub defer_reason: Option<String>,
    #[serde(default)]
    pub next_eligible_at: Option<String>,
    #[serde(default)]
    pub retry_count: u32,
    #[serde(default)]
    pub max_retries: u32,
    #[serde(default)]
    pub auto_paused_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCliPostUpdateCheck {
    pub status: ProviderCliPostUpdateCheckStatus,
    #[serde(default)]
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCliUpdateRecord {
    pub started_at: String,
    pub finished_at: String,
    pub outcome: ProviderCliUpdateOutcome,
    #[serde(default)]
    pub before_version: Option<String>,
    #[serde(default)]
    pub after_version: Option<String>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_null_as_empty_string")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<ProviderCliUpdateTrigger>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_detail: Option<ProviderCliUpdateOutcomeDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_class: Option<ProviderCliUpdateFailureClass>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCliUpdateStatus {
    pub provider: String,
    pub installed: bool,
    #[serde(default)]
    pub current_version: Option<String>,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default)]
    pub new_version_available: Option<bool>,
    pub state: ProviderCliUpdateState,
    #[serde(default)]
    pub last_update: Option<ProviderCliUpdateRecord>,
    #[serde(default)]
    pub af_reinstall_needed: bool,
    #[serde(default)]
    pub af_reinstall_roots: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_status: Option<ProviderCliUpdateCheckStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_published_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<ProviderCliAutoUpdateStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_update_check: Option<ProviderCliPostUpdateCheck>,
}
