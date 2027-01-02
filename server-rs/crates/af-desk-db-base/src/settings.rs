use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use af_protocol::policy::AutonomyLevel;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use af_desk_db_core::DbError;

use af_protocol::providers::ProviderId;
pub use af_protocol::providers::{
    ACCOUNT_FAILOVER_PROVIDERS, CLI_AUTO_UPDATE_PROVIDERS, KNOWN_PROVIDER_IDS, TRANSIT_PROVIDER_IDS,
};
pub use af_protocol::settings::{
    AF_ATTACH_DEFAULT_BACKOFF_MS, AF_ATTACH_DEFAULT_FAST_EXIT_THRESHOLD_MS,
    AF_ATTACH_DEFAULT_MAX_FAST_EXITS, AF_ATTACH_DEFAULT_MAX_STALLED_TURNS,
    AF_ATTACH_MAX_STALLED_TURNS_LIMIT, AF_ATTACH_SAFE_INTEGER_MAX,
    AfAttachBackoffSettings as AfAttachSettingsData, AfProgressSettings as AfProgressSettingsData,
    RESPONSE_STYLE_DEFAULT_PRESET,
    RESPONSE_STYLE_MAX_CUSTOM_CHARS as RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS,
    RESPONSE_STYLE_PRESETS,
};

pub const ACCOUNT_FAILOVER_MAX_BACKUPS: usize = 16;
pub const ACCOUNT_FAILOVER_MAX_FALLBACK_MODELS: usize = 8;
pub const ACCOUNT_FAILOVER_MAX_MODEL_ID_LEN: usize = af_protocol::policy::MAX_MODEL_ID_LEN;
pub const ACCOUNT_FAILOVER_MIN_PROACTIVE_PCT: u8 = 1;
pub const ACCOUNT_FAILOVER_MAX_PROACTIVE_PCT: u8 = 50;
pub const PROVIDER_ALLOWLIST_MAX_ENTRIES: usize = 2048;
pub const CLI_DEFAULT_MODEL_TOKEN: &str = "default";
pub const NOTIFICATION_CATEGORY_TURN_COMPLETED: &str = "turn_completed";
pub const NOTIFICATION_TURN_COMPLETED_INSTALL_ORIGIN_KEY: &str =
    "notifications_turn_completed_install_origin_v1";
