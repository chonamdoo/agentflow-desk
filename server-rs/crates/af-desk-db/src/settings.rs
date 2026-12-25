use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use af_protocol::policy::AutonomyLevel;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::migrate::DbError;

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
pub const ACCOUNT_FAILOVER_MAX_MODEL_ID_LEN: usize = 128;
pub const PROVIDER_ALLOWLIST_MAX_ENTRIES: usize = 2048;
pub const CLI_DEFAULT_MODEL_TOKEN: &str = "default";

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
        DefaultProviderKind::Session => {
            DefaultProviderSource::SettingsDefault { fallback: "claude" }
        }
        DefaultProviderKind::Bot => DefaultProviderSource::Fixed("codex"),
        DefaultProviderKind::Automation => DefaultProviderSource::Fixed("claude"),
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
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountFailoverSettingsData {
    pub claude: ProviderAccountFailoverPolicy,
    pub codex: ProviderAccountFailoverPolicy,
    pub agy: ProviderAccountFailoverPolicy,
}

impl AccountFailoverSettingsData {
    pub fn policy_for(&self, provider: &str) -> Option<&ProviderAccountFailoverPolicy> {
        match normalize_provider_id(&provider.to_ascii_lowercase()) {
            "claude" => Some(&self.claude),
            "codex" => Some(&self.codex),
            "agy" => Some(&self.agy),
            _ => None,
        }
    }

    pub fn is_auto_switch_enabled(&self, provider: &str) -> bool {
        self.policy_for(provider)
            .is_some_and(|policy| policy.auto_switch_on_limit)
    }

    pub fn is_auto_downgrade_model_enabled(&self) -> bool {
        false
    }
}

pub(crate) fn is_valid_fallback_model_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= ACCOUNT_FAILOVER_MAX_MODEL_ID_LEN
        && !raw.chars().any(|c| c.is_control() || c.is_whitespace())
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
    }
}

