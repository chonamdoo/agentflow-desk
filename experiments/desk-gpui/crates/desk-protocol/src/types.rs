pub use af_protocol::capabilities::{
    CAPABILITIES_SCHEMA, CAPABILITY_UNAVAILABLE_CODE, Capabilities, CapabilityId, CapabilityState,
    CapabilityUnavailableError, CapabilityUnavailableErrorBody, CapabilityUnavailableReason,
};
pub use af_protocol::host_mode::{
    HostLocalServer, HostMode, HostModeChangedPayload, HostPressureKind,
    HostResourcesChangedPayload, HostResourcesSnapshot, HostResumeResponse, HostServerSource,
    HostStatusResponse,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

use crate::inbox::InboxItem;

fn default_true() -> bool {
    true
}

pub(crate) fn deserialize_project_mode<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    Ok(match raw.as_ref().and_then(Value::as_str) {
        Some(mode @ ("coding" | "general" | "mixed")) => Some(mode.to_string()),
        _ => None,
    })
}

fn deserialize_snapshot_capabilities<'de, D>(
    deserializer: D,
) -> Result<Option<Capabilities>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    let Some(Value::Object(mut obj)) = raw else {
        return Ok(None);
    };
    let schema = obj
        .get("schema")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok());
    if schema != Some(CAPABILITIES_SCHEMA) {
        return Ok(None);
    }
    let Some(Value::Object(raw_items)) = obj.remove("items") else {
        return Ok(None);
    };
    let fallback = CapabilityState::Unavailable {
        reason: CapabilityUnavailableReason::NotBuilt,
    };
    let items = raw_items
        .into_iter()
        .map(|(k, v)| (k, serde_json::from_value(v).unwrap_or(fallback)))
        .collect();
    let os = obj
        .remove("os")
        .and_then(|v| v.as_str().map(str::to_string));
    let arch = obj
        .remove("arch")
        .and_then(|v| v.as_str().map(str::to_string));
    let ssh_attach_enabled = obj.remove("sshAttachEnabled").and_then(|v| v.as_bool());
    Ok(Some(Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items,
        os,
        arch,
        ssh_attach_enabled,
    }))
}

pub fn resolve_capability_state(
    caps: Option<&Capabilities>,
    id: CapabilityId,
) -> Option<CapabilityState> {
    let caps = caps?;
    if caps.schema != CAPABILITIES_SCHEMA {
        return Some(CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::NotBuilt,
        });
    }
    Some(
        caps.items
            .get(id.id())
            .copied()
            .unwrap_or(CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::NotBuilt,
            }),
    )
}

pub const PROJECTS_MODES_CAPABILITY_ID: &str = "projects.modes";
pub const SESSIONS_LIMIT_RESUME_POLICY_CAPABILITY_ID: &str = "sessions.limit_resume_policy";
pub const SESSIONS_LIMIT_RESET_NOTIFY_CAPABILITY_ID: &str = "sessions.limit_reset_notify";
pub const BOTS_WORKFLOW_TRIALS_CAPABILITY_ID: &str = "bots.workflow_trials";

pub fn is_capability_available(caps: Option<&Capabilities>, id: CapabilityId) -> bool {
    matches!(
        resolve_capability_state(caps, id),
        Some(CapabilityState::Available)
    )
}

pub fn is_remote_encrypted_available(caps: Option<&Capabilities>) -> bool {
    let Some(caps) = caps else {
        return false;
    };
    caps.schema == CAPABILITIES_SCHEMA
        && matches!(
            caps.items.get(crate::REMOTE_ENCRYPTED_CAPABILITY_ID),
            Some(CapabilityState::Available)
        )
}

pub fn is_bots_workflow_trials_available(caps: Option<&Capabilities>) -> bool {
    let Some(caps) = caps else {
        return false;
    };
    caps.schema == CAPABILITIES_SCHEMA
        && matches!(
            caps.items.get(BOTS_WORKFLOW_TRIALS_CAPABILITY_ID),
            Some(CapabilityState::Available)
        )
}

pub fn is_projects_modes_available(caps: Option<&Capabilities>) -> bool {
    let Some(caps) = caps else {
        return false;
    };
    caps.schema == CAPABILITIES_SCHEMA
        && matches!(
            caps.items.get(PROJECTS_MODES_CAPABILITY_ID),
            Some(CapabilityState::Available)
        )
}

pub fn is_sessions_limit_resume_policy_available(caps: Option<&Capabilities>) -> bool {
    let Some(caps) = caps else {
        return false;
    };
    caps.schema == CAPABILITIES_SCHEMA
        && matches!(
            caps.items.get(SESSIONS_LIMIT_RESUME_POLICY_CAPABILITY_ID),
            Some(CapabilityState::Available)
        )
}

pub fn is_sessions_limit_reset_notify_available(caps: Option<&Capabilities>) -> bool {
    let Some(caps) = caps else {
        return false;
    };
    caps.schema == CAPABILITIES_SCHEMA
        && matches!(
            caps.items.get(SESSIONS_LIMIT_RESET_NOTIFY_CAPABILITY_ID),
            Some(CapabilityState::Available)
        )
}

pub fn is_limit_resume_split_available(caps: Option<&Capabilities>) -> bool {
    is_sessions_limit_resume_policy_available(caps)
        && is_sessions_limit_reset_notify_available(caps)
}

pub fn filter_af_efforts(efforts: Vec<String>, allow_max: bool) -> Vec<String> {
    if allow_max {
        return efforts;
    }
    efforts.into_iter().filter(|e| e != "max").collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFeatures {
    #[serde(default)]
    pub automations: Option<bool>,
}

/// Top-level `GET /api/snapshot` payload mirroring `@codeden/contracts` `Snapshot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub seq: u64,
    #[serde(default)]
    pub server_version: String,
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub settings: Value,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub sessions: Vec<Session>,
    #[serde(default)]
    pub archived_session_counts: HashMap<String, u64>,
    #[serde(default)]
    pub inbox: Vec<InboxItem>,
    #[serde(default)]
    pub af_inbox_version: Option<Value>,
    #[serde(default)]
    pub automations: Vec<Value>,
    #[serde(default)]
    pub scheduled: Vec<Value>,
    #[serde(default)]
    pub role_sessions: Option<Value>,
    pub runner: RunnerConnectionStatus,
    #[serde(default)]
    pub providers: Vec<ProviderDescriptorDto>,
    #[serde(default)]
    pub runners: Vec<RunnerRecord>,
    #[serde(default)]
    pub af: Option<AfState>,
    #[serde(default)]
    pub host_mode: Option<HostMode>,
    #[serde(default)]
    pub features: Option<SnapshotFeatures>,
    #[serde(default, deserialize_with = "deserialize_snapshot_capabilities")]
    pub capabilities: Option<Capabilities>,
}