pub const NOTIFICATION_INSTALL_ORIGIN_NEW: &str = "new_install";
pub const NOTIFICATION_INSTALL_ORIGIN_LEGACY: &str = "legacy_install";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationInstallOrigin {
    VerifiedNewInstall,
    ExistingOrUnknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultProviderKind {
    Session,
    Bot,
    Automation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DefaultProviderSource {
    SettingsDefault { fallback: &'static str },
    Fixed(&'static str),
}

const fn default_provider_source(kind: DefaultProviderKind) -> DefaultProviderSource {
    match kind {
        DefaultProviderKind::Session => DefaultProviderSource::SettingsDefault {
            fallback: af_protocol::providers::DEFAULT_SESSION_PROVIDER_ID,
        },
        DefaultProviderKind::Bot => {
            DefaultProviderSource::Fixed(af_protocol::providers::DEFAULT_BOT_PROVIDER_ID)
        }
        DefaultProviderKind::Automation => {
            DefaultProviderSource::Fixed(af_protocol::providers::DEFAULT_AUTOMATION_PROVIDER_ID)
        }
    }
}

pub fn resolve_default_provider_for_kind(kind: DefaultProviderKind, settings: &Value) -> String {
    match default_provider_source(kind) {
        DefaultProviderSource::SettingsDefault { fallback } => {
            read_settings_default_provider(settings).unwrap_or_else(|| fallback.to_string())
        }
        DefaultProviderSource::Fixed(id) => id.to_string(),
    }
}

fn read_settings_default_provider(settings: &Value) -> Option<String> {
    settings
        .get("providers")
        .and_then(|p| p.get("default"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        .map(|s| normalize_provider_id(&s.to_ascii_lowercase()).to_string())
        .filter(|s| is_known_provider_id(s))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAllowlistEntry {
    pub provider: String,
    pub model: String,
    pub account: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderAllowlistTruncation {
    pub provider: String,
    pub kept: usize,
    pub dropped: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderPolicySeed {
    pub settings: Value,
    pub truncated: Vec<ProviderAllowlistTruncation>,
}

pub fn fair_share_provider_allowlist(
    groups: Vec<(String, Vec<ProviderAllowlistEntry>)>,
    cap: usize,
) -> (
    Vec<ProviderAllowlistEntry>,
    Vec<ProviderAllowlistTruncation>,
) {
    let mut quotas = vec![0usize; groups.len()];
    let mut remaining = cap;
    loop {
        let open: Vec<usize> = (0..groups.len())
            .filter(|&i| quotas[i] < groups[i].1.len())
            .collect();
        if open.is_empty() || remaining == 0 {
            break;
        }
        let share = (remaining / open.len()).max(1);
        for i in open {
            if remaining == 0 {
                break;
            }
            let take = share.min(groups[i].1.len() - quotas[i]).min(remaining);
            quotas[i] += take;
            remaining -= take;
        }
    }
    let mut kept_entries = Vec::new();
    let mut truncated = Vec::new();
    for ((provider, entries), quota) in groups.into_iter().zip(quotas) {
        if quota < entries.len() {
            truncated.push(ProviderAllowlistTruncation {
                provider,
                kept: quota,
                dropped: entries.len() - quota,
            });
        }
        kept_entries.extend(keep_default_combinations_first(entries, quota));
    }
    (kept_entries, truncated)
}

fn keep_default_combinations_first(
    entries: Vec<ProviderAllowlistEntry>,
    quota: usize,
) -> Vec<ProviderAllowlistEntry> {
    if quota >= entries.len() {
        return entries;
    }
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_key(|&i| {
        (
            entries[i].model != CLI_DEFAULT_MODEL_TOKEN,
            entries[i].account != "default",
        )
    });
    let mut keep = vec![false; entries.len()];
    for &i in order.iter().take(quota) {
        keep[i] = true;
    }
    entries
        .into_iter()
        .zip(keep)
        .filter_map(|(entry, kept)| kept.then_some(entry))
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountFailoverPolicy {
    pub auto_switch_on_limit: bool,
    pub backup_account_ids: Vec<String>,
    #[serde(default)]
    pub auto_downgrade_model_on_limit: bool,
    #[serde(default)]
    pub fallback_models: Vec<String>,
    #[serde(default)]
    pub owner_auto_rotate: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proactive_switch_remaining_pct: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct AccountFailoverSettingsData {
    pub policies: BTreeMap<String, ProviderAccountFailoverPolicy>,
}

impl<'de> Deserialize<'de> for AccountFailoverSettingsData {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct FailoverMapVisitor;

        impl<'de> serde::de::Visitor<'de> for FailoverMapVisitor {
            type Value = AccountFailoverSettingsData;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a map of provider ids to account failover policies")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut policies = BTreeMap::new();
                while let Some((raw_key, policy)) =
                    map.next_entry::<String, ProviderAccountFailoverPolicy>()?
                {
                    let canonical = af_protocol::policy::normalize_provider_key(&raw_key);
                    if policies.contains_key(&canonical) {
                        return Err(serde::de::Error::custom(format!(
                            "duplicate account failover policy for provider '{canonical}' (key '{raw_key}')"
                        )));
                    }
                    policies.insert(canonical, policy);
                }
                Ok(AccountFailoverSettingsData { policies })
            }
        }

        deserializer.deserialize_map(FailoverMapVisitor)
    }
}

impl Default for AccountFailoverSettingsData {
    fn default() -> Self {
        let policies = ACCOUNT_FAILOVER_PROVIDERS
            .iter()
            .map(|&provider| {
                (
                    provider.to_string(),
                    ProviderAccountFailoverPolicy::default(),
                )
            })
            .collect();
        Self { policies }
    }
}

impl AccountFailoverSettingsData {
    pub fn with_policy(provider: &str, policy: ProviderAccountFailoverPolicy) -> Self {
        let mut settings = Self::default();
        settings.policies.insert(
            af_protocol::policy::normalize_provider_key(provider),
            policy,
        );
        settings
    }

    pub fn policy_for(&self, provider: &str) -> Option<&ProviderAccountFailoverPolicy> {
        let canonical = af_protocol::policy::normalize_provider_key(provider);
        self.policies.get(&canonical)
    }

    pub fn is_auto_switch_enabled(&self, provider: &str) -> bool {
        self.policy_for(provider)
            .is_some_and(|policy| policy.auto_switch_on_limit)
    }

    pub fn is_owner_auto_rotate_enabled(&self, provider: &str) -> bool {
        self.policy_for(provider)
            .is_some_and(|policy| policy.owner_auto_rotate)
    }

    pub fn proactive_switch_remaining_pct(&self, provider: &str) -> Option<u8> {
        self.policy_for(provider)
            .and_then(|policy| policy.proactive_switch_remaining_pct)
            .filter(|pct| {
                (ACCOUNT_FAILOVER_MIN_PROACTIVE_PCT..=ACCOUNT_FAILOVER_MAX_PROACTIVE_PCT)
                    .contains(pct)
            })
    }

    pub fn is_auto_downgrade_model_enabled(&self) -> bool {
        false
    }
}

pub fn is_valid_account_failover_provider_key(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > 64 || raw != raw.trim() {
        return false;
    }
    let bytes = raw.as_bytes();
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
    {
        return false;
    }
    af_protocol::policy::normalize_provider_key(raw) == raw
}

pub fn patch_touches_owner_account_failover_opt_in(
    patch: &Value,
    persisted: Option<&Value>,
) -> bool {
    let Some(section) = patch
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("accountFailover"))
    else {
        return false;
    };
    let Some(map) = section.as_object() else {
        return false;
    };
    let persisted_section = persisted
        .and_then(|root| root.get("providers"))
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("accountFailover"))
        .and_then(Value::as_object);
    for (provider, entry) in map {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        if obj.contains_key("ownerAutoRotate") || obj.contains_key("proactiveSwitchRemainingPct") {
            return true;
        }
        if obj.contains_key("backupAccountIds") {
            let persisted_opt_in = persisted_section
                .and_then(|pmap| pmap.get(provider))
                .and_then(Value::as_object)
                .and_then(|pobj| pobj.get("ownerAutoRotate"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if persisted_opt_in {
                return true;
            }
            if persisted.is_none()
                && obj
                    .get("backupAccountIds")
                    .and_then(Value::as_array)
                    .is_none_or(|arr| !arr.is_empty())
            {
                return true;
            }
        }
    }
    false
}

pub fn is_valid_fallback_model_id(raw: &str) -> bool {
    af_protocol::policy::is_valid_model_id(raw)
}

fn dedup_trimmed_fallback_models(values: &[Value]) -> Vec<String> {
    let mut out = Vec::with_capacity(values.len().min(ACCOUNT_FAILOVER_MAX_FALLBACK_MODELS));
    for model in values
        .iter()
        .filter_map(|v| v.as_str().map(str::trim))
        .filter(|s| is_valid_fallback_model_id(s))
    {
        if !out.iter().any(|existing| existing == model) {
            out.push(model.to_string());
            if out.len() >= ACCOUNT_FAILOVER_MAX_FALLBACK_MODELS {
                break;
            }
        }
    }
    out
}

fn dedup_trimmed_backup_ids(values: &[Value]) -> Vec<String> {
    let mut out = Vec::with_capacity(values.len().min(ACCOUNT_FAILOVER_MAX_BACKUPS));
    for id in values
        .iter()
        .filter_map(|v| v.as_str().map(str::trim))
        .filter(|s| !s.is_empty())
    {
        if !out.iter().any(|existing| existing == id) {
            out.push(id.to_string());
            if out.len() >= ACCOUNT_FAILOVER_MAX_BACKUPS {
                break;
            }
        }
    }
    out
}

fn read_single_provider_account_failover_raw(
    section: Option<&Map<String, Value>>,
    provider: &str,
) -> ProviderAccountFailoverPolicy {
    let entry = section
        .and_then(|map| map.get(provider))
        .and_then(Value::as_object);
    ProviderAccountFailoverPolicy {
        auto_switch_on_limit: entry
            .and_then(|obj| obj.get("autoSwitchOnLimit"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        backup_account_ids: entry
            .and_then(|obj| obj.get("backupAccountIds"))
            .and_then(Value::as_array)
            .map(|arr| dedup_trimmed_backup_ids(arr))
            .unwrap_or_default(),
        auto_downgrade_model_on_limit: entry
            .and_then(|obj| obj.get("autoDowngradeModelOnLimit"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        fallback_models: entry
            .and_then(|obj| obj.get("fallbackModels"))
            .and_then(Value::as_array)
            .map(|arr| dedup_trimmed_fallback_models(arr))
            .unwrap_or_default(),
        owner_auto_rotate: entry
            .and_then(|obj| obj.get("ownerAutoRotate"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        proactive_switch_remaining_pct: entry
            .and_then(|obj| obj.get("proactiveSwitchRemainingPct"))
            .and_then(Value::as_u64)
            .and_then(|v| u8::try_from(v).ok())
            .filter(|pct| {
                (ACCOUNT_FAILOVER_MIN_PROACTIVE_PCT..=ACCOUNT_FAILOVER_MAX_PROACTIVE_PCT)
                    .contains(pct)
            }),
    }
}

fn read_single_provider_account_failover(
    section: Option<&Map<String, Value>>,
    provider: &str,
) -> ProviderAccountFailoverPolicy {
    let mut policy = read_single_provider_account_failover_raw(section, provider);
    policy.auto_switch_on_limit = false;
    policy.auto_downgrade_model_on_limit = false;
    if !policy.owner_auto_rotate {
        policy.backup_account_ids.clear();
    }
    policy
}

pub fn read_mobile_allow_conversation_account_switch(settings: &Value) -> bool {
    settings
        .get("mobile")
        .and_then(Value::as_object)
        .and_then(|mobile| mobile.get("allowConversationAccountSwitch"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub fn read_mobile_allow_conversation_account_switch_from_dir(data_dir: &Path) -> bool {
    read_mobile_allow_conversation_account_switch(&read_settings_json(data_dir))
}

pub fn read_mobile_allow_account_management(settings: &Value) -> bool {
    settings
        .get("mobile")
        .and_then(Value::as_object)
        .and_then(|mobile| mobile.get("allowAccountManagement"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub fn read_mobile_allow_account_management_from_dir(data_dir: &Path) -> bool {
    read_mobile_allow_account_management(&read_settings_json(data_dir))
}

pub fn read_mobile_allow_secret_requests(settings: &Value) -> bool {
    settings
        .get("mobile")
        .and_then(Value::as_object)
        .and_then(|mobile| mobile.get("allowSecretRequests"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub fn read_mobile_allow_secret_requests_from_dir(data_dir: &Path) -> bool {
    read_mobile_allow_secret_requests(&read_settings_json(data_dir))
}

pub(crate) fn validate_mobile_settings_patch(patch: &Value) -> Result<(), DbError> {
    let Some(mobile) = patch.get("mobile") else {
        return Ok(());
    };
    let obj = mobile
        .as_object()
        .ok_or_else(|| invalid_settings_patch("mobile must be a JSON object"))?;
    if let Some(k) = obj.keys().find(|k| {
        !matches!(
            k.as_str(),
            "allowConversationAccountSwitch" | "allowAccountManagement" | "allowSecretRequests"
        )
    }) {
        return Err(invalid_settings_patch(format!(
            "Unknown mobile setting field '{k}'"
        )));
    }
    if obj
        .get("allowConversationAccountSwitch")
        .is_some_and(|v| !v.is_boolean())
    {
        return Err(invalid_settings_patch(
            "mobile.allowConversationAccountSwitch must be a boolean",
        ));
    }
    if obj
        .get("allowAccountManagement")
        .is_some_and(|v| !v.is_boolean())
    {
        return Err(invalid_settings_patch(
            "mobile.allowAccountManagement must be a boolean",
        ));
    }
    if obj
        .get("allowSecretRequests")
        .is_some_and(|v| !v.is_boolean())
    {
        return Err(invalid_settings_patch(
            "mobile.allowSecretRequests must be a boolean",
        ));
    }
    Ok(())
}

pub fn read_account_failover_settings(settings: &Value) -> AccountFailoverSettingsData {
    let section = settings
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("accountFailover"))
        .and_then(Value::as_object);
    let mut policies: BTreeMap<String, ProviderAccountFailoverPolicy> = ACCOUNT_FAILOVER_PROVIDERS
        .iter()
        .map(|&provider| {
            (
                provider.to_string(),
                read_single_provider_account_failover(section, provider),
            )
        })
        .collect();
    if let Some(map) = section {
        for raw_key in map.keys() {
            if !is_valid_account_failover_provider_key(raw_key) {
                continue;
            }
            policies.insert(
                raw_key.clone(),
                read_single_provider_account_failover(section, raw_key),
            );
        }
    }
    AccountFailoverSettingsData { policies }
}

pub fn read_account_failover_settings_from_dir(data_dir: &Path) -> AccountFailoverSettingsData {
    read_account_failover_settings(&read_settings_json(data_dir))
}

pub fn normalize_account_failover_in_place(settings: &mut Value) {
    let normalized = read_account_failover_settings(settings);
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    if !root.get("providers").is_some_and(Value::is_object) {
        root.insert("providers".to_string(), json!({}));
    }
    if let Some(providers) = root.get_mut("providers").and_then(Value::as_object_mut) {
        if providers.contains_key("autoSwitchOnLimit") {
            providers.insert("autoSwitchOnLimit".to_string(), Value::Bool(false));
        }
        if let Ok(val) = serde_json::to_value(&normalized) {
            providers.insert("accountFailover".to_string(), val);
        }
    }
}

pub fn read_provider_allowlist(settings: &Value) -> Option<Vec<ProviderAllowlistEntry>> {
    let raw = settings
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("allowlist"))?;
    let arr = raw.as_array()?;
    let mut out = Vec::with_capacity(arr.len().min(PROVIDER_ALLOWLIST_MAX_ENTRIES));
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(provider_raw) = obj.get("provider").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        let Some(model) = obj
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|m| is_valid_fallback_model_id(m))
        else {
            continue;
        };
        let entry = if af_desk_db_core::direct_api_fixed_host(provider_raw).is_some() {
            if model.eq_ignore_ascii_case(CLI_DEFAULT_MODEL_TOKEN) {
                continue;
            }
            let Some(account) = obj
                .get("account")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
            else {
                continue;
            };
            ProviderAllowlistEntry {
                provider: provider_raw.to_string(),
                model: model.to_string(),
                account: account.to_string(),
            }
        } else {
            let lower_provider = provider_raw.to_ascii_lowercase();
            let provider = normalize_provider_id(&lower_provider);
            if !is_known_provider_id(provider) {
                continue;
            }
            let account = obj
                .get("account")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("default");
            ProviderAllowlistEntry {
                provider: provider.to_string(),
                model: model.to_string(),
                account: account.to_string(),
            }
        };
        if !out.contains(&entry) {
            out.push(entry);
            if out.len() >= PROVIDER_ALLOWLIST_MAX_ENTRIES {
                break;
            }
        }
    }
    Some(out)
}

pub fn read_provider_default_models(settings: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(map) = settings
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("defaultModels"))
        .and_then(Value::as_object)
    else {
        return out;
    };
    for (raw_provider, val) in map {
        let lower = raw_provider.trim().to_ascii_lowercase();
        let provider = normalize_provider_id(&lower);
        if !is_known_provider_id(provider) {
            continue;
        }
        if let Some(model) = val
            .as_str()
            .map(str::trim)
            .filter(|m| is_valid_fallback_model_id(m))
        {
            out.insert(provider.to_string(), model.to_string());
        }
    }
    out
}

pub fn read_provider_default_model(settings: &Value, provider: &str) -> Option<String> {
    let lower = provider.trim().to_ascii_lowercase();
    let canonical = normalize_provider_id(&lower);
    read_provider_default_models(settings).remove(canonical)
}

pub fn read_provider_cli_auto_update_map(settings: &Value) -> BTreeMap<String, bool> {
    let mut out = BTreeMap::new();
    for provider in CLI_AUTO_UPDATE_PROVIDERS {
        out.insert((*provider).to_string(), false);
    }
    let Some(map) = settings
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("cliAutoUpdate"))
        .and_then(Value::as_object)
    else {
        return out;
    };
    for (raw_provider, entry) in map {
        let lower = raw_provider.trim().to_ascii_lowercase();
        let canonical = normalize_provider_id(&lower);
        if !CLI_AUTO_UPDATE_PROVIDERS.contains(&canonical) {
            continue;
        }
        let enabled = entry
            .as_object()
            .and_then(|obj| obj.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        out.insert(canonical.to_string(), enabled);
    }
    out
}

pub fn read_provider_cli_auto_update_enabled(settings: &Value, provider: &str) -> bool {
    let lower = provider.trim().to_ascii_lowercase();
    let canonical = normalize_provider_id(&lower);
    if !CLI_AUTO_UPDATE_PROVIDERS.contains(&canonical) {
        return false;
    }
    read_provider_cli_auto_update_map(settings)
        .get(canonical)
        .copied()
        .unwrap_or(false)
}

fn invalid_cli_auto_update(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: "invalid_settings_patch",
        message: message.into(),
    }
}

pub(crate) const LSP_OPT_IN_BOOL_KEYS: &[&str] = &["enabled", "bridgeEnabled", "directDownload"];
pub(crate) const SESSIONS_BOOL_KEYS: &[&str] = &[
    "autoRetry",
    "prFeedback",
    "conversationQuote",
    "approvedRecall",
    "pmWorkTasks",
    "continueAfterRestart",
];
pub const DEFAULT_TEAM_TURN_LIMIT: usize = 4;
const TEAM_TURN_LIMITS: std::ops::RangeInclusive<u64> = 1..=8;
pub(crate) const BOTS_OPT_IN_BOOL_KEYS: &[&str] = &["memoryRestoreReview"];
pub(crate) const PROVIDERS_OPT_IN_BOOL_KEYS: &[&str] =
    &["multiAccountLogin", "claudeForceLivePreflight"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsWriter {
    Other,
    OwnerApproval,
    LocalOwner,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OptInSettingsPatchTouch {
    pub(crate) lsp_section_invalid: bool,
    pub(crate) lsp_enabled: bool,
    pub(crate) lsp_bridge_enabled: bool,
    pub(crate) lsp_direct_download: bool,
    pub(crate) sessions_section_invalid: bool,
    pub(crate) sessions_conversation_quote: bool,
    pub(crate) sessions_approved_recall: bool,
    pub(crate) sessions_pm_work_tasks: bool,
    pub(crate) sessions_continue_after_restart: bool,
    pub(crate) sessions_team_turn_limit: bool,
    pub(crate) sessions_limit_resume_auto_resume: bool,
    pub(crate) project_skill_approvals: bool,
    pub(crate) bots_section_invalid: bool,
    pub(crate) bots_memory_restore_review: bool,
    pub(crate) providers_section_invalid: bool,
    pub(crate) providers_multi_account_login: bool,
    pub(crate) providers_agy_read_only_sandbox: bool,
    pub(crate) providers_claude_force_live_preflight: bool,
}

impl OptInSettingsPatchTouch {
    pub fn touches_local_owner_only(self) -> bool {
        self.lsp_section_invalid
            || self.lsp_enabled
            || self.lsp_bridge_enabled
            || self.lsp_direct_download
            || self.bots_section_invalid
            || self.bots_memory_restore_review
    }

    pub fn touches_owner_approval(self) -> bool {
        self.sessions_section_invalid
            || self.sessions_conversation_quote
            || self.sessions_approved_recall
            || self.sessions_pm_work_tasks
            || self.sessions_continue_after_restart
            || self.sessions_team_turn_limit
            || self.sessions_limit_resume_auto_resume
            || self.project_skill_approvals
            || self.providers_section_invalid
            || self.providers_multi_account_login
            || self.providers_agy_read_only_sandbox
            || self.providers_claude_force_live_preflight
    }
}

pub const PROJECT_APPROVED_SKILLS_KEY: &str = "approvedSkills";
pub const PROJECT_APPROVED_SKILLS_VERSION_KEY: &str = "approvedSkillsVersion";
pub const PROJECT_APPROVED_SKILLS_PINS_KEY: &str = "approvedSkillsPins";
pub const SKILL_SOURCE_CHOICES_KEY: &str = "skillSourceChoices";
pub const MAX_SKILL_SOURCE_CHOICES: usize = 64;
pub const PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE: &str =
    "project_skill_approval_version_conflict";

fn is_valid_skill_source_choice_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && !slug.contains("..")
        && slug
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

pub fn touches_skill_source_choices(patch: &Value) -> bool {
    if patch.get(SKILL_SOURCE_CHOICES_KEY).is_some() {
        return true;
    }
    patch
        .get("projects")
        .and_then(Value::as_object)
        .is_some_and(|map| {
            map.values()
                .any(|entry| entry.get(SKILL_SOURCE_CHOICES_KEY).is_some())
        })
}

fn is_mandatory_product_skill_slug(slug: &str) -> bool {
    slug.eq_ignore_ascii_case(af_skill_bundle::auto_resolve::MANDATORY_CODING_PRINCIPLES_SKILL_ID)
}

pub fn read_global_skill_source_choices(
    settings: &Value,
) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let Some(map) = settings
        .get(SKILL_SOURCE_CHOICES_KEY)
        .and_then(Value::as_object)
    else {
        return out;
    };
    for (slug, val) in map {
        if !is_valid_skill_source_choice_slug(slug) || is_mandatory_product_skill_slug(slug) {
            continue;
        }
        if let Some(choice) = val.as_str()
            && matches!(choice, "product" | "user")
        {
            out.insert(slug.clone(), choice.to_owned());
        }
    }
    out
}

pub fn read_project_skill_source_choices(
    settings: &Value,
    project_id: &str,
) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let Some(map) = read_project_settings_entry(settings, project_id)
        .and_then(|entry| entry.get(SKILL_SOURCE_CHOICES_KEY))
        .and_then(Value::as_object)
    else {
        return out;
    };
    for (slug, val) in map {
        if !is_valid_skill_source_choice_slug(slug) || is_mandatory_product_skill_slug(slug) {
            continue;
        }
        if let Some(choice) = val.as_str()
            && matches!(choice, "product" | "project")
        {
            out.insert(slug.clone(), choice.to_owned());
        }
    }
    out
}

fn validate_skill_source_choices_map(
    path_label: &str,
    value: &Value,
    allowed_override: &str,
) -> Result<(), DbError> {
    if value.is_null() {
        return Ok(());
    }
    let Some(map) = value.as_object() else {
        return Err(invalid_settings_patch(format!(
            "{path_label} must be an object or null"
        )));
    };
    if map.len() > MAX_SKILL_SOURCE_CHOICES {
        return Err(invalid_settings_patch(format!(
            "{path_label} exceeds the {MAX_SKILL_SOURCE_CHOICES}-entry limit"
        )));
    }
    for (slug, entry) in map {
        if !is_valid_skill_source_choice_slug(slug) {
            return Err(invalid_settings_patch(format!(
                "{path_label} contains an invalid skill slug"
            )));
        }
        if entry.is_null() {
            continue;
        }
        let Some(choice) = entry.as_str() else {
            return Err(invalid_settings_patch(format!(
                "{path_label}.{slug} must be 'product', '{allowed_override}', or null"
            )));
        };
        if choice != "product" && choice != allowed_override {
            return Err(invalid_settings_patch(format!(
                "{path_label}.{slug} must be 'product', '{allowed_override}', or null"
            )));
        }
        if is_mandatory_product_skill_slug(slug) && choice != "product" {
            return Err(invalid_settings_patch(format!(
                "{path_label}.{slug} cannot override mandatory internal skill"
            )));
        }
    }
    Ok(())
}

fn validate_skill_source_choices_patch(patch: &Value) -> Result<(), DbError> {
    if let Some(global) = patch.get(SKILL_SOURCE_CHOICES_KEY) {
        validate_skill_source_choices_map(SKILL_SOURCE_CHOICES_KEY, global, "user")?;
    }
    if let Some(projects) = patch.get("projects").and_then(Value::as_object) {
        for (pid, entry) in projects {
            if let Some(choices) = entry.get(SKILL_SOURCE_CHOICES_KEY) {
                let label = format!("projects.{pid}.{SKILL_SOURCE_CHOICES_KEY}");
                validate_skill_source_choices_map(&label, choices, "project")?;
            }
        }
    }
    Ok(())
}

fn is_valid_project_skill_approval_version(value: &Value) -> bool {
    value
        .as_u64()
        .is_some_and(|n| n <= AF_ATTACH_SAFE_INTEGER_MAX)
}

fn has_project_skill_approval_state(entry: &Value) -> bool {
    entry.as_object().is_some_and(|obj| {
        obj.contains_key(PROJECT_APPROVED_SKILLS_KEY)
            || obj.contains_key(PROJECT_APPROVED_SKILLS_VERSION_KEY)
            || obj.contains_key(PROJECT_APPROVED_SKILLS_PINS_KEY)
            || obj.contains_key(SKILL_SOURCE_CHOICES_KEY)
    })
}

pub fn read_project_skill_approval_version(settings: &Value, project_id: &str) -> u64 {
    checked_project_skill_approval_version(settings, project_id).unwrap_or(0)
}

pub fn checked_project_skill_approval_version(settings: &Value, project_id: &str) -> Option<u64> {
    match read_project_settings_entry(settings, project_id)
        .and_then(|entry| entry.get(PROJECT_APPROVED_SKILLS_VERSION_KEY))
    {
        None => Some(0),
        Some(version) => version
            .as_u64()
            .filter(|n| *n <= AF_ATTACH_SAFE_INTEGER_MAX),
    }
}

pub fn touches_project_skill_approvals(patch: &Value) -> bool {
    patch
        .get("projects")
        .and_then(Value::as_object)
        .is_some_and(|map| {
            map.values().any(|entry| {
                entry.get(PROJECT_APPROVED_SKILLS_KEY).is_some()
                    || entry.get(PROJECT_APPROVED_SKILLS_VERSION_KEY).is_some()
                    || entry.get(PROJECT_APPROVED_SKILLS_PINS_KEY).is_some()
            })
        })
}

pub fn touches_project_skill_approval_removal(patch: &Value, persisted: Option<&Value>) -> bool {
    let Some(persisted_projects) = persisted
        .and_then(|root| root.get("projects"))
        .and_then(Value::as_object)
    else {
        return false;
    };
    let Some(patch_projects) = patch.get("projects") else {
        return false;
    };
    if patch_projects.is_null() {
        return persisted_projects
            .values()
            .any(has_project_skill_approval_state);
    }
    patch_projects.as_object().is_some_and(|map| {
        map.iter().any(|(pid, entry)| {
            entry.is_null()
                && persisted_projects
                    .get(pid)
                    .is_some_and(has_project_skill_approval_state)
        })
    })
}

pub fn validate_project_skill_approval_entry_against_base(
    base: &Value,
    pid: &str,
    entry: &Value,
) -> Result<Option<u64>, DbError> {
    let Some(obj) = entry.as_object() else {
        return Ok(None);
    };
    if obj.contains_key(PROJECT_APPROVED_SKILLS_PINS_KEY) {
        return Err(invalid_settings_patch(format!(
            "projects.{pid}.{PROJECT_APPROVED_SKILLS_PINS_KEY} is managed by the server"
        )));
    }
    let list = obj.get(PROJECT_APPROVED_SKILLS_KEY);
    let version = obj.get(PROJECT_APPROVED_SKILLS_VERSION_KEY);
    if list.is_none() && version.is_none() {
        return Ok(None);
    }
    let Some(list) = list else {
        return Err(invalid_settings_patch(format!(
            "projects.{pid}.{PROJECT_APPROVED_SKILLS_VERSION_KEY} is managed by the server"
        )));
    };
    if !list.is_array() {
        return Err(invalid_settings_patch(format!(
            "projects.{pid}.{PROJECT_APPROVED_SKILLS_KEY} must be an array"
        )));
    }
    let Some(version) = version else {
        return Err(DbError::Conflict {
            code: PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
            message: format!(
                "Refresh project skills for '{pid}' and retry with the current \
                 {PROJECT_APPROVED_SKILLS_VERSION_KEY}."
            ),
        });
    };
    let Some(expected) = version
        .as_u64()
        .filter(|n| *n <= AF_ATTACH_SAFE_INTEGER_MAX)
    else {
        return Err(invalid_settings_patch(format!(
            "projects.{pid}.{PROJECT_APPROVED_SKILLS_VERSION_KEY} must be a non-negative integer"
        )));
    };
    let current = match base
        .get("projects")
        .and_then(Value::as_object)
        .and_then(|projects| projects.get(pid))
        .and_then(Value::as_object)
        .and_then(|saved| saved.get(PROJECT_APPROVED_SKILLS_VERSION_KEY))
    {
        None => 0,
        Some(val) => val
            .as_u64()
            .filter(|n| *n <= AF_ATTACH_SAFE_INTEGER_MAX)
            .ok_or_else(|| {
                invalid_settings_patch(format!(
                    "projects.{pid}.{PROJECT_APPROVED_SKILLS_VERSION_KEY} must be a non-negative integer"
                ))
            })?,
    };
    if expected != current {
        return Err(DbError::Conflict {
            code: PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
            message: format!(
                "Project skills approval for '{pid}' changed (expected version {expected}, \
                 current version {current}). Refresh and retry."
            ),
        });
    }
    let next = current
        .checked_add(1)
        .filter(|n| *n <= AF_ATTACH_SAFE_INTEGER_MAX)
        .ok_or_else(|| DbError::Conflict {
            code: PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
            message: format!("Project skills approval version exhausted for '{pid}'."),
        })?;
    Ok(Some(next))
}

fn validate_project_skill_approval_static_patch(patch: &Value) -> Result<(), DbError> {
    let Some(projects) = patch.get("projects").and_then(Value::as_object) else {
        return Ok(());
    };
    for (pid, entry) in projects {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        if obj.contains_key(PROJECT_APPROVED_SKILLS_PINS_KEY) {
            return Err(invalid_settings_patch(format!(
                "projects.{pid}.{PROJECT_APPROVED_SKILLS_PINS_KEY} is managed by the server"
            )));
        }
        let list = obj.get(PROJECT_APPROVED_SKILLS_KEY);
        let version = obj.get(PROJECT_APPROVED_SKILLS_VERSION_KEY);
        if list.is_none() && version.is_some() {
            return Err(invalid_settings_patch(format!(
                "projects.{pid}.{PROJECT_APPROVED_SKILLS_VERSION_KEY} is managed by the server"
            )));
        }
        if list.is_some_and(|v| !v.is_array()) {
            return Err(invalid_settings_patch(format!(
                "projects.{pid}.{PROJECT_APPROVED_SKILLS_KEY} must be an array"
            )));
        }
        if version.is_some_and(|v| !is_valid_project_skill_approval_version(v)) {
            return Err(invalid_settings_patch(format!(
                "projects.{pid}.{PROJECT_APPROVED_SKILLS_VERSION_KEY} must be a non-negative integer"
            )));
        }
    }
    Ok(())
}

pub fn validate_project_skill_approval_patch_against_base(
    base: &Value,
    patch: &Value,
) -> Result<Vec<(String, u64)>, DbError> {
    let Some(patch_projects_val) = patch.get("projects") else {
        return Ok(Vec::new());
    };
    let base_projects = base.get("projects").and_then(Value::as_object);
    if patch_projects_val.is_null() {
        if base_projects.is_some_and(|map| map.values().any(has_project_skill_approval_state)) {
            return Err(invalid_settings_patch(format!(
                "projects with {PROJECT_APPROVED_SKILLS_KEY} cannot be removed via PATCH /api/settings"
            )));
        }
        return Ok(Vec::new());
    }
    let Some(patch_projects) = patch_projects_val.as_object() else {
        return Ok(Vec::new());
    };
    let mut updates = Vec::new();
    for (pid, entry) in patch_projects {
        if entry.is_null() {
            if base_projects
                .and_then(|map| map.get(pid))
                .is_some_and(has_project_skill_approval_state)
            {
                return Err(invalid_settings_patch(format!(
                    "projects.{pid}.{PROJECT_APPROVED_SKILLS_KEY} cannot be removed via PATCH /api/settings"
                )));
            }
            continue;
        }
        if let Some(next) = validate_project_skill_approval_entry_against_base(base, pid, entry)? {
            updates.push((pid.clone(), next));
        }
    }
    Ok(updates)
}

pub fn apply_project_skill_approval_versions(settings: &mut Value, updates: &[(String, u64)]) {
    if updates.is_empty() {
        return;
    }
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    let projects = root
        .entry("projects".to_string())
        .or_insert_with(|| json!({}));
    if !projects.is_object() {
        *projects = json!({});
    }
    let Some(projects_map) = projects.as_object_mut() else {
        return;
    };
    for (pid, next) in updates {
        let entry = projects_map.entry(pid.clone()).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        entry[PROJECT_APPROVED_SKILLS_VERSION_KEY] = json!(*next);
    }
}

pub fn validate_project_skill_pin_update(
    pid: &str,
    expected_version: u64,
    patch_list: &Value,
    pin_value: &Value,
) -> Result<(), DbError> {
    let Some(expected_items) = patch_list.as_array() else {
        return Err(invalid_settings_patch(format!(
            "projects.{pid}.{PROJECT_APPROVED_SKILLS_KEY} must be an array"
        )));
    };
    let Some(pin_obj) = pin_value.as_object() else {
        return Err(invalid_settings_patch(format!(
            "projects.{pid}.{PROJECT_APPROVED_SKILLS_PINS_KEY} must be an object"
        )));
    };
    if pin_obj.get("approvalVersion").and_then(Value::as_u64) != Some(expected_version) {
        return Err(DbError::Conflict {
            code: PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
            message: format!(
                "Project skills approval for '{pid}' changed before saving metadata. Refresh and retry."
            ),
        });
    }
    let Some(pins) = pin_obj.get("pins").and_then(Value::as_array) else {
        return Err(invalid_settings_patch(format!(
            "projects.{pid}.{PROJECT_APPROVED_SKILLS_PINS_KEY} is invalid"
        )));
    };
    if pins.len() != expected_items.len() {
        return Err(DbError::Conflict {
            code: PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
            message: format!(
                "Project skills approval metadata for '{pid}' did not match the requested approvals."
            ),
        });
    }
    for (idx, item) in expected_items.iter().enumerate() {
        if expected_items[..idx].iter().any(|prev| prev == item) {
            return Err(invalid_settings_patch(format!(
                "projects.{pid}.{PROJECT_APPROVED_SKILLS_KEY} contains duplicate entries"
            )));
        }
        if !pins.iter().any(|pin| pin.get("approval") == Some(item)) {
            return Err(DbError::Conflict {
                code: PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
                message: format!(
                    "Project skills approval metadata for '{pid}' did not match the requested approvals."
                ),
            });
        }
    }
    Ok(())
}

pub fn apply_project_skill_approval_pins(
    settings: &mut Value,
    updates: &[(String, u64)],
    pins_by_project: Option<&BTreeMap<String, Value>>,
) {
    if updates.is_empty() {
        return;
    }
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    let Some(projects_map) = root.get_mut("projects").and_then(Value::as_object_mut) else {
        return;
    };
    for (pid, _) in updates {
        let Some(entry) = projects_map.get_mut(pid).and_then(Value::as_object_mut) else {
            continue;
        };
        match pins_by_project.and_then(|map| map.get(pid)) {
            Some(pin_value) if !pin_value.is_null() => {
                entry.insert(
                    PROJECT_APPROVED_SKILLS_PINS_KEY.to_string(),
                    pin_value.clone(),
                );
            }
            _ => {
                entry.remove(PROJECT_APPROVED_SKILLS_PINS_KEY);
            }
        }
    }
}

fn strip_private_project_skill_pins_in_place(settings: &mut Value) {
    let Some(projects) = settings.get_mut("projects").and_then(Value::as_object_mut) else {
        return;
    };
    for entry in projects.values_mut() {
        if let Some(obj) = entry.as_object_mut() {
            obj.remove(PROJECT_APPROVED_SKILLS_PINS_KEY);
        }
    }
}

pub fn inspect_opt_in_settings_patch(patch: &Value) -> OptInSettingsPatchTouch {
    let mut out = OptInSettingsPatchTouch {
        project_skill_approvals: touches_project_skill_approvals(patch)
            || touches_skill_source_choices(patch),
        ..Default::default()
    };
    match patch.get("lsp") {
        None => {}
        Some(Value::Object(obj)) => {
            out.lsp_enabled = obj.contains_key("enabled");
            out.lsp_bridge_enabled = obj.contains_key("bridgeEnabled");
            out.lsp_direct_download = obj.contains_key("directDownload");
        }
        Some(_) => out.lsp_section_invalid = true,
    }
    match patch.get("sessions") {
        None => {}
        Some(Value::Object(obj)) => {
            out.sessions_conversation_quote = obj.contains_key("conversationQuote");
            out.sessions_approved_recall = obj.contains_key("approvedRecall");
            out.sessions_pm_work_tasks = obj.contains_key("pmWorkTasks");
            out.sessions_continue_after_restart = obj.contains_key("continueAfterRestart");
            out.sessions_team_turn_limit = obj.contains_key("teamTurnLimit");
            out.sessions_limit_resume_auto_resume =
                obj.get("limitResumeMode").and_then(Value::as_str)
                    == Some(LimitResumeMode::AutoResume.as_str());
        }
        Some(_) => out.sessions_section_invalid = true,
    }
    match patch.get("bots") {
        None => {}
        Some(Value::Object(obj)) => {
            out.bots_memory_restore_review = obj.contains_key("memoryRestoreReview");
        }
        Some(_) => out.bots_section_invalid = true,
    }
    match patch.get("providers") {
        None => {}
        Some(Value::Object(obj)) => {
            out.providers_multi_account_login = obj.contains_key("multiAccountLogin");
            out.providers_agy_read_only_sandbox = obj.contains_key("agyReadOnlySandbox");
            out.providers_claude_force_live_preflight =
                obj.contains_key("claudeForceLivePreflight");
        }
        Some(_) => out.providers_section_invalid = true,
    }
    out
}

pub(crate) fn validate_provider_policy_patch(patch: &Value) -> Result<(), DbError> {
    let Some(providers) = patch.get("providers").and_then(Value::as_object) else {
        return Ok(());
    };
    if providers
        .get("agyReadOnlySandbox")
        .is_some_and(|v| !v.is_boolean() && !v.is_null())
    {
        return Err(invalid_account_failover(
            "providers.agyReadOnlySandbox must be a boolean or null",
        ));
    }
    for field in PROVIDERS_OPT_IN_BOOL_KEYS {
        if providers.get(*field).is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_settings_patch(format!(
                "providers.{field} must be a boolean"
            )));
        }
    }
    if let Some(allowlist_val) = providers.get("allowlist")
        && !allowlist_val.is_null()
    {
        let arr = allowlist_val.as_array().ok_or_else(|| {
            invalid_account_failover("providers.allowlist must be an array or null")
        })?;
        if arr.len() > PROVIDER_ALLOWLIST_MAX_ENTRIES {
            return Err(invalid_account_failover(format!(
                "providers.allowlist must have <= {PROVIDER_ALLOWLIST_MAX_ENTRIES} entries"
            )));
        }
        for item in arr {
            let obj = item.as_object().ok_or_else(|| {
                invalid_account_failover("providers.allowlist entries must be objects")
            })?;
            if let Some(unknown) = obj
                .keys()
                .find(|k| !matches!(k.as_str(), "provider" | "model" | "account"))
            {
                return Err(invalid_account_failover(format!(
                    "Unknown field '{unknown}' in providers.allowlist entry"
                )));
            }
            let raw_provider = obj
                .get("provider")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    invalid_account_failover("providers.allowlist entry requires provider string")
                })?;
            let is_direct_api = af_desk_db_core::direct_api_fixed_host(raw_provider).is_some();
            if !is_direct_api {
                let lower = raw_provider.to_ascii_lowercase();
                let norm = normalize_provider_id(&lower);
                if !is_known_provider_id(norm) {
                    return Err(invalid_account_failover(format!(
                        "Invalid provider ID in providers.allowlist: '{raw_provider}'"
                    )));
                }
            }
            let model = obj
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .ok_or_else(|| {
                    invalid_account_failover("providers.allowlist entry requires model string")
                })?;
            if !is_valid_fallback_model_id(model) {
                return Err(invalid_account_failover(format!(
                    "Invalid model ID in providers.allowlist: '{model}'"
                )));
            }
            if is_direct_api && model.eq_ignore_ascii_case(CLI_DEFAULT_MODEL_TOKEN) {
                return Err(invalid_account_failover(
                    "Direct API providers.allowlist entry requires an explicit model (not 'default')",
                ));
            }
            if is_direct_api {
                if obj
                    .get("account")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
                    .is_none()
                {
                    return Err(invalid_account_failover(
                        "Direct API providers.allowlist entry requires an explicit account",
                    ));
                }
            } else if let Some(acc_val) = obj.get("account")
                && !acc_val.is_null()
                && acc_val.as_str().map(str::trim).is_none_or(str::is_empty)
            {
                return Err(invalid_account_failover(
                    "providers.allowlist entry account must be a non-empty string",
                ));
            }
        }
    }
    if let Some(defaults_val) = providers.get("defaultModels")
        && !defaults_val.is_null()
    {
        let map = defaults_val.as_object().ok_or_else(|| {
            invalid_account_failover("providers.defaultModels must be an object or null")
        })?;
        for (raw_provider, val) in map {
            let lower = raw_provider.trim().to_ascii_lowercase();
            let norm = normalize_provider_id(&lower);
            if !is_known_provider_id(norm) {
                return Err(invalid_account_failover(format!(
                    "Invalid provider ID in providers.defaultModels: '{raw_provider}'"
                )));
            }
            if !val.is_null()
                && val
                    .as_str()
                    .map(str::trim)
                    .is_none_or(|m| !is_valid_fallback_model_id(m))
            {
                return Err(invalid_account_failover(format!(
                    "providers.defaultModels.{raw_provider} must be a valid model ID string or null"
                )));
            }
        }
    }
    if let Some(blackbox_val) = providers.get("blackboxModels")
        && !blackbox_val.is_null()
    {
        let arr = blackbox_val.as_array().ok_or_else(|| {
            invalid_account_failover("providers.blackboxModels must be an array or null")
        })?;
        if arr.len() > 128 {
            return Err(invalid_account_failover(
                "providers.blackboxModels must have <= 128 entries",
            ));
        }
        for item in arr {
            if item
                .as_str()
                .map(str::trim)
                .is_none_or(|s| s.is_empty() || s.len() > 160)
            {
                return Err(invalid_account_failover(
                    "providers.blackboxModels entries must be non-empty strings",
                ));
            }
        }
    }
    if let Some(auto_val) = providers.get("cliAutoUpdate")
        && !auto_val.is_null()
    {
        let map = auto_val.as_object().ok_or_else(|| {
            invalid_cli_auto_update("providers.cliAutoUpdate must be an object or null")
        })?;
        for (raw_provider, entry) in map {
            let trimmed = raw_provider.trim();
            if !CLI_AUTO_UPDATE_PROVIDERS.contains(&trimmed) {
                return Err(invalid_cli_auto_update(format!(
                    "Invalid provider ID in providers.cliAutoUpdate: '{raw_provider}'"
                )));
            }
            if entry.is_null() {
                continue;
            }
            let obj = entry.as_object().ok_or_else(|| {
                invalid_cli_auto_update(format!(
                    "providers.cliAutoUpdate.{raw_provider} must be an object or null"
                ))
            })?;
            if let Some(unknown) = obj.keys().find(|k| k.as_str() != "enabled") {
                return Err(invalid_cli_auto_update(format!(
                    "Unknown field '{unknown}' in providers.cliAutoUpdate.{raw_provider}"
                )));
            }
            if !obj.get("enabled").is_some_and(Value::is_boolean) {
                return Err(invalid_cli_auto_update(format!(
                    "providers.cliAutoUpdate.{raw_provider}.enabled must be a boolean"
                )));
            }
        }
    }
    Ok(())
}

pub fn normalize_provider_policy_in_place(settings: &mut Value) {
    let normalized_allowlist = read_provider_allowlist(settings);
    let has_allowlist_key = settings
        .get("providers")
        .and_then(Value::as_object)
        .is_some_and(|p| p.contains_key("allowlist"));
    let normalized_defaults = read_provider_default_models(settings);
    let has_defaults_key = settings
        .get("providers")
        .and_then(Value::as_object)
        .is_some_and(|p| p.contains_key("defaultModels"));
    let normalized_cli_auto_update = read_provider_cli_auto_update_map(settings);
    let has_cli_auto_update_key = settings
        .get("providers")
        .and_then(Value::as_object)
        .is_some_and(|p| p.contains_key("cliAutoUpdate"));
    let Some(providers) = settings.get_mut("providers").and_then(Value::as_object_mut) else {
        return;
    };
    if has_allowlist_key {
        if let Some(entries) = normalized_allowlist
            && let Ok(val) = serde_json::to_value(entries)
        {
            providers.insert("allowlist".to_string(), val);
        } else {
            providers.remove("allowlist");
        }
    }
    if has_defaults_key {
        if normalized_defaults.is_empty() {
            providers.remove("defaultModels");
        } else if let Ok(val) = serde_json::to_value(normalized_defaults) {
            providers.insert("defaultModels".to_string(), val);
        }
    }
    if has_cli_auto_update_key {
        let mut out = Map::new();
        for (provider, enabled) in normalized_cli_auto_update {
            out.insert(provider, json!({ "enabled": enabled }));
        }
        providers.insert("cliAutoUpdate".to_string(), Value::Object(out));
    }
}

fn invalid_account_failover(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: "invalid_settings_patch",
        message: message.into(),
    }
}

pub fn validate_account_failover_patch(patch: &Value) -> Result<(), DbError> {
    let Some(section) = patch
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("accountFailover"))
    else {
        return Ok(());
    };
    let map = section
        .as_object()
        .ok_or_else(|| invalid_account_failover("providers.accountFailover must be an object"))?;
    for (p, val) in map {
        if !is_valid_account_failover_provider_key(p) {
            return Err(invalid_account_failover(format!(
                "Unsupported provider '{p}'"
            )));
        }
        let obj = val.as_object().ok_or_else(|| {
            invalid_account_failover(format!("accountFailover.{p} must be object"))
        })?;
        if let Some(k) = obj.keys().find(|k| {
            !matches!(
                k.as_str(),
                "autoSwitchOnLimit"
                    | "backupAccountIds"
                    | "autoDowngradeModelOnLimit"
                    | "fallbackModels"
                    | "ownerAutoRotate"
                    | "proactiveSwitchRemainingPct"
            )
        }) {
            return Err(invalid_account_failover(format!("Unknown field '{k}'")));
        }
        if obj
            .get("autoSwitchOnLimit")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err(invalid_account_failover(format!(
                "{p}.autoSwitchOnLimit must be bool"
            )));
        }
        if obj
            .get("autoDowngradeModelOnLimit")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err(invalid_account_failover(format!(
                "{p}.autoDowngradeModelOnLimit must be bool"
            )));
        }
        if obj.get("ownerAutoRotate").is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_account_failover(format!(
                "{p}.ownerAutoRotate must be bool"
            )));
        }
        if let Some(pct_val) = obj.get("proactiveSwitchRemainingPct")
            && !pct_val.is_null()
            && !pct_val.as_u64().is_some_and(|n| {
                (u64::from(ACCOUNT_FAILOVER_MIN_PROACTIVE_PCT)
                    ..=u64::from(ACCOUNT_FAILOVER_MAX_PROACTIVE_PCT))
                    .contains(&n)
            })
        {
            return Err(invalid_account_failover(format!(
                "{p}.proactiveSwitchRemainingPct must be null or integer {ACCOUNT_FAILOVER_MIN_PROACTIVE_PCT}..={ACCOUNT_FAILOVER_MAX_PROACTIVE_PCT}"
            )));
        }
        if let Some(backups) = obj.get("backupAccountIds") {
            let arr = backups.as_array().ok_or_else(|| {
                invalid_account_failover(format!("{p}.backupAccountIds must be array"))
            })?;
            if arr.len() > ACCOUNT_FAILOVER_MAX_BACKUPS
                || arr
                    .iter()
                    .any(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
            {
                return Err(invalid_account_failover(format!(
                    "{p}.backupAccountIds must have <= {ACCOUNT_FAILOVER_MAX_BACKUPS} non-empty strings"
                )));
            }
        }
        if let Some(models) = obj.get("fallbackModels") {
            let arr = models.as_array().ok_or_else(|| {
                invalid_account_failover(format!("{p}.fallbackModels must be array"))
            })?;
            if arr.len() > ACCOUNT_FAILOVER_MAX_FALLBACK_MODELS
                || arr.iter().any(|v| {
                    v.as_str()
                        .map(str::trim)
                        .is_none_or(|s| !is_valid_fallback_model_id(s))
                })
            {
                return Err(invalid_account_failover(format!(
                    "{p}.fallbackModels must have <= {ACCOUNT_FAILOVER_MAX_FALLBACK_MODELS} valid model IDs"
                )));
            }
        }
    }
    Ok(())
}
pub const SELF_IMPROVEMENT_PROPOSAL_MODE_DRAFT_ONLY: &str = "draft_only";

pub fn read_af_attach_settings(settings: &Value) -> AfAttachSettingsData {
    let section = settings
        .get("af")
        .and_then(Value::as_object)
        .and_then(|af| af.get("attach"))
        .and_then(Value::as_object);
    let fast_exit_threshold_ms = section
        .and_then(|obj| obj.get("fastExitThresholdMs"))
        .and_then(Value::as_u64)
        .filter(|value| *value <= AF_ATTACH_SAFE_INTEGER_MAX)
        .unwrap_or(AF_ATTACH_DEFAULT_FAST_EXIT_THRESHOLD_MS);
    let max_fast_exits = section
        .and_then(|obj| obj.get("maxFastExits"))
        .and_then(Value::as_u64)
        .filter(|value| *value <= AF_ATTACH_SAFE_INTEGER_MAX)
        .unwrap_or(AF_ATTACH_DEFAULT_MAX_FAST_EXITS);
    let backoff_ms = section
        .and_then(|obj| obj.get("backoffMs"))
        .and_then(Value::as_u64)
        .filter(|value| *value <= AF_ATTACH_SAFE_INTEGER_MAX)
        .unwrap_or(AF_ATTACH_DEFAULT_BACKOFF_MS);
    let max_stalled_turns = section
        .and_then(|obj| obj.get("maxStalledTurns"))
        .and_then(Value::as_u64)
        .filter(|value| *value <= AF_ATTACH_MAX_STALLED_TURNS_LIMIT)
        .unwrap_or(AF_ATTACH_DEFAULT_MAX_STALLED_TURNS);
    AfAttachSettingsData {
        fast_exit_threshold_ms,
        max_fast_exits,
        backoff_ms,
        max_stalled_turns,
    }
}

pub fn read_af_progress_settings(settings: &Value) -> AfProgressSettingsData {
    let section = settings.pointer("/af/progress");
    let read = |key: &str| {
        section
            .and_then(|progress| progress.get(key))
            .and_then(Value::as_u64)
            .filter(|value| *value <= AF_ATTACH_SAFE_INTEGER_MAX)
    };
    let defaults = AfProgressSettingsData::default();
    AfProgressSettingsData {
        provider_backoff_deadline_ms: read("providerBackoffDeadlineMs")
            .unwrap_or(defaults.provider_backoff_deadline_ms),
        ci_deadline_ms: read("ciDeadlineMs").unwrap_or(defaults.ci_deadline_ms),
        worker_turn_deadline_ms: read("workerTurnDeadlineMs")
            .unwrap_or(defaults.worker_turn_deadline_ms),
        max_retries: read("maxRetries")
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(defaults.max_retries),
    }
}

fn normalize_af_attach_in_place(settings: &mut Value) {
    let normalized = read_af_attach_settings(settings);
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    if !root.get("af").is_some_and(Value::is_object) {
        root.insert("af".to_string(), json!({}));
    }
    let Some(af_obj) = root.get_mut("af").and_then(Value::as_object_mut) else {
        return;
    };
    if !af_obj.get("attach").is_some_and(Value::is_object) {
        af_obj.insert("attach".to_string(), json!({}));
    }
    let Some(attach_obj) = af_obj.get_mut("attach").and_then(Value::as_object_mut) else {
        return;
    };
    attach_obj.insert(
        "fastExitThresholdMs".to_string(),
        json!(normalized.fast_exit_threshold_ms),
    );
    attach_obj.insert("maxFastExits".to_string(), json!(normalized.max_fast_exits));
    attach_obj.insert("backoffMs".to_string(), json!(normalized.backoff_ms));
    attach_obj.insert(
        "maxStalledTurns".to_string(),
        json!(normalized.max_stalled_turns),
    );
}

fn validate_af_attach_int_field(
    obj: &Map<String, Value>,
    key: &str,
    max_inclusive: Option<u64>,
) -> Result<(), DbError> {
    let Some(value) = obj.get(key) else {
        return Ok(());
    };
    let Some(parsed) = value.as_u64() else {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: match max_inclusive {
                Some(max) => format!("af.attach.{key} must be an integer between 0 and {max}"),
                None => format!("af.attach.{key} must be a non-negative integer"),
            },
        });
    };
    let max = max_inclusive.unwrap_or(AF_ATTACH_SAFE_INTEGER_MAX);
    if parsed > max {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: format!("af.attach.{key} must be an integer between 0 and {max}"),
        });
    }
    Ok(())
}

fn validate_af_attach_patch(patch: &Value) -> Result<(), DbError> {
    let Some(af) = patch.get("af") else {
        return Ok(());
    };
    let Some(af_obj) = af.as_object() else {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "af must be an object".to_string(),
        });
    };
    let Some(attach) = af_obj.get("attach") else {
        return Ok(());
    };
    let Some(attach_obj) = attach.as_object() else {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "af.attach must be an object".to_string(),
        });
    };
    validate_af_attach_int_field(attach_obj, "fastExitThresholdMs", None)?;
    validate_af_attach_int_field(attach_obj, "maxFastExits", None)?;
    validate_af_attach_int_field(attach_obj, "backoffMs", None)?;
    validate_af_attach_int_field(
        attach_obj,
        "maxStalledTurns",
        Some(AF_ATTACH_MAX_STALLED_TURNS_LIMIT),
    )?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseStyleSettingsData {
    pub preset: String,
    pub custom_text: String,
}

impl Default for ResponseStyleSettingsData {
    fn default() -> Self {
        Self {
            preset: RESPONSE_STYLE_DEFAULT_PRESET.to_string(),
            custom_text: String::new(),
        }
    }
}

pub fn is_valid_response_style_preset(preset: &str) -> bool {
    RESPONSE_STYLE_PRESETS.contains(&preset)
}

pub fn read_response_style_settings(settings: &Value) -> ResponseStyleSettingsData {
    let section = settings.get("responseStyle").and_then(Value::as_object);
    let preset = section
        .and_then(|obj| obj.get("preset"))
        .and_then(Value::as_str)
        .filter(|value| is_valid_response_style_preset(value))
        .unwrap_or(RESPONSE_STYLE_DEFAULT_PRESET)
        .to_string();
    let custom_text = section
        .and_then(|obj| obj.get("customText"))
        .and_then(Value::as_str)
        .map(|text| {
            text.chars()
                .take(RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS)
                .collect::<String>()
        })
        .unwrap_or_default();
    ResponseStyleSettingsData {
        preset,
        custom_text,
    }
}

fn normalize_response_style_in_place(settings: &mut Value) {
    let normalized = read_response_style_settings(settings);
    if let Some(root) = settings.as_object_mut() {
        root.insert(
            "responseStyle".to_string(),
            json!({
                "preset": normalized.preset,
                "customText": normalized.custom_text,
            }),
        );
    }
}

pub fn validate_response_style_patch(patch: &Value) -> Result<(), DbError> {
    let Some(section) = patch.get("responseStyle") else {
        return Ok(());
    };
    let Some(obj) = section.as_object() else {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "responseStyle must be an object".to_string(),
        });
    };
    if let Some(preset_val) = obj.get("preset") {
        let Some(preset) = preset_val.as_str() else {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message:
                    "responseStyle.preset must be one of: default, concise, friendly, custom, none"
                        .to_string(),
            });
        };
        if !is_valid_response_style_preset(preset) {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: format!(
                    "Invalid responseStyle.preset '{preset}'; expected one of: default, concise, friendly, custom, none"
                ),
            });
        }
    }
    if let Some(custom_val) = obj.get("customText") {
        let Some(text) = custom_val.as_str() else {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: "responseStyle.customText must be a string".to_string(),
            });
        };
        if text.chars().count() > RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: format!(
                    "responseStyle.customText must not exceed {RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS} characters"
                ),
            });
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfImprovementSettingsData {
    pub enabled: bool,
    pub capture_review_lessons: bool,
    pub proposal_mode: String,
}

