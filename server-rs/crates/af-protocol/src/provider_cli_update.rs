use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(default)]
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
    pub state: ProviderCliUpdateState,
    #[serde(default)]
    pub last_update: Option<ProviderCliUpdateRecord>,
    #[serde(default)]
    pub af_reinstall_needed: bool,
    #[serde(default)]
    pub af_reinstall_roots: Option<Vec<String>>,
}