impl Snapshot {
    pub fn provider_registry(&self) -> ProviderRegistry {
        ProviderRegistry::from_snapshot(self)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRefreshDto {
    Background,
    Manual,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilitiesDto {
    #[serde(default)]
    pub reasoning_effort: bool,
    #[serde(default)]
    pub routing_tools: bool,
    #[serde(default)]
    pub auto_fallback: bool,
    #[serde(default)]
    pub af_coding_delegation: bool,
    #[serde(default = "default_true")]
    pub read_only: bool,
    #[serde(default, alias = "managed_cost_unobserved")]
    pub managed_cost_unobserved: Option<bool>,
    #[serde(default, alias = "per_account_usage_source")]
    pub per_account_usage_source: Option<bool>,
    #[serde(default, alias = "latest_version_check")]
    pub latest_version_check: Option<bool>,
    #[serde(default, alias = "opt_in_auto_update")]
    pub opt_in_auto_update: Option<bool>,
}

impl Default for ProviderCapabilitiesDto {
    fn default() -> Self {
        Self {
            reasoning_effort: false,
            routing_tools: false,
            auto_fallback: false,
            af_coding_delegation: false,
            read_only: true,
            managed_cost_unobserved: None,
            per_account_usage_source: None,
            latest_version_check: None,
            opt_in_auto_update: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDescriptorDto {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub setup_label: String,
    #[serde(default)]
    pub setup_subtitle: String,
    #[serde(default)]
    pub login_command: Option<String>,
    #[serde(default)]
    pub login_deferred_to_session: bool,
    #[serde(default)]
    pub manual_refresh_only: bool,
    #[serde(default)]
    pub model_refresh: ModelRefreshDto,
    #[serde(default)]
    pub capabilities: ProviderCapabilitiesDto,
    #[serde(
        default,
        alias = "usage_mode",
        deserialize_with = "deserialize_null_default"
    )]
    pub usage_mode: String,
    #[serde(default)]
    pub cli_sync_supported: bool,
    #[serde(default)]
    pub cli_sync_path: Option<String>,
    #[serde(default)]
    pub config_root: Option<String>,
    #[serde(default, alias = "min_usage_interval_secs")]
    pub min_usage_interval_secs: Option<u64>,
}

impl ProviderDescriptorDto {
    pub fn supports_read_only(&self) -> bool {
        self.capabilities.read_only
    }

    pub fn hides_unverified_start_models(&self) -> bool {
        if let Some(explicit) = self.capabilities.managed_cost_unobserved {
            return explicit;
        }
        self.usage_mode == "cumulative_thread"
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderRegistry(pub Vec<ProviderDescriptorDto>);

impl ProviderRegistry {
    pub fn new(providers: Vec<ProviderDescriptorDto>) -> Self {
        Self(providers)
    }

    pub fn from_snapshot(snap: &Snapshot) -> Self {
        if !snap.providers.is_empty() {
            return Self(snap.providers.clone());
        }
        Self::from_runner_providers(&snap.runner.providers)
    }

    pub fn from_runner_providers(providers: &[ProviderInfo]) -> Self {
        let mapped = providers
            .iter()
            .filter_map(|p| {
                let id = p.id.trim();
                if id.is_empty() {
                    return None;
                }
                let display_name = if p.display_name.trim().is_empty() {
                    id.to_string()
                } else {
                    p.display_name.trim().to_string()
                };
                let reasoning_effort = p
                    .capabilities
                    .get("reasoningEffort")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let read_only = p
                    .capabilities
                    .get("readOnly")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let managed_cost_unobserved = p
                    .capabilities
                    .get("managedCostUnobserved")
                    .or_else(|| p.capabilities.get("managed_cost_unobserved"))
                    .and_then(Value::as_bool);
                let per_account_usage_source = p
                    .capabilities
                    .get("perAccountUsageSource")
                    .or_else(|| p.capabilities.get("per_account_usage_source"))
                    .and_then(Value::as_bool);
                let latest_version_check = p
                    .capabilities
                    .get("latestVersionCheck")
                    .or_else(|| p.capabilities.get("latest_version_check"))
                    .and_then(Value::as_bool);
                let opt_in_auto_update = p
                    .capabilities
                    .get("optInAutoUpdate")
                    .or_else(|| p.capabilities.get("opt_in_auto_update"))
                    .and_then(Value::as_bool);
                let min_usage_interval_secs = p
                    .capabilities
                    .get("minUsageIntervalSecs")
                    .or_else(|| p.capabilities.get("min_usage_interval_secs"))
                    .and_then(Value::as_u64);
                let usage_mode = p
                    .capabilities
                    .get("usageMode")
                    .or_else(|| p.capabilities.get("usage_mode"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                Some(ProviderDescriptorDto {
                    id: id.to_string(),
                    display_name: display_name.clone(),
                    aliases: Vec::new(),
                    enabled: true,
                    setup_label: display_name,
                    setup_subtitle: String::new(),
                    login_command: None,
                    login_deferred_to_session: false,
                    manual_refresh_only: false,
                    model_refresh: ModelRefreshDto::Unknown,
                    capabilities: ProviderCapabilitiesDto {
                        reasoning_effort,
                        routing_tools: false,
                        auto_fallback: false,
                        af_coding_delegation: false,
                        read_only,
                        managed_cost_unobserved,
                        per_account_usage_source,
                        latest_version_check,
                        opt_in_auto_update,
                    },
                    usage_mode,
                    cli_sync_supported: false,
                    cli_sync_path: None,
                    config_root: None,
                    min_usage_interval_secs,
                })
            })
            .collect();
        Self(mapped)
    }

    pub fn descriptors(&self) -> &[ProviderDescriptorDto] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn ids(&self) -> Vec<&str> {
        self.0.iter().map(|d| d.id.as_str()).collect()
    }

    pub fn enabled_ids(&self) -> Vec<&str> {
        self.0
            .iter()
            .filter(|d| d.enabled)
            .map(|d| d.id.as_str())
            .collect()
    }

    pub fn resolve(&self, raw: &str) -> Option<&ProviderDescriptorDto> {
        let key = raw.trim();
        if key.is_empty() {
            return None;
        }
        self.0.iter().find(|d| {
            d.id.eq_ignore_ascii_case(key)
                || d.aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(key))
        })
    }

    pub fn canonical_id(&self, raw: &str) -> Option<&str> {
        self.resolve(raw).map(|d| d.id.as_str())
    }

    pub fn normalize_or_raw(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        self.canonical_id(trimmed)
            .map(ToString::to_string)
            .unwrap_or_else(|| trimmed.to_string())
    }

    pub fn display_name(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if let Some(desc) = self.resolve(trimmed) {
            let label = desc.display_name.trim();
            if !label.is_empty() {
                return label.to_string();
            }
            return desc.id.clone();
        }
        trimmed.to_string()
    }

    pub fn setup_label(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        if let Some(desc) = self.resolve(trimmed) {
            let label = desc.setup_label.trim();
            if !label.is_empty() {
                return label.to_string();
            }
        }
        self.display_name(trimmed)
    }

    pub fn is_manual_refresh_only(&self, provider_kind: &str, account_id: &str) -> bool {
        if let Some(desc) = self.resolve(provider_kind) {
            return desc.manual_refresh_only;
        }
        if let Some(suffix) = account_id
            .trim()
            .to_ascii_lowercase()
            .strip_prefix("default:")
            && let Some(desc) = self.resolve(suffix)
        {
            return desc.manual_refresh_only;
        }
        false
    }

    pub fn cli_sync_ids(&self) -> Vec<&str> {
        self.0
            .iter()
            .filter(|d| d.cli_sync_supported)
            .map(|d| d.id.as_str())
            .collect()
    }

    pub fn config_root_ids(&self) -> Vec<&str> {
        self.0
            .iter()
            .filter(|d| {
                d.config_root
                    .as_deref()
                    .is_some_and(|root| !root.trim().is_empty())
            })
            .map(|d| d.id.as_str())
            .collect()
    }

    pub fn supports_read_only(&self, raw: &str) -> bool {
        let key = raw.trim();
        if key.is_empty() || key.eq_ignore_ascii_case("auto") {
            return true;
        }
        self.resolve(key)
            .map(ProviderDescriptorDto::supports_read_only)
            .unwrap_or(true)
    }

    pub fn hides_unverified_start_models(&self, raw: &str) -> bool {
        self.resolve(raw)
            .is_some_and(ProviderDescriptorDto::hides_unverified_start_models)
    }
}

/// Authenticated session scope mirroring `MobileScope` in `@codeden/contracts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionScope {
    #[serde(rename = "mobile:standard")]
    MobileStandard,
    #[serde(rename = "mobile:readonly")]
    MobileReadonly,
    #[serde(rename = "qa:node")]
    QaNode,
    #[serde(rename = "desktop:attach")]
    DesktopAttach,
    #[serde(other)]
    Unknown,
}

/// HTTP listener ingress kind mirroring `network/ingress.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IngressKind {
    #[serde(rename = "local")]
    Local,
    #[serde(rename = "tailscale-remote")]
    TailscaleRemote,
    #[serde(rename = "ssh-attach")]
    SshAttach,
}

/// GitHub coordinates attached to a `github` project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubRepo {
    pub owner: String,
    pub repo: String,
    pub remote_url: String,
    pub default_branch: String,
    #[serde(default)]
    pub host: Option<serde_json::Value>,
    #[serde(default)]
    pub url: Option<serde_json::Value>,
    #[serde(default)]
    pub html_url: Option<serde_json::Value>,
}

/// Project entry in `Snapshot.projects`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub slug: String,
    pub path: String,
    #[serde(default = "default_true")]
    pub is_git_repo: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_project_mode"
    )]
    pub project_mode: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub code_scope_globs: Vec<String>,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub default_provider: Option<String>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    #[serde(default)]
    pub default_accounts: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub autonomy: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub autonomy_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub factory_limits: Option<Value>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub sort_order: u64,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub github: Option<GitHubRepo>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub kill_switch: bool,
}

impl Project {
    pub fn known_project_mode(&self) -> Option<&str> {
        match self.project_mode.as_deref() {
            Some(mode @ ("coding" | "general" | "mixed")) => Some(mode),
            _ => None,
        }
    }

    pub fn is_general_mode(&self) -> bool {
        self.project_mode.as_deref() == Some("general")
    }
}

/// Session lifecycle status from `@codeden/contracts` `SessionStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Created,
    Queued,
    Starting,
    Running,
    Waiting,
    Idle,
    Interrupted,
    Completed,
    Failed,
    Stopped,
    #[serde(other)]
    Unknown,
}

/// Source metadata for a forked, handed-off, review, or side-chat session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkOrigin {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub checkpoint: Option<u64>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub turn_id: Option<String>,
}

/// Kind of a composer `/` menu entry (`command` or `skill`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlashCommandKind {
    Command,
    Skill,
}

/// One `/` command or skill returned by `/api/commands`, `/api/projects/:id/commands`, or `/api/sessions/:id/commands`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlashCommand {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub kind: SlashCommandKind,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub argument_hint: Option<String>,
}

/// Request body for `POST /api/sessions/:id/side-chat`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartSideChatRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
}