impl Default for SelfImprovementSettingsData {
    fn default() -> Self {
        Self {
            enabled: false,
            capture_review_lessons: false,
            proposal_mode: SELF_IMPROVEMENT_PROPOSAL_MODE_DRAFT_ONLY.to_string(),
        }
    }
}

pub fn read_self_improvement_settings(settings: &Value) -> SelfImprovementSettingsData {
    let section = settings.get("selfImprovement").and_then(Value::as_object);
    let enabled = section
        .and_then(|obj| obj.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let capture_review_lessons = section
        .and_then(|obj| obj.get("captureReviewLessons"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let proposal_mode = section
        .and_then(|obj| obj.get("proposalMode"))
        .and_then(Value::as_str)
        .filter(|mode| *mode == SELF_IMPROVEMENT_PROPOSAL_MODE_DRAFT_ONLY)
        .unwrap_or(SELF_IMPROVEMENT_PROPOSAL_MODE_DRAFT_ONLY)
        .to_string();
    SelfImprovementSettingsData {
        enabled,
        capture_review_lessons,
        proposal_mode,
    }
}

fn validate_self_improvement_patch(patch: &Value) -> Result<(), DbError> {
    let Some(section) = patch.get("selfImprovement") else {
        return Ok(());
    };
    let Some(obj) = section.as_object() else {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "selfImprovement must be an object".to_string(),
        });
    };
    if obj.get("enabled").is_some_and(|v| !v.is_boolean()) {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "selfImprovement.enabled must be a boolean".to_string(),
        });
    }
    if obj
        .get("captureReviewLessons")
        .is_some_and(|v| !v.is_boolean())
    {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "selfImprovement.captureReviewLessons must be a boolean".to_string(),
        });
    }
    if let Some(mode_val) = obj.get("proposalMode") {
        let Some(mode) = mode_val.as_str() else {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: "selfImprovement.proposalMode must be 'draft_only'".to_string(),
            });
        };
        if mode != SELF_IMPROVEMENT_PROPOSAL_MODE_DRAFT_ONLY {
            return Err(DbError::Forbidden {
                code: "promotion_gated_by_m7_g7",
                message: format!(
                    "Proposal mode '{mode}' is gated by M7/G7; only 'draft_only' is permitted"
                ),
            });
        }
    }
    Ok(())
}

/// Depth of the Token Saver system instruction note applied to turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenSaverLevel {
    Off,
    Lite,
    Full,
    Ultra,
}

impl TokenSaverLevel {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "lite" => Some(Self::Lite),
            "full" => Some(Self::Full),
            "ultra" => Some(Self::Ultra),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Lite => "lite",
            Self::Full => "full",
            Self::Ultra => "ultra",
        }
    }
}