fn read_single_provider_account_failover(
    section: Option<&Map<String, Value>>,
    provider: &str,
) -> ProviderAccountFailoverPolicy {
    let mut policy = read_single_provider_account_failover_raw(section, provider);
    policy.auto_switch_on_limit = false;
    policy.backup_account_ids.clear();
    policy.auto_downgrade_model_on_limit = false;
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

pub(crate) fn validate_mobile_settings_patch(patch: &Value) -> Result<(), DbError> {
    let Some(mobile) = patch.get("mobile") else {
        return Ok(());
    };
    let obj = mobile
        .as_object()
        .ok_or_else(|| invalid_settings_patch("mobile must be a JSON object"))?;
    if let Some(k) = obj
        .keys()
        .find(|k| k.as_str() != "allowConversationAccountSwitch")
    {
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
    Ok(())
}

pub fn read_account_failover_settings(settings: &Value) -> AccountFailoverSettingsData {
    let section = settings
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("accountFailover"))
        .and_then(Value::as_object);
    AccountFailoverSettingsData {
        claude: read_single_provider_account_failover(section, "claude"),
        codex: read_single_provider_account_failover(section, "codex"),
        agy: read_single_provider_account_failover(section, "agy"),
    }
}

pub fn read_account_failover_settings_from_dir(data_dir: &Path) -> AccountFailoverSettingsData {
    read_account_failover_settings(&read_settings_json(data_dir))
}

pub(crate) fn normalize_account_failover_in_place(settings: &mut Value) {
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
        let entry = if crate::direct_api_binding::direct_api_fixed_host(provider_raw).is_some() {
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
];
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
pub(crate) struct OptInSettingsPatchTouch {
    pub(crate) lsp_section_invalid: bool,
    pub(crate) lsp_enabled: bool,
    pub(crate) lsp_bridge_enabled: bool,
    pub(crate) lsp_direct_download: bool,
    pub(crate) sessions_section_invalid: bool,
    pub(crate) sessions_conversation_quote: bool,
    pub(crate) sessions_approved_recall: bool,
    pub(crate) sessions_pm_work_tasks: bool,
    pub(crate) bots_section_invalid: bool,
    pub(crate) bots_memory_restore_review: bool,
    pub(crate) providers_section_invalid: bool,
    pub(crate) providers_multi_account_login: bool,
    pub(crate) providers_agy_read_only_sandbox: bool,
    pub(crate) providers_claude_force_live_preflight: bool,
}

impl OptInSettingsPatchTouch {
    pub(crate) fn touches_local_owner_only(self) -> bool {
        self.lsp_section_invalid
            || self.lsp_enabled
            || self.lsp_bridge_enabled
            || self.lsp_direct_download
            || self.bots_section_invalid
            || self.bots_memory_restore_review
    }

    pub(crate) fn touches_owner_approval(self) -> bool {
        self.sessions_section_invalid
            || self.sessions_conversation_quote
            || self.sessions_approved_recall
            || self.sessions_pm_work_tasks
            || self.providers_section_invalid
            || self.providers_multi_account_login
            || self.providers_agy_read_only_sandbox
            || self.providers_claude_force_live_preflight
    }
}

pub(crate) fn inspect_opt_in_settings_patch(patch: &Value) -> OptInSettingsPatchTouch {
    let mut out = OptInSettingsPatchTouch::default();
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
            let is_direct_api =
                crate::direct_api_binding::direct_api_fixed_host(raw_provider).is_some();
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

pub(crate) fn normalize_provider_policy_in_place(settings: &mut Value) {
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

pub(crate) fn validate_account_failover_patch(patch: &Value) -> Result<(), DbError> {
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
        if !ACCOUNT_FAILOVER_PROVIDERS.contains(&p.as_str()) {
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

pub(crate) fn validate_response_style_patch(patch: &Value) -> Result<(), DbError> {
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
pub const VALID_THEME_MODES: &[&str] = &["system", "dark", "light"];
pub const VALID_UI_LOCALES: &[&str] = &["ko", "en"];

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
            crate::completion_checks::validate_completion_checks_setting(pid, cc)?;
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
        for field in SESSIONS_BOOL_KEYS {
            if obj.get(*field).is_some_and(|v| !v.is_boolean()) {
                return Err(invalid_settings_patch(format!(
                    "sessions.{field} must be a boolean"
                )));
            }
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
    crate::idle_compaction::validate_idle_compaction_patch(patch)?;
    validate_runtime_settings_sections(patch)?;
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

pub(crate) fn validate_merged_settings(settings: &Value) -> Result<(), DbError> {
    validate_self_improvement_patch(settings)?;
    validate_account_failover_patch(settings)?;
    validate_mobile_settings_patch(settings)?;
    validate_provider_policy_patch(settings)?;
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

pub(crate) fn sync_patch_touched_aliases(settings: &mut Value, patch: &Value) {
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
pub fn normalize_autonomy_level(raw: Option<&str>) -> Option<&'static str> {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("read_only" | "readonly" | "read-only") => Some("read_only"),
        Some("supervised") => Some("supervised"),
        Some("auto") => Some("auto"),
        Some("full") => Some("full"),
        _ => None,
    }
}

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

pub(crate) fn is_unattended_started_by(started_by: &Value) -> bool {
    let kind = match started_by {
        Value::String(s) => s.trim(),
        Value::Object(obj) => obj
            .get("kind")
            .or_else(|| obj.get("type"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default(),
        _ => "",
    };
    !kind.is_empty() && !kind.eq_ignore_ascii_case("human") && !kind.eq_ignore_ascii_case("user")
}

pub(crate) fn is_unattended_session_input(input: &Value) -> bool {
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

pub(crate) fn with_autonomy_explicit_meta(start_meta: Option<&Value>, explicit: bool) -> Value {
    let mut map = start_meta
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    map.insert("autonomyExplicit".to_string(), Value::Bool(explicit));
    Value::Object(map)
}

pub(crate) fn with_model_selection_explicit_meta(
    start_meta: Option<&Value>,
    explicit: bool,
) -> Value {
    let mut map = start_meta
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    map.insert("modelSelectionExplicit".to_string(), Value::Bool(explicit));
    Value::Object(map)
}

/// Resolves an enabled provider into `body["provider"]` using explicit override, preference, project, role, default, and known fallbacks.
pub fn resolve_session_body_with_enabled_provider(
    db: &crate::DeskDb,
    data_dir: &Path,
    role: &str,
    project_id: Option<&str>,
    preferred_provider: Option<&str>,
    body: &Value,
) -> Result<Value, DbError> {
    let settings = read_settings_json(data_dir);
    let disabled = disabled_providers_from_settings(&settings);
    resolve_session_body_from_settings(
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

pub fn resolve_session_body_from_settings(
    db: &crate::DeskDb,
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

fn resolve_session_account_id(
    db: &crate::DeskDb,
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
    let Ok(accounts) = db.list_provider_accounts() else {
        return explicit.map(ToString::to_string);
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
    if let Some(req_id) = explicit {
        let owner_kind = match accounts
            .iter()
            .find(|acc| acc.get("id").and_then(Value::as_str) == Some(req_id))
        {
            Some(acc) => Some(
                acc.get("providerKind")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
            ),
            None => match db.get_provider_account(req_id) {
                Ok(acc) => Some(
                    acc.get("providerKind")
                        .and_then(Value::as_str)
                        .map(ToString::to_string),
                ),
                Err(crate::DbError::NotFound { .. }) => None,
                Err(_) => Some(None),
            },
        };
        if let Some(kind) = owner_kind
            && kind
                .as_deref()
                .map(str::trim)
                .filter(|pk| !pk.is_empty())
                .is_none_or(|pk| !normalize_provider_id(pk).eq_ignore_ascii_case(norm_provider))
        {
            return Some(req_id.to_string());
        }
    }
    let requested = explicit.or(default_account_id);
    match requested {
        Some(req_id) => {
            if matching_enabled
                .iter()
                .any(|acc| acc.get("id").and_then(Value::as_str) == Some(req_id))
            {
                Some(req_id.to_string())
            } else {
                highest_priority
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
            "default": "claude",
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
            "allowConversationAccountSwitch": false
        },
        "compaction": {
            "idleCompactEnabled": false,
            "idleCompactMinUsedPercent": crate::idle_compaction::IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT
        },
        "projects": {}
    })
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
                    Value::String(crate::write::now_iso())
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

pub(crate) fn try_read_persisted_settings_json(data_dir: &Path) -> Result<Value, DbError> {
    let mut base = default_settings_json();
    let bytes = match fs::read(data_dir.join("settings.json")) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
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
    overlay_persisted_in_place(&mut base, parsed);
    Ok(base)
}

pub(crate) fn normalize_unreleased_reply_style(view: &mut Value) {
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
    crate::idle_compaction::normalize_idle_compaction_fields(&mut view);
    sync_appearance_fields(&mut view, None);
    sync_setup_completion_fields(&mut view, None, false);
    crate::settings_contract::sanitize_settings_contract_for_read(&mut view);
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
    let raw = try_read_persisted_settings_json(data_dir)?;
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
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::DeskDb;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("af-db-settings-{label}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn migrations_dir() -> PathBuf {
        crate::test_support::migrations_dir()
    }

    #[test]
    fn malformed_map_keys_can_be_explicitly_removed_without_losing_siblings() {
        let dir = temp_dir("settings-explicit-key-repair");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).unwrap();
        let file = dir.join("settings.json");
        let raw = json!({
            "version":1, "appearance":7,
            "models":{"custom":{"Bad Key":[], "agy":[{"id":"keep"}]},"hidden":{"Bad Key":[], "codex":["keep"]}},
            "providers":{"fallbacks":{"bad_slot":[], "orchestrator":[]}, "projects":{"p":{"bad_slot":7}}}
        });
        let original = serde_json::to_vec(&raw).unwrap();
        std::fs::write(&file, &original).unwrap();
        assert!(
            db.patch_settings_json(&dir, &json!({"theme":"light"}))
                .is_err()
        );
        assert_eq!(std::fs::read(&file).unwrap(), original);
        let repair = json!({
            "appearance":null,
            "models":{"custom":{"Bad Key":null},"hidden":{"Bad Key":null}},
            "providers":{"fallbacks":{"bad_slot":null},"projects":{"p":{"bad_slot":null}}}
        });
        for _ in 0..2 {
            db.patch_settings_json(&dir, &repair).unwrap();
            let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(saved["models"]["custom"], json!({"agy":[{"id":"keep"}]}));
            assert_eq!(saved["models"]["hidden"], json!({"codex":["keep"]}));
            assert_eq!(saved["providers"]["fallbacks"], json!({"orchestrator":[]}));
            assert_eq!(saved["providers"]["projects"]["p"], json!({}));
            assert!(saved["appearance"].is_object());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn damaged_limits_are_restrictive_and_direct_api_disables_round_trip() {
        let ids = json!([
            "anthropic-messages",
            "openai-responses",
            "google-generate-content"
        ]);
        let patch = json!({"providers":{"disabled":ids}});
        validate_settings_patch(&patch).unwrap();
        validate_merged_settings(&patch).unwrap();
        assert_eq!(
            project_settings_for_read(&patch)["providers"]["disabled"],
            ids
        );
        for invalid in ["unknown-slug", "openai_responses", "Anthropic-Messages"] {
            let entry = json!({"providers":{"disabled":[invalid]}});
            assert!(validate_settings_patch(&entry).is_err());
            assert!(validate_merged_settings(&entry).is_err());
        }
        let price = json!({"provider":"codex","model":"a","inputPerMTok":1,"outputPerMTok":2,
                        "cacheReadPerMTok":0,"cacheWritePerMTok":0,"asOf":"2026-01-01"});
        let invalid_default = project_settings_for_read(&json!({"autonomy":{"default":null}}));
        assert_eq!(invalid_default["autonomy"]["default"], "read_only");
        let raw = json!({
            "autonomy":{"ownerCap":7,"default":"invalid","unattendedCap":false},
            "tokenSaver":{"roles":{"reviewer":"bad","agent":"lite"}},
            "usage":{"prices":[1, price],"budgets":"bad"},
            "providers":{"disabled":["unknown-slug","openai-responses"]}
        });
        let view = project_settings_for_read(&raw);
        assert_eq!(read_owner_autonomy_cap(&view), Some("read_only"));
        assert_eq!(read_unattended_autonomy_cap(&view), Some("read_only"));
        assert_eq!(view["autonomy"]["default"], "read_only");
        assert_eq!(
            view["tokenSaver"]["roles"],
            json!({"reviewer":null,"agent":"lite"})
        );
        assert_eq!(view["usage"], json!({"prices":[price],"budgets":[]}));
        assert_eq!(view["providers"]["disabled"], json!(["openai-responses"]));
        assert!(validate_merged_settings(&raw).is_err());
        let scalar = project_settings_for_read(&json!({"autonomy":7}));
        assert_eq!(read_owner_autonomy_cap(&scalar), Some("read_only"));
        let reset =
            project_settings_for_read(&json!({"autonomy":{"ownerCap":null,"default":"auto"}}));
        assert_eq!(read_owner_autonomy_cap(&reset), None);
        assert_eq!(reset["autonomy"]["default"], "auto");
    }

    #[test]
    fn validates_and_deduplicates_disabled_providers_in_patch_settings() {
        let dir = temp_dir("validate");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let bad_type = db
            .patch_settings_json(&dir, &json!({ "providers": { "disabled": "claude" } }))
            .expect_err("non-array disabled must fail");
        assert!(matches!(
            bad_type,
            DbError::InvalidInput {
                code: "invalid_provider_id",
                ..
            }
        ));

        let bad_elem = db
            .patch_settings_json(&dir, &json!({ "providers": { "disabled": [42] } }))
            .expect_err("non-string entry must fail");
        assert!(matches!(
            bad_elem,
            DbError::InvalidInput {
                code: "invalid_provider_id",
                ..
            }
        ));

        let bad_id = db
            .patch_settings_json(&dir, &json!({ "providers": { "disabled": ["unknown"] } }))
            .expect_err("unknown provider id must fail");
        assert!(matches!(
            bad_id,
            DbError::InvalidInput {
                code: "invalid_provider_id",
                ..
            }
        ));

        let updated = db
            .patch_settings_json(
                &dir,
                &json!({ "providers": { "disabled": ["gemini", "gemini", "cursor"] } }),
            )
            .expect("valid patch");
        assert_eq!(
            updated["providers"]["disabled"],
            json!(["gemini", "cursor"])
        );
        assert_eq!(
            read_disabled_providers(&dir),
            vec!["gemini".to_string(), "cursor".to_string()]
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_enabled_provider_handles_explicit_auto_all_disabled_and_alias() {
        let disabled = vec!["claude".to_string()];
        let order = ["claude", "codex", "cursor"];

        let explicit_disabled = resolve_enabled_provider(Some("claude"), &disabled, &order)
            .expect_err("explicit disabled must fail");
        assert!(matches!(
            explicit_disabled,
            DbError::Conflict {
                code: "provider_disabled",
                ..
            }
        ));

        let alias_disabled = resolve_enabled_provider(Some("claude-code"), &disabled, &order)
            .expect_err("claude-code alias must match claude");
        assert!(matches!(
            alias_disabled,
            DbError::Conflict {
                code: "provider_disabled",
                ..
            }
        ));

        assert_eq!(
            resolve_enabled_provider(Some("claude-code"), &[], &order).expect("alias enabled"),
            "claude"
        );
        assert_eq!(normalize_provider_id("antigravity"), "agy");
        assert!(is_known_provider_id("agy"));
        assert_eq!(
            resolve_enabled_provider(Some("antigravity"), &[], &order).expect("agy alias enabled"),
            "agy"
        );
        let agy_alias_disabled =
            resolve_enabled_provider(Some("antigravity"), &["agy".to_string()], &order)
                .expect_err("agy alias disabled");
        assert!(matches!(
            agy_alias_disabled,
            DbError::Conflict {
                code: "provider_disabled",
                ..
            }
        ));
        let first_disabled = resolve_enabled_provider(None, &disabled, &order)
            .expect_err("disabled primary fallback must be denied without skipping");
        assert!(matches!(
            first_disabled,
            DbError::Conflict {
                code: "provider_disabled",
                ..
            }
        ));
        let auto_disabled = resolve_enabled_provider(Some("auto"), &disabled, &order)
            .expect_err("auto must not skip disabled default provider");
        assert!(matches!(
            auto_disabled,
            DbError::Conflict {
                code: "provider_disabled",
                ..
            }
        ));
        assert_eq!(
            resolve_enabled_provider(Some("codex"), &disabled, &order).expect("explicit enabled"),
            "codex"
        );

        let all_disabled: Vec<String> = KNOWN_PROVIDER_IDS
            .iter()
            .map(|id| (*id).to_string())
            .collect();
        let none_left = resolve_enabled_provider(None, &all_disabled, KNOWN_PROVIDER_IDS)
            .expect_err("all disabled must fail");
        assert!(matches!(
            none_left,
            DbError::Conflict {
                code: "provider_disabled",
                ..
            }
        ));
    }

    #[test]
    fn resolve_session_body_binds_and_falls_back_account_id_for_agy() {
        let dir = temp_dir("agy-account-bind");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let acc_low = db
            .create_provider_account(&json!({
                "id": "agy-acc-low",
                "providerKind": "agy",
                "label": "AGY Low",
                "enabled": true
            }))
            .expect("create low priority");
        let acc_high = db
            .create_provider_account(&json!({
                "id": "agy-acc-high",
                "providerKind": "agy",
                "label": "AGY High",
                "enabled": true
            }))
            .expect("create high priority");
        db.reorder_provider_accounts(&[
            acc_high["id"].as_str().unwrap().to_string(),
            acc_low["id"].as_str().unwrap().to_string(),
        ])
        .expect("reorder");

        let exact = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            None,
            None,
            &json!({ "provider": "agy", "accountId": "agy-acc-low" }),
        )
        .expect("exact account");
        assert_eq!(exact["provider"], "agy");
        assert_eq!(exact["accountId"], "agy-acc-low");

        let legacy_fallback = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            None,
            None,
            &json!({ "provider": "agy", "accountId": "default:agy" }),
        )
        .expect("legacy alias fallback");
        assert_eq!(legacy_fallback["accountId"], "agy-acc-high");

        let missing_fallback = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            None,
            None,
            &json!({ "provider": "agy", "accountId": "deleted-missing-id" }),
        )
        .expect("missing id fallback");
        assert_eq!(missing_fallback["accountId"], "agy-acc-high");

        let omitted_auto = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            None,
            None,
            &json!({ "provider": "agy" }),
        )
        .expect("omitted auto bind");
        assert_eq!(omitted_auto["accountId"], "agy-acc-high");

        let no_accounts = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            None,
            None,
            &json!({ "provider": "codex", "accountId": "missing-codex" }),
        )
        .expect("no accounts omits gracefully");
        assert!(no_accounts.get("accountId").is_none());

        let cross_provider = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            None,
            None,
            &json!({ "provider": "codex", "accountId": "agy-acc-low" }),
        )
        .expect("cross provider account is kept for the execution policy");
        assert_eq!(cross_provider["provider"], "codex");
        assert_eq!(cross_provider["accountId"], "agy-acc-low");

        db.create_provider_account(&json!({
            "id": "agy-acc-archived",
            "providerKind": "agy",
            "label": "AGY Archived",
            "enabled": true
        }))
        .expect("create archived");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE provider_accounts SET archived_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                ["agy-acc-archived"],
            )?;
            Ok(())
        })
        .expect("archive account");
        let archived_cross = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            None,
            None,
            &json!({ "provider": "codex", "accountId": "agy-acc-archived" }),
        )
        .expect("archived cross provider account is kept for the execution policy");
        assert_eq!(archived_cross["accountId"], "agy-acc-archived");

        db.create_provider_account(&json!({
            "id": "claude-acc-upper",
            "providerKind": "Claude",
            "label": "Claude Upper",
            "enabled": true
        }))
        .expect("create upper-case kind");
        let upper_same = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            None,
            None,
            &json!({ "provider": "claude", "accountId": "claude-acc-upper" }),
        )
        .expect("case-variant same provider account is kept");
        assert_eq!(upper_same["accountId"], "claude-acc-upper");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_opencode_default_falls_back_cleanly_and_explicit_opencode_is_rejected() {
        let dir = temp_dir("legacy-opencode");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        assert_eq!(
            resolve_enabled_provider(None, &[], &["opencode", "codex"]).expect("skip opencode"),
            "codex"
        );

        let project_dir = dir.join("proj");
        fs::create_dir_all(&project_dir).expect("mkdir proj");
        let (project, _) = db
            .create_project(&json!({
                "name": "Legacy",
                "path": project_dir.display().to_string(),
            }))
            .expect("create project");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET default_provider = 'opencode' WHERE id = ?1",
                rusqlite::params![project.id],
            )
            .map_err(DbError::from)
        })
        .expect("set legacy project default_provider");

        fs::write(
            dir.join("settings.json"),
            json!({
                "providers": {
                    "default": "opencode",
                    "roles": {
                        "agent": { "provider": "opencode" }
                    }
                }
            })
            .to_string(),
        )
        .expect("seed legacy settings");

        let resolved = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            Some(&project.id),
            Some("opencode"),
            &json!({ "provider": "auto" }),
        )
        .expect("fallback from legacy opencode");
        assert_eq!(resolved["provider"], "claude");

        db.patch_settings_json(
            &dir,
            &json!({
                "providers": {
                    "disabled": ["claude"],
                    "default": "opencode",
                    "roles": {
                        "agent": { "provider": "opencode" }
                    }
                }
            }),
        )
        .expect("disable claude");

        let disabled_default_err = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            Some(&project.id),
            None,
            &json!({}),
        )
        .expect_err("disabled default provider must fail without skipping to next provider");
        assert!(matches!(
            disabled_default_err,
            DbError::Conflict {
                code: "provider_disabled",
                ..
            }
        ));

        let explicit_err = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "agent",
            Some(&project.id),
            None,
            &json!({ "provider": "opencode" }),
        )
        .expect_err("explicit opencode must fail");
        assert!(matches!(
            explicit_err,
            DbError::InvalidInput {
                code: "unknown_provider",
                ..
            }
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_registered_ids_start_a_session_and_a_stored_retired_default_is_kept_but_skipped() {
        let dir = temp_dir("retired-provider-default");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let resolve = |body: Value| {
            resolve_session_body_with_enabled_provider(&db, &dir, "agent", None, None, &body)
        };

        for provider in ProviderId::ALL {
            let resolved =
                resolve(json!({ "provider": provider.id() })).expect("registered provider");
            assert_eq!(resolved["provider"], provider.id());
        }
        for name in ["cursor", "gemini", "never-registered"] {
            let refused = resolve(json!({ "provider": name })).expect_err(name);
            assert!(
                matches!(
                    refused,
                    DbError::InvalidInput {
                        code: "unknown_provider",
                        ..
                    }
                ),
                "{name}: {refused:?}"
            );
        }
        for retired in ["cursor", "gemini"] {
            db.patch_settings_json(
                &dir,
                &json!({ "providers": {
                    "default": retired,
                    "roles": { "agent": { "provider": retired } }
                } }),
            )
            .expect("store retired default");
            let resolved = resolve(json!({})).expect("skip retired default");
            assert_eq!(resolved["provider"], "claude", "{retired}");
            let stored = read_settings_json(&dir);
            assert_eq!(stored["providers"]["default"], retired);
            assert_eq!(
                resolve_default_provider_for_kind(DefaultProviderKind::Session, &stored),
                retired
            );
            assert_eq!(stored["providers"]["roles"]["agent"]["provider"], retired);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn syncs_setup_completed_flat_and_nested_keys_on_read_and_patch() {
        let dir = temp_dir("setup-sync");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let defaults = read_settings_json(&dir);
        assert_eq!(defaults["setupCompleted"], json!(false));
        assert_eq!(defaults["setup"]["completed"], json!(false));
        assert_eq!(defaults["setup"]["completedAt"], Value::Null);
        assert!(!is_setup_completed(&defaults));

        fs::write(dir.join("settings.json"), r#"{"setupCompleted": true}"#)
            .expect("write legacy flat");
        let from_flat = read_settings_json(&dir);
        assert_eq!(from_flat["setupCompleted"], json!(true));
        assert_eq!(from_flat["setup"]["completed"], json!(true));
        assert!(is_setup_completed(&from_flat));

        fs::write(
            dir.join("settings.json"),
            r#"{"setup": {"completed": true, "completedAt": "2026-11-30T10:00:00.000Z"}}"#,
        )
        .expect("write legacy nested");
        let from_nested = read_settings_json(&dir);
        assert_eq!(from_nested["setupCompleted"], json!(true));
        assert_eq!(from_nested["setup"]["completed"], json!(true));
        assert_eq!(
            from_nested["setup"]["completedAt"],
            json!("2026-11-30T10:00:00.000Z")
        );

        fs::write(
            dir.join("settings.json"),
            r#"{"setup": {"completed": false}, "setupCompleted": true}"#,
        )
        .expect("write mixed false nested true flat");
        let mixed_flat_true = read_settings_json(&dir);
        assert_eq!(mixed_flat_true["setupCompleted"], json!(true));
        assert_eq!(mixed_flat_true["setup"]["completed"], json!(true));
        assert!(is_setup_completed(&mixed_flat_true));

        fs::write(
            dir.join("settings.json"),
            r#"{"setup": {"completed": true}, "setupCompleted": false}"#,
        )
        .expect("write mixed true nested false flat");
        let mixed_nested_true = read_settings_json(&dir);
        assert_eq!(mixed_nested_true["setupCompleted"], json!(true));
        assert_eq!(mixed_nested_true["setup"]["completed"], json!(true));
        assert!(is_setup_completed(&mixed_nested_true));

        let cleared = db
            .patch_settings_json(&dir, &json!({ "setup": { "completed": false } }))
            .expect("clear via nested");
        assert_eq!(cleared["setupCompleted"], json!(false));
        assert_eq!(cleared["setup"]["completed"], json!(false));
        assert_eq!(cleared["setup"]["completedAt"], Value::Null);
        assert!(!is_setup_completed(&read_settings_json(&dir)));

        let completed = db
            .patch_settings_json(&dir, &json!({ "setupCompleted": true }))
            .expect("complete via flat");
        assert_eq!(completed["setupCompleted"], json!(true));
        assert_eq!(completed["setup"]["completed"], json!(true));
        assert!(completed["setup"]["completedAt"].as_str().is_some());

        let events = db.list_events_after(0, 20).expect("events");
        let last_ev = events.last().expect("settings.updated event");
        assert_eq!(last_ev.event_type, "settings.updated");
        assert_eq!(last_ev.payload["settings"]["setupCompleted"], json!(true));
        assert_eq!(
            last_ev.payload["settings"]["setup"]["completed"],
            json!(true)
        );

        let bad_flat = db
            .patch_settings_json(&dir, &json!({ "setupCompleted": "yes" }))
            .expect_err("non-bool setupCompleted");
        assert!(matches!(
            bad_flat,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ));
        let bad_nested = db
            .patch_settings_json(&dir, &json!({ "setup": { "completed": 1 } }))
            .expect_err("non-bool setup.completed");
        assert!(matches!(
            bad_nested,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn option1_autonomy_defaults_inheritance_and_unattended_protection() {
        assert_eq!(
            normalize_autonomy_level(Some("read_only")),
            Some("read_only")
        );
        assert_eq!(
            normalize_autonomy_level(Some(" readonly ")),
            Some("read_only")
        );
        assert_eq!(
            normalize_autonomy_level(Some("read-only")),
            Some("read_only")
        );
        assert_eq!(normalize_autonomy_level(Some("auto")), Some("auto"));
        assert_eq!(
            normalize_autonomy_level(Some(" SUPERVISED ")),
            Some("supervised")
        );
        assert_eq!(normalize_autonomy_level(Some("full")), Some("full"));
        assert_eq!(normalize_autonomy_level(Some("assisted")), None);
        assert_eq!(normalize_autonomy_level(Some("")), None);
        assert_eq!(normalize_autonomy_level(None), None);

        let defs = default_settings_json();
        assert_eq!(defs["autonomy"]["default"], json!("auto"));

        let dir = temp_dir("option1-autonomy");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let proj_dir = dir.join("proj");
        fs::create_dir_all(&proj_dir).expect("mkdir proj");
        let (proj, _) = db
            .create_project(&json!({ "path": proj_dir.display().to_string(), "name": "Opt1" }))
            .expect("create project");

        let human_default = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "worker",
            Some(&proj.id),
            None,
            &json!({ "provider": "codex" }),
        )
        .expect("human default");
        assert_eq!(human_default["autonomy"], json!("auto"));
        assert_eq!(human_default["startMeta"]["autonomyExplicit"], json!(false));

        db.patch_settings_json(&dir, &json!({ "autonomy": { "default": "full" } }))
            .expect("set global full");
        let human_settings_full = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "worker",
            Some(&proj.id),
            None,
            &json!({ "provider": "claude" }),
        )
        .expect("human inherits settings full");
        assert_eq!(human_settings_full["autonomy"], json!("full"));
        assert_eq!(
            human_settings_full["startMeta"]["autonomyExplicit"],
            json!(false)
        );
        let pm_stays_read_only = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "pm",
            Some(&proj.id),
            None,
            &json!({ "provider": "claude" }),
        )
        .expect("pm stays read_only under full global setting");
        assert_eq!(pm_stays_read_only["autonomy"], json!("read_only"));
        assert_eq!(
            pm_stays_read_only["startMeta"]["autonomyExplicit"],
            json!(false)
        );

        let unattended_blocked = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "worker",
            Some(&proj.id),
            None,
            &json!({ "provider": "claude", "startedBy": { "kind": "cron" } }),
        )
        .expect("unattended blocked");
        assert_eq!(unattended_blocked["autonomy"], json!("supervised"));
        assert_eq!(
            unattended_blocked["startMeta"]["autonomyExplicit"],
            json!(false)
        );

        db.update_project(&proj.id, &json!({ "autonomy": "supervised" }))
            .expect("set project autonomy");
        let human_proj_override = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "worker",
            Some(&proj.id),
            None,
            &json!({ "provider": "codex" }),
        )
        .expect("project autonomy overrides settings");
        assert_eq!(human_proj_override["autonomy"], json!("supervised"));
        assert_eq!(
            human_proj_override["startMeta"]["autonomyExplicit"],
            json!(false)
        );

        let human_explicit = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "worker",
            Some(&proj.id),
            None,
            &json!({ "provider": "codex", "autonomy": "full" }),
        )
        .expect("explicit overrides project");
        assert_eq!(human_explicit["autonomy"], json!("full"));
        assert_eq!(human_explicit["startMeta"]["autonomyExplicit"], json!(true));

        db.update_project(&proj.id, &json!({ "autonomy": null }))
            .expect("clear project autonomy");
        db.patch_settings_json(&dir, &json!({ "autonomy": { "default": "read_only" } }))
            .expect("set global read_only");
        let human_read_only = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "worker",
            Some(&proj.id),
            None,
            &json!({ "provider": "codex" }),
        )
        .expect("human inherits settings read_only");
        assert_eq!(human_read_only["autonomy"], json!("read_only"));
        assert_eq!(
            human_read_only["startMeta"]["autonomyExplicit"],
            json!(false)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_autonomy_mode_never_leaks_into_session_permissions() {
        let dir = temp_dir("factory-mode-isolation");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let proj_dir = dir.join("proj");
        fs::create_dir_all(&proj_dir).expect("mkdir proj");
        let (proj, _) = db
            .create_project(&json!({ "path": proj_dir.display().to_string(), "name": "Iso" }))
            .expect("create project");
        db.patch_settings_json(&dir, &json!({ "autonomy": { "default": "read_only" } }))
            .expect("set global read_only");

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET autonomy = NULL, autonomy_mode = 'full' WHERE id = ?1",
                rusqlite::params![proj.id],
            )
            .map_err(DbError::from)
        })
        .expect("seed legacy autonomy_mode=full row");

        let from_legacy_full = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "worker",
            Some(&proj.id),
            None,
            &json!({ "provider": "codex" }),
        )
        .expect("resolve session with legacy autonomy_mode=full");
        assert_eq!(from_legacy_full["autonomy"], json!("read_only"));

        for mode in crate::factory::FACTORY_AUTONOMY_MODES {
            db.set_project_factory_mode(&proj.id, mode, None)
                .expect("set factory mode");
            let resolved = resolve_session_body_with_enabled_provider(
                &db,
                &dir,
                "worker",
                Some(&proj.id),
                None,
                &json!({ "provider": "codex" }),
            )
            .expect("resolve session");
            assert_eq!(resolved["autonomy"], json!("read_only"));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn self_improvement_settings_enforces_draft_only_and_is_decoupled_from_factory() {
        let dir = temp_dir("self-improvement-settings");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let defaults = read_settings_json(&dir);
        assert_eq!(
            read_self_improvement_settings(&defaults),
            SelfImprovementSettingsData {
                enabled: false,
                capture_review_lessons: false,
                proposal_mode: "draft_only".to_string(),
            }
        );

        let factory_only = json!({ "factory": { "enabled": true, "lessonsAutoInject": true } });
        assert_eq!(
            read_self_improvement_settings(&factory_only),
            SelfImprovementSettingsData {
                enabled: false,
                capture_review_lessons: false,
                proposal_mode: "draft_only".to_string(),
            }
        );

        for blocked in ["staged", "local", "team", "auto_promote", "promote"] {
            let err = db
                .patch_settings_json(
                    &dir,
                    &json!({ "selfImprovement": { "proposalMode": blocked } }),
                )
                .expect_err("non-draft proposalMode must be rejected");
            assert!(matches!(
                err,
                DbError::Forbidden {
                    code: "promotion_gated_by_m7_g7",
                    ..
                }
            ));
        }

        let bad_shape = db
            .patch_settings_json(&dir, &json!({ "selfImprovement": "invalid" }))
            .expect_err("non-object selfImprovement must fail");
        assert!(matches!(
            bad_shape,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ));

        let updated = db
            .patch_settings_json(
                &dir,
                &json!({
                    "selfImprovement": {
                        "enabled": true,
                        "captureReviewLessons": true,
                        "proposalMode": "draft_only"
                    }
                }),
            )
            .expect("valid selfImprovement patch");
        assert_eq!(
            read_self_improvement_settings(&updated),
            SelfImprovementSettingsData {
                enabled: true,
                capture_review_lessons: true,
                proposal_mode: "draft_only".to_string(),
            }
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn response_style_settings_defaults_validates_and_deep_merges() {
        let dir = temp_dir("response-style-settings");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let defaults = try_read_settings_json(&dir).expect("default settings");
        assert_eq!(
            defaults["responseStyle"],
            json!({ "preset": "default", "customText": "" })
        );
        assert_eq!(
            read_response_style_settings(&defaults),
            ResponseStyleSettingsData::default()
        );

        fs::write(
            dir.join("settings.json"),
            r#"{"theme":"dark","locale":"en"}"#,
        )
        .expect("write legacy settings");
        let legacy = try_read_settings_json(&dir).expect("legacy settings without responseStyle");
        assert_eq!(
            legacy["responseStyle"],
            json!({ "preset": "default", "customText": "" })
        );

        let non_obj = db
            .patch_settings_json(&dir, &json!({ "responseStyle": "concise" }))
            .expect_err("non-object responseStyle must fail");
        assert!(matches!(
            non_obj,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ));

        let invalid_preset = db
            .patch_settings_json(&dir, &json!({ "responseStyle": { "preset": "pirate" } }))
            .expect_err("unknown preset must fail");
        assert!(matches!(
            invalid_preset,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ));

        let invalid_custom_type = db
            .patch_settings_json(&dir, &json!({ "responseStyle": { "customText": 123 } }))
            .expect_err("non-string customText must fail");
        assert!(matches!(
            invalid_custom_type,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ));

        let too_long = "가".repeat(RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS + 1);
        let over_limit = db
            .patch_settings_json(
                &dir,
                &json!({ "responseStyle": { "customText": too_long } }),
            )
            .expect_err("customText exceeding 4000 Unicode chars must fail");
        assert!(matches!(
            over_limit,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ));

        let exact_limit = "한".repeat(RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS);
        let updated_custom = db
            .patch_settings_json(
                &dir,
                &json!({ "responseStyle": { "preset": "custom", "customText": exact_limit } }),
            )
            .expect("4000 Unicode chars customText must succeed");
        assert_eq!(updated_custom["responseStyle"]["preset"], json!("custom"));
        assert_eq!(
            updated_custom["responseStyle"]["customText"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS
        );

        let merged_preset = db
            .patch_settings_json(&dir, &json!({ "responseStyle": { "preset": "friendly" } }))
            .expect("partial preset update must deep merge");
        assert_eq!(merged_preset["responseStyle"]["preset"], json!("friendly"));
        assert_eq!(
            merged_preset["responseStyle"]["customText"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            RESPONSE_STYLE_CUSTOM_TEXT_MAX_CHARS
        );

        for preset in RESPONSE_STYLE_PRESETS {
            let res = db
                .patch_settings_json(&dir, &json!({ "responseStyle": { "preset": preset } }))
                .expect("every allowed preset must succeed");
            assert_eq!(res["responseStyle"]["preset"], json!(preset));
        }

        fs::write(
            dir.join("settings.json"),
            r#"{"theme":"dark","responseStyle":"corrupted"}"#,
        )
        .expect("write corrupted responseStyle string");
        let recovered_str =
            try_read_settings_json(&dir).expect("corrupted string responseStyle must recover");
        assert_eq!(
            recovered_str["responseStyle"],
            json!({ "preset": "default", "customText": "" })
        );

        fs::write(
            dir.join("settings.json"),
            r#"{"theme":"dark","responseStyle":{"preset":"bogus","customText":42}}"#,
        )
        .expect("write corrupted responseStyle object");
        let recovered_obj =
            try_read_settings_json(&dir).expect("corrupted object responseStyle must recover");
        assert_eq!(
            recovered_obj["responseStyle"],
            json!({ "preset": "default", "customText": "" })
        );
        let repaired = db
            .patch_settings_json(&dir, &json!({ "responseStyle": { "preset": "concise" } }))
            .expect("PATCH must succeed and repair corrupted persisted responseStyle");
        assert_eq!(
            repaired["responseStyle"],
            json!({ "preset": "concise", "customText": "" })
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_patch_validates_af_attach() {
        let dir = temp_dir("af-attach-validate");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        for bad_af in [json!(null), json!("bad"), json!(42), json!([])] {
            let err = db
                .patch_settings_json(&dir, &json!({ "af": bad_af }))
                .expect_err("non-object af must fail");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ));
        }

        for bad_attach in [json!(null), json!("bad"), json!(42), json!([])] {
            let err = db
                .patch_settings_json(&dir, &json!({ "af": { "attach": bad_attach } }))
                .expect_err("non-object af.attach must fail");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ));
        }

        for bad_stalled in [
            json!(-1),
            json!(101),
            json!(1.5),
            json!("5"),
            json!(null),
            json!(true),
        ] {
            let err = db
                .patch_settings_json(
                    &dir,
                    &json!({ "af": { "attach": { "maxStalledTurns": bad_stalled } } }),
                )
                .expect_err("invalid maxStalledTurns must fail");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ));
        }

        for legacy_key in ["fastExitThresholdMs", "maxFastExits", "backoffMs"] {
            for bad_val in [json!(-1), json!(1.5), json!("10"), json!(null), json!(true)] {
                let mut attach = Map::new();
                attach.insert(legacy_key.to_string(), bad_val);
                let err = db
                    .patch_settings_json(
                        &dir,
                        &json!({ "af": { "attach": Value::Object(attach) } }),
                    )
                    .expect_err("invalid legacy af.attach field must fail");
                assert!(matches!(
                    err,
                    DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        ..
                    }
                ));
            }
        }

        let missing_patch = db
            .patch_settings_json(&dir, &json!({ "af": { "attach": {} } }))
            .expect("empty af.attach patch keeps defaults");
        assert_eq!(
            read_af_attach_settings(&missing_patch),
            AfAttachSettingsData::default()
        );

        let zero_stalled = db
            .patch_settings_json(
                &dir,
                &json!({ "af": { "attach": { "maxStalledTurns": 0 } } }),
            )
            .expect("maxStalledTurns 0 means off and must succeed");
        assert_eq!(zero_stalled["af"]["attach"]["maxStalledTurns"], json!(0));
        assert_eq!(read_af_attach_settings(&zero_stalled).max_stalled_turns, 0);

        let max_stalled = db
            .patch_settings_json(
                &dir,
                &json!({ "af": { "attach": { "maxStalledTurns": 100 } } }),
            )
            .expect("maxStalledTurns 100 boundary must succeed");
        assert_eq!(max_stalled["af"]["attach"]["maxStalledTurns"], json!(100));
        assert_eq!(read_af_attach_settings(&max_stalled).max_stalled_turns, 100);

        let legacy_zero = db
            .patch_settings_json(
                &dir,
                &json!({
                    "af": {
                        "attach": {
                            "fastExitThresholdMs": 0,
                            "maxFastExits": 0,
                            "backoffMs": 0
                        }
                    }
                }),
            )
            .expect("legacy keys accept 0");
        assert_eq!(
            read_af_attach_settings(&legacy_zero),
            AfAttachSettingsData {
                fast_exit_threshold_ms: 0,
                max_fast_exits: 0,
                backoff_ms: 0,
                max_stalled_turns: 100,
            }
        );

        let file = dir.join("settings.json");
        let mut saved: Value =
            serde_json::from_slice(&fs::read(&file).expect("settings")).expect("json");
        saved["af"]["attach"]["unknownExtra"] = json!("keep");
        fs::write(&file, saved.to_string()).expect("seed unknown key");

        let legacy_large = db
            .patch_settings_json(
                &dir,
                &json!({
                    "af": {
                        "progress": { "maxRetries": 7 },
                        "attach": {
                            "fastExitThresholdMs": 25_000,
                            "maxFastExits": 101,
                            "backoffMs": 1_000_000
                        }
                    }
                }),
            )
            .expect("legacy keys have no 100 cap and saved unknown keys are kept");
        assert_eq!(
            read_af_attach_settings(&legacy_large),
            AfAttachSettingsData {
                fast_exit_threshold_ms: 25_000,
                max_fast_exits: 101,
                backoff_ms: 1_000_000,
                max_stalled_turns: 100,
            }
        );
        assert_eq!(legacy_large["af"]["progress"]["maxRetries"], json!(7));
        assert_eq!(legacy_large["af"]["attach"]["unknownExtra"], json!("keep"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn af_attach_legacy_keys_stay_within_safe_integer() {
        let dir = temp_dir("af-attach-safe-int");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        for legacy_key in ["fastExitThresholdMs", "maxFastExits", "backoffMs"] {
            let mut ok = Map::new();
            ok.insert(legacy_key.to_string(), json!(AF_ATTACH_SAFE_INTEGER_MAX));
            db.patch_settings_json(&dir, &json!({ "af": { "attach": ok } }))
                .expect("safe integer max is accepted");

            let mut too_big = Map::new();
            too_big.insert(
                legacy_key.to_string(),
                json!(AF_ATTACH_SAFE_INTEGER_MAX + 1),
            );
            let err = db
                .patch_settings_json(&dir, &json!({ "af": { "attach": too_big } }))
                .expect_err("above safe integer must fail");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ));
        }

        let stored = json!({ "af": { "attach": {
            "fastExitThresholdMs": AF_ATTACH_SAFE_INTEGER_MAX + 1,
            "maxFastExits": AF_ATTACH_SAFE_INTEGER_MAX + 1,
            "backoffMs": AF_ATTACH_SAFE_INTEGER_MAX + 1
        } } });
        assert_eq!(
            read_af_attach_settings(&stored),
            AfAttachSettingsData::default()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn af_attach_settings_default_and_recover() {
        let dir = temp_dir("af-attach-defaults");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let defaults = read_settings_json(&dir);
        assert_eq!(
            defaults["af"]["attach"],
            json!({
                "fastExitThresholdMs": 10_000,
                "maxFastExits": 3,
                "backoffMs": 300_000,
                "maxStalledTurns": 5
            })
        );
        assert_eq!(
            read_af_attach_settings(&defaults),
            AfAttachSettingsData {
                fast_exit_threshold_ms: 10_000,
                max_fast_exits: 3,
                backoff_ms: 300_000,
                max_stalled_turns: 5,
            }
        );
        assert_eq!(
            read_af_attach_settings(&json!({})),
            AfAttachSettingsData::default()
        );

        fs::write(dir.join("settings.json"), r#"{"theme":"dark"}"#).expect("write legacy");
        let legacy = try_read_settings_json(&dir).expect("legacy settings without af");
        assert_eq!(
            legacy["af"]["attach"],
            json!({
                "fastExitThresholdMs": 10_000,
                "maxFastExits": 3,
                "backoffMs": 300_000,
                "maxStalledTurns": 5
            })
        );
        assert_eq!(
            read_af_attach_settings(&legacy),
            AfAttachSettingsData::default()
        );

        fs::write(
            dir.join("settings.json"),
            r#"{"af":{"progress":{"maxRetries":9},"attach":"corrupted"}}"#,
        )
        .expect("write corrupted af.attach");
        let recovered_attach =
            try_read_settings_json(&dir).expect("corrupted af.attach must recover");
        assert_eq!(recovered_attach["af"]["progress"]["maxRetries"], json!(9));
        assert_eq!(
            read_af_attach_settings(&recovered_attach),
            AfAttachSettingsData::default()
        );

        fs::write(dir.join("settings.json"), r#"{"af":"corrupted"}"#).expect("write corrupted af");
        let recovered_af = try_read_settings_json(&dir).expect("corrupted af must recover");
        assert_eq!(
            read_af_attach_settings(&recovered_af),
            AfAttachSettingsData::default()
        );

        fs::write(dir.join("settings.json"), r#"{"af":null}"#).expect("write null af");
        let recovered_null_af = try_read_settings_json(&dir).expect("null af must recover");
        assert_eq!(
            read_af_attach_settings(&recovered_null_af),
            AfAttachSettingsData::default()
        );
        assert_eq!(
            recovered_null_af["af"]["attach"],
            json!({
                "fastExitThresholdMs": 10_000,
                "maxFastExits": 3,
                "backoffMs": 300_000,
                "maxStalledTurns": 5
            })
        );

        assert_eq!(
            read_af_attach_settings(&json!({ "af": { "attach": { "maxStalledTurns": 100 } } }))
                .max_stalled_turns,
            100
        );

        let all_invalid = json!({
            "af": {
                "attach": {
                    "fastExitThresholdMs": -1,
                    "maxFastExits": "3",
                    "backoffMs": 1.5,
                    "maxStalledTurns": 101
                }
            }
        });
        assert_eq!(
            read_af_attach_settings(&all_invalid),
            AfAttachSettingsData::default()
        );

        for bad_stalled in [json!(-1), json!(101), json!(1.5), json!("5"), json!(null)] {
            let raw = json!({ "af": { "attach": { "maxStalledTurns": bad_stalled } } });
            assert_eq!(read_af_attach_settings(&raw).max_stalled_turns, 5);
        }

        fs::write(
            dir.join("settings.json"),
            r#"{"af":{"attach":{"fastExitThresholdMs":0,"maxFastExits":-2,"backoffMs":60000,"maxStalledTurns":101}}}"#,
        )
        .expect("write mixed valid and invalid af.attach");
        let mixed = try_read_settings_json(&dir).expect("mixed af.attach must recover per key");
        assert_eq!(
            read_af_attach_settings(&mixed),
            AfAttachSettingsData {
                fast_exit_threshold_ms: 0,
                max_fast_exits: 3,
                backoff_ms: 60_000,
                max_stalled_turns: 5,
            }
        );
        assert_eq!(
            mixed["af"]["attach"],
            json!({
                "fastExitThresholdMs": 0,
                "maxFastExits": 3,
                "backoffMs": 60_000,
                "maxStalledTurns": 5
            })
        );

        let repaired = db
            .patch_settings_json(
                &dir,
                &json!({ "af": { "attach": { "maxStalledTurns": 0 } } }),
            )
            .expect("patch repairs corrupted persisted af.attach");
        assert_eq!(
            read_af_attach_settings(&repaired),
            AfAttachSettingsData {
                fast_exit_threshold_ms: 0,
                max_fast_exits: 3,
                backoff_ms: 60_000,
                max_stalled_turns: 0,
            }
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn account_failover_settings_default_off_isolated_from_legacy_and_validated() {
        let dir = temp_dir("account-failover-settings");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        assert_eq!(
            read_account_failover_settings(&read_settings_json(&dir)),
            AccountFailoverSettingsData::default()
        );
        db.patch_settings_json(&dir, &json!({"providers":{"autoSwitchOnLimit":true}}))
            .expect("legacy patch");
        let after = read_account_failover_settings_from_dir(&dir);
        assert!(
            ACCOUNT_FAILOVER_PROVIDERS
                .iter()
                .all(|p| !after.is_auto_switch_enabled(p))
        );
        for (id, kind) in [
            ("acc-c1", "claude"),
            ("acc-c2", "claude"),
            ("acc-x1", "codex"),
            ("acc-arch", "claude"),
        ] {
            db.create_provider_account(
                &json!({"id":id,"providerKind":kind,"label":id,"authMode":"subscription_cli"}),
            )
            .expect("create");
        }
        db.delete_provider_account("acc-arch").expect("archive");
        let updated = db
            .patch_settings_json(
                &dir,
                &json!({"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":true,"backupAccountIds":["acc-c2"," acc-c1 ","acc-c2"]}}}}),
            )
            .expect("valid patch");
        let cfg = read_account_failover_settings(&updated);
        assert!(
            ACCOUNT_FAILOVER_PROVIDERS
                .iter()
                .all(|p| !cfg.is_auto_switch_enabled(p))
        );
        assert!(cfg.claude.backup_account_ids.is_empty());
        for raw in [
            r#"{"providers":{"accountFailover":{"gemini":{"autoSwitchOnLimit":true}}}}"#,
            r#"{"providers":{"accountFailover":{"claude":{"backupAccountIds":["acc-x1"]}}}}"#,
            r#"{"providers":{"accountFailover":{"claude":{"backupAccountIds":["acc-arch"]}}}}"#,
            r#"{"providers":{"accountFailover":{"claude":{"unknownField":true}}}}"#,
            r#"{"providers":{"accountFailover":{"claude":{"autoDowngradeModelOnLimit":"yes"}}}}"#,
            r#"{"providers":{"accountFailover":{"claude":{"fallbackModels":"claude-sonnet-4-5"}}}}"#,
            r#"{"providers":{"accountFailover":{"claude":{"fallbackModels":[""]}}}}"#,
            r#"{"providers":{"accountFailover":{"claude":{"fallbackModels":["bad model"]}}}}"#,
            r#"{"providers":{"accountFailover":{"claude":{"fallbackModels":["bad\nmodel"]}}}}"#,
        ] {
            let v: Value = serde_json::from_str(raw).unwrap();
            assert!(matches!(
                db.patch_settings_json(&dir, &v),
                Err(DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                })
            ));
        }
        let too_many_models = json!({
            "providers": {
                "accountFailover": {
                    "claude": {
                        "fallbackModels": (0..=ACCOUNT_FAILOVER_MAX_FALLBACK_MODELS)
                            .map(|i| format!("claude-model-{i}"))
                            .collect::<Vec<_>>()
                    }
                }
            }
        });
        assert!(matches!(
            db.patch_settings_json(&dir, &too_many_models),
            Err(DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            })
        ));
        assert!(!after.is_auto_downgrade_model_enabled());
        let model_patched = db
            .patch_settings_json(
                &dir,
                &json!({
                    "providers": {
                        "accountFailover": {
                            "claude": {
                                "autoDowngradeModelOnLimit": true,
                                "fallbackModels": [" claude-sonnet-4-5 ", "claude-haiku-4-5", "claude-sonnet-4-5"]
                            }
                        }
                    }
                }),
            )
            .expect("valid model downgrade patch");
        assert_eq!(
            model_patched["providers"]["accountFailover"]["claude"]["autoDowngradeModelOnLimit"],
            false
        );
        let model_cfg = read_account_failover_settings(&model_patched);
        assert!(!model_cfg.claude.auto_downgrade_model_on_limit);
        assert!(!model_cfg.is_auto_downgrade_model_enabled());
        assert_eq!(
            model_cfg.claude.fallback_models,
            vec![
                "claude-sonnet-4-5".to_string(),
                "claude-haiku-4-5".to_string()
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_provider_table_matches_kind_contract() {
        let empty = json!({});
        assert_eq!(
            resolve_default_provider_for_kind(DefaultProviderKind::Bot, &empty),
            "codex"
        );
        assert_eq!(
            resolve_default_provider_for_kind(DefaultProviderKind::Automation, &empty),
            "claude"
        );
        assert_eq!(
            resolve_default_provider_for_kind(DefaultProviderKind::Session, &empty),
            "claude"
        );

        let custom_default = json!({ "providers": { "default": "agy" } });
        assert_eq!(
            resolve_default_provider_for_kind(DefaultProviderKind::Bot, &custom_default),
            "codex"
        );
        assert_eq!(
            resolve_default_provider_for_kind(DefaultProviderKind::Automation, &custom_default),
            "claude"
        );
        assert_eq!(
            resolve_default_provider_for_kind(DefaultProviderKind::Session, &custom_default),
            "agy"
        );
    }

    #[test]
    fn read_projection_sanitizes_only_corrupted_fields_and_preserves_disk_original() {
        let dir = temp_dir("read-projection-corrupt");
        let file = dir.join("settings.json");
        let favorite = json!({"provider":"agy","model":"kept","accountId":"default:agy"});
        let legacy = json!({
            "version": 1,
            "theme": "dark",
            "providers": {
                "orchestrator": { "provider": "claude", "model": 7, "effort": "high" }
            },
            "utilityModel": {
                "provider": "claude",
                "model": 7,
                "jobs": { "followups": false, "sessionTitles": "yes" }
            },
            "models": {
                "hidden": { "codex": [7, "x", "", null, "y"], "agy": ["z"], "Bad Key": [], "claude": false },
                "favorites": [false, favorite, { "provider": "codex", "model": "bad", "accountId": null }],
                "custom": {
                    "agy": ["legacy", { "id": " legacy " }, null, { "id": "kept", "label": false }],
                    "Bad Key": [],
                    "codex": false,
                    "claude": [{ "id": "x", "label": "X" }]
                }
            }
        });
        let raw_text = legacy.to_string();
        fs::write(&file, &raw_text).expect("write legacy");

        let view = try_read_settings_json(&dir).expect("read sanitized view");
        assert_eq!(view["theme"], json!("dark"));
        assert_eq!(
            view["providers"]["orchestrator"]["provider"],
            json!("claude")
        );
        assert_eq!(view["providers"]["orchestrator"]["model"], Value::Null);
        assert_eq!(view["providers"]["orchestrator"]["effort"], json!("high"));
        assert_eq!(view["utilityModel"]["provider"], json!("claude"));
        assert_eq!(view["utilityModel"]["model"], Value::Null);
        assert_eq!(view["utilityModel"]["jobs"]["followups"], json!(false));
        assert!(view["utilityModel"]["jobs"].get("sessionTitles").is_none());
        assert_eq!(
            view["models"],
            json!({
                "hidden": { "codex": ["x", "y"], "agy": ["z"] },
                "favorites": [favorite],
                "custom": {
                    "agy": [{ "id": "legacy" }, { "id": "kept" }],
                    "claude": [{ "id": "x", "label": "X" }]
                }
            })
        );
        assert_eq!(fs::read_to_string(&file).expect("disk unchanged"), raw_text);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_boundary_rejects_unrepaired_merged_corruption_without_losing_or_resaving() {
        let dir = temp_dir("write-boundary-corrupt");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let stored = json!({
            "version": 1,
            "theme": "dark",
            "utilityModel": {
                "provider": "claude",
                "model": 7,
                "jobs": { "followups": false }
            },
            "models": {
                "custom": {
                    "agy": ["legacy"],
                    "claude": [{ "id": "keep", "label": "Keep" }]
                }
            }
        })
        .to_string();
        fs::write(&file, &stored).expect("seed corrupted settings");
        let seq_before = db.head_seq().expect("seq");

        for partial in [
            json!({ "theme": "light" }),
            json!({ "utilityModel": { "jobs": { "sessionTitles": false } } }),
            json!({ "models": { "custom": { "agy": [{ "id": "fixed" }] } } }),
            json!({ "utilityModel": { "model": null } }),
        ] {
            let err = db
                .patch_settings_json(&dir, &partial)
                .expect_err("partial patch leaving corruption unrepaired must fail");
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        ..
                    }
                ),
                "{err:?}"
            );
            assert_eq!(fs::read_to_string(&file).expect("disk preserved"), stored);
            assert_eq!(db.head_seq().expect("seq unchanged"), seq_before);
        }

        let repaired = db
            .patch_settings_json(
                &dir,
                &json!({
                    "utilityModel": { "model": null },
                    "models": { "custom": { "agy": [{ "id": "fixed" }] } }
                }),
            )
            .expect("explicit repair of all corrupted fields must succeed");
        assert_eq!(repaired["utilityModel"]["provider"], json!("claude"));
        assert_eq!(repaired["utilityModel"]["model"], Value::Null);
        assert_eq!(repaired["utilityModel"]["jobs"]["followups"], json!(false));
        assert_eq!(
            repaired["models"]["custom"]["agy"],
            json!([{ "id": "fixed" }])
        );
        assert_eq!(
            repaired["models"]["custom"]["claude"],
            json!([{ "id": "keep", "label": "Keep" }])
        );
        let persisted: Value =
            serde_json::from_slice(&fs::read(&file).expect("read repaired")).expect("json");
        validate_merged_settings(&persisted).expect("persisted file is valid");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn internal_writers_preserve_raw_corrupted_fields_and_emit_sanitized_events() {
        let dir = temp_dir("internal-writers-raw");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        let stored = json!({
            "version": 1,
            "theme": "dark",
            "utilityModel": { "provider": "claude", "model": 7, "jobs": { "followups": false } },
            "models": { "custom": { "agy": ["legacy"] } }
        });
        fs::write(&file, stored.to_string()).expect("seed");

        let seeded = db
            .seed_initial_provider_policy_before_clients(&dir)
            .expect("boot seed succeeds with corrupted utilityModel");
        assert_eq!(seeded.settings["utilityModel"]["model"], Value::Null);
        assert_eq!(
            seeded.settings["models"]["custom"]["agy"],
            json!([{ "id": "legacy" }])
        );
        let disk_after_seed: Value =
            serde_json::from_slice(&fs::read(&file).expect("read after seed")).expect("json");
        assert_eq!(disk_after_seed["utilityModel"]["model"], json!(7));
        assert_eq!(
            disk_after_seed["models"]["custom"]["agy"],
            json!(["legacy"])
        );

        db.apply_global_factory_command(&dir, crate::write::GlobalFactoryCommand::Stop)
            .expect("kill switch succeeds despite corrupted utilityModel");
        let disk_after_stop: Value =
            serde_json::from_slice(&fs::read(&file).expect("read after stop")).expect("json");
        assert_eq!(disk_after_stop["utilityModel"]["model"], json!(7));
        assert_eq!(disk_after_stop["factory"]["killSwitch"], json!(true));

        let events = db.list_events_after(0, 50).expect("events");
        let last = events
            .iter()
            .rev()
            .find(|ev| ev.event_type == "settings.updated")
            .expect("settings.updated event");
        assert_eq!(
            last.payload["settings"]["utilityModel"]["model"],
            Value::Null
        );
        assert_eq!(
            last.payload["settings"]["factory"]["killSwitch"],
            json!(true)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn patch_validates_all_model_schema_version_and_contract_sections() {
        let dir = temp_dir("contract-validate");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        db.patch_settings_json(
            &dir,
            &json!({
                "version": 1,
                "schemaVersion": 1,
                "theme": "dark",
                "models": {
                    "custom": {
                        "agy": [{ "id": "x", "label": "Local" }],
                        "codex": [{ "id": "x" }]
                    },
                    "hidden": { "agy": ["x"], "codex": [] },
                    "favorites": [
                        { "provider": "agy", "model": "x", "effort": "minimal", "accountId": "0:_-a" }
                    ]
                },
                "utilityModel": { "provider": "agy", "model": "m1", "jobs": { "followups": false } }
            }),
        )
        .expect("valid baseline");
        let saved = fs::read(&file).expect("read baseline");
        let seq = db.head_seq().expect("seq");

        for invalid in [
            json!({ "schemaVersion": 2, "theme": "light" }),
            json!({ "schemaVersion": "1" }),
            json!({ "models": false }),
            json!({ "models": { "custom": [] } }),
            json!({ "models": { "custom": { "Bad Key": [] } } }),
            json!({ "models": { "custom": { "codex": null } } }),
            json!({ "models": { "custom": { "codex": ["x"] } } }),
            json!({ "models": { "custom": { "codex": [{ "id": "\u{feff} " }] } } }),
            json!({ "models": { "custom": { "codex": [{ "id": "x" }, { "id": " x " }] } } }),
            json!({ "models": { "custom": { "codex": [{ "id": "x", "label": "" }] } } }),
            json!({ "models": { "custom": { "codex": [{ "id": "x", "label": null }] } } }),
            json!({ "models": { "custom": { "codex": [{ "id": "x", "label": "가".repeat(101) }] } } }),
            json!({ "models": { "custom": { "codex": [{ "id": "\u{20000}".repeat(101) }] } } }),
            json!({ "models": { "hidden": { "codex": [7] } } }),
            json!({ "models": { "hidden": { "codex": [""] } } }),
            json!({ "models": { "favorites": [{ "provider": "codex", "model": "x", "accountId": null }] } }),
            json!({ "models": { "favorites": [{ "provider": "codex", "model": "x", "effort": "ultra" }] } }),
            json!({ "utilityModel": { "model": 7 } }),
            json!({ "utilityModel": { "provider": "Bad" } }),
            json!({ "utilityModel": { "jobs": { "sessionTitles": "yes" } } }),
            json!({ "providers": { "orchestrator": { "model": 7 } } }),
            json!({ "providers": { "failoverCooldownMs": 100 } }),
            json!({ "voice": { "readAloud": { "quietHours": { "start": "99:00", "end": "07:00" } } } }),
            json!({ "imageGeneration": { "dailyCap": -1 } }),
            json!({ "updates": { "mode": "sometimes" } }),
            json!({ "setup": { "completedAt": "not-a-date" } }),
            json!({ "mcp": { "remoteRegistryHosts": ["*.bad.example"] } }),
        ] {
            let err = db
                .patch_settings_json(&dir, &invalid)
                .expect_err(&format!("invalid patch must fail: {invalid}"));
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        ..
                    }
                ),
                "{invalid}: {err:?}"
            );
            assert_eq!(fs::read(&file).expect("disk unchanged"), saved);
        }
        assert_eq!(db.head_seq().expect("seq unchanged"), seq);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_patch_contention_preserves_valid_settings_invariants() {
        let dir = temp_dir("concurrent-patch");
        let db = std::sync::Arc::new(
            DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
        );
        db.patch_settings_json(
            &dir,
            &json!({
                "version": 1,
                "schemaVersion": 1,
                "utilityModel": { "provider": "claude", "model": "claude-sonnet-4", "jobs": { "followups": true } },
                "models": { "custom": { "agy": [{ "id": "m0" }] } }
            }),
        )
        .expect("seed clean settings");

        let mut handles = Vec::new();
        for idx in 0..8 {
            let db_c = std::sync::Arc::clone(&db);
            let dir_c = dir.clone();
            handles.push(std::thread::spawn(move || {
                for step in 0..6 {
                    let bad = match (idx + step) % 3 {
                        0 => json!({ "utilityModel": { "model": 7 } }),
                        1 => json!({ "models": { "custom": { "agy": ["bad-str"] } } }),
                        _ => json!({ "schemaVersion": 2 }),
                    };
                    let err = db_c
                        .patch_settings_json(&dir_c, &bad)
                        .expect_err("invalid concurrent patch must be rejected");
                    assert!(matches!(
                        err,
                        DbError::InvalidInput {
                            code: "invalid_settings_patch",
                            ..
                        }
                    ));
                    let good = json!({
                        "utilityModel": { "jobs": { "sessionTitles": (idx + step) % 2 == 0 } }
                    });
                    let ok = db_c
                        .patch_settings_json(&dir_c, &good)
                        .expect("valid concurrent patch must succeed");
                    validate_merged_settings(&ok).expect("valid merged result");
                    let view = try_read_settings_json(&dir_c).expect("concurrent read");
                    validate_merged_settings(&view).expect("concurrent read valid");
                }
            }));
        }
        for h in handles {
            h.join().expect("thread join");
        }
        let persisted: Value =
            serde_json::from_slice(&fs::read(dir.join("settings.json")).expect("read final"))
                .expect("json");
        validate_merged_settings(&persisted).expect("final persisted settings valid");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn r2_normalizes_token_saver_and_autonomy_across_write_read_and_events() {
        let dir = temp_dir("r2-normalize-enum");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        fs::write(
            &file,
            json!({
                "version": 1,
                "autonomy": { "default": " read-only ", "ownerCap": " FULL ", "unattendedCap": " SUPERVISED " },
                "tokenSaver": {
                    "default": " FULL ",
                    "roles": { "orchestrator": " LITE ", "pm": " Ultra ", "agent": null },
                    "projects": { "p1": { "level": " FULL " }, "p2": { "level": "bad" } }
                }
            })
            .to_string(),
        )
        .expect("seed non-canonical settings");
        let read_view = try_read_settings_json(&dir).expect("read sanitized view");
        assert_eq!(read_view["autonomy"]["default"], json!("read_only"));
        assert_eq!(read_view["autonomy"]["ownerCap"], json!("full"));
        assert_eq!(read_view["autonomy"]["unattendedCap"], json!("supervised"));
        assert_eq!(read_view["tokenSaver"]["default"], json!("full"));
        assert_eq!(
            read_view["tokenSaver"]["roles"]["orchestrator"],
            json!("lite")
        );
        assert_eq!(read_view["tokenSaver"]["roles"]["pm"], json!("ultra"));
        assert_eq!(
            read_view["tokenSaver"]["projects"]["p1"]["level"],
            json!("full")
        );
        assert!(read_view["tokenSaver"]["projects"].get("p2").is_none());

        fs::write(&file, json!({ "version": 1 }).to_string()).expect("reset clean");
        let patched = db
            .patch_settings_json(
                &dir,
                &json!({
                    "autonomy": { "default": " read-only ", "ownerCap": " FULL ", "unattendedCap": " SUPERVISED " },
                    "tokenSaver": {
                        "default": " FULL ",
                        "roles": { "orchestrator": " LITE ", "pm": " Ultra " },
                        "projects": { "p1": { "level": " Lite " } }
                    }
                }),
            )
            .expect("canonicalizing patch must succeed");
        assert_eq!(patched["autonomy"]["default"], json!("read_only"));
        assert_eq!(patched["autonomy"]["ownerCap"], json!("full"));
        assert_eq!(patched["autonomy"]["unattendedCap"], json!("supervised"));
        assert_eq!(patched["tokenSaver"]["default"], json!("full"));
        assert_eq!(
            patched["tokenSaver"]["roles"]["orchestrator"],
            json!("lite")
        );
        assert_eq!(patched["tokenSaver"]["roles"]["pm"], json!("ultra"));
        assert_eq!(
            patched["tokenSaver"]["projects"]["p1"]["level"],
            json!("lite")
        );

        let on_disk: Value =
            serde_json::from_slice(&fs::read(&file).expect("read disk")).expect("json");
        assert_eq!(on_disk["autonomy"]["default"], json!("read_only"));
        assert_eq!(on_disk["tokenSaver"]["default"], json!("full"));
        assert_eq!(
            on_disk["tokenSaver"]["projects"]["p1"]["level"],
            json!("lite")
        );

        let events = db.list_events_after(0, 50).expect("events");
        let last = events
            .iter()
            .rev()
            .find(|ev| ev.event_type == "settings.updated")
            .expect("settings.updated");
        assert_eq!(
            last.payload["settings"]["autonomy"]["default"],
            json!("read_only")
        );
        assert_eq!(
            last.payload["settings"]["tokenSaver"]["default"],
            json!("full")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn r2_map_null_deletes_arrays_and_corrupted_scalars_and_rejects_token_saver_level_null() {
        let dir = temp_dir("r2-map-null-delete");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        db.patch_settings_json(
            &dir,
            &json!({
                "providers": {
                    "fallbacks": {
                        "orchestrator": [{ "provider": "claude", "model": "claude-sonnet-4" }]
                    },
                    "projects": {
                        "p1": {
                            "orchestrator": { "provider": "claude", "model": "claude-sonnet-4" }
                        }
                    }
                }
            }),
        )
        .expect("seed fallbacks and project slot");
        let cleared_fallback = db
            .patch_settings_json(
                &dir,
                &json!({ "providers": { "fallbacks": { "orchestrator": null } } }),
            )
            .expect("null deletes array entry in providers.fallbacks");
        assert!(
            cleared_fallback["providers"]["fallbacks"]
                .get("orchestrator")
                .is_none()
        );

        fs::write(
            &file,
            json!({
                "version": 1,
                "providers": {
                    "fallbacks": { "orchestrator": 7 },
                    "projects": { "p-bad": 7, "p-slot": { "orchestrator": 7 } }
                },
                "imageGeneration": { "projects": { "p-img": 7 } },
                "tokenSaver": { "projects": { "p-ts": 7 } },
                "af": { "workflowDefaults": { "wf-bad": 7 } }
            })
            .to_string(),
        )
        .expect("seed corrupted scalar map entries");
        let repaired = db
            .patch_settings_json(
                &dir,
                &json!({
                    "providers": {
                        "fallbacks": { "orchestrator": null },
                        "projects": { "p-bad": null, "p-slot": { "orchestrator": null } }
                    },
                    "imageGeneration": { "projects": { "p-img": null } },
                    "tokenSaver": { "projects": { "p-ts": null } },
                    "af": { "workflowDefaults": { "wf-bad": null } }
                }),
            )
            .expect("null deletes corrupted scalar entries across all map-delete containers");
        assert!(
            repaired["providers"]["fallbacks"]
                .get("orchestrator")
                .is_none()
        );
        assert!(repaired["providers"]["projects"].get("p-bad").is_none());
        assert!(
            repaired["providers"]["projects"]["p-slot"]
                .get("orchestrator")
                .is_none()
        );
        assert!(
            repaired["imageGeneration"]["projects"]
                .get("p-img")
                .is_none()
        );
        assert!(repaired["tokenSaver"]["projects"].get("p-ts").is_none());
        assert!(repaired["af"]["workflowDefaults"].get("wf-bad").is_none());

        let err_pre = validate_settings_patch(&json!({
            "tokenSaver": { "projects": { "p1": { "level": null } } }
        }))
        .expect_err("tokenSaver.projects.<pid>.level: null must fail pre-validation");
        assert!(matches!(
            err_pre,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ));
        let err_patch = db
            .patch_settings_json(
                &dir,
                &json!({ "tokenSaver": { "projects": { "p1": { "level": null } } } }),
            )
            .expect_err("tokenSaver.projects.<pid>.level: null must fail patch");
        assert!(matches!(
            err_patch,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn r2_workflow_default_model_bom_trim_and_factory_revision_safe_int_guard() {
        let dir = temp_dir("r2-bom-and-safe-int");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        for bad_model in ["\u{feff}", "\u{feff}   ", " \u{feff}\t "] {
            let err = db
                .patch_settings_json(
                    &dir,
                    &json!({
                        "af": {
                            "workflowDefaults": {
                                "wf1": { "provider": "claude", "model": bad_model }
                            }
                        }
                    }),
                )
                .expect_err("BOM-only workflowDefaults model must fail write");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ));
        }

        fs::write(
            &file,
            json!({
                "version": 1,
                "af": {
                    "workflowDefaults": {
                        "wf1": { "provider": "claude", "model": "\u{feff} ", "effort": "high" }
                    }
                }
            })
            .to_string(),
        )
        .expect("seed BOM model");
        let view = try_read_settings_json(&dir).expect("read sanitized BOM model");
        assert_eq!(view["af"]["workflowDefaults"]["wf1"]["model"], Value::Null);
        assert_eq!(
            view["af"]["workflowDefaults"]["wf1"]["provider"],
            json!("claude")
        );

        fs::write(
            &file,
            json!({
                "version": 1,
                "factory": {
                    "enabled": false,
                    "killSwitch": false,
                    "killSwitchRevision": AF_ATTACH_SAFE_INTEGER_MAX + 1
                }
            })
            .to_string(),
        )
        .expect("seed unsafe killSwitchRevision");
        let read_err = try_read_settings_json(&dir)
            .expect_err("killSwitchRevision above MAX_SAFE_INTEGER must fail closed on read");
        assert!(matches!(read_err, DbError::Io(_)));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn r3_map_null_delete_is_idempotent_on_missing_and_corrupted_parent_containers() {
        let dir = temp_dir("r3-map-null-idempotent");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let default_delete_patch = json!({
            "projects": { "p-missing": null },
            "providers": {
                "fallbacks": { "orchestrator": null },
                "projects": {
                    "p-missing": null,
                    "p-slot": { "orchestrator": null }
                }
            },
            "imageGeneration": { "projects": { "p-missing": null } },
            "tokenSaver": { "projects": { "p-missing": null } },
            "af": { "workflowDefaults": { "wf-missing": null } }
        });
        let fresh = db
            .patch_settings_json(&dir, &default_delete_patch)
            .expect("null delete on missing parent containers must succeed without tombstones");
        assert!(fresh["projects"].get("p-missing").is_none());
        assert!(
            fresh["providers"]["fallbacks"]
                .get("orchestrator")
                .is_none()
        );
        assert!(fresh["providers"]["projects"].get("p-missing").is_none());
        assert!(
            fresh["providers"]["projects"]["p-slot"]
                .get("orchestrator")
                .is_none()
        );
        assert!(
            fresh["imageGeneration"]["projects"]
                .get("p-missing")
                .is_none()
        );
        assert!(fresh["tokenSaver"]["projects"].get("p-missing").is_none());
        assert!(fresh["af"]["workflowDefaults"].get("wf-missing").is_none());

        fs::write(
            &file,
            json!({
                "version": 1,
                "projects": 7,
                "providers": {
                    "fallbacks": 7,
                    "projects": 7
                },
                "imageGeneration": { "projects": 7 },
                "tokenSaver": { "projects": 7 },
                "af": { "workflowDefaults": 7 }
            })
            .to_string(),
        )
        .expect("seed corrupted scalar parent containers");
        let repaired = db
            .patch_settings_json(&dir, &default_delete_patch)
            .expect("null delete on corrupted scalar parent containers must succeed");
        assert_eq!(repaired["projects"], json!({}));
        assert_eq!(repaired["providers"]["fallbacks"], json!({}));
        assert_eq!(repaired["providers"]["projects"], json!({ "p-slot": {} }));
        assert_eq!(repaired["imageGeneration"]["projects"], json!({}));
        assert_eq!(repaired["tokenSaver"]["projects"], json!({}));
        assert_eq!(repaired["af"]["workflowDefaults"], json!({}));

        fs::write(
            &file,
            json!({
                "version": 1,
                "providers": { "projects": { "p-slot": 7 } }
            })
            .to_string(),
        )
        .expect("seed corrupted scalar nested project slot container");
        let repaired_nested = db
            .patch_settings_json(
                &dir,
                &json!({ "providers": { "projects": { "p-slot": { "orchestrator": null } } } }),
            )
            .expect("null delete on corrupted nested providers.projects.<pid> must succeed");
        assert_eq!(
            repaired_nested["providers"]["projects"],
            json!({ "p-slot": {} })
        );
        let persisted: Value =
            serde_json::from_slice(&fs::read(&file).expect("read final")).expect("json");
        validate_merged_settings(&persisted).expect("persisted file valid without null tombstones");
        let _ = fs::remove_dir_all(&dir);
    }

    fn read_optional_bool(settings: &Value, section: &str, key: &str) -> Option<bool> {
        settings
            .get(section)
            .and_then(Value::as_object)
            .and_then(|obj| obj.get(key))
            .and_then(Value::as_bool)
    }

    fn read_lsp_enabled(settings: &Value) -> Option<bool> {
        read_optional_bool(settings, "lsp", "enabled")
    }

    fn read_lsp_bridge_enabled(settings: &Value) -> Option<bool> {
        read_optional_bool(settings, "lsp", "bridgeEnabled")
    }

    fn read_lsp_direct_download(settings: &Value) -> Option<bool> {
        read_optional_bool(settings, "lsp", "directDownload")
    }

    fn read_conversation_quote(settings: &Value) -> Option<bool> {
        read_optional_bool(settings, "sessions", "conversationQuote")
    }

    fn read_approved_recall(settings: &Value) -> Option<bool> {
        read_optional_bool(settings, "sessions", "approvedRecall")
    }

    fn read_memory_restore_review(settings: &Value) -> Option<bool> {
        read_optional_bool(settings, "bots", "memoryRestoreReview")
    }

    fn read_multi_account_login(settings: &Value) -> Option<bool> {
        read_optional_bool(settings, "providers", "multiAccountLogin")
    }

    fn read_agy_read_only_sandbox(settings: &Value) -> Option<bool> {
        read_optional_bool(settings, "providers", "agyReadOnlySandbox")
    }

    fn read_claude_force_live_preflight(settings: &Value) -> Option<bool> {
        read_optional_bool(settings, "providers", "claudeForceLivePreflight")
    }

    fn all_opt_in_readers(settings: &Value) -> [Option<bool>; 9] {
        [
            read_lsp_enabled(settings),
            read_lsp_bridge_enabled(settings),
            read_lsp_direct_download(settings),
            read_conversation_quote(settings),
            read_approved_recall(settings),
            read_memory_restore_review(settings),
            read_multi_account_login(settings),
            read_agy_read_only_sandbox(settings),
            read_claude_force_live_preflight(settings),
        ]
    }

    #[test]
    fn opt_in_settings_preserve_absence_false_true_and_tri_state_across_restart() {
        let dir = temp_dir("opt-in-tri-state");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let defaults = default_settings_json();
        assert_eq!(all_opt_in_readers(&defaults), [None; 9]);

        let raw_empty = try_read_persisted_settings_json(&dir).expect("read empty raw");
        assert_eq!(all_opt_in_readers(&raw_empty), [None; 9]);
        let view_empty = try_read_settings_json(&dir).expect("read empty view");
        assert_eq!(all_opt_in_readers(&view_empty), [None; 9]);

        let all_false = json!({
            "lsp": {
                "enabled": false,
                "bridgeEnabled": false,
                "directDownload": false
            },
            "sessions": {
                "conversationQuote": false,
                "approvedRecall": false
            },
            "bots": {
                "memoryRestoreReview": false
            },
            "providers": {
                "multiAccountLogin": false,
                "agyReadOnlySandbox": false,
                "claudeForceLivePreflight": false
            }
        });
        db.patch_settings_json_for_actor(&dir, &all_false, SettingsWriter::LocalOwner)
            .expect("persist false");
        let raw_false = try_read_persisted_settings_json(&dir).expect("read raw false");
        assert_eq!(all_opt_in_readers(&raw_false), [Some(false); 9]);
        let view_false = read_settings_json(&dir);
        assert_eq!(all_opt_in_readers(&view_false), [Some(false); 9]);

        drop(db);
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("reopen");
        assert_eq!(
            all_opt_in_readers(&read_settings_json(&dir)),
            [Some(false); 9]
        );

        let all_true = json!({
            "lsp": {
                "enabled": true,
                "bridgeEnabled": true,
                "directDownload": true
            },
            "sessions": {
                "conversationQuote": true,
                "approvedRecall": true
            },
            "bots": {
                "memoryRestoreReview": true
            },
            "providers": {
                "multiAccountLogin": true,
                "agyReadOnlySandbox": true,
                "claudeForceLivePreflight": true
            }
        });
        db.patch_settings_json_for_actor(&dir, &all_true, SettingsWriter::LocalOwner)
            .expect("persist true");
        assert_eq!(
            all_opt_in_readers(&read_settings_json(&dir)),
            [Some(true); 9]
        );

        db.patch_settings_json_for_actor(
            &dir,
            &json!({ "providers": { "agyReadOnlySandbox": null } }),
            SettingsWriter::LocalOwner,
        )
        .expect("agyReadOnlySandbox accepts null");
        let after_reset = read_settings_json(&dir);
        assert_eq!(read_agy_read_only_sandbox(&after_reset), None);
        assert_eq!(read_multi_account_login(&after_reset), Some(true));
        assert_eq!(read_claude_force_live_preflight(&after_reset), Some(true));
        let raw_after_reset = try_read_persisted_settings_json(&dir).expect("raw after reset");
        assert_eq!(read_agy_read_only_sandbox(&raw_after_reset), None);
        assert_eq!(
            raw_after_reset["providers"].get("agyReadOnlySandbox"),
            Some(&Value::Null)
        );

        let snapshot = fs::read(&file).expect("snapshot settings");
        let non_nullable_keys = [
            ("lsp", "enabled"),
            ("lsp", "bridgeEnabled"),
            ("lsp", "directDownload"),
            ("sessions", "conversationQuote"),
            ("sessions", "approvedRecall"),
            ("sessions", "pmWorkTasks"),
            ("bots", "memoryRestoreReview"),
            ("providers", "multiAccountLogin"),
            ("providers", "claudeForceLivePreflight"),
        ];
        let bad_values = [json!("true"), json!(1), json!(0), json!([]), json!({})];
        for (section, key) in non_nullable_keys {
            for bad in bad_values.iter().chain(std::iter::once(&Value::Null)) {
                let patch = json!({ section: { key: bad } });
                let err = db
                    .patch_settings_json_for_actor(&dir, &patch, SettingsWriter::LocalOwner)
                    .expect_err("invalid non-boolean value must fail");
                assert!(
                    matches!(
                        err,
                        DbError::InvalidInput {
                            code: "invalid_settings_patch",
                            ..
                        }
                    ),
                    "{section}.{key}={bad}: {err:?}"
                );
            }
        }
        for bad in &bad_values {
            let patch = json!({ "providers": { "agyReadOnlySandbox": bad } });
            let err = db
                .patch_settings_json_for_actor(&dir, &patch, SettingsWriter::LocalOwner)
                .expect_err("invalid agyReadOnlySandbox value must fail");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ));
        }
        let mixed_err = db
            .patch_settings_json_for_actor(
                &dir,
                &json!({
                    "lsp": { "enabled": false },
                    "sessions": { "approvedRecall": "invalid" }
                }),
                SettingsWriter::LocalOwner,
            )
            .expect_err("mixed valid and invalid patch must fail atomically");
        assert!(matches!(
            mixed_err,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ));
        assert_eq!(fs::read(&file).expect("settings unchanged"), snapshot);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn opt_in_settings_reject_parent_bypasses_and_non_owner_mutations() {
        let dir = temp_dir("opt-in-owner-guard");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let seeded = json!({
            "lsp": {
                "enabled": true,
                "bridgeEnabled": true,
                "directDownload": true
            },
            "sessions": {
                "autoRetry": true,
                "conversationQuote": true,
                "approvedRecall": true
            },
            "bots": {
                "memoryRestoreReview": true
            },
            "providers": {
                "multiAccountLogin": true,
                "agyReadOnlySandbox": true,
                "claudeForceLivePreflight": true
            }
        });
        db.patch_settings_json_for_actor(&dir, &seeded, SettingsWriter::LocalOwner)
            .expect("seed opt-in keys");
        let snapshot = fs::read(&file).expect("snapshot");

        let non_objects = [
            Value::Null,
            json!(true),
            json!(false),
            json!(1),
            json!("off"),
            json!([]),
        ];
        for section in ["lsp", "sessions", "bots", "providers"] {
            for bad in &non_objects {
                let patch = json!({ section: bad });
                let non_owner = db
                    .patch_settings_json_for_actor(&dir, &patch, SettingsWriter::Other)
                    .expect_err("non-owner parent bypass must fail");
                assert!(
                    matches!(
                        non_owner,
                        DbError::Forbidden {
                            code: "owner_required",
                            ..
                        }
                    ),
                    "non-owner {section}={bad}: {non_owner:?}"
                );
                let owner = db
                    .patch_settings_json_for_actor(&dir, &patch, SettingsWriter::LocalOwner)
                    .expect_err("owner non-object parent must fail");
                assert!(
                    matches!(
                        owner,
                        DbError::InvalidInput {
                            code: "invalid_settings_patch",
                            ..
                        }
                    ),
                    "owner {section}={bad}: {owner:?}"
                );
            }
        }

        let all_keys = [
            ("lsp", "enabled"),
            ("lsp", "bridgeEnabled"),
            ("lsp", "directDownload"),
            ("sessions", "conversationQuote"),
            ("sessions", "approvedRecall"),
            ("sessions", "pmWorkTasks"),
            ("bots", "memoryRestoreReview"),
            ("providers", "multiAccountLogin"),
            ("providers", "agyReadOnlySandbox"),
            ("providers", "claudeForceLivePreflight"),
        ];
        for (section, key) in all_keys {
            for val in [
                json!(true),
                json!(false),
                Value::Null,
                json!("true"),
                json!(1),
            ] {
                let patch = json!({ section: { key: val } });
                let err = db
                    .patch_settings_json_for_actor(&dir, &patch, SettingsWriter::Other)
                    .expect_err("non-owner opt-in leaf mutation must fail");
                assert!(
                    matches!(
                        err,
                        DbError::Forbidden {
                            code: "owner_required",
                            ..
                        }
                    ),
                    "non-owner {section}.{key}={val}: {err:?}"
                );
            }
        }
        assert_eq!(fs::read(&file).expect("unchanged after denials"), snapshot);

        for local_only in [
            json!({ "lsp": { "enabled": false } }),
            json!({ "lsp": { "bridgeEnabled": false } }),
            json!({ "lsp": { "directDownload": false } }),
            json!({ "bots": { "memoryRestoreReview": false } }),
            json!({ "lsp": null }),
            json!({ "bots": null }),
            json!({ "lsp": { "enabled": false }, "sessions": { "approvedRecall": false } }),
        ] {
            let err = db
                .patch_settings_json_for_actor(&dir, &local_only, SettingsWriter::OwnerApproval)
                .expect_err("ssh_attach/OwnerApproval must not modify local-owner-only settings");
            assert!(
                matches!(
                    err,
                    DbError::Forbidden {
                        code: "owner_required",
                        ..
                    }
                ),
                "owner_approval {local_only}: {err:?}"
            );
        }
        assert_eq!(
            fs::read(&file).expect("unchanged after owner_approval denials"),
            snapshot
        );

        let approval_ok = db
            .patch_settings_json_for_actor(
                &dir,
                &json!({
                    "sessions": {
                        "conversationQuote": false,
                        "approvedRecall": false
                    },
                    "providers": {
                        "multiAccountLogin": false,
                        "agyReadOnlySandbox": false,
                        "claudeForceLivePreflight": false
                    }
                }),
                SettingsWriter::OwnerApproval,
            )
            .expect("OwnerApproval may update sessions/providers opt-in keys");
        assert_eq!(read_conversation_quote(&approval_ok), Some(false));
        assert_eq!(read_approved_recall(&approval_ok), Some(false));
        assert_eq!(read_multi_account_login(&approval_ok), Some(false));
        assert_eq!(read_agy_read_only_sandbox(&approval_ok), Some(false));
        assert_eq!(read_claude_force_live_preflight(&approval_ok), Some(false));
        assert_eq!(read_lsp_enabled(&approval_ok), Some(true));
        assert_eq!(read_lsp_bridge_enabled(&approval_ok), Some(true));
        assert_eq!(read_lsp_direct_download(&approval_ok), Some(true));
        assert_eq!(read_memory_restore_review(&approval_ok), Some(true));

        let unrelated = db
            .patch_settings_json_for_actor(
                &dir,
                &json!({
                    "theme": "light",
                    "sessions": { "autoRetry": false },
                    "providers": { "disabled": ["cursor"] }
                }),
                SettingsWriter::Other,
            )
            .expect("non-owner unrelated patch stays allowed");
        assert_eq!(unrelated["theme"], json!("light"));
        assert!(!read_sessions_settings(&unrelated).auto_retry);
        assert_eq!(read_lsp_enabled(&unrelated), Some(true));
        assert_eq!(read_conversation_quote(&unrelated), Some(false));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn opt_in_settings_read_projection_sanitizes_corrupt_values_without_coercion() {
        let corrupt = json!({
            "lsp": {
                "enabled": "true",
                "bridgeEnabled": 1,
                "directDownload": null
            },
            "sessions": {
                "autoRetry": true,
                "conversationQuote": [],
                "approvedRecall": {}
            },
            "bots": {
                "memoryRestoreReview": "yes"
            },
            "providers": {
                "multiAccountLogin": 1,
                "agyReadOnlySandbox": "true",
                "claudeForceLivePreflight": null
            }
        });
        assert_eq!(all_opt_in_readers(&corrupt), [None; 9]);
        assert!(validate_merged_settings(&corrupt).is_err());

        let sanitized = project_settings_for_read(&corrupt);
        assert_eq!(all_opt_in_readers(&sanitized), [None; 9]);
        assert!(sanitized["lsp"].get("enabled").is_none());
        assert!(sanitized["lsp"].get("bridgeEnabled").is_none());
        assert!(sanitized["lsp"].get("directDownload").is_none());
        assert_eq!(sanitized["sessions"]["autoRetry"], json!(true));
        assert!(sanitized["sessions"].get("conversationQuote").is_none());
        assert!(sanitized["sessions"].get("approvedRecall").is_none());
        assert!(sanitized["bots"].get("memoryRestoreReview").is_none());
        assert!(sanitized["providers"].get("multiAccountLogin").is_none());
        assert!(sanitized["providers"].get("agyReadOnlySandbox").is_none());
        assert!(
            sanitized["providers"]
                .get("claudeForceLivePreflight")
                .is_none()
        );

        let corrupt_parents = json!({
            "lsp": null,
            "sessions": 7,
            "bots": [],
            "providers": "bad"
        });
        assert_eq!(all_opt_in_readers(&corrupt_parents), [None; 9]);
        assert!(validate_merged_settings(&corrupt_parents).is_err());
        let sanitized_parents = project_settings_for_read(&corrupt_parents);
        assert_eq!(all_opt_in_readers(&sanitized_parents), [None; 9]);
        assert!(sanitized_parents.get("lsp").is_none());
        assert!(sanitized_parents.get("sessions").is_none());
        assert!(sanitized_parents.get("bots").is_none());
        let sanitized_providers = sanitized_parents["providers"]
            .as_object()
            .expect("providers normalized to clean object");
        assert!(!sanitized_providers.contains_key("multiAccountLogin"));
        assert!(!sanitized_providers.contains_key("agyReadOnlySandbox"));
        assert!(!sanitized_providers.contains_key("claudeForceLivePreflight"));
    }

    #[test]
    fn inspect_opt_in_settings_patch_classifies_tiers_and_parent_bypasses() {
        for unrelated in [
            json!({}),
            json!({ "theme": "dark" }),
            json!({ "lsp": {}, "sessions": {}, "bots": {}, "providers": {} }),
            json!({ "sessions": { "autoRetry": false, "prFeedback": true } }),
            json!({ "providers": { "disabled": ["codex"] } }),
        ] {
            let touch = inspect_opt_in_settings_patch(&unrelated);
            assert!(
                !touch.touches_local_owner_only() && !touch.touches_owner_approval(),
                "{unrelated}: {touch:?}"
            );
        }

        for (section, key) in [
            ("lsp", "enabled"),
            ("lsp", "bridgeEnabled"),
            ("lsp", "directDownload"),
            ("bots", "memoryRestoreReview"),
        ] {
            for val in [json!(true), json!(false), Value::Null] {
                let patch = json!({ section: { key: val } });
                let touch = inspect_opt_in_settings_patch(&patch);
                assert!(touch.touches_local_owner_only(), "{patch}: {touch:?}");
                assert!(!touch.touches_owner_approval(), "{patch}: {touch:?}");
            }
        }

        for (section, key) in [
            ("sessions", "conversationQuote"),
            ("sessions", "approvedRecall"),
            ("sessions", "pmWorkTasks"),
            ("providers", "multiAccountLogin"),
            ("providers", "agyReadOnlySandbox"),
            ("providers", "claudeForceLivePreflight"),
        ] {
            for val in [json!(true), json!(false), Value::Null] {
                let patch = json!({ section: { key: val } });
                let touch = inspect_opt_in_settings_patch(&patch);
                assert!(!touch.touches_local_owner_only(), "{patch}: {touch:?}");
                assert!(touch.touches_owner_approval(), "{patch}: {touch:?}");
            }
        }

        for section in ["lsp", "bots"] {
            for bad in [Value::Null, json!([]), json!("x"), json!(1)] {
                let touch = inspect_opt_in_settings_patch(&json!({ section: bad }));
                assert!(touch.touches_local_owner_only());
                assert!(!touch.touches_owner_approval());
            }
        }
        for section in ["sessions", "providers"] {
            for bad in [Value::Null, json!([]), json!("x"), json!(1)] {
                let touch = inspect_opt_in_settings_patch(&json!({ section: bad }));
                assert!(!touch.touches_local_owner_only());
                assert!(touch.touches_owner_approval());
            }
        }
    }

    #[test]
    fn opt_in_settings_preserve_concurrent_unrelated_updates() {
        let dir = temp_dir("opt-in-concurrent");
        let db_path = dir.join("agentflow.db");
        let _seed = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open seed db");
        let dir_a = dir.clone();
        let path_a = db_path.clone();
        let dir_b = dir.clone();
        let path_b = db_path.clone();

        let h_a = std::thread::spawn(move || {
            let db = DeskDb::open(&path_a, None).expect("open db a");
            db.patch_settings_json_for_actor(
                &dir_a,
                &json!({ "lsp": { "enabled": true, "directDownload": false } }),
                SettingsWriter::LocalOwner,
            )
            .expect("patch a");
        });
        let h_b = std::thread::spawn(move || {
            let db = DeskDb::open(&path_b, None).expect("open db b");
            db.patch_settings_json_for_actor(
                &dir_b,
                &json!({ "theme": "light", "sessions": { "autoRetry": false } }),
                SettingsWriter::Other,
            )
            .expect("patch b");
        });
        h_a.join().expect("thread a");
        h_b.join().expect("thread b");

        let saved = read_settings_json(&dir);
        assert_eq!(read_lsp_enabled(&saved), Some(true));
        assert_eq!(read_lsp_direct_download(&saved), Some(false));
        assert_eq!(read_lsp_bridge_enabled(&saved), None);
        assert_eq!(saved["theme"], json!("light"));
        assert!(!read_sessions_settings(&saved).auto_retry);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn obsolete_auto_failover_keys_rejected_on_write_while_fallbacks_and_mobile_preserved() {
        let dir = temp_dir("obsolete-failover-write-reject");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let baseline = db
            .patch_settings_json(
                &dir,
                &json!({
                    "providers": {
                        "fallbacks": {
                            "orchestrator": [{ "provider": "claude", "model": "claude-sonnet-4-6" }]
                        },
                        "projects": {
                            "proj-1": {
                                "code_implement": {
                                    "provider": "codex",
                                    "model": "gpt-5.4",
                                    "fallback": [{ "provider": "claude", "model": "claude-sonnet-4-6" }]
                                }
                            }
                        },
                        "autoFailoverScopes": {
                            "bots": false,
                            "sessions": true
                        }
                    },
                    "mobile": {
                        "allowConversationAccountSwitch": true
                    }
                }),
            )
            .expect("valid baseline patch");
        assert_eq!(
            baseline["providers"]["fallbacks"]["orchestrator"][0]["model"],
            json!("claude-sonnet-4-6")
        );
        assert_eq!(
            baseline["providers"]["projects"]["proj-1"]["code_implement"]["fallback"][0]["provider"],
            json!("claude")
        );
        assert_eq!(
            baseline["providers"]["autoFailoverScopes"],
            json!({ "bots": false, "sessions": true })
        );
        assert!(read_mobile_allow_conversation_account_switch(&baseline));

        let saved_before = fs::read_to_string(&file).expect("read baseline file");
        let seq_before = db.head_seq().expect("seq before");

        for obsolete in [
            json!({ "providers": { "failoverChain": [{ "provider": "claude", "model": "claude-sonnet-4-6" }] } }),
            json!({ "providers": { "failoverChain": [] } }),
            json!({ "providers": { "failoverChain": null } }),
            json!({ "providers": { "returnOnReset": true } }),
            json!({ "providers": { "returnOnReset": false } }),
            json!({ "providers": { "returnOnReset": null } }),
            json!({ "providers": { "autoFailoverScopes": { "roles": true } } }),
            json!({ "providers": { "autoFailoverScopes": { "roles": false } } }),
            json!({ "providers": { "autoFailoverScopes": { "afPreStart": true } } }),
            json!({ "providers": { "autoFailoverScopes": { "bots": true, "afPreStart": false } } }),
        ] {
            let err = db
                .patch_settings_json(&dir, &obsolete)
                .expect_err(&format!("obsolete patch must fail: {obsolete}"));
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        ..
                    }
                ),
                "{obsolete}: {err:?}"
            );
            assert_eq!(
                fs::read_to_string(&file).expect("disk unchanged"),
                saved_before
            );
            assert_eq!(db.head_seq().expect("seq unchanged"), seq_before);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_on_disk_auto_failover_keys_preserved_on_read_without_runtime_restoration() {
        let dir = temp_dir("legacy-failover-read-compat");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        let legacy = json!({
            "version": 1,
            "theme": "dark",
            "providers": {
                "failoverChain": [{ "provider": "claude", "model": "claude-sonnet-4-6" }],
                "returnOnReset": true,
                "autoFailoverScopes": {
                    "roles": true,
                    "afPreStart": true,
                    "bots": false,
                    "sessions": true
                },
                "fallbacks": {
                    "orchestrator": [{ "provider": "codex", "model": "gpt-5.4" }]
                },
                "projects": {
                    "proj-legacy": {
                        "code_review": {
                            "provider": "claude",
                            "model": "claude-sonnet-4-6",
                            "fallback": [{ "provider": "codex", "model": "gpt-5.4" }]
                        }
                    }
                }
            },
            "mobile": {
                "allowConversationAccountSwitch": true
            }
        });
        let raw_text = legacy.to_string();
        fs::write(&file, &raw_text).expect("write legacy settings");

        let view = try_read_settings_json(&dir).expect("read legacy settings without crashing");
        assert_eq!(
            fs::read_to_string(&file).expect("disk original preserved on read"),
            raw_text
        );
        let providers = view["providers"].as_object().expect("providers object");
        assert!(providers.get("failoverChain").is_none());
        assert!(providers.get("returnOnReset").is_none());
        let scopes = providers["autoFailoverScopes"]
            .as_object()
            .expect("autoFailoverScopes object");
        assert!(scopes.get("roles").is_none());
        assert!(scopes.get("afPreStart").is_none());
        assert_eq!(scopes.get("bots"), Some(&json!(false)));
        assert_eq!(scopes.get("sessions"), Some(&json!(true)));
        assert_eq!(
            view["providers"]["fallbacks"]["orchestrator"][0]["model"],
            json!("gpt-5.4")
        );
        assert_eq!(
            view["providers"]["projects"]["proj-legacy"]["code_review"]["fallback"][0]["provider"],
            json!("codex")
        );
        assert!(read_mobile_allow_conversation_account_switch(&view));

        let updated = db
            .patch_settings_json(&dir, &json!({ "theme": "light" }))
            .expect("unrelated patch succeeds against legacy disk settings");
        assert_eq!(updated["theme"], json!("light"));
        assert!(updated["providers"].get("failoverChain").is_none());
        assert!(updated["providers"].get("returnOnReset").is_none());
        assert!(
            updated["providers"]["autoFailoverScopes"]
                .get("roles")
                .is_none()
        );
        assert!(
            updated["providers"]["autoFailoverScopes"]
                .get("afPreStart")
                .is_none()
        );
        assert_eq!(
            updated["providers"]["autoFailoverScopes"]["bots"],
            json!(false)
        );
        assert_eq!(
            updated["providers"]["autoFailoverScopes"]["sessions"],
            json!(true)
        );
        assert_eq!(
            updated["providers"]["fallbacks"]["orchestrator"][0]["model"],
            json!("gpt-5.4")
        );
        assert!(read_mobile_allow_conversation_account_switch(&updated));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn workflow_defaults_provider_follows_provider_registry() {
        let dir = temp_dir("workflow-provider-registry");
        let file = dir.join("settings.json");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

        for provider in ProviderId::ALL {
            let updated = db
                .patch_settings_json(
                    &dir,
                    &json!({
                        "af": {
                            "workflowDefaults": {
                                "wf-reg": { "provider": provider.id() }
                            }
                        }
                    }),
                )
                .expect("registered provider must save");
            assert_eq!(
                updated["af"]["workflowDefaults"]["wf-reg"]["provider"],
                json!(provider.id())
            );
            for alias in provider.registration().aliases {
                let updated = db
                    .patch_settings_json(
                        &dir,
                        &json!({
                            "af": {
                                "workflowDefaults": {
                                    "wf-reg": { "provider": alias }
                                }
                            }
                        }),
                    )
                    .expect("registered provider alias must save");
                assert_eq!(
                    updated["af"]["workflowDefaults"]["wf-reg"]["provider"],
                    json!(provider.id())
                );
            }
        }

        for invalid in ["never-registered", "cursor", "gemini", "", "   "] {
            let err = db
                .patch_settings_json(
                    &dir,
                    &json!({
                        "af": {
                            "workflowDefaults": {
                                "wf-reg": { "provider": invalid }
                            }
                        }
                    }),
                )
                .expect_err("unregistered provider must fail");
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        ..
                    }
                ),
                "{invalid}: {err:?}"
            );
        }

        let mut seeded = serde_json::Map::new();
        for provider in ProviderId::ALL {
            seeded.insert(
                format!("wf-{}", provider.id()),
                json!({ "provider": provider.id() }),
            );
        }
        seeded.insert(
            "wf-unknown".to_string(),
            json!({ "provider": "never-registered" }),
        );
        fs::write(
            &file,
            json!({ "version": 1, "af": { "workflowDefaults": seeded } }).to_string(),
        )
        .expect("seed workflow defaults");
        let view = try_read_settings_json(&dir).expect("read sanitized workflow defaults");
        for provider in ProviderId::ALL {
            assert_eq!(
                view["af"]["workflowDefaults"][format!("wf-{}", provider.id())]["provider"],
                json!(provider.id())
            );
        }
        assert_eq!(
            view["af"]["workflowDefaults"]["wf-unknown"]["provider"],
            Value::Null
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_quality_auto_is_read_as_low_until_a_patch_saves_it() {
        let dir = temp_dir("image-quality-auto");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
        fs::write(
            dir.join("settings.json"),
            r#"{"imageGeneration":{"quality":"auto"}}"#,
        )
        .expect("write old settings");

        let old = try_read_settings_json(&dir).expect("read old settings");
        assert_eq!(old["imageGeneration"]["quality"], json!("low"));

        let saved = db
            .patch_settings_json(&dir, &json!({"imageGeneration":{"quality":"auto"}}))
            .expect("pick auto");
        assert_eq!(saved["imageGeneration"]["quality"], json!("auto"));
        let reread = try_read_settings_json(&dir).expect("read picked settings");
        assert_eq!(reread["imageGeneration"]["quality"], json!("auto"));
        assert!(reread["imageGeneration"].get("qualityChosen").is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