/// Response body from `POST /api/sessions/:id/side-chat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartSideChatResponse {
    pub session_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompletionCheckTone {
    Passed,
    Failed,
    Active,
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionCheckFailure {
    pub index: u64,
    pub command: String,
    #[serde(default)]
    pub exit_code: Option<i64>,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub log_tail_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionCheckItem {
    pub chain_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub origin_turn_id: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub stopped_by: Option<String>,
    #[serde(default)]
    pub stop_detail: Option<String>,
    #[serde(default)]
    pub behavior_check: Option<String>,
    #[serde(default)]
    pub returned_count: u64,
    #[serde(default)]
    pub max_returns: u64,
    #[serde(default)]
    pub commands_hash: Option<String>,
    #[serde(default)]
    pub failures: Vec<CompletionCheckFailure>,
    #[serde(default)]
    pub auto_turn_ids: Vec<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
}

const KNOWN_COMPLETION_CHECK_STATUSES: &[&str] = &["passed", "failed", "not_run"];

const KNOWN_COMPLETION_CHECK_REASONS: &[&str] = &[
    "limit_reached",
    "no_progress",
    "retry_unavailable",
    "stopped",
    "interrupted",
    "approval_required",
    "remote_host",
    "check_error",
];

const KNOWN_COMPLETION_CHECK_STOPPED_BY: &[&str] = &[
    "user_message",
    "cancel",
    "estop",
    "project_paused",
    "provider_disabled",
    "usage_limit",
    "policy_denied",
    "approval_changed",
    "feature_disabled",
];

impl CompletionCheckItem {
    pub fn from_value(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        let kind = obj.get("kind").and_then(Value::as_str)?;
        if !kind.trim().eq_ignore_ascii_case("completion_check") {
            return None;
        }
        let non_empty = |key: &str| {
            obj.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let chain_id = non_empty("chainId").or_else(|| non_empty("id"))?;
        let failures = obj
            .get("failures")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .enumerate()
                    .filter_map(|(pos, entry)| {
                        let f = entry.as_object()?;
                        let command = f
                            .get("command")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())?
                            .to_string();
                        Some(CompletionCheckFailure {
                            index: f.get("index").and_then(Value::as_u64).unwrap_or(pos as u64),
                            command,
                            exit_code: f.get("exitCode").and_then(Value::as_i64),
                            timed_out: f.get("timedOut").and_then(Value::as_bool).unwrap_or(false),
                            log_tail_bytes: f.get("logTailBytes").and_then(Value::as_u64),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let auto_turn_ids = obj
            .get("autoTurnIds")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|entry| {
                        entry
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            chain_id,
            session_id: non_empty("sessionId"),
            project_id: non_empty("projectId"),
            origin_turn_id: non_empty("originTurnId"),
            state: non_empty("state"),
            status: non_empty("status"),
            reason: non_empty("reason"),
            stopped_by: non_empty("stoppedBy"),
            stop_detail: non_empty("stopDetail"),
            behavior_check: non_empty("behaviorCheck"),
            returned_count: obj
                .get("returnedCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            max_returns: obj.get("maxReturns").and_then(Value::as_u64).unwrap_or(3),
            commands_hash: non_empty("commandsHash"),
            failures,
            auto_turn_ids,
            updated_at: non_empty("updatedAt"),
        })
    }

    pub fn tone(&self) -> CompletionCheckTone {
        if self
            .status
            .as_deref()
            .is_some_and(|s| !KNOWN_COMPLETION_CHECK_STATUSES.contains(&s))
        {
            return CompletionCheckTone::NotRun;
        }
        if self
            .reason
            .as_deref()
            .is_some_and(|r| !KNOWN_COMPLETION_CHECK_REASONS.contains(&r))
        {
            return CompletionCheckTone::NotRun;
        }
        if self
            .stopped_by
            .as_deref()
            .is_some_and(|s| !KNOWN_COMPLETION_CHECK_STOPPED_BY.contains(&s))
        {
            return CompletionCheckTone::NotRun;
        }
        match self.state.as_deref() {
            Some("reported") => match self.status.as_deref() {
                Some("passed") => CompletionCheckTone::Passed,
                Some("failed") => CompletionCheckTone::Failed,
                _ => CompletionCheckTone::NotRun,
            },
            Some("check_pending" | "check_running" | "retry_queued" | "retry_running") => {
                CompletionCheckTone::Active
            }
            _ => CompletionCheckTone::NotRun,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitResumeState {
    Scheduled,
    NotScheduled,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitResume {
    pub state: LimitResumeState,
    #[serde(default)]
    pub failed_turn_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

impl LimitResume {
    pub fn matches_turn(&self, turn_id: Option<&str>) -> bool {
        let failed = self.failed_turn_id.trim();
        !failed.is_empty() && turn_id.is_some_and(|id| id.trim() == failed)
    }

    pub fn scheduled_resume_at(&self) -> Option<&str> {
        if self.state != LimitResumeState::Scheduled || self.failed_turn_id.trim().is_empty() {
            return None;
        }
        let raw = self.resume_at.as_deref()?.trim();
        if raw.is_empty() || chrono::DateTime::parse_from_rfc3339(raw).is_err() {
            return None;
        }
        Some(raw)
    }

    pub fn is_scheduled(&self) -> bool {
        self.scheduled_resume_at().is_some()
    }

    pub fn reason_code(&self) -> Option<&str> {
        match self.state {
            LimitResumeState::NotScheduled => self
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            LimitResumeState::Scheduled | LimitResumeState::Unknown => None,
        }
    }

    pub fn normalized_revision(&self) -> Option<&str> {
        self.revision
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

fn deserialize_opt_limit_resume<'de, D>(deserializer: D) -> Result<Option<LimitResume>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(None);
    };
    Ok(serde_json::from_value::<LimitResume>(value).ok())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitNotificationState {
    Scheduled,
    Notified,
    NotScheduled,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitNotification {
    pub state: LimitNotificationState,
    #[serde(default)]
    pub failed_turn_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notified_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

impl LimitNotification {
    pub fn matches_turn(&self, turn_id: Option<&str>) -> bool {
        let failed = self.failed_turn_id.trim();
        !failed.is_empty() && turn_id.is_some_and(|id| id.trim() == failed)
    }

    pub fn scheduled_notify_at(&self) -> Option<&str> {
        if self.state != LimitNotificationState::Scheduled || self.failed_turn_id.trim().is_empty()
        {
            return None;
        }
        let raw = self.notify_at.as_deref()?.trim();
        if raw.is_empty() || chrono::DateTime::parse_from_rfc3339(raw).is_err() {
            return None;
        }
        Some(raw)
    }

    pub fn confirmed_notified_at(&self) -> Option<&str> {
        if self.state != LimitNotificationState::Notified || self.failed_turn_id.trim().is_empty() {
            return None;
        }
        let raw = self.notified_at.as_deref()?.trim();
        if raw.is_empty() || chrono::DateTime::parse_from_rfc3339(raw).is_err() {
            return None;
        }
        Some(raw)
    }

    pub fn is_scheduled(&self) -> bool {
        self.scheduled_notify_at().is_some()
    }

    pub fn is_notified(&self) -> bool {
        self.confirmed_notified_at().is_some()
    }

    pub fn reason_code(&self) -> Option<&str> {
        match self.state {
            LimitNotificationState::NotScheduled => self
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            LimitNotificationState::Scheduled
            | LimitNotificationState::Notified
            | LimitNotificationState::Unknown => None,
        }
    }

    pub fn normalized_revision(&self) -> Option<&str> {
        self.revision
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

fn deserialize_opt_limit_notification<'de, D>(
    deserializer: D,
) -> Result<Option<LimitNotification>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    let Some(value) = value else {
        return Ok(None);
    };
    Ok(serde_json::from_value::<LimitNotification>(value).ok())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitResumeChangeMode {
    Notify,
    AutoResume,
}

impl LimitResumeChangeMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Notify => "notify",
            Self::AutoResume => "auto_resume",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitResumeMutationResponse {
    pub ok: bool,
    pub session_id: String,
    pub failed_turn_id: String,
    #[serde(default, deserialize_with = "deserialize_opt_limit_resume")]
    pub limit_resume: Option<LimitResume>,
    #[serde(default, deserialize_with = "deserialize_opt_limit_notification")]
    pub limit_notification: Option<LimitNotification>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitResumeMutationErrorKind {
    AlreadyStarted,
    AlreadyNotified,
    NotPending,
    OwnerRequired,
    Forbidden,
    Unsupported,
    SettingsUnreadable,
    DisconnectedOrFailed,
}

impl LimitResumeMutationErrorKind {
    pub fn from_desk_error(err: &crate::error::DeskError) -> Self {
        match err {
            crate::error::DeskError::HttpStatus { status, message } => {
                let code = serde_json::from_str::<Value>(message)
                    .ok()
                    .and_then(|v| {
                        v.get("code")
                            .and_then(Value::as_str)
                            .or_else(|| v.pointer("/error/code").and_then(Value::as_str))
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                match (*status, code.as_str()) {
                    (409, "limit_resume_already_started") => Self::AlreadyStarted,
                    (409, "limit_resume_already_notified") => Self::AlreadyNotified,
                    (409, "limit_resume_not_pending") => Self::NotPending,
                    (409, _) if message.contains("limit_resume_already_started") => {
                        Self::AlreadyStarted
                    }
                    (409, _) if message.contains("limit_resume_already_notified") => {
                        Self::AlreadyNotified
                    }
                    (409, _) if message.contains("limit_resume_not_pending") => Self::NotPending,
                    (403, "owner_required") => Self::OwnerRequired,
                    (403, _) => Self::Forbidden,
                    (503, "settings_unreadable") => Self::SettingsUnreadable,
                    (503, _) if message.contains("capability_unavailable") => Self::Unsupported,
                    (404 | 405 | 501, _) => Self::Unsupported,
                    _ => Self::DisconnectedOrFailed,
                }
            }
            _ => Self::DisconnectedOrFailed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceTierOption {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Agent session entry in `Snapshot.sessions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub session_mode: Option<String>,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub scope: Option<Value>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_login_in_use: Option<bool>,
    #[serde(default)]
    pub autonomy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_autonomy: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_opt_limit_resume",
        skip_serializing_if = "Option::is_none"
    )]
    pub limit_resume: Option<LimitResume>,
    #[serde(
        default,
        deserialize_with = "deserialize_opt_limit_notification",
        skip_serializing_if = "Option::is_none"
    )]
    pub limit_notification: Option<LimitNotification>,
    pub status: SessionStatus,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub runner_id: Option<String>,
    #[serde(default)]
    pub root_thread_id: Option<String>,
    #[serde(default)]
    pub forked_from: Option<ForkOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_handoff: Option<crate::sessions::SessionContextHandoff>,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub pinned_at: Option<String>,
    #[serde(default)]
    pub af_run: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedSession {
    #[serde(flatten)]
    pub session: Session,
    #[serde(default)]
    worktree_removed_at: Option<String>,
}

impl ArchivedSession {
    pub fn worktree_removed(&self) -> bool {
        self.worktree_removed_at.is_some()
    }
}

/// Home runner connection state as reported by the Desk server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerState {
    Disabled,
    Starting,
    Connected,
    Disconnected,
    Incompatible,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveStreamSupport {
    Supported,
    Unsupported,
    Unknown,
}

impl LiveStreamSupport {
    pub const fn from_option(value: Option<bool>) -> Self {
        match value {
            Some(true) => Self::Supported,
            Some(false) => Self::Unsupported,
            None => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DroppedModelEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OmittedModelReasonSummary {
    pub reason: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<String>,
}

pub(crate) fn deserialize_optional_omitted_model_reasons<'de, D>(
    deserializer: D,
) -> Result<Vec<OmittedModelReasonSummary>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Option<Value> = Option::deserialize(deserializer)?;
    Ok(raw
        .and_then(|value| serde_json::from_value::<Vec<OmittedModelReasonSummary>>(value).ok())
        .map(|items| items.into_iter().filter(|item| item.count > 0).collect())
        .unwrap_or_default())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DroppedModelsSummary {
    pub count: usize,
    #[serde(default)]
    pub reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<DroppedModelEntry>,
}

impl DroppedModelsSummary {
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn push_reason(&mut self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        if !self.reasons.iter().any(|existing| existing == trimmed) {
            self.reasons.push(trimmed.to_string());
        }
    }

    pub fn normalized(&self) -> Self {
        let mut out = Self {
            count: self.count.max(self.items.len()),
            reasons: Vec::new(),
            items: self.items.clone(),
        };
        for reason in &self.reasons {
            out.push_reason(reason);
        }
        for item in &self.items {
            if let Some(reason) = item.reason.as_deref() {
                out.push_reason(reason);
            }
        }
        out
    }
}

pub(crate) fn deserialize_optional_dropped_models<'de, D>(
    deserializer: D,
) -> Result<Option<DroppedModelsSummary>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: Option<Value> = Option::deserialize(deserializer)?;
    Ok(raw.and_then(|value| serde_json::from_value::<DroppedModelsSummary>(value).ok()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub capabilities: Value,
    #[serde(default)]
    pub models: Vec<Value>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_optional_dropped_models"
    )]
    pub dropped_models: Option<DroppedModelsSummary>,
}

impl ProviderInfo {
    pub fn dropped_models_summary(&self) -> DroppedModelsSummary {
        self.dropped_models
            .as_ref()
            .map(DroppedModelsSummary::normalized)
            .unwrap_or_default()
    }

    pub fn discovery_status(&self) -> Option<&str> {
        self.capabilities
            .get("discoveryStatus")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn discovery_error(&self) -> Option<&str> {
        self.capabilities
            .get("discoveryError")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn discovery_failure_kind(&self) -> Option<&str> {
        self.capabilities
            .get("discoveryFailureKind")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn omitted_model_count(&self) -> Option<usize> {
        self.capabilities
            .get("omittedModelCount")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
    }

    pub fn omitted_model_reasons(&self) -> Vec<OmittedModelReasonSummary> {
        self.capabilities
            .get("omittedModelReasons")
            .and_then(|v| serde_json::from_value::<Vec<OmittedModelReasonSummary>>(v.clone()).ok())
            .map(|items| items.into_iter().filter(|item| item.count > 0).collect())
            .unwrap_or_default()
    }

    pub fn subagents_capability(&self) -> Option<bool> {
        self.capabilities.get("subagents").and_then(Value::as_bool)
    }

    pub fn live_todo_stream(&self) -> Option<bool> {
        self.capabilities
            .get("liveTodoStream")
            .and_then(Value::as_bool)
    }

    pub fn live_subagent_stream(&self) -> Option<bool> {
        self.capabilities
            .get("liveSubagentStream")
            .and_then(Value::as_bool)
    }

    pub fn live_todo_support(&self) -> LiveStreamSupport {
        LiveStreamSupport::from_option(self.live_todo_stream())
    }

    pub fn live_subagent_support(&self) -> LiveStreamSupport {
        LiveStreamSupport::from_option(self.live_subagent_stream())
    }
}

impl Snapshot {
    fn runner_provider_info(&self, provider_id: &str) -> Option<&ProviderInfo> {
        let key = provider_id.trim();
        if key.is_empty() {
            return None;
        }
        let canonical = ProviderRegistry::from_snapshot(self)
            .canonical_id(key)
            .unwrap_or(key)
            .to_string();
        self.runner
            .providers
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(key) || p.id.eq_ignore_ascii_case(&canonical))
    }

    pub fn live_todo_support_for_provider(&self, provider_id: &str) -> LiveStreamSupport {
        self.runner_provider_info(provider_id)
            .map(ProviderInfo::live_todo_support)
            .unwrap_or(LiveStreamSupport::Unknown)
    }

    pub fn live_subagent_support_for_provider(&self, provider_id: &str) -> LiveStreamSupport {
        self.runner_provider_info(provider_id)
            .map(ProviderInfo::live_subagent_support)
            .unwrap_or(LiveStreamSupport::Unknown)
    }
}

/// Runner connection summary in `Snapshot.runner` and `runner` WS frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerConnectionStatus {
    pub state: RunnerState,
    #[serde(default)]
    pub runner_id: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub providers: Vec<ProviderInfo>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub responsive: Option<bool>,
}

/// Per-runner record in `Snapshot.runners`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerRecord {
    pub id: String,
    pub backend: String,
    pub home: bool,
    #[serde(default)]
    pub runner_id: Option<String>,
    #[serde(default)]
    pub sandbox_ref: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    pub state: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub image_version: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// AgentFlow hold state (`af.hold` / `af.projects[].hold`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfHoldState {
    #[serde(rename = "gen")]
    pub generation: u64,
    pub mode: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub drained: Option<bool>,
}

/// AgentFlow card state (`af.cards`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfCard {
    pub key: String,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
    pub card_state: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub refused: Option<String>,
    #[serde(default)]
    pub cleanup: Option<Value>,
    #[serde(default)]
    pub aborting_since: Option<u64>,
}

/// Active attempt summary within `AfRun`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfAttempt {
    pub task: String,
    pub n: u64,
}

/// Lock diagnostics within `AfRun`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfRunLock {
    pub held: bool,
    #[serde(default)]
    pub pid: Option<u64>,
    #[serde(default)]
    pub verb: Option<String>,
    #[serde(default)]
    pub age_s: Option<f64>,
}

/// Waiting state diagnostics within `AfRun`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfRunWaiting {
    pub kind: String,
    #[serde(default)]
    pub since: Option<f64>,
    #[serde(default)]
    pub retry_at: Option<f64>,
    #[serde(default)]
    pub retries: Option<u64>,
    #[serde(default)]
    pub argv: Option<Vec<String>>,
}

/// Per-reviewer slot summary inside `af-board/1` run review status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfBoardRunReviewSlot {
    pub reviewer: String,
    #[serde(default)]
    pub model_requested: Option<String>,
    #[serde(default)]
    pub model_observed: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub verdict: Option<String>,
    #[serde(default)]
    pub seq: Option<u64>,
}

/// Ledger-derived review stage state inside `af-board/1` runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfBoardRunReview {
    #[serde(default)]
    pub floor: Option<String>,
    #[serde(default)]
    pub required: Option<u64>,
    #[serde(default)]
    pub max_parallel: Option<u64>,
    #[serde(default)]
    pub independence: Option<String>,
    #[serde(default)]
    pub slots: Vec<AfBoardRunReviewSlot>,
}

/// AgentFlow run entry (`af.runs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfRun {
    pub run: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub desired: Option<String>,
    pub card_state: String,
    #[serde(default)]
    pub worktree: Option<String>,
    #[serde(default)]
    pub attempt: Option<AfAttempt>,
    #[serde(default)]
    pub lock: Option<AfRunLock>,
    #[serde(default)]
    pub cleanup: Option<Value>,
    #[serde(default)]
    pub scope: Option<Value>,
    #[serde(default)]
    pub actions: Option<Vec<Value>>,
    #[serde(default)]
    pub waiting: Option<AfRunWaiting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<AfBoardRunReview>,
}

/// AgentFlow start request row projected from `af status --board`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfRequestRow {
    pub request_id: String,
    pub state: String,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
}

/// AgentFlow PR row projected from `af status --board` (`prs[].sha` for QA requests).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfPrRow {
    #[serde(default)]
    pub run: Option<String>,
    #[serde(default)]
    pub sha: Option<String>,
    #[serde(default)]
    pub number: Option<u64>,
    #[serde(default)]
    pub url: Option<String>,
}

/// Per-project AgentFlow state (`af.projects`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfProjectState {
    pub id: String,
    pub path: String,
    #[serde(default)]
    pub kit: Option<Value>,
    #[serde(default)]
    pub cards: Vec<AfCard>,
    #[serde(default)]
    pub runs: Vec<AfRun>,
    #[serde(default)]
    pub requests: Vec<AfRequestRow>,
    #[serde(default)]
    pub prs: Option<Vec<Value>>,
    #[serde(default)]
    pub capacity: Option<Value>,
    #[serde(default)]
    pub hold: Option<AfHoldState>,
    #[serde(default)]
    pub scope: Option<Value>,
    #[serde(default)]
    pub recovery: Option<Value>,
    #[serde(default)]
    pub state_root: Option<String>,
    #[serde(default)]
    pub state_root_mismatch: Option<bool>,
}

impl AfProjectState {
    /// Parses projected PR rows (`prs[].{run, sha, number, url}`) from the `af` snapshot.
    pub fn pr_rows(&self) -> Vec<AfPrRow> {
        self.prs
            .as_ref()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| serde_json::from_value::<AfPrRow>(v.clone()).ok())
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfAttachBlocked {
    pub project: String,
    pub card: String,
    #[serde(default)]
    pub run: Option<String>,
    pub code: String,
    #[serde(default)]
    pub until: Option<String>,
    #[serde(default)]
    pub count: Option<u64>,
    #[serde(default)]
    pub inbox_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AfAttachState {
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub host_id: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub active_runs: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub blocked: Vec<AfAttachBlocked>,
}

/// Server-projected AgentFlow state (`Snapshot.af`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfState {
    #[serde(default)]
    pub state_root: Option<String>,
    #[serde(default)]
    pub host_state_root: Option<String>,
    #[serde(default)]
    pub state_root_mismatch: Option<bool>,
    #[serde(default)]
    pub state_root_warning: Option<String>,
    #[serde(default)]
    pub hold: Option<AfHoldState>,
    #[serde(default)]
    pub scope: Option<Value>,
    #[serde(default)]
    pub recovery: Option<Value>,
    #[serde(default)]
    pub presets: Option<Vec<Value>>,
    #[serde(default)]
    pub unregistered_scopes: Option<Vec<Value>>,
    #[serde(default)]
    pub projects: Vec<AfProjectState>,
    #[serde(default)]
    pub cards: Vec<AfCard>,
    #[serde(default)]
    pub runs: Vec<AfRun>,
    #[serde(default)]
    pub requests: Vec<AfRequestRow>,
    #[serde(default)]
    pub attach: Option<AfAttachState>,
}

fn deserialize_event_ts<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match Value::deserialize(deserializer)? {
        Value::String(text) => Ok(text),
        Value::Number(millis) => Ok(millis.to_string()),
        _ => Err(serde::de::Error::custom("invalid event timestamp")),
    }
}

/// Raw persisted event envelope from `/ws` `events` batches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawEventEnvelope {
    pub seq: u64,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default, deserialize_with = "deserialize_event_ts")]
    pub ts: String,
}

/// Reason reported in a `/ws` `resync` frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResyncReason {
    Gap,
    TooFarBehind,
    ServerRestarted,
    ProjectionUpdated,
    #[serde(other)]
    Unknown,
}

fn deserialize_opt_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.and_then(|v| match v {
        Value::String(s) => Some(s),
        _ => None,
    }))
}

/// Structured error payload inside `/ws` `error` frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerErrorInfo {
    #[serde(default)]
    pub code: Option<String>,
    pub message: String,
    #[serde(default)]
    pub retryable: Option<bool>,
    #[serde(
        default,
        deserialize_with = "deserialize_opt_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub resets_at: Option<String>,
}

/// Client-to-server control messages on `/ws`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsClientMessage {
    Subscribe {
        #[serde(rename = "fromSeq")]
        from_seq: u64,
        #[serde(rename = "sessionIds", skip_serializing_if = "Option::is_none")]
        session_ids: Option<Vec<String>>,
        #[serde(rename = "agentEvents", skip_serializing_if = "Option::is_none")]
        agent_events: Option<bool>,
    },
    Unsubscribe,
    Ping {
        id: String,
    },
}

/// Server-to-client messages on `/ws`; unknown message types decode into `Unknown`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsServerMessage {
    Hello {
        #[serde(rename = "protocolVersion")]
        protocol_version: u32,
        #[serde(rename = "serverVersion")]
        server_version: String,
        seq: u64,
        #[serde(
            default,
            rename = "connectionId",
            skip_serializing_if = "Option::is_none"
        )]
        connection_id: Option<String>,
    },
    Events {
        events: Vec<RawEventEnvelope>,
    },
    Resync {
        reason: ResyncReason,
        seq: u64,
    },
    Runner {
        runner: RunnerConnectionStatus,
        #[serde(default)]
        runners: Option<Vec<RunnerRecord>>,
    },
    Update {
        update: Value,
    },
    Inbox {
        items: Vec<InboxItem>,
        #[serde(default, rename = "afInboxVersion")]
        af_inbox_version: Option<Value>,
    },
    BotEvent {
        event: Value,
    },
    #[serde(rename = "swarm_batch")]
    SwarmBatch {
        #[serde(default)]
        action: String,
        #[serde(default, rename = "projectId")]
        project_id: String,
        #[serde(default, rename = "batchId")]
        batch_id: String,
        #[serde(default, rename = "planSha")]
        plan_sha: String,
        #[serde(default)]
        state: String,
        #[serde(default)]
        at: String,
    },
    #[serde(rename = "work_tasks")]
    WorkTasks {
        #[serde(default)]
        action: String,
        #[serde(default, rename = "projectId")]
        project_id: String,
        #[serde(default, rename = "sessionId")]
        session_id: String,
        #[serde(default)]
        revision: String,
        #[serde(default)]
        at: String,
    },
    #[serde(rename = "session_schedules")]
    SessionSchedules {
        #[serde(default)]
        action: String,
        #[serde(default, rename = "projectId")]
        project_id: Option<String>,
        #[serde(default, rename = "sessionId")]
        session_id: String,
        #[serde(default)]
        revision: String,
        #[serde(default)]
        at: String,
    },
    #[serde(rename = "session_agents")]
    SessionAgents {
        #[serde(default)]
        action: String,
        #[serde(default, rename = "projectId")]
        project_id: Option<String>,
        #[serde(default, rename = "sessionId")]
        session_id: String,
        #[serde(default)]
        revision: String,
        #[serde(default)]
        at: String,
    },
    Pong {
        id: String,
    },
    Error {
        error: ServerErrorInfo,
    },
    #[serde(other)]
    Unknown,
}

/// Response from `GET /api/health`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub ok: bool,
    pub name: String,
    pub version: String,
    pub uptime_sec: f64,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub host_mode: Option<HostMode>,
}

/// Scope selector sent to `POST /api/sessions/:id/diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DiffScope {
    Session,
    Turn {
        #[serde(rename = "turnId")]
        turn_id: String,
    },
    Uncommitted,
    Compare {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
}

/// File change classification in `DiffFile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffChange {
    Add,
    Modify,
    Delete,
    Rename,
}

/// One changed file in `DiffResult.files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffFile {
    pub path: String,
    #[serde(default)]
    pub previous_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    pub change: DiffChange,
    pub additions: u64,
    pub deletions: u64,
    #[serde(default)]
    pub binary: bool,
    pub patch: String,
}

/// Turn checkpoint summary in `DiffResult.turns`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffTurn {
    pub id: String,
    pub index: u64,
    pub label: String,
    pub at: String,
}

/// Comparison baseline metadata for `compare` scope diffs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffAgainst {
    pub session_id: String,
    pub index: u64,
    pub at: String,
}

/// Response from `POST /api/sessions/:id/diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffResult {
    pub scope: DiffScope,
    #[serde(default)]
    pub files: Vec<DiffFile>,
    #[serde(default)]
    pub turns: Vec<DiffTurn>,
    #[serde(default)]
    pub against: Option<DiffAgainst>,
}

pub use af_protocol::workbench::{RestoreFilesRequest, RestoreFilesResponse};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFileEntry {
    pub path: String,
    pub kind: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFileListResponse {
    pub root: String,
    #[serde(default)]
    pub entries: Vec<SessionFileEntry>,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFileContentResponse {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub binary: bool,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGitStatusFile {
    pub path: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGitStatusResponse {
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub ahead: u64,
    #[serde(default)]
    pub behind: u64,
    #[serde(default)]
    pub files: Vec<SessionGitStatusFile>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn provider_registry_resolves_aliases_and_preserves_unknown_verbatim() {
        let registry = ProviderRegistry::new(vec![
            ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                aliases: vec!["claude-code".to_string()],
                enabled: true,
                setup_label: "Claude Code".to_string(),
                setup_subtitle: "Anthropic 구독 CLI".to_string(),
                login_command: Some("claude login".to_string()),
                cli_sync_supported: true,
                cli_sync_path: Some(".claude/CLAUDE.md".to_string()),
                config_root: Some(".claude".to_string()),
                capabilities: ProviderCapabilitiesDto {
                    reasoning_effort: true,
                    routing_tools: false,
                    auto_fallback: true,
                    af_coding_delegation: true,
                    read_only: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                aliases: vec!["antigravity".to_string()],
                enabled: true,
                setup_label: "Antigravity (agy)".to_string(),
                setup_subtitle: "Antigravity 구독 CLI".to_string(),
                login_command: Some("agy acp --login".to_string()),
                login_deferred_to_session: true,
                manual_refresh_only: true,
                model_refresh: ModelRefreshDto::Manual,
                cli_sync_supported: true,
                cli_sync_path: Some(".gemini/GEMINI.md".to_string()),
                config_root: None,
                capabilities: ProviderCapabilitiesDto {
                    reasoning_effort: false,
                    routing_tools: true,
                    auto_fallback: false,
                    af_coding_delegation: false,
                    read_only: false,
                    ..Default::default()
                },
                ..Default::default()
            },
        ]);

        assert_eq!(registry.ids(), vec!["claude", "agy"]);
        assert_eq!(registry.canonical_id("CLAUDE-CODE"), Some("claude"));
        assert_eq!(registry.canonical_id("AntiGravity"), Some("agy"));
        assert_eq!(registry.canonical_id("unknown-cli"), None);
        assert_eq!(registry.display_name("antigravity"), "Antigravity");
        assert_eq!(registry.display_name("unknown-cli"), "unknown-cli");
        assert_eq!(registry.setup_label("claude-code"), "Claude Code");
        assert!(registry.is_manual_refresh_only("antigravity", ""));
        assert!(registry.is_manual_refresh_only("", "default:agy"));
        assert!(!registry.is_manual_refresh_only("claude", "default:claude"));
        assert!(registry.supports_read_only("claude"));
        assert!(registry.supports_read_only("auto"));
        assert!(!registry.supports_read_only("agy"));
        assert!(!registry.supports_read_only("AntiGravity"));
        assert_eq!(registry.config_root_ids(), vec!["claude"]);
        assert_eq!(registry.cli_sync_ids(), vec!["claude", "agy"]);

        let synthetic_registry = ProviderRegistry::new(vec![
            ProviderDescriptorDto {
                id: "acme-ai".to_string(),
                display_name: "Acme AI".to_string(),
                usage_mode: "cumulative_thread".to_string(),
                capabilities: ProviderCapabilitiesDto {
                    read_only: false,
                    ..Default::default()
                },
                ..Default::default()
            },
            ProviderDescriptorDto {
                id: "acme-explicit".to_string(),
                display_name: "Acme Explicit".to_string(),
                usage_mode: "cumulative_thread".to_string(),
                capabilities: ProviderCapabilitiesDto {
                    read_only: true,
                    managed_cost_unobserved: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            },
        ]);
        assert!(!synthetic_registry.supports_read_only("acme-ai"));
        assert!(synthetic_registry.supports_read_only("acme-explicit"));
        assert!(synthetic_registry.supports_read_only("unlisted-provider"));
        assert!(synthetic_registry.hides_unverified_start_models("acme-ai"));
        assert!(!synthetic_registry.hides_unverified_start_models("acme-explicit"));
        assert!(!synthetic_registry.hides_unverified_start_models("unlisted-provider"));

        let null_usage_mode: ProviderDescriptorDto =
            serde_json::from_value(json!({ "id": "acme-null", "usageMode": null }))
                .expect("decode null usageMode");
        assert_eq!(null_usage_mode.usage_mode, "");
        assert!(!null_usage_mode.hides_unverified_start_models());
        assert_eq!(null_usage_mode.min_usage_interval_secs, None);
        assert_eq!(null_usage_mode.capabilities.per_account_usage_source, None);
        assert_eq!(null_usage_mode.capabilities.latest_version_check, None);
        assert_eq!(null_usage_mode.capabilities.opt_in_auto_update, None);

        let with_meta: ProviderDescriptorDto = serde_json::from_value(json!({
            "id": "codex",
            "minUsageIntervalSecs": 60,
            "capabilities": {
                "perAccountUsageSource": true,
                "latestVersionCheck": true,
                "optInAutoUpdate": false
            }
        }))
        .expect("decode provider meta");
        assert_eq!(with_meta.min_usage_interval_secs, Some(60));
        assert_eq!(with_meta.capabilities.per_account_usage_source, Some(true));
        assert_eq!(with_meta.capabilities.latest_version_check, Some(true));
        assert_eq!(with_meta.capabilities.opt_in_auto_update, Some(false));
    }

    #[test]
    fn snapshot_provider_registry_falls_back_to_runner_only_when_providers_empty() {
        let legacy: Snapshot = serde_json::from_value(json!({
            "seq": 1,
            "runner": {
                "state": "connected",
                "providers": [{
                    "id": "codex",
                    "displayName": "Codex",
                    "capabilities": { "reasoningEffort": true, "readOnly": true },
                    "models": []
                }, {
                    "id": "agy",
                    "displayName": "Antigravity",
                    "capabilities": { "reasoningEffort": false, "readOnly": false },
                    "models": []
                }]
            }
        }))
        .expect("legacy snapshot");
        let legacy_reg = legacy.provider_registry();
        assert_eq!(legacy_reg.ids(), vec!["codex", "agy"]);
        assert!(legacy_reg.descriptors()[0].capabilities.reasoning_effort);
        assert!(legacy_reg.supports_read_only("codex"));
        assert!(!legacy_reg.supports_read_only("agy"));
        let decoded_caps: ProviderCapabilitiesDto =
            serde_json::from_value(json!({})).expect("default caps");
        assert!(decoded_caps.read_only);

        let empty: Snapshot = serde_json::from_value(json!({
            "seq": 2,
            "runner": { "state": "disconnected", "providers": [] }
        }))
        .expect("empty snapshot");
        assert!(empty.provider_registry().is_empty());
    }

    #[test]
    fn snapshot_decodes_typed_capabilities_and_host_mode_from_af_protocol() {
        let snap: Snapshot = serde_json::from_value(json!({
            "seq": 7,
            "hostMode": "boot-hold",
            "capabilities": {
                "schema": 1,
                "items": {
                    "images.remote_fetch": { "state": "available" },
                    "github.sync": { "state": "unavailable", "reason": "not_built" }
                }
            },
            "runner": { "state": "disconnected", "providers": [] }
        }))
        .expect("snapshot with typed capabilities");
        assert_eq!(snap.host_mode, Some(HostMode::BootHold));
        let caps = snap.capabilities.expect("capabilities");
        assert_eq!(caps.schema, CAPABILITIES_SCHEMA);
        assert_eq!(
            caps.items.get("images.remote_fetch"),
            Some(&CapabilityState::Available)
        );
        assert_eq!(
            caps.items.get("github.sync"),
            Some(&CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::NotBuilt,
            })
        );
    }

    #[test]
    fn snapshot_capabilities_degrade_leniently_on_unknown_schema_state_and_reason() {
        let newer: Snapshot = serde_json::from_value(json!({
            "seq": 8,
            "capabilities": {
                "schema": 2,
                "items": { "images.remote_fetch": { "state": "available" } }
            },
            "runner": { "state": "disconnected", "providers": [] }
        }))
        .expect("unknown schema must not fail snapshot decode");
        assert_eq!(newer.capabilities, None);

        let bad_shape: Snapshot = serde_json::from_value(json!({
            "seq": 9,
            "capabilities": "not-an-object",
            "runner": { "state": "disconnected", "providers": [] }
        }))
        .expect("malformed capabilities must not fail snapshot decode");
        assert_eq!(bad_shape.capabilities, None);

        let forward_items: Snapshot = serde_json::from_value(json!({
            "seq": 10,
            "capabilities": {
                "schema": 1,
                "items": {
                    "images.remote_fetch": { "state": "available" },
                    "future.state": { "state": "degraded" },
                    "future.reason": { "state": "unavailable", "reason": "quota_exhausted" },
                    "bad.entry": 42
                }
            },
            "runner": { "state": "disconnected", "providers": [] }
        }))
        .expect("unknown capability state/reason must degrade to unavailable(not_built)");
        let caps = forward_items.capabilities.expect("schema 1 capabilities");
        let unknown = CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::NotBuilt,
        };
        assert_eq!(
            caps.items.get("images.remote_fetch"),
            Some(&CapabilityState::Available)
        );
        assert_eq!(caps.items.get("future.state"), Some(&unknown));
        assert_eq!(caps.items.get("future.reason"), Some(&unknown));
        assert_eq!(caps.items.get("bad.entry"), Some(&unknown));
    }

    #[test]
    fn capability_availability_fails_closed_when_missing_disabled_or_unknown_schema() {
        use std::collections::BTreeMap;

        assert!(!is_capability_available(None, CapabilityId::AfStageModels));
        assert_eq!(
            resolve_capability_state(None, CapabilityId::AfStageModels),
            None
        );

        let disabled = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(
                CapabilityId::AfStageModels.id().to_string(),
                CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::Disabled,
                },
            )]),
            ..Default::default()
        };
        assert!(!is_capability_available(
            Some(&disabled),
            CapabilityId::AfStageModels
        ));
        assert!(!is_capability_available(
            Some(&disabled),
            CapabilityId::AfParallelReview
        ));

        let wrong_schema = Capabilities {
            schema: CAPABILITIES_SCHEMA + 1,
            items: BTreeMap::from([(
                CapabilityId::AfStageModels.id().to_string(),
                CapabilityState::Available,
            )]),
            ..Default::default()
        };
        assert!(!is_capability_available(
            Some(&wrong_schema),
            CapabilityId::AfStageModels
        ));

        let enabled = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(
                CapabilityId::AfStageModels.id().to_string(),
                CapabilityState::Available,
            )]),
            ..Default::default()
        };
        assert!(is_capability_available(
            Some(&enabled),
            CapabilityId::AfStageModels
        ));
        let parsed: Option<Capabilities> = deserialize_snapshot_capabilities(serde_json::json!({
            "schema": CAPABILITIES_SCHEMA,
            "items": {
                "host.managed_coding_worker": { "state": "unavailable", "reason": "unsupported_platform" }
            },
            "os": "macos",
            "arch": "aarch64",
            "sshAttachEnabled": true
        }))
        .expect("deserialize snapshot capabilities");
        let parsed = parsed.expect("some capabilities");
        assert_eq!(parsed.os.as_deref(), Some("macos"));
        assert_eq!(parsed.arch.as_deref(), Some("aarch64"));
        assert_eq!(parsed.ssh_attach_enabled, Some(true));
        let parsed_minimal: Option<Capabilities> =
            deserialize_snapshot_capabilities(serde_json::json!({
                "schema": CAPABILITIES_SCHEMA,
                "items": {}
            }))
            .expect("deserialize minimal capabilities");
        let parsed_minimal = parsed_minimal.expect("some minimal capabilities");
        assert_eq!(parsed_minimal.os, None);
        assert_eq!(parsed_minimal.arch, None);
        assert_eq!(parsed_minimal.ssh_attach_enabled, None);
    }

    #[test]
    fn filters_effort_max_when_disabled() {
        let efforts = vec![
            "low".to_string(),
            "medium".to_string(),
            "high".to_string(),
            "max".to_string(),
        ];
        assert_eq!(
            filter_af_efforts(efforts.clone(), false),
            vec!["low", "medium", "high"]
        );
        assert_eq!(
            filter_af_efforts(efforts, true),
            vec!["low", "medium", "high", "max"]
        );
    }

    #[test]
    fn session_af_run_uses_canonical_camel_case_af_run_and_roundtrips() {
        let dual: Session = serde_json::from_value(json!({
            "id": "sess-trusted-dual",
            "projectId": "proj-1",
            "role": "agent",
            "status": "running",
            "afRun": "run-trusted-1",
            "af_run": "run-trusted-1"
        }))
        .expect("trusted dual-field session");
        assert_eq!(dual.af_run.as_deref(), Some("run-trusted-1"));

        let camel_only: Session = serde_json::from_value(json!({
            "id": "sess-trusted-camel",
            "projectId": "proj-1",
            "role": "agent",
            "status": "running",
            "afRun": "run-trusted-2"
        }))
        .expect("trusted camelCase session");
        assert_eq!(camel_only.af_run.as_deref(), Some("run-trusted-2"));

        let conflicting: Session = serde_json::from_value(json!({
            "id": "sess-trusted-conflict",
            "projectId": "proj-1",
            "role": "agent",
            "status": "running",
            "afRun": "run-db-trusted",
            "af_run": "run-forged-snake",
            "startMeta": {
                "afRun": "run-forged-meta",
                "af_run": "run-forged-meta",
                "meta": {
                    "afRun": "run-forged-nested",
                    "af_run": "run-forged-nested"
                }
            }
        }))
        .expect("trusted afRun takes precedence over forged fields");
        assert_eq!(conflicting.af_run.as_deref(), Some("run-db-trusted"));

        let serialized = serde_json::to_value(&dual).expect("serialize session");
        assert_eq!(serialized.get("afRun"), Some(&json!("run-trusted-1")));
        assert_eq!(serialized.get("af_run"), None);
        let roundtrip: Session = serde_json::from_value(serialized).expect("roundtrip session");
        assert_eq!(roundtrip, dual);
    }

    #[test]
    fn session_af_run_rejects_forged_snake_and_metadata_fallbacks() {
        let untrusted_null: Session = serde_json::from_value(json!({
            "id": "sess-forged-null",
            "projectId": "proj-1",
            "role": "agent",
            "status": "running",
            "afRun": null,
            "af_run": "run-forged-compat",
            "startMeta": {
                "afRun": "run-forged-start-meta",
                "af_run": "run-forged-start-meta",
                "meta": {
                    "afRun": "run-forged-nested",
                    "af_run": "run-forged-nested"
                }
            }
        }))
        .expect("untrusted session with null afRun");
        assert_eq!(untrusted_null.af_run, None);

        let forged_omitted: Session = serde_json::from_value(json!({
            "id": "sess-forged-omitted",
            "projectId": "proj-1",
            "role": "agent",
            "status": "running",
            "af_run": "run-forged-snake",
            "startMeta": {
                "afRun": "run-forged-camel-meta",
                "af_run": "run-forged-snake-meta"
            },
            "start_meta": {
                "af_run": "run-forged-start-meta-snake",
                "meta": {
                    "afRun": "run-forged-nested-camel",
                    "af_run": "run-forged-nested-snake"
                }
            },
            "meta": {
                "afRun": "run-forged-meta",
                "af_run": "run-forged-meta"
            },
            "metadata": {
                "afRun": "run-forged-metadata",
                "af_run": "run-forged-metadata"
            }
        }))
        .expect("forged session without afRun");
        assert_eq!(forged_omitted.af_run, None);
    }

    #[test]
    fn session_without_af_run_decodes_cleanly_for_unrelated_roles() {
        for (role, payload) in [
            (
                "pm",
                json!({
                    "id": "sess-pm",
                    "projectId": "proj-1",
                    "role": "pm",
                    "status": "idle"
                }),
            ),
            (
                "qa",
                json!({
                    "id": "sess-qa",
                    "projectId": "proj-1",
                    "role": "qa",
                    "status": "running",
                    "afRun": null
                }),
            ),
            (
                "user",
                json!({
                    "id": "sess-user",
                    "projectId": "proj-1",
                    "role": "user",
                    "status": "completed",
                    "afRun": null,
                    "af_run": "run-forged-unrelated"
                }),
            ),
        ] {
            let session: Session = serde_json::from_value(payload).expect("unrelated role");
            assert_eq!(session.role, role);
            assert_eq!(session.af_run, None);
        }
    }

    #[test]
    fn completion_check_item_decodes_passed_failed_not_run_and_tolerates_extra_fields() {
        let passed = CompletionCheckItem::from_value(&json!({
            "id": "cc-1",
            "kind": "completion_check",
            "chainId": "cc-1",
            "sessionId": "s-1",
            "projectId": "p-1",
            "originTurnId": "t-1",
            "state": "reported",
            "status": "passed",
            "reason": null,
            "stoppedBy": null,
            "stopDetail": null,
            "returnedCount": 0,
            "maxReturns": 3,
            "failures": [],
            "autoTurnIds": [],
            "updatedAt": "2026-12-27T05:00:00Z",
            "futureField": { "nested": true }
        }))
        .expect("passed item");
        assert_eq!(passed.tone(), CompletionCheckTone::Passed);
        assert_eq!(passed.chain_id, "cc-1");
        assert!(passed.failures.is_empty());

        let failed = CompletionCheckItem::from_value(&json!({
            "kind": "completion_check",
            "chainId": "cc-2",
            "state": "reported",
            "status": "failed",
            "reason": "limit_reached",
            "returnedCount": 3,
            "maxReturns": 3,
            "failures": [
                { "index": 0, "command": "cargo test", "exitCode": 101, "timedOut": false, "logTailBytes": 420 },
                {},
                7
            ],
            "autoTurnIds": ["t-2", " ", "t-3"],
            "extra": "ignored"
        }))
        .expect("failed item");
        assert_eq!(failed.tone(), CompletionCheckTone::Failed);
        assert_eq!(failed.failures.len(), 1);
        assert_eq!(failed.failures[0].command, "cargo test");
        assert_eq!(failed.failures[0].exit_code, Some(101));
        assert_eq!(failed.auto_turn_ids, vec!["t-2", "t-3"]);

        let not_run = CompletionCheckItem::from_value(&json!({
            "kind": "completion_check",
            "chainId": "cc-3",
            "state": "reported",
            "status": "not_run",
            "reason": "approval_required",
            "autoTurnIds": null
        }))
        .expect("not_run item");
        assert_eq!(not_run.tone(), CompletionCheckTone::NotRun);
        assert_eq!(not_run.reason.as_deref(), Some("approval_required"));
        assert!(not_run.auto_turn_ids.is_empty());

        for unknown in [
            json!({ "kind": "completion_check", "chainId": "cc-u1", "state": "future_state" }),
            json!({ "kind": "completion_check", "chainId": "cc-u2", "state": "reported", "status": "future_status" }),
            json!({ "kind": "completion_check", "chainId": "cc-u3", "state": "reported", "status": "passed", "reason": "future_reason" }),
            json!({ "kind": "completion_check", "chainId": "cc-u4", "state": "reported", "status": "failed", "reason": "stopped", "stoppedBy": "future_stop" }),
            json!({ "kind": "completion_check", "chainId": "cc-u5", "state": "check_running", "status": "future_status" }),
            json!({ "kind": "completion_check", "chainId": "cc-u6", "state": "check_pending", "status": "future_status" }),
            json!({ "kind": "completion_check", "chainId": "cc-u7", "state": "retry_queued", "status": "future_status" }),
            json!({ "kind": "completion_check", "chainId": "cc-u8", "state": "retry_running", "status": "future_status" }),
        ] {
            let item = CompletionCheckItem::from_value(&unknown).expect("unknown degrades");
            assert_eq!(item.tone(), CompletionCheckTone::NotRun, "{unknown}");
        }

        let active = CompletionCheckItem::from_value(&json!({
            "kind": "completion_check",
            "chainId": "cc-active",
            "state": "check_running",
            "status": null
        }))
        .expect("active item");
        assert_eq!(active.tone(), CompletionCheckTone::Active);

        assert_eq!(
            CompletionCheckItem::from_value(&json!({ "kind": "todo_list", "id": "t-1" })),
            None
        );
        assert_eq!(
            CompletionCheckItem::from_value(&json!({ "kind": "completion_check" })),
            None
        );
    }

    #[test]
    fn projects_modes_capability_and_project_mode_fail_closed() {
        use std::collections::BTreeMap;

        assert!(!is_projects_modes_available(None));

        let mut items = BTreeMap::new();
        items.insert(
            PROJECTS_MODES_CAPABILITY_ID.to_string(),
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::NotBuilt,
            },
        );
        let unavailable = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items,
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        };
        assert!(!is_projects_modes_available(Some(&unavailable)));

        let mut ok_items = BTreeMap::new();
        ok_items.insert(
            PROJECTS_MODES_CAPABILITY_ID.to_string(),
            CapabilityState::Available,
        );
        let available = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: ok_items.clone(),
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        };
        assert!(is_projects_modes_available(Some(&available)));

        let wrong_schema = Capabilities {
            schema: CAPABILITIES_SCHEMA + 1,
            items: ok_items,
            os: None,
            arch: None,
            ssh_attach_enabled: None,
        };
        assert!(!is_projects_modes_available(Some(&wrong_schema)));

        let missing_mode: Project = serde_json::from_value(json!({
            "id": "p-legacy",
            "name": "Legacy",
            "path": "/tmp/legacy",
            "isGitRepo": false
        }))
        .expect("legacy project");
        assert!(!missing_mode.is_general_mode());
        assert_eq!(missing_mode.known_project_mode(), None);
        assert!(missing_mode.code_scope_globs.is_empty());

        let general: Project = serde_json::from_value(json!({
            "id": "p-gen",
            "name": "Notes",
            "path": "/tmp/notes",
            "isGitRepo": false,
            "projectMode": "general",
            "codeScopeGlobs": null
        }))
        .expect("general project");
        assert!(general.is_general_mode());
        assert_eq!(general.known_project_mode(), Some("general"));
        assert!(general.code_scope_globs.is_empty());

        let mixed: Project = serde_json::from_value(json!({
            "id": "p-mix",
            "name": "Mixed",
            "path": "/tmp/mixed",
            "isGitRepo": true,
            "projectMode": "mixed",
            "codeScopeGlobs": ["src/**"]
        }))
        .expect("mixed project");
        assert!(!mixed.is_general_mode());
        assert_eq!(mixed.known_project_mode(), Some("mixed"));
        assert_eq!(mixed.code_scope_globs, vec!["src/**".to_string()]);

        let unknown: Project = serde_json::from_value(json!({
            "id": "p-unk",
            "name": "Unknown",
            "path": "/tmp/unk",
            "projectMode": "research"
        }))
        .expect("unknown project");
        assert_eq!(unknown.project_mode, None);
        assert_eq!(unknown.known_project_mode(), None);
        assert!(!unknown.is_general_mode());

        let non_string: Project = serde_json::from_value(json!({
            "id": "p-num",
            "name": "Num",
            "path": "/tmp/num",
            "projectMode": 123
        }))
        .expect("non-string project");
        assert_eq!(non_string.project_mode, None);
    }

    #[test]
    fn session_and_requests_round_trip_service_tier() {
        let sess: Session = serde_json::from_value(json!({
            "id": "s-fast",
            "status": "idle",
            "serviceTier": "fast"
        }))
        .expect("session");
        assert_eq!(sess.service_tier.as_deref(), Some("fast"));

        let start = crate::sessions::StartSessionRequest {
            service_tier: Some("ultrafast".to_string()),
            ..Default::default()
        };
        let start_wire = serde_json::to_value(&start).expect("start wire");
        assert_eq!(start_wire["serviceTier"], "ultrafast");

        let patch = crate::sessions::UpdateSessionRequest {
            service_tier: Some(None),
            ..Default::default()
        };
        let patch_wire = serde_json::to_value(&patch).expect("patch wire");
        assert_eq!(patch_wire["serviceTier"], serde_json::Value::Null);

        let send_sel = crate::sessions::SendMessageModelSelection {
            provider: Some("acme".to_string()),
            model: "m1".to_string(),
            effort: None,
            service_tier: Some(Some("fast".to_string())),
            account_id: "host:acme".to_string(),
        };
        let send_wire = serde_json::to_value(&send_sel).expect("send wire");
        assert_eq!(send_wire["serviceTier"], "fast");

        let clear_sel = crate::sessions::SendMessageModelSelection {
            service_tier: Some(None),
            ..send_sel.clone()
        };
        let clear_wire = serde_json::to_value(&clear_sel).expect("clear wire");
        assert_eq!(
            clear_wire.get("serviceTier"),
            Some(&serde_json::Value::Null)
        );

        let omit_sel = crate::sessions::SendMessageModelSelection {
            service_tier: None,
            ..send_sel
        };
        let omit_wire = serde_json::to_value(&omit_sel).expect("omit wire");
        assert!(omit_wire.get("serviceTier").is_none());

        let provider_canonical: ProviderInfo = serde_json::from_value(json!({
            "id": "acme",
            "displayName": "Acme",
            "models": [],
            "droppedModels": {
                "count": 2,
                "reasons": ["unsupported"],
                "items": [{ "id": "m-bad", "reason": "malformed" }]
            }
        }))
        .expect("canonical droppedModels");
        let summary = provider_canonical.dropped_models_summary();
        assert_eq!(summary.count, 2);
        assert_eq!(
            summary.reasons,
            vec!["unsupported".to_string(), "malformed".to_string()]
        );

        let provider_non_canonical: ProviderInfo = serde_json::from_value(json!({
            "id": "acme",
            "displayName": "Acme",
            "models": [],
            "omittedModels": { "count": 3, "reasons": ["alias"] }
        }))
        .expect("non-canonical alias ignored");
        assert!(provider_non_canonical.dropped_models_summary().is_empty());

        let provider_malformed: ProviderInfo = serde_json::from_value(json!({
            "id": "acme",
            "displayName": "Acme",
            "models": [],
            "droppedModels": "not-an-object"
        }))
        .expect("malformed droppedModels falls back to none");
        assert!(provider_malformed.dropped_models_summary().is_empty());
    }
}