/// Resolves effective `tokenSaver` level: project override, then role default, then global default.
pub fn read_token_saver_level(
    settings: &Value,
    role: &str,
    project_id: Option<&str>,
) -> TokenSaverLevel {
    let Some(section) = settings.get("tokenSaver").and_then(Value::as_object) else {
        return TokenSaverLevel::Off;
    };
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty())
        && let Some(level) = section
            .get("projects")
            .and_then(|p| p.get(pid))
            .and_then(|o| o.get("level"))
            .and_then(Value::as_str)
            .and_then(TokenSaverLevel::parse)
    {
        return level;
    }
    let norm_role = match role.trim().to_ascii_lowercase().as_str() {
        "orchestrator" => "orchestrator",
        "pm" => "pm",
        _ => "agent",
    };
    if let Some(level) = section
        .get("roles")
        .and_then(|r| r.get(norm_role).or_else(|| r.get(role.trim())))
        .and_then(Value::as_str)
        .and_then(TokenSaverLevel::parse)
    {
        return level;
    }
    section
        .get("default")
        .and_then(Value::as_str)
        .and_then(TokenSaverLevel::parse)
        .unwrap_or(TokenSaverLevel::Off)
}

/// Reads the master switch for scheduled automations (`settings.automations.enabled`, default `true`).
pub fn read_automations_enabled(settings: &Value) -> bool {
    settings
        .get("automations")
        .and_then(|a| a.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// Inactive worktree cleanup configuration under `settings.worktrees`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorktreesSettingsData {
    pub cleanup: bool,
    pub after_days: u64,
}

impl Default for WorktreesSettingsData {
    fn default() -> Self {
        Self {
            cleanup: true,
            after_days: 7,
        }
    }
}

/// Reads `settings.worktrees.{cleanup,afterDays}` with defaults `(true, 7)` and bounds `1..=365`.
pub fn read_worktrees_settings(settings: &Value) -> WorktreesSettingsData {
    let section = settings.get("worktrees").and_then(Value::as_object);
    let cleanup = section
        .and_then(|o| o.get("cleanup"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let after_days = section
        .and_then(|o| o.get("afterDays"))
        .and_then(Value::as_u64)
        .map(|d| d.clamp(1, 365))
        .unwrap_or(7);
    WorktreesSettingsData {
        cleanup,
        after_days,
    }
}

/// Background recovery behavior under `settings.sessions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionsSettingsData {
    pub auto_retry: bool,
    pub pr_feedback: bool,
}

impl Default for SessionsSettingsData {
    fn default() -> Self {
        Self {
            auto_retry: true,
            pr_feedback: true,
        }
    }
}

/// Reads `settings.sessions.{autoRetry,prFeedback}` with defaults `(true, true)`.
pub fn read_sessions_settings(settings: &Value) -> SessionsSettingsData {
    let section = settings.get("sessions").and_then(Value::as_object);
    let auto_retry = section
        .and_then(|o| o.get("autoRetry"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let pr_feedback = section
        .and_then(|o| o.get("prFeedback"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    SessionsSettingsData {
        auto_retry,
        pr_feedback,
    }
}

pub const LIMIT_RESUME_INSTALL_ORIGIN_KEY: &str = "sessions_limit_resume_install_origin_v1";
pub const LIMIT_RESUME_INSTALL_ORIGIN_NEW: &str = "new_install";
pub const LIMIT_RESUME_INSTALL_ORIGIN_EXISTING: &str = "existing_install";
pub const LIMIT_RESUME_INSTALL_ORIGIN_OWNER_CONFIRMED: &str = "owner_confirmed";
pub const LIMIT_RESUME_SETTINGS_GENERATION_KEY: &str =
    "sessions_limit_resume_settings_generation_v1";
pub const LIMIT_RESUME_ROLLBACK_RECORD_KEY: &str = "sessions_limit_resume_rollback_v1";
pub const LIMIT_RESUME_ROLLBACK_RECORD_SCHEMA: u32 = 1;
pub const LIMIT_RESUME_MODES: &[&str] = &["manual", "notify", "auto_resume"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitResumeMode {
    Manual,
    Notify,
    AutoResume,
}

impl LimitResumeMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "manual" => Some(Self::Manual),
            "notify" => Some(Self::Notify),
            "auto_resume" => Some(Self::AutoResume),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Notify => "notify",
            Self::AutoResume => "auto_resume",
        }
    }

    pub const fn allows_auto_resume(self) -> bool {
        matches!(self, Self::AutoResume)
    }

    pub const fn allows_notify(self) -> bool {
        matches!(self, Self::Notify)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitResumeInstallOrigin {
    VerifiedNewInstall,
    VerifiedExistingInstall,
    OwnerConfirmed,
    Unknown,
}

impl LimitResumeInstallOrigin {
    pub fn from_flag_value(raw: &str) -> Self {
        match raw {
            LIMIT_RESUME_INSTALL_ORIGIN_NEW => Self::VerifiedNewInstall,
            LIMIT_RESUME_INSTALL_ORIGIN_EXISTING => Self::VerifiedExistingInstall,
            LIMIT_RESUME_INSTALL_ORIGIN_OWNER_CONFIRMED => Self::OwnerConfirmed,
            _ => Self::Unknown,
        }
    }

    pub const fn as_flag_value(self) -> Option<&'static str> {
        match self {
            Self::VerifiedNewInstall => Some(LIMIT_RESUME_INSTALL_ORIGIN_NEW),
            Self::VerifiedExistingInstall => Some(LIMIT_RESUME_INSTALL_ORIGIN_EXISTING),
            Self::OwnerConfirmed => Some(LIMIT_RESUME_INSTALL_ORIGIN_OWNER_CONFIRMED),
            Self::Unknown => None,
        }
    }

    pub const fn as_api_str(self) -> &'static str {
        match self.as_flag_value() {
            Some(value) => value,
            None => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallOriginMarkerState {
    Missing,
    Corrupt,
    Recorded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallOriginRollbackState {
    None,
    Active,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOriginRecoveryCounts {
    pub sessions: u64,
    pub pending_limit_resumes: u64,
    pub pending_limit_notifications: u64,
    pub pending_restart_continues: u64,
    pub pending_bot_restart_continues: u64,
    pub enabled_automations: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOriginRecoveryInspection {
    pub origin: String,
    pub marker_state: InstallOriginMarkerState,
    pub rollback_state: InstallOriginRollbackState,
    pub settings_readable: bool,
    pub allowlist_key_absent: bool,
    pub current_limit_resume_mode: Option<LimitResumeMode>,
    pub effective_limit_resume_mode: Option<LimitResumeMode>,
    pub settings_generation: u64,
    pub counts: InstallOriginRecoveryCounts,
    pub can_confirm: bool,
    pub blocked_code: Option<String>,
    pub blocked_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOriginRecoveryReport {
    pub ok: bool,
    pub previous_marker_state: InstallOriginMarkerState,
    pub origin: String,
    pub previous_limit_resume_mode: Option<LimitResumeMode>,
    pub saved_limit_resume_mode: LimitResumeMode,
    pub seeded_allowlist: bool,
    pub closed_resumes: usize,
    pub closed_notifications: usize,
    pub closed_restart_continues: usize,
    pub closed_bot_restart_continues: usize,
    pub settings_generation: u64,
    pub counts: InstallOriginRecoveryCounts,
}

pub fn providers_allowlist_key_is_absent(settings: &Value) -> bool {
    match settings.get("providers") {
        None => true,
        Some(Value::Object(providers)) => providers.get("allowlist").is_none_or(Value::is_null),
        Some(_) => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitResumePolicyBlockReason {
    SettingsUnreadable,
    InstallOriginUnknown,
    PendingRollbackReconciliation,
    RollbackRecordInvalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectiveSessionsLimitPolicy {
    Active {
        auto_retry: bool,
        limit_resume_mode: LimitResumeMode,
        explicit_limit_resume_mode: bool,
    },
    Withheld(LimitResumePolicyBlockReason),
}

impl EffectiveSessionsLimitPolicy {
    pub const fn transient_auto_retry_enabled(self) -> bool {
        match self {
            Self::Active { auto_retry, .. } => auto_retry,
            Self::Withheld(_) => false,
        }
    }

    pub const fn limit_resume_mode(self) -> Option<LimitResumeMode> {
        match self {
            Self::Active {
                limit_resume_mode, ..
            } => Some(limit_resume_mode),
            Self::Withheld(_) => None,
        }
    }

    pub const fn effective_limit_resume_mode_fail_closed(self) -> LimitResumeMode {
        match self {
            Self::Active {
                limit_resume_mode, ..
            } => limit_resume_mode,
            Self::Withheld(_) => LimitResumeMode::Manual,
        }
    }

    pub const fn allows_auto_resume(self) -> bool {
        matches!(
            self,
            Self::Active {
                limit_resume_mode: LimitResumeMode::AutoResume,
                ..
            }
        )
    }

    pub const fn allows_notify(self) -> bool {
        matches!(
            self,
            Self::Active {
                limit_resume_mode: LimitResumeMode::Notify,
                ..
            }
        )
    }

    pub const fn block_reason(self) -> Option<LimitResumePolicyBlockReason> {
        match self {
            Self::Active { .. } => None,
            Self::Withheld(reason) => Some(reason),
        }
    }

    pub const fn is_withheld(self) -> bool {
        matches!(self, Self::Withheld(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitResumePatchEffect {
    pub prev_auto_retry: bool,
    pub next_auto_retry: bool,
    pub prev_mode: LimitResumeMode,
    pub next_mode: LimitResumeMode,
    pub legacy_auto_retry_write: bool,
    pub close_pending_exec_resumes: bool,
    pub close_pending_notifications: bool,
    pub revoke_single_exec_grants: bool,
    pub revoke_single_notify_grants: bool,
}

impl LimitResumePatchEffect {
    pub const fn is_downgrade(self) -> bool {
        self.close_pending_exec_resumes || self.close_pending_notifications
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyServerRollbackRecord {
    pub schema: u32,
    pub active: bool,
    pub origin: String,
    pub pre_rollback_auto_retry: bool,
    pub pre_rollback_limit_resume_mode: LimitResumeMode,
    pub pre_rollback_limit_resume_mode_explicit: bool,
    pub combined_legacy_auto_retry: bool,
    pub settings_generation: u64,
    pub baseline_events_max_seq: i64,
    pub expected_legacy_settings_sha256: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyServerRollbackReport {
    pub record: LegacyServerRollbackRecord,
    pub closed_unconsented_exec_resumes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyRollbackReconcileOutcome {
    PreservedUnchanged,
    AppliedVerifiedLegacyChanges,
    ClosedToManualUnverifiable,
    ClosedToManualAfterLegacyDisable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LegacyRollbackReconcileReport {
    NotRolledBack,
    Reconciled {
        outcome: LegacyRollbackReconcileOutcome,
        auto_retry: bool,
        limit_resume_mode: LimitResumeMode,
        closed_pending_exec_resumes: usize,
        settings_generation: u64,
    },
}

pub fn probe_limit_resume_install_origin(
    db_existed_before_open: bool,
    has_existing_user_tables: bool,
    data_dir: Option<&Path>,
) -> LimitResumeInstallOrigin {
    let Some(dir) = data_dir else {
        return LimitResumeInstallOrigin::Unknown;
    };
    let mut existing_artifact = db_existed_before_open || has_existing_user_tables;
    for filename in ["settings.json", "desk.db", "codeden.db"] {
        match dir.join(filename).try_exists() {
            Ok(true) => existing_artifact = true,
            Ok(false) => {}
            Err(_) => return LimitResumeInstallOrigin::Unknown,
        }
    }
    if existing_artifact {
        LimitResumeInstallOrigin::VerifiedExistingInstall
    } else {
        LimitResumeInstallOrigin::VerifiedNewInstall
    }
}

pub fn patch_requests_limit_resume_auto_resume(patch: &Value) -> bool {
    patch
        .get("sessions")
        .and_then(Value::as_object)
        .and_then(|sessions| sessions.get("limitResumeMode"))
        .and_then(Value::as_str)
        == Some(LimitResumeMode::AutoResume.as_str())
}

pub fn validate_persisted_sessions_section(settings: &Value) -> Result<(), DbError> {
    let Some(sessions) = settings.get("sessions") else {
        return Ok(());
    };
    let obj = sessions
        .as_object()
        .ok_or_else(|| invalid_settings_patch("sessions must be an object"))?;
    if obj.get("autoRetry").is_some_and(|v| !v.is_boolean()) {
        return Err(invalid_settings_patch(
            "sessions.autoRetry must be a boolean",
        ));
    }
    if let Some(mode) = obj.get("limitResumeMode")
        && mode.as_str().and_then(LimitResumeMode::parse).is_none()
    {
        return Err(invalid_settings_patch(
            "sessions.limitResumeMode must be manual, notify, or auto_resume",
        ));
    }
    Ok(())
}

pub fn read_persisted_auto_retry(settings: &Value) -> bool {
    settings
        .get("sessions")
        .and_then(Value::as_object)
        .and_then(|o| o.get("autoRetry"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

pub fn read_persisted_limit_resume_mode(settings: &Value) -> Option<LimitResumeMode> {
    settings
        .get("sessions")
        .and_then(Value::as_object)
        .and_then(|o| o.get("limitResumeMode"))
        .and_then(Value::as_str)
        .and_then(LimitResumeMode::parse)
}

pub fn resolve_sessions_limit_policy(
    settings: &Value,
    origin: LimitResumeInstallOrigin,
) -> EffectiveSessionsLimitPolicy {
    if !settings.is_object()
        || crate::settings_contract::validate_settings_versions(settings).is_err()
        || validate_persisted_sessions_section(settings).is_err()
    {
        return EffectiveSessionsLimitPolicy::Withheld(
            LimitResumePolicyBlockReason::SettingsUnreadable,
        );
    }
    if origin == LimitResumeInstallOrigin::Unknown {
        return EffectiveSessionsLimitPolicy::Withheld(
            LimitResumePolicyBlockReason::InstallOriginUnknown,
        );
    }
    let auto_retry = read_persisted_auto_retry(settings);
    if let Some(explicit) = read_persisted_limit_resume_mode(settings) {
        return EffectiveSessionsLimitPolicy::Active {
            auto_retry,
            limit_resume_mode: explicit,
            explicit_limit_resume_mode: true,
        };
    }
    let inferred = match origin {
        LimitResumeInstallOrigin::VerifiedNewInstall => LimitResumeMode::Notify,
        LimitResumeInstallOrigin::VerifiedExistingInstall => {
            if auto_retry {
                LimitResumeMode::AutoResume
            } else {
                LimitResumeMode::Manual
            }
        }
        LimitResumeInstallOrigin::OwnerConfirmed => LimitResumeMode::Manual,
        LimitResumeInstallOrigin::Unknown => {
            return EffectiveSessionsLimitPolicy::Withheld(
                LimitResumePolicyBlockReason::InstallOriginUnknown,
            );
        }
    };
    EffectiveSessionsLimitPolicy::Active {
        auto_retry,
        limit_resume_mode: inferred,
        explicit_limit_resume_mode: false,
    }
}

pub fn try_resolve_sessions_limit_policy(
    data_dir: &Path,
    origin: LimitResumeInstallOrigin,
) -> EffectiveSessionsLimitPolicy {
    let Ok(persisted) = try_read_persisted_settings_json(data_dir) else {
        return EffectiveSessionsLimitPolicy::Withheld(
            LimitResumePolicyBlockReason::SettingsUnreadable,
        );
    };
    resolve_sessions_limit_policy(&persisted, origin)
}

fn pin_sessions_limit_resume_mode(settings: &mut Value, mode: LimitResumeMode) {
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    if !root.get("sessions").is_some_and(Value::is_object) {
        root.insert("sessions".to_string(), json!({}));
    }
    if let Some(sessions) = root.get_mut("sessions").and_then(Value::as_object_mut) {
        sessions.insert(
            "limitResumeMode".to_string(),
            Value::String(mode.as_str().to_string()),
        );
    }
}

pub fn settle_sessions_limit_resume_on_patch(
    prev_persisted: &Value,
    merged: &mut Value,
    patch: &Value,
    origin: LimitResumeInstallOrigin,
) -> Result<LimitResumePatchEffect, DbError> {
    let prev_policy = resolve_sessions_limit_policy(prev_persisted, origin);
    let (prev_auto_retry, prev_mode, prev_explicit) = match prev_policy {
        EffectiveSessionsLimitPolicy::Active {
            auto_retry,
            limit_resume_mode,
            explicit_limit_resume_mode,
        } => (auto_retry, limit_resume_mode, explicit_limit_resume_mode),
        EffectiveSessionsLimitPolicy::Withheld(
            LimitResumePolicyBlockReason::InstallOriginUnknown,
        ) => {
            return Err(DbError::Conflict {
                code: "install_origin_unknown",
                message: "Cannot save settings while installation origin is unverified".into(),
            });
        }
        EffectiveSessionsLimitPolicy::Withheld(_) => {
            return Err(invalid_settings_patch(
                "Persisted sessions settings are invalid",
            ));
        }
    };

    let patch_sessions = match patch.get("sessions") {
        None => None,
        Some(Value::Object(obj)) => Some(obj),
        Some(_) => return Err(invalid_settings_patch("sessions must be an object")),
    };
    let patch_auto_retry = match patch_sessions.and_then(|s| s.get("autoRetry")) {
        None => None,
        Some(v) => Some(
            v.as_bool()
                .ok_or_else(|| invalid_settings_patch("sessions.autoRetry must be a boolean"))?,
        ),
    };
    let patch_limit_mode = match patch_sessions.and_then(|s| s.get("limitResumeMode")) {
        None => None,
        Some(v) => Some(v.as_str().and_then(LimitResumeMode::parse).ok_or_else(|| {
            invalid_settings_patch(
                "sessions.limitResumeMode must be manual, notify, or auto_resume",
            )
        })?),
    };

    let (
        next_auto_retry,
        next_mode,
        pin_mode,
        legacy_auto_retry_write,
        close_pending_exec_resumes,
        close_pending_notifications,
    ) = match (patch_auto_retry, patch_limit_mode) {
        (auto_opt, Some(explicit_mode)) => {
            let next_auto = auto_opt.unwrap_or(prev_auto_retry);
            let close_exec = matches!(
                (prev_mode, explicit_mode),
                (
                    LimitResumeMode::AutoResume,
                    LimitResumeMode::Notify | LimitResumeMode::Manual
                ) | (LimitResumeMode::Notify, LimitResumeMode::Manual)
            );
            (
                next_auto,
                explicit_mode,
                Some(explicit_mode),
                false,
                close_exec,
                close_exec,
            )
        }
        (Some(true), None) => {
            let pin = (prev_mode != LimitResumeMode::AutoResume).then_some(prev_mode);
            (true, prev_mode, pin, true, false, false)
        }
        (Some(false), None) => {
            let next_mode = match prev_mode {
                LimitResumeMode::AutoResume => LimitResumeMode::Manual,
                other => other,
            };
            (
                false,
                next_mode,
                Some(next_mode),
                true,
                true,
                prev_mode == LimitResumeMode::AutoResume,
            )
        }
        (None, None) => {
            let pin = (origin == LimitResumeInstallOrigin::VerifiedNewInstall && !prev_explicit)
                .then_some(LimitResumeMode::Notify);
            (prev_auto_retry, prev_mode, pin, false, false, false)
        }
    };

    if let Some(mode) = pin_mode {
        pin_sessions_limit_resume_mode(merged, mode);
    }

    Ok(LimitResumePatchEffect {
        prev_auto_retry,
        next_auto_retry,
        prev_mode,
        next_mode,
        legacy_auto_retry_write,
        close_pending_exec_resumes,
        close_pending_notifications,
        revoke_single_exec_grants: close_pending_exec_resumes,
        revoke_single_notify_grants: close_pending_notifications,
    })
}

pub fn ensure_limit_resume_policy_for_initial_seed(
    settings: &mut Value,
    origin: LimitResumeInstallOrigin,
) -> Result<(), DbError> {
    if origin == LimitResumeInstallOrigin::Unknown {
        return Err(DbError::Conflict {
            code: "install_origin_unknown",
            message: "Cannot seed settings while installation origin is unverified".into(),
        });
    }
    validate_persisted_sessions_section(settings)?;
    if read_persisted_limit_resume_mode(settings).is_none() {
        match origin {
            LimitResumeInstallOrigin::VerifiedNewInstall => {
                pin_sessions_limit_resume_mode(settings, LimitResumeMode::Notify);
            }
            LimitResumeInstallOrigin::OwnerConfirmed => {
                pin_sessions_limit_resume_mode(settings, LimitResumeMode::Manual);
            }
            LimitResumeInstallOrigin::VerifiedExistingInstall
            | LimitResumeInstallOrigin::Unknown => {}
        }
    }
    Ok(())
}

fn apply_projected_sessions_limit_policy(view: &mut Value, policy: EffectiveSessionsLimitPolicy) {
    let continues_after_restart = read_continue_after_restart(view);
    let team_turn_limit = read_team_turn_limit(view);
    let Some(root) = view.as_object_mut() else {
        return;
    };
    if !root.get("sessions").is_some_and(Value::is_object) {
        root.insert("sessions".to_string(), json!({}));
    }
    if let Some(sessions) = root.get_mut("sessions").and_then(Value::as_object_mut) {
        sessions.insert(
            "autoRetry".to_string(),
            Value::Bool(policy.transient_auto_retry_enabled()),
        );
        sessions.insert(
            "limitResumeMode".to_string(),
            Value::String(
                policy
                    .effective_limit_resume_mode_fail_closed()
                    .as_str()
                    .to_string(),
            ),
        );
        sessions.insert(
            "continueAfterRestart".to_string(),
            Value::Bool(continues_after_restart),
        );
        sessions.insert("teamTurnLimit".to_string(), json!(team_turn_limit));
    }
}

pub fn project_settings_for_read_with_limit_resume_policy(
    raw: &Value,
    policy: EffectiveSessionsLimitPolicy,
) -> Value {
    let mut view = project_settings_for_read(raw);
    apply_projected_sessions_limit_policy(&mut view, policy);
    view
}

pub fn project_settings_for_read_with_reply_style_and_limit_resume_policy(
    raw: &Value,
    reply_style_enabled: bool,
    policy: EffectiveSessionsLimitPolicy,
) -> Value {
    let mut view = project_settings_for_read_with_reply_style(raw, reply_style_enabled);
    apply_projected_sessions_limit_policy(&mut view, policy);
    view
}

pub fn read_continue_after_restart(settings: &Value) -> bool {
    match settings.get("sessions") {
        None => true,
        Some(Value::Object(sessions)) => match sessions.get("continueAfterRestart") {
            None => true,
            Some(chosen) => chosen.as_bool().unwrap_or(false),
        },
        Some(_) => false,
    }
}

fn parse_team_turn_limit(value: &Value) -> Option<usize> {
    value
        .as_u64()
        .filter(|limit| TEAM_TURN_LIMITS.contains(limit))
        .and_then(|limit| usize::try_from(limit).ok())
}

pub(crate) fn is_valid_team_turn_limit(value: &Value) -> bool {
    parse_team_turn_limit(value).is_some()
}

pub fn read_team_turn_limit(settings: &Value) -> usize {
    settings
        .get("sessions")
        .and_then(|sessions| sessions.get("teamTurnLimit"))
        .and_then(parse_team_turn_limit)
        .unwrap_or(DEFAULT_TEAM_TURN_LIMIT)
}

pub(crate) fn validate_team_turn_limit(
    sessions: &serde_json::Map<String, Value>,
) -> Result<(), DbError> {
    if sessions
        .get("teamTurnLimit")
        .is_some_and(|limit| !is_valid_team_turn_limit(limit))
    {
        return Err(invalid_settings_patch(
            "sessions.teamTurnLimit must be an integer from 1 to 8",
        ));
    }
    Ok(())
}

pub fn read_desktop_keep_awake(settings: &Value) -> bool {
    settings
        .get("desktop")
        .and_then(Value::as_object)
        .and_then(|o| o.get("keepAwake"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

fn is_forbidden_http_endpoint_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1")
        || [
            ".local",
            ".localhost",
            ".ts.net",
            ".home.arpa",
            ".internal",
            ".lan",
        ]
        .iter()
        .any(|suffix| host.ends_with(suffix))
}

/// Validates a strict lowercase public DNS hostname for `providers.httpEndpointHosts`.
pub fn is_valid_http_endpoint_host(raw: &str) -> bool {
    if raw.is_empty()
        || raw.len() > 253
        || raw.contains("://")
        || raw.contains('/')
        || raw.contains(':')
        || raw.contains('*')
        || raw != raw.to_ascii_lowercase()
        || is_forbidden_http_endpoint_host(raw)
    {
        return false;
    }
    let labels: Vec<&str> = raw.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    for label in &labels {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        let bytes = label.as_bytes();
        if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
            return false;
        }
        if !bytes[bytes.len() - 1].is_ascii_lowercase() && !bytes[bytes.len() - 1].is_ascii_digit()
        {
            return false;
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        {
            return false;
        }
    }
    let tld = labels[labels.len() - 1];
    (tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_lowercase()))
        || (tld.starts_with("xn--") && tld.len() >= 6)
}

/// Reads normalized `providers.httpEndpointHosts` from `settings.json`.
pub fn read_http_endpoint_hosts(settings: &Value) -> Vec<String> {
    settings
        .get("providers")
        .and_then(|p| p.get("httpEndpointHosts"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| is_valid_http_endpoint_host(s))
                .collect()
        })
        .unwrap_or_default()
}

pub fn read_mcp_remote_registry_hosts(data_dir: &Path) -> Result<Vec<String>, DbError> {
    let settings = try_read_persisted_settings_json(data_dir)?;
    let invalid = || invalid_settings_patch("Saved mcp.remoteRegistryHosts is not a list of hosts");
    let Some(mcp) = settings.get("mcp") else {
        return Ok(Vec::new());
    };
    let Some(hosts) = mcp
        .as_object()
        .ok_or_else(invalid)?
        .get("remoteRegistryHosts")
    else {
        return Ok(Vec::new());
    };
    hosts
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|host| {
            host.as_str()
                .filter(|raw| is_valid_http_endpoint_host(raw))
                .map(ToString::to_string)
                .ok_or_else(invalid)
        })
        .collect()
}

/// Enforces `providers.httpEndpointHosts` on remote provider endpoint URLs when configured.
pub fn check_endpoint_url_against_hosts(
    endpoint_url: &str,
    allowed_hosts: &[String],
) -> Result<(), String> {
    if allowed_hosts.is_empty() {
        return Ok(());
    }
    let trimmed = endpoint_url.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err("Provider endpointUrl must include a scheme".to_string());
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_raw = if let Some(inner) = authority.strip_prefix('[') {
        inner.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    let host = host_raw.to_ascii_lowercase();
    if matches!(host.as_str(), "localhost" | "127.0.0.1" | "::1") {
        return Ok(());
    }
    if !scheme.eq_ignore_ascii_case("https") {
        return Err(format!(
            "Remote endpoint '{trimmed}' must use HTTPS when providers.httpEndpointHosts is configured"
        ));
    }
    if allowed_hosts.iter().any(|allowed| allowed == &host) {
        return Ok(());
    }
    Err(format!(
        "Remote provider endpoint host '{host}' is not listed in providers.httpEndpointHosts"
    ))
}

pub const SETTINGS_SCHEMA_VERSION: u64 = 1;

pub fn read_settings_schema_version(settings: &Value) -> Result<u64, DbError> {
    match settings.get("version") {
        None => Ok(SETTINGS_SCHEMA_VERSION),
        Some(v) if v.as_u64() == Some(SETTINGS_SCHEMA_VERSION) => Ok(SETTINGS_SCHEMA_VERSION),
        Some(_) => Err(invalid_settings_patch(format!(
            "version must be {SETTINGS_SCHEMA_VERSION}"
        ))),
    }
}

pub fn normalize_theme_mode(raw: Option<&str>) -> Option<&'static str> {
    let norm = raw?.trim().to_ascii_lowercase();
    match norm.as_str() {
        "system" => Some("system"),
        "dark" => Some("dark"),
        "light" => Some("light"),
        _ => None,
    }
}

pub fn normalize_ui_locale(raw: Option<&str>) -> Option<&'static str> {
    let norm = raw?.trim().to_ascii_lowercase();
    match norm.as_str() {
        "ko" => Some("ko"),
        "en" => Some("en"),
        _ => None,
    }
}

pub fn read_theme_mode(settings: &Value) -> &'static str {
    normalize_theme_mode(
        settings
            .get("appearance")
            .and_then(|app| app.get("theme"))
            .and_then(Value::as_str),
    )
    .or_else(|| normalize_theme_mode(settings.get("theme").and_then(Value::as_str)))
    .unwrap_or("system")
}

pub fn read_ui_locale(settings: &Value) -> &'static str {
    normalize_ui_locale(
        settings
            .get("appearance")
            .and_then(|app| app.get("language"))
            .and_then(Value::as_str),
    )
    .or_else(|| normalize_ui_locale(settings.get("locale").and_then(Value::as_str)))
    .unwrap_or("ko")
}

pub fn read_project_settings_entry<'a>(
    settings: &'a Value,
    project_id: &str,
) -> Option<&'a Map<String, Value>> {
    let pid = project_id.trim();
    if pid.is_empty() {
        return None;
    }
    settings
        .get("projects")
        .and_then(|projects| projects.get(pid))
        .and_then(Value::as_object)
}

pub fn sync_appearance_fields(settings: &mut Value, source_patch: Option<&Value>) {
    let patch_theme = source_patch.and_then(|p| {
        normalize_theme_mode(
            p.get("appearance")
                .and_then(|a| a.get("theme"))
                .and_then(Value::as_str),
        )
        .or_else(|| normalize_theme_mode(p.get("theme").and_then(Value::as_str)))
    });
    let patch_locale = source_patch.and_then(|p| {
        normalize_ui_locale(
            p.get("appearance")
                .and_then(|a| a.get("language"))
                .and_then(Value::as_str),
        )
        .or_else(|| normalize_ui_locale(p.get("locale").and_then(Value::as_str)))
    });
    let resolved_theme = patch_theme.unwrap_or_else(|| read_theme_mode(settings));
    let resolved_locale = patch_locale.unwrap_or_else(|| read_ui_locale(settings));
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    root.insert(
        "theme".to_string(),
        Value::String(resolved_theme.to_string()),
    );
    root.insert(
        "locale".to_string(),
        Value::String(resolved_locale.to_string()),
    );
    if !root.get("appearance").is_some_and(Value::is_object) {
        root.insert("appearance".to_string(), json!({}));
    }
    if let Some(app_obj) = root.get_mut("appearance").and_then(Value::as_object_mut) {
        app_obj.insert(
            "theme".to_string(),
            Value::String(resolved_theme.to_string()),
        );
        app_obj.insert(
            "language".to_string(),
            Value::String(resolved_locale.to_string()),
        );
    }
}

fn normalize_projects_in_place(settings: &mut Value) {
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    if !root.get("projects").is_some_and(Value::is_object) {
        root.insert("projects".to_string(), json!({}));
    }
}

fn validate_project_override_entry(
    pid: &str,
    entry: &Value,
    is_patch: bool,
) -> Result<(), DbError> {
    if entry.is_null() {
        return Ok(());
    }
    let obj = require_settings_object(entry, &format!("projects.{pid}"))?;
    if let Some(cc) = obj.get("completionChecks") {
        if is_patch {
            return Err(invalid_settings_patch(format!(
                "projects.{pid}.completionChecks cannot be modified via PATCH /api/settings"
            )));
        }
        if !cc.is_null() {
            af_desk_db_core::validate_completion_checks_setting(pid, cc)?;
        }
    }
    if let Some(autonomy) = obj.get("autonomy")
        && !autonomy.is_null()
        && autonomy
            .as_str()
            .and_then(|s| normalize_autonomy_level(Some(s)))
            .is_none()
    {
        return Err(invalid_settings_patch(format!(
            "projects.{pid}.autonomy must be read_only, supervised, auto, full, or null"
        )));
    }
    for key in ["provider", "defaultProvider"] {
        if let Some(prov) = obj.get(key)
            && !prov.is_null()
        {
            let Some(raw) = prov.as_str().map(str::trim) else {
                return Err(invalid_settings_patch(format!(
                    "projects.{pid}.{key} must be a provider string or null"
                )));
            };
            let norm = normalize_provider_id(raw);
            if !raw.eq_ignore_ascii_case("auto") && !is_known_provider_id(norm) {
                return Err(invalid_settings_patch(format!(
                    "projects.{pid}.{key} has unknown provider '{raw}'"
                )));
            }
        }
    }
    for key in ["model", "effort"] {
        if let Some(v) = obj.get(key)
            && !v.is_null()
            && !v.is_string()
        {
            return Err(invalid_settings_patch(format!(
                "projects.{pid}.{key} must be a string or null"
            )));
        }
    }
    if is_patch && obj.contains_key(PROJECT_APPROVED_SKILLS_PINS_KEY) {
        return Err(invalid_settings_patch(format!(
            "projects.{pid}.{PROJECT_APPROVED_SKILLS_PINS_KEY} is managed by the server"
        )));
    }
    if is_patch
        && obj
            .get(PROJECT_APPROVED_SKILLS_VERSION_KEY)
            .is_some_and(|v| !is_valid_project_skill_approval_version(v))
    {
        return Err(invalid_settings_patch(format!(
            "projects.{pid}.{PROJECT_APPROVED_SKILLS_VERSION_KEY} must be a non-negative integer"
        )));
    }
    Ok(())
}

fn invalid_settings_patch(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: "invalid_settings_patch",
        message: message.into(),
    }
}

fn require_settings_object<'a>(
    val: &'a Value,
    name: &str,
) -> Result<&'a Map<String, Value>, DbError> {
    val.as_object()
        .ok_or_else(|| invalid_settings_patch(format!("{name} must be an object")))
}

fn validate_runtime_settings_sections(patch: &Value) -> Result<(), DbError> {
    if let Some(ts) = patch.get("tokenSaver") {
        let obj = require_settings_object(ts, "tokenSaver")?;
        if let Some(def) = obj.get("default")
            && def
                .as_str()
                .is_none_or(|s| TokenSaverLevel::parse(s).is_none())
        {
            return Err(invalid_settings_patch(
                "tokenSaver.default must be off, lite, full, or ultra",
            ));
        }
        if let Some(roles) = obj.get("roles") {
            for (k, v) in require_settings_object(roles, "tokenSaver.roles")? {
                if !v.is_null()
                    && v.as_str()
                        .is_none_or(|s| TokenSaverLevel::parse(s).is_none())
                {
                    return Err(invalid_settings_patch(format!(
                        "tokenSaver.roles.{k} must be off, lite, full, ultra, or null"
                    )));
                }
            }
        }
        if let Some(projs) = obj.get("projects") {
            for (pid, v) in require_settings_object(projs, "tokenSaver.projects")? {
                if v.is_null() {
                    continue;
                }
                let ok = v.as_object().is_some_and(|o| {
                    o.get("level")
                        .and_then(Value::as_str)
                        .is_some_and(|s| TokenSaverLevel::parse(s).is_some())
                });
                if !ok {
                    return Err(invalid_settings_patch(format!(
                        "tokenSaver.projects.{pid}.level must be off, lite, full, or ultra"
                    )));
                }
            }
        }
    }
    if let Some(auto) = patch.get("automations") {
        let obj = require_settings_object(auto, "automations")?;
        if obj.get("enabled").is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_settings_patch(
                "automations.enabled must be a boolean",
            ));
        }
    }
    if let Some(wt) = patch.get("worktrees") {
        let obj = require_settings_object(wt, "worktrees")?;
        if obj.get("cleanup").is_some_and(|v| !v.is_boolean()) {
            return Err(invalid_settings_patch(
                "worktrees.cleanup must be a boolean",
            ));
        }
        if let Some(days) = obj.get("afterDays")
            && !days.as_u64().is_some_and(|d| (1..=365).contains(&d))
        {
            return Err(invalid_settings_patch(
                "worktrees.afterDays must be an integer between 1 and 365",
            ));
        }
    }
    if let Some(lsp) = patch.get("lsp") {
        let obj = require_settings_object(lsp, "lsp")?;
        for field in LSP_OPT_IN_BOOL_KEYS {
            if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_settings_patch(format!(
                    "lsp.{field} must be a boolean"
                )));
            }
        }
    }
    if let Some(sess) = patch.get("sessions") {
        let obj = require_settings_object(sess, "sessions")?;
        validate_team_turn_limit(obj)?;
        for field in SESSIONS_BOOL_KEYS {
            if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_settings_patch(format!(
                    "sessions.{field} must be a boolean"
                )));
            }
        }
        if let Some(mode) = obj.get("limitResumeMode")
            && mode.as_str().and_then(LimitResumeMode::parse).is_none()
        {
            return Err(invalid_settings_patch(
                "sessions.limitResumeMode must be manual, notify, or auto_resume",
            ));
        }
    }
    if let Some(bots) = patch.get("bots") {
        let obj = require_settings_object(bots, "bots")?;
        for field in BOTS_OPT_IN_BOOL_KEYS {
            if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_settings_patch(format!(
                    "bots.{field} must be a boolean"
                )));
            }
        }
    }
    if let Some(usage) = patch.get("usage") {
        let obj = require_settings_object(usage, "usage")?;
        for field in ["budgets", "prices"] {
            if obj.get(field).is_some_and(|v| !v.is_array()) {
                return Err(invalid_settings_patch(format!(
                    "usage.{field} must be an array"
                )));
            }
        }
    }
    crate::settings_contract::validate_settings_versions(patch)?;
    if let Some(theme) = patch.get("theme")
        && theme
            .as_str()
            .is_none_or(|s| normalize_theme_mode(Some(s)).is_none())
    {
        return Err(invalid_settings_patch(
            "theme must be system, dark, or light",
        ));
    }
    if let Some(locale) = patch.get("locale")
        && locale
            .as_str()
            .is_none_or(|s| normalize_ui_locale(Some(s)).is_none())
    {
        return Err(invalid_settings_patch("locale must be ko or en"));
    }
    if let Some(appearance) = patch.get("appearance")
        && !appearance.is_null()
    {
        let obj = require_settings_object(appearance, "appearance")?;
        if let Some(theme) = obj.get("theme")
            && theme
                .as_str()
                .is_none_or(|s| normalize_theme_mode(Some(s)).is_none())
        {
            return Err(invalid_settings_patch(
                "appearance.theme must be system, dark, or light",
            ));
        }
        if let Some(lang) = obj.get("language")
            && lang
                .as_str()
                .is_none_or(|s| normalize_ui_locale(Some(s)).is_none())
        {
            return Err(invalid_settings_patch(
                "appearance.language must be ko or en",
            ));
        }
    }
    if let Some(autonomy) = patch.get("autonomy") {
        let obj = require_settings_object(autonomy, "autonomy")?;
        if let Some(val) = obj.get("default")
            && val
                .as_str()
                .and_then(|s| normalize_autonomy_level(Some(s)))
                .is_none()
        {
            return Err(invalid_settings_patch(
                "autonomy.default must be read_only, supervised, auto, or full",
            ));
        }
        for field in ["ownerCap", "unattendedCap"] {
            if let Some(val) = obj.get(field)
                && !val.is_null()
                && val
                    .as_str()
                    .and_then(|s| normalize_autonomy_level(Some(s)))
                    .is_none()
            {
                return Err(invalid_settings_patch(format!(
                    "autonomy.{field} must be read_only, supervised, auto, full, or null"
                )));
            }
        }
    }
    if let Some(projects) = patch.get("projects") {
        let map = require_settings_object(projects, "projects")?;
        for (pid, entry) in map {
            validate_project_override_entry(pid, entry, true)?;
        }
    }
    Ok(())
}

pub fn normalize_provider_id(id: &str) -> &str {
    af_protocol::providers::canonical_provider_id(id)
}

pub fn is_direct_api_runtime_id(id: &str) -> bool {
    af_protocol::capabilities::CapabilityId::for_direct_api_runtime(id)
        .and_then(af_protocol::capabilities::CapabilityId::direct_api_runtime_id)
        == Some(id)
}

pub fn is_known_provider_id(id: &str) -> bool {
    KNOWN_PROVIDER_IDS.contains(&id)
}

pub fn is_registered_provider_id(id: &str) -> bool {
    ProviderId::ALL.iter().any(|provider| provider.id() == id)
}

pub fn is_provider_disabled(id: &str, disabled: &[String]) -> bool {
    let norm = normalize_provider_id(id);
    !norm.is_empty()
        && disabled
            .iter()
            .any(|entry| normalize_provider_id(entry) == norm)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionAutoCompactOverride {
    Inherit,
    ProviderDelegated,
    ThresholdPercent(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCompactionThreshold {
    pub owner: &'static str,
    pub source: &'static str,
    pub inherited_from: Option<&'static str>,
    pub threshold_percent: Option<u8>,
    pub threshold_tokens: Option<i64>,
}

fn parse_threshold_percent_value(val: &Value, field: &str) -> Result<Option<u8>, DbError> {
    if val.is_null() {
        return Ok(None);
    }
    let Some(raw) = val.as_i64() else {
        return Err(DbError::InvalidInput {
            code: "invalid_compaction_threshold",
            message: format!("{field} must be an integer between 1 and 100 or null"),
        });
    };
    if !(1..=100).contains(&raw) {
        return Err(DbError::InvalidInput {
            code: "invalid_compaction_threshold",
            message: format!("{field} must be an integer between 1 and 100 or null"),
        });
    }
    Ok(Some(raw as u8))
}

fn validate_compaction_settings_patch(patch: &Value) -> Result<(), DbError> {
    if let Some(val) = patch.get("autoCompactThresholdPercent") {
        let _ = parse_threshold_percent_value(val, "autoCompactThresholdPercent")?;
    }
    if let Some(comp) = patch.get("compaction") {
        if comp.is_null() {
            return Ok(());
        }
        let Some(obj) = comp.as_object() else {
            return Err(DbError::InvalidInput {
                code: "invalid_compaction_threshold",
                message: "compaction must be a JSON object or null".to_string(),
            });
        };
        if let Some(val) = obj.get("autoCompactThresholdPercent") {
            let _ = parse_threshold_percent_value(val, "compaction.autoCompactThresholdPercent")?;
        }
    }
    Ok(())
}

pub fn sync_compaction_fields(settings: &mut Value, source_patch: Option<&Value>) {
    let patch_override: Option<Option<u8>> = source_patch.and_then(|patch| {
        if let Some(comp) = patch.get("compaction") {
            if comp.is_null() {
                return Some(None);
            }
            if let Some(val) = comp.get("autoCompactThresholdPercent") {
                return Some(
                    val.as_i64()
                        .filter(|v| (1..=100).contains(v))
                        .map(|v| v as u8),
                );
            }
        }
        patch.get("autoCompactThresholdPercent").map(|val| {
            val.as_i64()
                .filter(|v| (1..=100).contains(v))
                .map(|v| v as u8)
        })
    });
    let Some(resolved_pct) = patch_override else {
        return;
    };
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    match resolved_pct {
        Some(pct) => {
            root.insert("autoCompactThresholdPercent".to_string(), json!(pct));
            if !root.get("compaction").is_some_and(Value::is_object) {
                root.insert("compaction".to_string(), json!({}));
            }
            if let Some(comp_obj) = root.get_mut("compaction").and_then(Value::as_object_mut) {
                comp_obj.insert("autoCompactThresholdPercent".to_string(), json!(pct));
            }
        }
        None => {
            root.remove("autoCompactThresholdPercent");
            let remove_compaction =
                if let Some(comp_obj) = root.get_mut("compaction").and_then(Value::as_object_mut) {
                    comp_obj.remove("autoCompactThresholdPercent");
                    comp_obj.is_empty()
                } else {
                    root.get("compaction").is_some_and(Value::is_null)
                };
            if remove_compaction {
                root.remove("compaction");
            }
        }
    }
}

pub fn read_global_auto_compact_threshold_percent(data_dir: Option<&Path>) -> Option<u8> {
    let dir = data_dir?;
    let settings = read_settings_json(dir);
    let raw = settings
        .pointer("/compaction/autoCompactThresholdPercent")
        .or_else(|| settings.get("autoCompactThresholdPercent"))?;
    raw.as_i64()
        .filter(|v| (1..=100).contains(v))
        .map(|v| v as u8)
}

pub fn parse_session_auto_compact_override(start_meta: Option<&str>) -> SessionAutoCompactOverride {
    let Some(val) = start_meta
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return SessionAutoCompactOverride::Inherit;
    };
    if val
        .get("autoCompactMode")
        .and_then(Value::as_str)
        .is_some_and(|m| m.eq_ignore_ascii_case("provider"))
    {
        return SessionAutoCompactOverride::ProviderDelegated;
    }
    if let Some(pct) = val
        .get("autoCompactThresholdPercent")
        .and_then(Value::as_i64)
        .filter(|v| (1..=100).contains(v))
    {
        return SessionAutoCompactOverride::ThresholdPercent(pct as u8);
    }
    SessionAutoCompactOverride::Inherit
}

pub fn resolve_known_model_context_window(_provider: &str, model: Option<&str>) -> Option<i64> {
    af_protocol::providers::model_traits(model?).context_window
}

pub fn resolve_effective_compaction_threshold(
    role: &str,
    context_window_tokens: Option<i64>,
    session_override: SessionAutoCompactOverride,
    global_threshold_percent: Option<u8>,
) -> ResolvedCompactionThreshold {
    let compute_tokens = |pct: u8| {
        context_window_tokens
            .filter(|&w| w > 0)
            .map(|w| (w * i64::from(pct)) / 100)
    };
    match session_override {
        SessionAutoCompactOverride::ThresholdPercent(pct) => ResolvedCompactionThreshold {
            owner: "session",
            source: "session_override",
            inherited_from: None,
            threshold_percent: Some(pct),
            threshold_tokens: compute_tokens(pct),
        },
        SessionAutoCompactOverride::ProviderDelegated => ResolvedCompactionThreshold {
            owner: "provider",
            source: "session_provider_delegation",
            inherited_from: None,
            threshold_percent: None,
            threshold_tokens: None,
        },
        SessionAutoCompactOverride::Inherit => {
            if let Some(pct) = global_threshold_percent {
                ResolvedCompactionThreshold {
                    owner: "user",
                    source: "user_setting",
                    inherited_from: Some("global"),
                    threshold_percent: Some(pct),
                    threshold_tokens: compute_tokens(pct),
                }
            } else {
                let is_pm = matches!(
                    role.trim().to_ascii_lowercase().as_str(),
                    "pm" | "orchestrator"
                );
                let default_pct = is_pm.then_some(75u8);
                ResolvedCompactionThreshold {
                    owner: "provider",
                    source: "provider_default",
                    inherited_from: Some("provider"),
                    threshold_percent: default_pct,
                    threshold_tokens: default_pct.and_then(compute_tokens),
                }
            }
        }
    }
}

pub fn parse_reply_style_patch(patch: &Value, is_owner: bool) -> Result<Option<bool>, DbError> {
    if patch.get("personalAssist").is_none() {
        return Ok(None);
    }
    if !is_owner {
        return Err(DbError::Forbidden {
            code: "owner_required",
            message: "Only the installation owner can change reply style settings.".into(),
        });
    }
    if patch == &json!({"personalAssist":{"replyStyleEnabled":true}}) {
        return Ok(Some(true));
    }
    if patch == &json!({"personalAssist":{"replyStyleEnabled":false}}) {
        return Ok(Some(false));
    }
    Err(DbError::InvalidInput {
        code: "invalid_settings_patch",
        message: "Set only personalAssist.replyStyleEnabled to a boolean.".into(),
    })
}

pub fn accepts_reply_style_disable(patch: &Value, is_owner: bool) -> Result<bool, DbError> {
    match parse_reply_style_patch(patch, is_owner)? {
        None => Ok(false),
        Some(false) => Ok(true),
        Some(true) => Err(DbError::Conflict {
            code: "reply_style_unavailable",
            message: "Reply style is not available in this release.".into(),
        }),
    }
}

pub fn validate_settings_patch(patch: &Value) -> Result<(), DbError> {
    if !patch.is_object()
        || patch.get("factory").is_some_and(|factory| {
            !factory.is_object()
                || factory.get("killSwitch").is_some()
                || factory.get("killSwitchRevision").is_some()
        })
    {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "Change the global stop setting through /api/factory/kill-switch".into(),
        });
    }
    if patch.get("setupCompleted").is_some_and(|v| !v.is_boolean()) {
        return Err(DbError::InvalidInput {
            code: "invalid_settings_patch",
            message: "setupCompleted must be a boolean".into(),
        });
    }
    if let Some(setup) = patch.get("setup") {
        let Some(setup_obj) = setup.as_object() else {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: "setup must be an object".into(),
            });
        };
        if setup_obj.get("completed").is_some_and(|v| !v.is_boolean()) {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: "setup.completed must be a boolean".into(),
            });
        }
        if setup_obj
            .get("completedAt")
            .is_some_and(|v| !v.is_null() && !v.is_string())
        {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: "setup.completedAt must be a string or null".into(),
            });
        }
    }
    validate_self_improvement_patch(patch)?;
    validate_response_style_patch(patch)?;
    validate_af_attach_patch(patch)?;
    validate_account_failover_patch(patch)?;
    validate_mobile_settings_patch(patch)?;
    validate_provider_policy_patch(patch)?;
    validate_compaction_settings_patch(patch)?;
    af_desk_db_core::validate_idle_compaction_patch(patch)?;
    validate_runtime_settings_sections(patch)?;
    validate_project_skill_approval_static_patch(patch)?;
    validate_skill_source_choices_patch(patch)?;
    if let Some(providers) = patch.get("providers") {
        let Some(obj) = providers.as_object() else {
            return Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                message: "providers must be a JSON object".to_string(),
            });
        };
        if let Some(hosts) = obj.get("httpEndpointHosts") {
            let Some(arr) = hosts.as_array() else {
                return Err(DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    message: "providers.httpEndpointHosts must be an array".to_string(),
                });
            };
            for item in arr {
                let Some(host) = item.as_str() else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        message: "providers.httpEndpointHosts entries must be strings".to_string(),
                    });
                };
                if !is_valid_http_endpoint_host(host) {
                    return Err(DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        message: format!("Invalid host in providers.httpEndpointHosts: '{host}'"),
                    });
                }
            }
        }
        if let Some(disabled) = obj.get("disabled") {
            let Some(arr) = disabled.as_array() else {
                return Err(DbError::InvalidInput {
                    code: "invalid_provider_id",
                    message: "providers.disabled must be an array of known provider IDs"
                        .to_string(),
                });
            };
            for item in arr {
                let Some(id) = item.as_str() else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_provider_id",
                        message: "providers.disabled entries must be strings".to_string(),
                    });
                };
                if !crate::settings_contract::is_disable_target(id) {
                    return Err(DbError::InvalidInput {
                        code: "invalid_provider_id",
                        message: format!("Invalid provider ID in providers.disabled: {id}"),
                    });
                }
            }
        }
    }
    crate::settings_contract::validate_settings_contract_patch(patch)?;
    Ok(())
}

