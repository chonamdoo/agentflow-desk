use serde::{Deserialize, Deserializer, Serialize};

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    let opt = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateOutcome {
    Updated,
    Unchanged,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateState {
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
    Unavailable,
    UnsupportedInstallMethod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateSummaryDisplayState {
    UpToDate,
    UpdateAvailable,
    Unavailable,
    UnsupportedInstallMethod,
    Updating,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCliUpdateSummaryItem {
    pub provider: String,
    #[serde(default)]
    pub current_version: Option<String>,
    #[serde(default)]
    pub latest_version: Option<String>,
    pub display_state: ProviderCliUpdateSummaryDisplayState,
    #[serde(default)]
    pub checked_at: Option<String>,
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
}

impl ProviderCliUpdateOutcomeDetail {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Upgraded => "upgraded",
            Self::Unchanged => "unchanged",
            Self::Downgraded => "downgraded",
            Self::BinaryPathChanged => "binary_path_changed",
            Self::AuthOrSourceError => "auth_or_source_error",
            Self::TransientNetwork => "transient_network",
            Self::Timeout => "timeout",
            Self::EstopActive => "estop_active",
            Self::ServerRestarted => "server_restarted",
            Self::NonzeroExit => "nonzero_exit",
            Self::VersionUnparseable => "version_unparseable",
        }
    }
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCliAutoUpdateStatus {
    pub enabled: bool,
    pub effective_enabled: bool,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCliUpdateRecord {
    pub started_at: String,
    pub finished_at: String,
    #[serde(default)]
    pub trigger: Option<ProviderCliUpdateTrigger>,
    #[serde(default)]
    pub target_version: Option<String>,
    pub outcome: ProviderCliUpdateOutcome,
    #[serde(default)]
    pub outcome_detail: Option<ProviderCliUpdateOutcomeDetail>,
    #[serde(default)]
    pub failure_class: Option<ProviderCliUpdateFailureClass>,
    #[serde(default)]
    pub before_version: Option<String>,
    #[serde(default)]
    pub after_version: Option<String>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(default)]
    pub check_status: Option<ProviderCliUpdateCheckStatus>,
    #[serde(default)]
    pub latest_published_at: Option<String>,
    #[serde(default)]
    pub checked_at: Option<String>,
    #[serde(default)]
    pub install_method: Option<String>,
    #[serde(default)]
    pub executable_path: Option<String>,
    pub state: ProviderCliUpdateState,
    #[serde(default)]
    pub last_update: Option<ProviderCliUpdateRecord>,
    #[serde(default)]
    pub af_reinstall_needed: bool,
    #[serde(default)]
    pub af_reinstall_roots: Option<Vec<String>>,
    #[serde(default)]
    pub auto_update: Option<ProviderCliAutoUpdateStatus>,
    #[serde(default)]
    pub post_update_check: Option<ProviderCliPostUpdateCheck>,
}