pub fn validate_merged_settings(settings: &Value) -> Result<(), DbError> {
    validate_self_improvement_patch(settings)?;
    validate_account_failover_patch(settings)?;
    validate_mobile_settings_patch(settings)?;
    validate_provider_policy_patch(settings)?;
    validate_skill_source_choices_patch(settings)?;
    if let Some(usage) = settings.get("usage") {
        let obj = require_settings_object(usage, "usage")?;
        for field in ["budgets", "prices"] {
            if obj.get(field).is_some_and(|v| !v.is_array()) {
                return Err(invalid_settings_patch(format!(
                    "usage.{field} must be an array"
                )));
            }
        }
    }
    if let Some(projects) = settings.get("projects") {
        let map = require_settings_object(projects, "projects")?;
        for (pid, entry) in map {
            validate_project_override_entry(pid, entry, false)?;
        }
    }
    crate::settings_contract::validate_merged_settings_contract(settings)
}

pub fn sync_patch_touched_aliases(settings: &mut Value, patch: &Value) {
    let touches_response_style = patch.get("responseStyle").is_some();
    if touches_response_style {
        normalize_response_style_in_place(settings);
    }
    let touches_af_attach = patch
        .get("af")
        .and_then(Value::as_object)
        .is_some_and(|af| af.contains_key("attach"));
    if touches_af_attach {
        normalize_af_attach_in_place(settings);
    }
    let patch_theme = normalize_theme_mode(
        patch
            .get("appearance")
            .and_then(|a| a.get("theme"))
            .and_then(Value::as_str),
    )
    .or_else(|| normalize_theme_mode(patch.get("theme").and_then(Value::as_str)));
    let patch_locale = normalize_ui_locale(
        patch
            .get("appearance")
            .and_then(|a| a.get("language"))
            .and_then(Value::as_str),
    )
    .or_else(|| normalize_ui_locale(patch.get("locale").and_then(Value::as_str)));
    if let Some(root) = settings.as_object_mut() {
        if let Some(theme) = patch_theme {
            root.insert("theme".to_string(), Value::String(theme.to_string()));
            if !root.get("appearance").is_some_and(Value::is_object) {
                root.insert("appearance".to_string(), json!({}));
            }
            if let Some(app) = root.get_mut("appearance").and_then(Value::as_object_mut) {
                app.insert("theme".to_string(), Value::String(theme.to_string()));
            }
        }
        if let Some(locale) = patch_locale {
            root.insert("locale".to_string(), Value::String(locale.to_string()));
            if !root.get("appearance").is_some_and(Value::is_object) {
                root.insert("appearance".to_string(), json!({}));
            }
            if let Some(app) = root.get_mut("appearance").and_then(Value::as_object_mut) {
                app.insert("language".to_string(), Value::String(locale.to_string()));
            }
        }
    }
    let touches_setup = patch.get("setupCompleted").is_some() || patch.get("setup").is_some();
    if touches_setup {
        sync_setup_completion_fields(settings, Some(patch), true);
    }
    crate::settings_contract::normalize_workflow_defaults_providers_in_place(settings);
}

pub fn dedup_disabled_providers(settings: &mut Value) {
    let Some(arr) = settings
        .get_mut("providers")
        .and_then(Value::as_object_mut)
        .and_then(|obj| obj.get_mut("disabled"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    let mut seen: Vec<String> = Vec::with_capacity(arr.len());
    arr.retain(|entry| {
        let Some(id) = entry.as_str() else {
            return false;
        };
        if seen.iter().any(|existing| existing == id) {
            return false;
        }
        seen.push(id.to_string());
        true
    });
}

pub fn read_disabled_providers(data_dir: &Path) -> Vec<String> {
    disabled_providers_from_settings(&read_settings_json(data_dir))
}

pub fn disabled_providers_from_settings(settings: &Value) -> Vec<String> {
    settings
        .get("providers")
        .and_then(|p| p.get("disabled"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn resolve_enabled_provider(
    requested: Option<&str>,
    disabled: &[String],
    fallback_order: &[&str],
) -> Result<String, DbError> {
    let explicit = requested
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));
    if let Some(req) = explicit {
        let norm = normalize_provider_id(req);
        if is_provider_disabled(norm, disabled) {
            return Err(DbError::Conflict {
                code: "provider_disabled",
                message: format!("Provider '{norm}' is disabled in Settings -> Providers"),
            });
        }
        return Ok(norm.to_string());
    }
    for candidate in fallback_order {
        let trimmed = candidate.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            continue;
        }
        let norm = normalize_provider_id(trimmed);
        if !is_registered_provider_id(norm) {
            continue;
        }
        if is_provider_disabled(norm, disabled) {
            return Err(DbError::Conflict {
                code: "provider_disabled",
                message: format!("Provider '{norm}' is disabled in Settings -> Providers"),
            });
        }
        return Ok(norm.to_string());
    }
    Err(DbError::Conflict {
        code: "provider_disabled",
        message: "All providers are disabled in Settings -> Providers".to_string(),
    })
}

/// Normalizes an Option 1 workspace autonomy level (`read_only`, `supervised`, `auto`, or `full`).
pub use af_desk_db_core::normalize_autonomy_level;

pub fn requested_autonomy(body: &Value) -> Option<&'static str> {
    AutonomyLevel::from_str_lossy(body.get("autonomy").and_then(Value::as_str))
        .map(AutonomyLevel::as_str)
}

pub fn canonicalize_requested_autonomy(body: &mut Value) {
    let requested = requested_autonomy(body);
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    match requested {
        Some(level) => {
            obj.insert("autonomy".to_string(), Value::String(level.to_string()));
        }
        None => {
            obj.remove("autonomy");
        }
    }
}

pub fn read_owner_autonomy_cap(settings: &Value) -> Option<&'static str> {
    normalize_autonomy_level(
        settings
            .get("autonomy")
            .and_then(|a| a.get("ownerCap"))
            .and_then(Value::as_str),
    )
}

pub fn read_unattended_autonomy_cap(settings: &Value) -> Option<&'static str> {
    normalize_autonomy_level(
        settings
            .get("autonomy")
            .and_then(|a| a.get("unattendedCap"))
            .and_then(Value::as_str),
    )
}

pub fn read_blackbox_models(settings: &Value) -> Vec<String> {
    settings
        .get("providers")
        .and_then(|p| p.get("blackboxModels"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub use af_desk_db_core::is_unattended_started_by;

pub fn is_unattended_session_input(input: &Value) -> bool {
    let has_automation_run = input
        .get("automationRunId")
        .or_else(|| input.get("automation_run_id"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if has_automation_run {
        return true;
    }
    input.get("startedBy").is_some_and(is_unattended_started_by)
}

pub fn with_autonomy_explicit_meta(start_meta: Option<&Value>, explicit: bool) -> Value {
    let mut map = start_meta
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    map.insert("autonomyExplicit".to_string(), Value::Bool(explicit));
    Value::Object(map)
}

pub fn with_model_selection_explicit_meta(start_meta: Option<&Value>, explicit: bool) -> Value {
    let mut map = start_meta
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    map.insert("modelSelectionExplicit".to_string(), Value::Bool(explicit));
    Value::Object(map)
}

pub trait SessionProviderLookup {
    fn get_project(
        &self,
        project_id: &str,
    ) -> Result<af_desk_db_core::models::ProjectRecord, DbError>;
    fn list_provider_accounts(&self) -> Result<Vec<Value>, DbError>;
    fn get_provider_account(&self, account_id: &str) -> Result<Value, DbError>;
}

pub fn resolve_session_body_with_enabled_provider_with(
    db: &impl SessionProviderLookup,
    data_dir: &Path,
    role: &str,
    project_id: Option<&str>,
    preferred_provider: Option<&str>,
    body: &Value,
) -> Result<Value, DbError> {
    let settings = read_settings_json(data_dir);
    let disabled = disabled_providers_from_settings(&settings);
    resolve_session_body_from_settings_with(
        db,
        &settings,
        &disabled,
        role,
        project_id,
        preferred_provider,
        body,
    )
}

pub fn requested_session_provider(body: &Value) -> Option<&str> {
    body.get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
}

pub fn resolve_session_body_from_settings_with(
    db: &impl SessionProviderLookup,
    settings: &Value,
    disabled: &[String],
    role: &str,
    project_id: Option<&str>,
    preferred_provider: Option<&str>,
    body: &Value,
) -> Result<Value, DbError> {
    let requested = requested_session_provider(body);
    if let Some(req) = requested {
        let norm = normalize_provider_id(req);
        if !is_registered_provider_id(norm) {
            return Err(DbError::InvalidInput {
                code: "unknown_provider",
                message: format!("Unknown provider '{norm}'"),
            });
        }
    }

    let mut fallback: Vec<String> = Vec::new();
    let mut push_unique = |candidate: &str| {
        let trimmed = candidate.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            return;
        }
        let norm = normalize_provider_id(trimmed);
        if is_registered_provider_id(norm) && !fallback.iter().any(|existing| existing == norm) {
            fallback.push(norm.to_string());
        }
    };
    if let Some(pref) = preferred_provider {
        push_unique(pref);
    }
    let role_lc = role.trim().to_ascii_lowercase();
    let project_override = project_id.and_then(|pid| {
        settings
            .get("providers")
            .and_then(|p| p.get("projects"))
            .and_then(|projs| projs.get(pid))
            .and_then(Value::as_object)
    });
    let project_role_entry = project_override.and_then(|proj_obj| {
        proj_obj
            .get(role)
            .or_else(|| proj_obj.get(role_lc.as_str()))
            .and_then(Value::as_object)
    });
    if let Some(proj_role_prov) = project_role_entry
        .and_then(|o| o.get("provider"))
        .and_then(Value::as_str)
    {
        push_unique(proj_role_prov);
    }
    if let Some(ov_prov) = project_override
        .and_then(|o| o.get("provider"))
        .and_then(Value::as_str)
    {
        push_unique(ov_prov);
    }
    let project = project_id.and_then(|pid| db.get_project(pid).ok());
    if let Some(def) = project.as_ref().and_then(|p| p.default_provider.as_deref()) {
        push_unique(def);
    }
    let settings_project_entry =
        project_id.and_then(|pid| read_project_settings_entry(settings, pid));
    if let Some(proj_prov) = settings_project_entry.and_then(|entry| {
        entry
            .get("defaultProvider")
            .or_else(|| entry.get("provider"))
            .and_then(Value::as_str)
    }) {
        push_unique(proj_prov);
    }
    let role_entry = settings
        .get("providers")
        .and_then(|p| {
            p.get("roles")
                .and_then(|r| r.get(role).or_else(|| r.get(role_lc.as_str())))
                .or_else(|| p.get(role).or_else(|| p.get(role_lc.as_str())))
        })
        .and_then(Value::as_object);
    if let Some(role_prov) = role_entry
        .and_then(|r| r.get("provider"))
        .and_then(Value::as_str)
    {
        push_unique(role_prov);
    }
    for source in [settings, &Value::Null] {
        push_unique(&resolve_default_provider_for_kind(
            DefaultProviderKind::Session,
            source,
        ));
    }
    let fallback_refs: Vec<&str> = fallback.iter().map(String::as_str).collect();
    let chosen = resolve_enabled_provider(requested, disabled, &fallback_refs)?;

    let mut out = if body.is_object() {
        body.clone()
    } else {
        json!({})
    };
    let has_explicit_model = out
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|m| {
            !m.is_empty() && !m.eq_ignore_ascii_case("auto") && !m.eq_ignore_ascii_case("default")
        });
    let has_explicit_effort = out
        .get("effort")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|e| !e.is_empty());
    let source_matches_chosen = |entry: Option<&Map<String, Value>>| -> bool {
        let Some(obj) = entry else {
            return false;
        };
        match obj
            .get("provider")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        {
            Some(p) => normalize_provider_id(p) == chosen,
            None => true,
        }
    };
    let matched_defaults = [
        project_role_entry,
        project_override,
        settings_project_entry,
        role_entry,
    ]
    .into_iter()
    .flatten()
    .find(|entry| {
        if let Some(p) = entry
            .get("provider")
            .or_else(|| entry.get("defaultProvider"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        {
            normalize_provider_id(p) == chosen
        } else {
            source_matches_chosen(Some(entry))
        }
    });
    let default_account_id = matched_defaults
        .and_then(|d| d.get("accountId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(defaults) = matched_defaults
        && let Some(obj) = out.as_object_mut()
    {
        if !has_explicit_model
            && let Some(model) = defaults
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|m| {
                    !m.is_empty()
                        && !m.eq_ignore_ascii_case("auto")
                        && !m.eq_ignore_ascii_case("default")
                })
        {
            obj.insert("model".to_string(), Value::String(model.to_string()));
        }
        if !has_explicit_effort
            && let Some(effort) = defaults
                .get("effort")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|e| !e.is_empty())
        {
            obj.insert("effort".to_string(), Value::String(effort.to_string()));
        }
    }
    let resolved_account_id = resolve_session_account_id(db, &chosen, body, default_account_id);
    let is_pm_role = role.trim().eq_ignore_ascii_case("pm");
    let explicit_autonomy = normalize_autonomy_level(body.get("autonomy").and_then(Value::as_str));
    let unattended = is_unattended_session_input(body);
    let (resolved_autonomy, autonomy_explicit) = if let Some(explicit) = explicit_autonomy {
        (explicit, true)
    } else if is_pm_role {
        ("read_only", false)
    } else if unattended {
        ("supervised", false)
    } else {
        let project_autonomy = project
            .as_ref()
            .and_then(|p| normalize_autonomy_level(p.autonomy.as_deref()));
        let settings_project_autonomy = settings_project_entry
            .and_then(|entry| entry.get("autonomy").and_then(Value::as_str))
            .and_then(|raw| normalize_autonomy_level(Some(raw)));
        let settings_autonomy = normalize_autonomy_level(
            settings
                .get("autonomy")
                .and_then(|a| a.get("default"))
                .and_then(Value::as_str),
        );
        (
            project_autonomy
                .or(settings_project_autonomy)
                .or(settings_autonomy)
                .unwrap_or("auto"),
            false,
        )
    };
    if let Some(obj) = out.as_object_mut() {
        obj.insert("provider".to_string(), Value::String(chosen));
        match resolved_account_id {
            Some(aid) => {
                obj.insert("accountId".to_string(), Value::String(aid));
            }
            None => {
                obj.remove("accountId");
            }
        }
        obj.insert(
            "autonomy".to_string(),
            Value::String(resolved_autonomy.to_string()),
        );
        let next_meta = with_autonomy_explicit_meta(obj.get("startMeta"), autonomy_explicit);
        obj.insert("startMeta".to_string(), next_meta);
    }
    Ok(out)
}

fn is_host_default_account_alias(req_id: &str, norm_provider: &str) -> bool {
    let trimmed = req_id.trim();
    if trimmed.eq_ignore_ascii_case("default") {
        return true;
    }
    let provider_lc = norm_provider.to_ascii_lowercase();
    if provider_lc.is_empty()
        || af_protocol::capabilities::CapabilityId::for_direct_api_runtime(&provider_lc).is_some()
    {
        return false;
    }
    trimmed.strip_prefix("default:") == Some(provider_lc.as_str())
        || ProviderId::resolve(&provider_lc).is_some_and(|provider| {
            provider
                .registration()
                .matches_legacy_account_alias(trimmed)
        })
}

fn resolve_session_account_id(
    db: &impl SessionProviderLookup,
    provider: &str,
    body: &Value,
    default_account_id: Option<&str>,
) -> Option<String> {
    let norm_provider = normalize_provider_id(provider);
    let explicit = body
        .get("accountId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let requested = explicit.or(default_account_id);
    let Ok(accounts) = db.list_provider_accounts() else {
        return requested.map(ToString::to_string);
    };
    let matching_enabled: Vec<&Value> = accounts
        .iter()
        .filter(|acc| {
            acc.get("enabled").and_then(Value::as_bool) == Some(true)
                && acc
                    .get("providerKind")
                    .and_then(Value::as_str)
                    .is_some_and(|pk| normalize_provider_id(pk).eq_ignore_ascii_case(norm_provider))
        })
        .collect();
    let highest_priority = matching_enabled
        .first()
        .and_then(|acc| acc.get("id").and_then(Value::as_str))
        .map(ToString::to_string);
    match requested {
        Some(req_id) => {
            let is_alias = is_host_default_account_alias(req_id, norm_provider);
            let has_stored_row = is_alias
                && (accounts
                    .iter()
                    .any(|acc| acc.get("id").and_then(Value::as_str) == Some(req_id))
                    || !matches!(
                        db.get_provider_account(req_id),
                        Err(DbError::NotFound { .. })
                    ));
            if is_alias && !has_stored_row {
                highest_priority
            } else {
                Some(req_id.to_string())
            }
        }
        None => highest_priority,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsData {
    pub raw: Value,
}

pub fn default_settings_json() -> Value {
    json!({
        "version": 1,
        "setupCompleted": false,
        "setup": {
            "completed": false,
            "completedAt": null
        },
        "theme": "system",
        "locale": "ko",
        "responseStyle": {
            "preset": RESPONSE_STYLE_DEFAULT_PRESET,
            "customText": ""
        },
        "providers": {
            "disabled": [],
            "default": af_protocol::providers::DEFAULT_SESSION_PROVIDER_ID,
            "roles": {},
            "accountFailover": serde_json::to_value(AccountFailoverSettingsData::default()).unwrap_or_else(|_| json!({}))
        },
        "autonomy": {
            "default": "auto"
        },
        "factory": {
            "enabled": false,
            "killSwitch": false,
            "killSwitchRevision": 0
        },
        "selfImprovement": {
            "enabled": false,
            "captureReviewLessons": false,
            "proposalMode": SELF_IMPROVEMENT_PROPOSAL_MODE_DRAFT_ONLY
        },
        "usage": {
            "budgets": [],
            "prices": []
        },
        "af": {
            "attach": {
                "fastExitThresholdMs": AF_ATTACH_DEFAULT_FAST_EXIT_THRESHOLD_MS,
                "maxFastExits": AF_ATTACH_DEFAULT_MAX_FAST_EXITS,
                "backoffMs": AF_ATTACH_DEFAULT_BACKOFF_MS,
                "maxStalledTurns": AF_ATTACH_DEFAULT_MAX_STALLED_TURNS
            }
        },
        "mobile": {
            "allowConversationAccountSwitch": false,
            "allowAccountManagement": false,
            "allowSecretRequests": false
        },
        "compaction": {
            "idleCompactEnabled": false,
            "idleCompactMinUsedPercent": af_desk_db_core::IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT
        },
        "sessions": {
            "autoRetry": true,
            "limitResumeMode": "notify"
        },
        "projects": {}
    })
}

pub fn resolve_notification_turn_completed_enabled(settings: &Value) -> bool {
    if let Some(explicit) = settings
        .pointer("/notifications/categories/turn_completed")
        .and_then(Value::as_bool)
    {
        return explicit;
    }
    settings
        .pointer("/notifications/categories/needs_you")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

fn ensure_projected_turn_completed_category(view: &mut Value) {
    let enabled = resolve_notification_turn_completed_enabled(view);
    let Some(root) = view.as_object_mut() else {
        return;
    };
    let notifications = root.entry("notifications").or_insert_with(|| json!({}));
    if !notifications.is_object() {
        *notifications = json!({});
    }
    if !notifications["categories"].is_object() {
        notifications["categories"] = json!({});
    }
    notifications["categories"][NOTIFICATION_CATEGORY_TURN_COMPLETED] = Value::Bool(enabled);
}

pub fn is_setup_completed(settings: &Value) -> bool {
    let nested = settings
        .get("setup")
        .and_then(|setup| setup.get("completed"))
        .and_then(Value::as_bool);
    let flat = settings.get("setupCompleted").and_then(Value::as_bool);
    nested.unwrap_or(false) || flat.unwrap_or(false)
}

pub fn sync_setup_completion_fields(
    settings: &mut Value,
    source_patch: Option<&Value>,
    fill_completed_at: bool,
) {
    let patch_nested = source_patch
        .and_then(|p| p.get("setup"))
        .and_then(|s| s.get("completed"))
        .and_then(Value::as_bool);
    let patch_flat = source_patch
        .and_then(|p| p.get("setupCompleted"))
        .and_then(Value::as_bool);
    let patch_has_completed_at = source_patch
        .and_then(|p| p.get("setup"))
        .and_then(|s| s.get("completedAt"))
        .is_some();

    let completed = patch_nested
        .or(patch_flat)
        .unwrap_or_else(|| is_setup_completed(settings));

    let Some(root) = settings.as_object_mut() else {
        return;
    };
    root.insert("setupCompleted".to_string(), Value::Bool(completed));
    if !root.get("setup").is_some_and(Value::is_object) {
        root.insert("setup".to_string(), json!({}));
    }
    if let Some(setup_obj) = root.get_mut("setup").and_then(Value::as_object_mut) {
        setup_obj.insert("completed".to_string(), Value::Bool(completed));
        if completed {
            let has_timestamp = setup_obj
                .get("completedAt")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !has_timestamp {
                let value = if fill_completed_at {
                    Value::String(af_desk_db_core::now_iso())
                } else {
                    Value::Null
                };
                setup_obj.insert("completedAt".to_string(), value);
            }
        } else if !patch_has_completed_at {
            setup_obj.insert("completedAt".to_string(), Value::Null);
        }
    }
}

pub fn read_settings_json(data_dir: &Path) -> Value {
    try_read_settings_json(data_dir).unwrap_or_else(|_| default_settings_json())
}

pub fn try_read_persisted_settings_json(data_dir: &Path) -> Result<Value, DbError> {
    try_read_persisted_settings_json_for_origin(
        data_dir,
        NotificationInstallOrigin::ExistingOrUnknown,
    )
}

fn new_install_settings_json() -> Value {
    json!({
        "notifications": {
            "toasts": true,
            "browser": false,
            "sound": false,
            "categories": { "turn_completed": false }
        }
    })
}

pub fn try_read_persisted_settings_json_for_origin(
    data_dir: &Path,
    origin: NotificationInstallOrigin,
) -> Result<Value, DbError> {
    let mut base = default_settings_json();
    if let Some(sessions) = base.get_mut("sessions").and_then(Value::as_object_mut) {
        sessions.remove("limitResumeMode");
    }
    let bytes = match fs::read(data_dir.join("settings.json")) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if origin == NotificationInstallOrigin::VerifiedNewInstall {
                overlay_persisted_in_place(&mut base, new_install_settings_json());
            }
            sync_appearance_fields(&mut base, None);
            return Ok(base);
        }
        Err(err) => return Err(err.into()),
    };
    let parsed: Value = serde_json::from_slice(&bytes)?;
    if !parsed.is_object()
        || parsed.get("factory").is_some_and(|factory| {
            !factory.is_object()
                || factory.get("killSwitch").is_some_and(|v| !v.is_boolean())
                || factory
                    .get("killSwitchRevision")
                    .is_some_and(|v| v.as_u64().is_none_or(|n| n > AF_ATTACH_SAFE_INTEGER_MAX))
        })
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Invalid persisted factory settings",
        )
        .into());
    }
    if crate::settings_contract::validate_settings_versions(&parsed).is_err() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Unsupported persisted settings version",
        )
        .into());
    }
    if validate_self_improvement_patch(&parsed).is_err() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Invalid persisted selfImprovement settings",
        )
        .into());
    }
    if validate_persisted_sessions_section(&parsed).is_err() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Invalid persisted sessions settings",
        )
        .into());
    }
    overlay_persisted_in_place(&mut base, parsed);
    Ok(base)
}

pub fn normalize_unreleased_reply_style(view: &mut Value) {
    if let Some(assist) = view.get_mut("personalAssist") {
        if !assist.is_object() {
            *assist = json!({});
        }
        assist["replyStyleEnabled"] = Value::Bool(false);
    }
}

pub fn project_settings_for_read(raw: &Value) -> Value {
    let mut view = raw.clone();
    normalize_unreleased_reply_style(&mut view);
    normalize_response_style_in_place(&mut view);
    normalize_af_attach_in_place(&mut view);
    normalize_account_failover_in_place(&mut view);
    normalize_projects_in_place(&mut view);
    strip_private_project_skill_pins_in_place(&mut view);
    af_desk_db_core::normalize_idle_compaction_fields(&mut view);
    sync_appearance_fields(&mut view, None);
    sync_setup_completion_fields(&mut view, None, false);
    crate::settings_contract::sanitize_settings_contract_for_read(&mut view);
    ensure_projected_turn_completed_category(&mut view);
    view
}

pub fn project_settings_for_read_with_reply_style(raw: &Value, reply_style_enabled: bool) -> Value {
    let mut view = project_settings_for_read(raw);
    if reply_style_enabled && let Some(root) = view.as_object_mut() {
        let assist = root
            .entry("personalAssist".to_string())
            .or_insert_with(|| json!({}));
        if !assist.is_object() {
            *assist = json!({});
        }
        assist["replyStyleEnabled"] = Value::Bool(true);
    }
    view
}

pub fn try_read_settings_json(data_dir: &Path) -> Result<Value, DbError> {
    let raw = try_read_persisted_settings_json(data_dir)?;
    Ok(project_settings_for_read(&raw))
}

pub fn try_read_settings_json_with_reply_style(
    data_dir: &Path,
    reply_style_enabled: bool,
) -> Result<Value, DbError> {
    try_read_settings_json_with_reply_style_for_origin(
        data_dir,
        reply_style_enabled,
        NotificationInstallOrigin::ExistingOrUnknown,
    )
}

pub fn try_read_settings_json_with_reply_style_for_origin(
    data_dir: &Path,
    reply_style_enabled: bool,
    origin: NotificationInstallOrigin,
) -> Result<Value, DbError> {
    let raw = try_read_persisted_settings_json_for_origin(data_dir, origin)?;
    Ok(project_settings_for_read_with_reply_style(
        &raw,
        reply_style_enabled,
    ))
}

fn overlay_persisted_in_place(base: &mut Value, persisted: Value) {
    match (base, persisted) {
        (Value::Object(base_map), Value::Object(persisted_map)) => {
            for (k, v) in persisted_map {
                match base_map.get_mut(&k) {
                    Some(existing) if existing.is_object() && v.is_object() => {
                        overlay_persisted_in_place(existing, v);
                    }
                    _ => {
                        base_map.insert(k, v);
                    }
                }
            }
        }
        (target, replacement) => {
            *target = replacement;
        }
    }
}

pub fn read_usage_settings_json(data_dir: &Path) -> Value {
    let mut resolved = json!({
        "timezone": null,
        "budgets": [],
        "prices": []
    });
    let file = data_dir.join("usage-settings.json");
    if let Ok(text) = fs::read_to_string(&file)
        && let Ok(parsed) = serde_json::from_str::<Value>(&text)
        && let Some(obj) = parsed.as_object()
        && let Some(out) = resolved.as_object_mut()
    {
        for (k, v) in obj {
            out.insert(k.clone(), v.clone());
        }
    }
    let settings = read_settings_json(data_dir);
    if let Some(usage) = settings.get("usage").and_then(Value::as_object)
        && let Some(out) = resolved.as_object_mut()
    {
        for field in ["budgets", "prices"] {
            let currently_empty = out
                .get(field)
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty);
            if currently_empty
                && let Some(arr) = usage.get(field).and_then(Value::as_array)
                && !arr.is_empty()
            {
                out.insert(field.to_string(), Value::Array(arr.clone()));
            }
        }
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeLookup {
        accounts: Result<Vec<Value>, ()>,
        extra: Vec<Value>,
    }

    impl SessionProviderLookup for FakeLookup {
        fn get_project(
            &self,
            _project_id: &str,
        ) -> Result<af_desk_db_core::models::ProjectRecord, DbError> {
            Err(DbError::NotFound {
                code: "not_found",
                message: "missing project".to_string(),
            })
        }

        fn list_provider_accounts(&self) -> Result<Vec<Value>, DbError> {
            self.accounts.clone().map_err(|()| DbError::InvalidInput {
                code: "db_error",
                message: "unavailable".to_string(),
            })
        }

        fn get_provider_account(&self, account_id: &str) -> Result<Value, DbError> {
            self.accounts
                .as_ref()
                .ok()
                .into_iter()
                .flatten()
                .chain(self.extra.iter())
                .find(|acc| acc.get("id").and_then(Value::as_str) == Some(account_id))
                .cloned()
                .ok_or_else(|| DbError::NotFound {
                    code: "not_found",
                    message: format!("missing {account_id}"),
                })
        }
    }

    #[test]
    fn resolve_session_account_preserves_unavailable_and_stored_aliases() {
        let lookup = FakeLookup {
            accounts: Ok(vec![
                json!({ "id": "agy-acc-high", "providerKind": "agy", "enabled": true }),
                json!({ "id": "claude-acc-1", "providerKind": "claude", "enabled": true }),
                json!({ "id": "default:claude", "providerKind": "claude", "enabled": false }),
            ]),
            extra: vec![json!({ "id": "default:codex", "providerKind": "codex", "enabled": true })],
        };

        assert_eq!(
            resolve_session_account_id(&lookup, "agy", &json!({ "accountId": "legacy:agy" }), None)
                .as_deref(),
            Some("agy-acc-high")
        );
        assert_eq!(
            resolve_session_account_id(
                &lookup,
                "agy",
                &json!({ "accountId": "deleted-missing-id" }),
                None,
            )
            .as_deref(),
            Some("deleted-missing-id")
        );
        assert_eq!(
            resolve_session_account_id(
                &lookup,
                "codex",
                &json!({ "accountId": "missing-codex" }),
                None
            )
            .as_deref(),
            Some("missing-codex")
        );
        for foreign_or_unknown in ["default:codex", "legacy:agy", "legacy:deleted-1"] {
            assert_eq!(
                resolve_session_account_id(
                    &lookup,
                    "claude",
                    &json!({ "accountId": foreign_or_unknown }),
                    None,
                )
                .as_deref(),
                Some(foreign_or_unknown)
            );
        }
        assert_eq!(
            resolve_session_account_id(
                &lookup,
                "claude",
                &json!({ "accountId": "default:claude" }),
                None,
            )
            .as_deref(),
            Some("default:claude")
        );
        assert_eq!(
            resolve_session_account_id(
                &lookup,
                "codex",
                &json!({ "accountId": "default:codex" }),
                None,
            )
            .as_deref(),
            Some("default:codex")
        );
        assert_eq!(
            resolve_session_account_id(
                &lookup,
                "acme-local",
                &json!({ "accountId": "default:acme-local" }),
                None,
            ),
            None
        );
        assert_eq!(
            resolve_session_account_id(
                &lookup,
                "acme-local",
                &json!({ "accountId": "default:codex" }),
                None,
            )
            .as_deref(),
            Some("default:codex")
        );
        assert_eq!(
            resolve_session_account_id(
                &lookup,
                "acme-local",
                &json!({ "accountId": "legacy:acme-local" }),
                None,
            )
            .as_deref(),
            Some("legacy:acme-local")
        );
        assert_eq!(
            resolve_session_account_id(
                &lookup,
                "openai_responses",
                &json!({ "accountId": "default:openai_responses" }),
                None,
            )
            .as_deref(),
            Some("default:openai_responses")
        );
        assert_eq!(
            resolve_session_account_id(
                &lookup,
                "openai-responses",
                &json!({ "accountId": "default:openai-responses" }),
                None,
            )
            .as_deref(),
            Some("default:openai-responses")
        );

        let err_lookup = FakeLookup {
            accounts: Err(()),
            extra: Vec::new(),
        };
        let resolved = resolve_session_body_from_settings_with(
            &err_lookup,
            &json!({
                "providers": {
                    "roles": {
                        "agent": {
                            "provider": "claude",
                            "accountId": "acc-role-default"
                        }
                    }
                }
            }),
            &[],
            "agent",
            None,
            None,
            &json!({ "provider": "claude" }),
        )
        .expect("resolve preserves configured default on db error");
        assert_eq!(resolved["accountId"], "acc-role-default");
    }

    #[test]
    fn account_failover_settings_round_trips_legacy_and_unknown_providers() {
        let legacy_json = json!({
            "claude": {
                "autoSwitchOnLimit": true,
                "backupAccountIds": ["acc-c1"],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": ["claude-sonnet-4-5"]
            },
            "codex": {
                "autoSwitchOnLimit": false,
                "backupAccountIds": [],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": []
            },
            "agy": {
                "autoSwitchOnLimit": false,
                "backupAccountIds": ["acc-a1"],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": []
            }
        });
        let legacy: AccountFailoverSettingsData =
            serde_json::from_value(legacy_json.clone()).expect("deserialize legacy failover");
        assert!(!legacy.is_owner_auto_rotate_enabled("claude"));
        assert_eq!(legacy.proactive_switch_remaining_pct("claude"), None);
        assert_eq!(
            serde_json::to_value(&legacy).expect("serialize legacy failover"),
            json!({
                "claude": {
                    "autoSwitchOnLimit": true,
                    "backupAccountIds": ["acc-c1"],
                    "autoDowngradeModelOnLimit": false,
                    "fallbackModels": ["claude-sonnet-4-5"],
                    "ownerAutoRotate": false
                },
                "codex": {
                    "autoSwitchOnLimit": false,
                    "backupAccountIds": [],
                    "autoDowngradeModelOnLimit": false,
                    "fallbackModels": [],
                    "ownerAutoRotate": false
                },
                "agy": {
                    "autoSwitchOnLimit": false,
                    "backupAccountIds": ["acc-a1"],
                    "autoDowngradeModelOnLimit": false,
                    "fallbackModels": [],
                    "ownerAutoRotate": false
                }
            })
        );
        assert!(legacy.is_auto_switch_enabled("claude"));
        assert!(legacy.is_auto_switch_enabled("claude-code"));
        assert_eq!(
            legacy
                .policy_for("agy")
                .map(|p| p.backup_account_ids.as_slice()),
            Some(&["acc-a1".to_string()][..])
        );

        let extended_json = json!({
            "claude": {
                "autoSwitchOnLimit": false,
                "backupAccountIds": [],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": [],
                "ownerAutoRotate": false
            },
            "acme": {
                "autoSwitchOnLimit": true,
                "backupAccountIds": ["acc-acme-1"],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": ["acme-mini"],
                "ownerAutoRotate": false
            }
        });
        let extended: AccountFailoverSettingsData =
            serde_json::from_value(extended_json.clone()).expect("deserialize 4th provider");
        assert_eq!(
            serde_json::to_value(&extended).expect("serialize 4th provider"),
            extended_json
        );
        assert!(extended.is_auto_switch_enabled("acme"));
        assert_eq!(
            extended
                .policy_for("acme")
                .map(|p| p.fallback_models.as_slice()),
            Some(&["acme-mini".to_string()][..])
        );

        let read = read_account_failover_settings(&json!({
            "providers": {
                "accountFailover": extended_json
            }
        }));
        for &provider in ACCOUNT_FAILOVER_PROVIDERS {
            assert!(read.policy_for(provider).is_some(), "{provider}");
            assert!(!read.is_auto_switch_enabled(provider), "{provider}");
            assert!(!read.is_owner_auto_rotate_enabled(provider), "{provider}");
        }
        assert!(read.policy_for("acme").is_some());
        assert!(!read.is_auto_switch_enabled("acme"));
        assert!(!read.is_owner_auto_rotate_enabled("acme"));
        assert_eq!(
            read.policy_for("acme")
                .map(|p| p.backup_account_ids.is_empty()),
            Some(true)
        );
        assert_eq!(
            read.policy_for("claude")
                .map(|p| p.backup_account_ids.is_empty()),
            Some(true)
        );
    }

    #[test]
    fn owner_auto_rotate_opt_in_preserves_backups_proactive_pct_and_nth_provider_keys() {
        let patch = json!({
            "providers": {
                "accountFailover": {
                    "claude": {
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": ["acc-legacy"]
                    },
                    "codex": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 15,
                        "backupAccountIds": ["acc-x2", "acc-x3"]
                    },
                    "fourth_cli": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 20,
                        "backupAccountIds": []
                    }
                }
            }
        });
        validate_account_failover_patch(&patch).expect("valid opt-in patch");

        let read = read_account_failover_settings(&patch);
        assert!(!read.is_auto_switch_enabled("claude"));
        assert!(!read.is_owner_auto_rotate_enabled("claude"));
        assert_eq!(
            read.policy_for("claude")
                .map(|p| p.backup_account_ids.is_empty()),
            Some(true)
        );

        assert!(!read.is_auto_switch_enabled("codex"));
        assert!(read.is_owner_auto_rotate_enabled("codex"));
        assert_eq!(read.proactive_switch_remaining_pct("codex"), Some(15));
        assert_eq!(
            read.policy_for("codex")
                .map(|p| p.backup_account_ids.as_slice()),
            Some(&["acc-x2".to_string(), "acc-x3".to_string()][..])
        );

        assert!(!read.is_auto_switch_enabled("fourth_cli"));
        assert!(read.is_owner_auto_rotate_enabled("fourth_cli"));
        assert_eq!(read.proactive_switch_remaining_pct("fourth_cli"), Some(20));

        assert!(
            validate_account_failover_patch(&json!({
                "providers": {
                    "accountFailover": {
                        "fourth_cli": {
                            "ownerAutoRotate": true,
                            "proactiveSwitchRemainingPct": null
                        }
                    }
                }
            }))
            .is_ok()
        );

        let padded_newline_key = format!("acme\n{}", " ".repeat(9000));
        let mut padded_map = Map::new();
        padded_map.insert(padded_newline_key, json!({"ownerAutoRotate": true}));
        let overlong_key = "a".repeat(65);
        let mut overlong_map = Map::new();
        overlong_map.insert(overlong_key, json!({"ownerAutoRotate": true}));
        for bad in [
            json!({"providers":{"accountFailover":{"claude":{"ownerAutoRotate":"yes"}}}}),
            json!({"providers":{"accountFailover":{"claude":{"proactiveSwitchRemainingPct":0}}}}),
            json!({"providers":{"accountFailover":{"claude":{"proactiveSwitchRemainingPct":51}}}}),
            json!({"providers":{"accountFailover":{"claude":{"proactiveSwitchRemainingPct":-5}}}}),
            json!({"providers":{"accountFailover":{"claude":{"proactiveSwitchRemainingPct":"15"}}}}),
            json!({"providers":{"accountFailover":{"claude-code":{"ownerAutoRotate":true}}}}),
            json!({"providers":{"accountFailover":{"BadKey":{"ownerAutoRotate":true}}}}),
            json!({"providers":{"accountFailover":{" claude ":{"ownerAutoRotate":true}}}}),
            json!({"providers":{"accountFailover":{"acme\t":{"ownerAutoRotate":true}}}}),
            json!({"providers":{"accountFailover": Value::Object(padded_map)}}),
            json!({"providers":{"accountFailover": Value::Object(overlong_map)}}),
        ] {
            assert!(validate_account_failover_patch(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn account_failover_settings_normalizes_alias_keys_and_rejects_collisions() {
        let alias_only: AccountFailoverSettingsData = serde_json::from_value(json!({
            "claude-code": {
                "autoSwitchOnLimit": true,
                "backupAccountIds": ["acc-c1"],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": ["claude-sonnet-4-5"]
            }
        }))
        .expect("deserialize alias-only failover");
        assert!(alias_only.is_auto_switch_enabled("claude"));
        assert!(alias_only.is_auto_switch_enabled("claude-code"));
        assert_eq!(
            alias_only
                .policy_for("claude")
                .map(|p| p.backup_account_ids.as_slice()),
            Some(&["acc-c1".to_string()][..])
        );
        assert!(alias_only.policies.contains_key("claude"));
        assert!(!alias_only.policies.contains_key("claude-code"));

        let collision = serde_json::from_value::<AccountFailoverSettingsData>(json!({
            "claude": {
                "autoSwitchOnLimit": false,
                "backupAccountIds": [],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": []
            },
            "claude-code": {
                "autoSwitchOnLimit": true,
                "backupAccountIds": ["acc-c2"],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": []
            }
        }));
        assert!(collision.is_err());

        let case_space_collision = serde_json::from_value::<AccountFailoverSettingsData>(json!({
            " claude ": {
                "autoSwitchOnLimit": false,
                "backupAccountIds": [],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": []
            },
            "CLAUDE": {
                "autoSwitchOnLimit": true,
                "backupAccountIds": [],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": []
            }
        }));
        assert!(case_space_collision.is_err());
    }

    #[test]
    fn limit_resume_policy_resolution_covers_all_states_and_fails_closed() {
        assert_eq!(
            LimitResumeMode::parse("manual"),
            Some(LimitResumeMode::Manual)
        );
        assert_eq!(
            LimitResumeMode::parse("notify"),
            Some(LimitResumeMode::Notify)
        );
        assert_eq!(
            LimitResumeMode::parse("auto_resume"),
            Some(LimitResumeMode::AutoResume)
        );
        for invalid in ["", "MANUAL", "Notify", " auto_resume", "auto", "off"] {
            assert_eq!(LimitResumeMode::parse(invalid), None, "{invalid}");
        }

        let empty = json!({ "version": 1 });
        assert_eq!(
            resolve_sessions_limit_policy(&empty, LimitResumeInstallOrigin::VerifiedNewInstall),
            EffectiveSessionsLimitPolicy::Active {
                auto_retry: true,
                limit_resume_mode: LimitResumeMode::Notify,
                explicit_limit_resume_mode: false,
            }
        );
        assert_eq!(
            resolve_sessions_limit_policy(
                &json!({ "version": 1, "sessions": { "autoRetry": true } }),
                LimitResumeInstallOrigin::VerifiedExistingInstall,
            ),
            EffectiveSessionsLimitPolicy::Active {
                auto_retry: true,
                limit_resume_mode: LimitResumeMode::AutoResume,
                explicit_limit_resume_mode: false,
            }
        );
        assert_eq!(
            resolve_sessions_limit_policy(
                &json!({ "version": 1, "sessions": { "autoRetry": false } }),
                LimitResumeInstallOrigin::VerifiedExistingInstall,
            ),
            EffectiveSessionsLimitPolicy::Active {
                auto_retry: false,
                limit_resume_mode: LimitResumeMode::Manual,
                explicit_limit_resume_mode: false,
            }
        );
        assert_eq!(
            resolve_sessions_limit_policy(
                &empty,
                LimitResumeInstallOrigin::VerifiedExistingInstall
            ),
            EffectiveSessionsLimitPolicy::Active {
                auto_retry: true,
                limit_resume_mode: LimitResumeMode::AutoResume,
                explicit_limit_resume_mode: false,
            }
        );
        assert_eq!(
            resolve_sessions_limit_policy(
                &json!({ "version": 1, "sessions": { "autoRetry": false, "limitResumeMode": "auto_resume" } }),
                LimitResumeInstallOrigin::VerifiedNewInstall,
            ),
            EffectiveSessionsLimitPolicy::Active {
                auto_retry: false,
                limit_resume_mode: LimitResumeMode::AutoResume,
                explicit_limit_resume_mode: true,
            }
        );

        let unknown = resolve_sessions_limit_policy(
            &json!({ "version": 1, "sessions": { "autoRetry": true, "limitResumeMode": "auto_resume" } }),
            LimitResumeInstallOrigin::Unknown,
        );
        assert_eq!(
            unknown,
            EffectiveSessionsLimitPolicy::Withheld(
                LimitResumePolicyBlockReason::InstallOriginUnknown
            )
        );
        assert!(!unknown.transient_auto_retry_enabled());
        assert!(!unknown.allows_auto_resume());
        assert!(!unknown.allows_notify());
        assert_eq!(
            unknown.effective_limit_resume_mode_fail_closed(),
            LimitResumeMode::Manual
        );

        for corrupt in [
            json!("not-object"),
            json!({ "version": 99 }),
            json!({ "version": 1, "sessions": "bad" }),
            json!({ "version": 1, "sessions": { "autoRetry": "yes" } }),
            json!({ "version": 1, "sessions": { "limitResumeMode": "bad" } }),
            json!({ "version": 1, "sessions": { "limitResumeMode": null } }),
        ] {
            let resolved = resolve_sessions_limit_policy(
                &corrupt,
                LimitResumeInstallOrigin::VerifiedExistingInstall,
            );
            assert_eq!(
                resolved,
                EffectiveSessionsLimitPolicy::Withheld(
                    LimitResumePolicyBlockReason::SettingsUnreadable
                ),
                "{corrupt}"
            );
            assert!(!resolved.transient_auto_retry_enabled());
            assert!(!resolved.allows_auto_resume());
        }

        let dir = std::env::temp_dir().join(format!(
            "af-limit-resume-read-only-{}",
            af_desk_db_core::new_uuid()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        assert_eq!(
            probe_limit_resume_install_origin(false, false, Some(&dir)),
            LimitResumeInstallOrigin::VerifiedNewInstall
        );
        assert_eq!(
            probe_limit_resume_install_origin(true, false, Some(&dir)),
            LimitResumeInstallOrigin::VerifiedExistingInstall
        );
        assert_eq!(
            probe_limit_resume_install_origin(false, true, Some(&dir)),
            LimitResumeInstallOrigin::VerifiedExistingInstall
        );
        assert_eq!(
            probe_limit_resume_install_origin(false, false, None),
            LimitResumeInstallOrigin::Unknown
        );
        let policy =
            try_resolve_sessions_limit_policy(&dir, LimitResumeInstallOrigin::VerifiedNewInstall);
        assert_eq!(policy.limit_resume_mode(), Some(LimitResumeMode::Notify));
        assert!(!dir.join("settings.json").exists());

        let corrupt_raw = r#"{"version":1,"sessions":{"limitResumeMode":"bogus"}}"#;
        fs::write(dir.join("settings.json"), corrupt_raw).expect("write corrupt");
        assert_eq!(
            probe_limit_resume_install_origin(false, false, Some(&dir)),
            LimitResumeInstallOrigin::VerifiedExistingInstall
        );
        assert!(try_read_persisted_settings_json(&dir).is_err());
        assert_eq!(
            try_resolve_sessions_limit_policy(
                &dir,
                LimitResumeInstallOrigin::VerifiedExistingInstall
            ),
            EffectiveSessionsLimitPolicy::Withheld(
                LimitResumePolicyBlockReason::SettingsUnreadable
            )
        );
        assert_eq!(
            fs::read_to_string(dir.join("settings.json")).expect("disk unchanged"),
            corrupt_raw
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settle_limit_resume_patch_enforces_legacy_modern_unrelated_and_origin_rules() {
        let new_empty = json!({ "version": 1 });

        let mut merged_unknown = new_empty.clone();
        let unknown_err = settle_sessions_limit_resume_on_patch(
            &new_empty,
            &mut merged_unknown,
            &json!({ "theme": "dark" }),
            LimitResumeInstallOrigin::Unknown,
        )
        .expect_err("unknown origin must block unrelated writes");
        assert!(matches!(
            unknown_err,
            DbError::Conflict {
                code: "install_origin_unknown",
                ..
            }
        ));

        let mut seed_unknown = new_empty.clone();
        assert!(matches!(
            ensure_limit_resume_policy_for_initial_seed(
                &mut seed_unknown,
                LimitResumeInstallOrigin::Unknown
            ),
            Err(DbError::Conflict {
                code: "install_origin_unknown",
                ..
            })
        ));

        let mut seed_new = new_empty.clone();
        ensure_limit_resume_policy_for_initial_seed(
            &mut seed_new,
            LimitResumeInstallOrigin::VerifiedNewInstall,
        )
        .expect("seed new install");
        assert_eq!(seed_new["sessions"]["limitResumeMode"], json!("notify"));

        let mut unrelated_new = json!({ "version": 1, "theme": "light" });
        let unrelated_effect = settle_sessions_limit_resume_on_patch(
            &new_empty,
            &mut unrelated_new,
            &json!({ "theme": "light" }),
            LimitResumeInstallOrigin::VerifiedNewInstall,
        )
        .expect("unrelated patch on new install");
        assert_eq!(unrelated_effect.next_mode, LimitResumeMode::Notify);
        assert!(!unrelated_effect.is_downgrade());
        assert_eq!(
            unrelated_new["sessions"]["limitResumeMode"],
            json!("notify")
        );

        let mut legacy_on_new = json!({ "version": 1, "sessions": { "autoRetry": true } });
        let legacy_on_new_effect = settle_sessions_limit_resume_on_patch(
            &new_empty,
            &mut legacy_on_new,
            &json!({ "sessions": { "autoRetry": true } }),
            LimitResumeInstallOrigin::VerifiedNewInstall,
        )
        .expect("legacy autoRetry true on new install");
        assert_eq!(legacy_on_new_effect.next_mode, LimitResumeMode::Notify);
        assert!(legacy_on_new_effect.legacy_auto_retry_write);
        assert_eq!(
            legacy_on_new["sessions"]["limitResumeMode"],
            json!("notify")
        );

        let existing_false = json!({ "version": 1, "sessions": { "autoRetry": false } });
        let mut legacy_on_existing_false =
            json!({ "version": 1, "sessions": { "autoRetry": true } });
        let existing_false_effect = settle_sessions_limit_resume_on_patch(
            &existing_false,
            &mut legacy_on_existing_false,
            &json!({ "sessions": { "autoRetry": true } }),
            LimitResumeInstallOrigin::VerifiedExistingInstall,
        )
        .expect("legacy autoRetry true on existing false");
        assert_eq!(existing_false_effect.prev_mode, LimitResumeMode::Manual);
        assert_eq!(existing_false_effect.next_mode, LimitResumeMode::Manual);
        assert_eq!(
            legacy_on_existing_false["sessions"]["limitResumeMode"],
            json!("manual")
        );

        let existing_auto = json!({ "version": 1, "sessions": { "autoRetry": true } });
        let mut legacy_off_auto = json!({ "version": 1, "sessions": { "autoRetry": false } });
        let legacy_off_effect = settle_sessions_limit_resume_on_patch(
            &existing_auto,
            &mut legacy_off_auto,
            &json!({ "sessions": { "autoRetry": false } }),
            LimitResumeInstallOrigin::VerifiedExistingInstall,
        )
        .expect("legacy autoRetry false disables auto_resume");
        assert_eq!(legacy_off_effect.prev_mode, LimitResumeMode::AutoResume);
        assert_eq!(legacy_off_effect.next_mode, LimitResumeMode::Manual);
        assert!(legacy_off_effect.close_pending_exec_resumes);
        assert!(legacy_off_effect.revoke_single_exec_grants);
        assert!(legacy_off_effect.close_pending_notifications);
        assert!(legacy_off_effect.revoke_single_notify_grants);
        assert_eq!(
            legacy_off_auto["sessions"]["limitResumeMode"],
            json!("manual")
        );

        let mut legacy_re_on = legacy_off_auto.clone();
        legacy_re_on["sessions"]["autoRetry"] = json!(true);
        let re_on_effect = settle_sessions_limit_resume_on_patch(
            &legacy_off_auto,
            &mut legacy_re_on,
            &json!({ "sessions": { "autoRetry": true } }),
            LimitResumeInstallOrigin::VerifiedExistingInstall,
        )
        .expect("legacy re-enable cannot revive auto_resume");
        assert_eq!(re_on_effect.next_mode, LimitResumeMode::Manual);
        assert_eq!(legacy_re_on["sessions"]["limitResumeMode"], json!("manual"));

        let notify_base = json!({
            "version": 1,
            "sessions": { "autoRetry": true, "limitResumeMode": "notify" }
        });
        let mut legacy_off_notify = json!({
            "version": 1,
            "sessions": { "autoRetry": false, "limitResumeMode": "notify" }
        });
        let legacy_off_notify_effect = settle_sessions_limit_resume_on_patch(
            &notify_base,
            &mut legacy_off_notify,
            &json!({ "sessions": { "autoRetry": false } }),
            LimitResumeInstallOrigin::VerifiedNewInstall,
        )
        .expect("legacy autoRetry false keeps notify and closes exec grants");
        assert_eq!(legacy_off_notify_effect.next_mode, LimitResumeMode::Notify);
        assert!(legacy_off_notify_effect.close_pending_exec_resumes);
        assert!(legacy_off_notify_effect.revoke_single_exec_grants);
        assert!(!legacy_off_notify_effect.close_pending_notifications);
        assert_eq!(
            legacy_off_notify["sessions"]["limitResumeMode"],
            json!("notify")
        );

        let mut modern_split = json!({
            "version": 1,
            "sessions": { "autoRetry": false, "limitResumeMode": "auto_resume" }
        });
        let modern_split_effect = settle_sessions_limit_resume_on_patch(
            &existing_auto,
            &mut modern_split,
            &json!({ "sessions": { "autoRetry": false, "limitResumeMode": "auto_resume" } }),
            LimitResumeInstallOrigin::VerifiedExistingInstall,
        )
        .expect("modern patch keeps auto_resume with autoRetry false");
        assert!(!modern_split_effect.next_auto_retry);
        assert_eq!(modern_split_effect.next_mode, LimitResumeMode::AutoResume);
        assert!(!modern_split_effect.close_pending_exec_resumes);

        let mut downgrade_to_manual = json!({
            "version": 1,
            "sessions": { "autoRetry": true, "limitResumeMode": "manual" }
        });
        let downgrade_effect = settle_sessions_limit_resume_on_patch(
            &notify_base,
            &mut downgrade_to_manual,
            &json!({ "sessions": { "limitResumeMode": "manual" } }),
            LimitResumeInstallOrigin::VerifiedNewInstall,
        )
        .expect("notify to manual closes both");
        assert!(downgrade_effect.close_pending_exec_resumes);
        assert!(downgrade_effect.close_pending_notifications);
        assert!(downgrade_effect.revoke_single_exec_grants);
        assert!(downgrade_effect.revoke_single_notify_grants);

        let touch_auto = inspect_opt_in_settings_patch(
            &json!({ "sessions": { "limitResumeMode": "auto_resume" } }),
        );
        assert!(touch_auto.touches_owner_approval());
        assert!(patch_requests_limit_resume_auto_resume(
            &json!({ "sessions": { "limitResumeMode": "auto_resume" } })
        ));
        for non_owner_ok in [
            json!({ "sessions": { "limitResumeMode": "notify" } }),
            json!({ "sessions": { "limitResumeMode": "manual" } }),
            json!({ "sessions": { "autoRetry": false } }),
        ] {
            assert!(!inspect_opt_in_settings_patch(&non_owner_ok).touches_owner_approval());
            assert!(!patch_requests_limit_resume_auto_resume(&non_owner_ok));
        }

        let projected_corrupt = project_settings_for_read(&json!({
            "version": 1,
            "sessions": { "autoRetry": "yes", "limitResumeMode": "bogus" }
        }));
        assert_eq!(projected_corrupt["sessions"]["autoRetry"], json!(false));
        assert_eq!(
            projected_corrupt["sessions"]["limitResumeMode"],
            json!("manual")
        );
    }
}
