use std::collections::BTreeMap;

use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::client::{DeskClient, FactorySettings, SelfImprovementSettings, decode_json_response};
use crate::error::DeskError;
use crate::setup::SetupSettings;
use crate::types::AfState;

fn default_true() -> bool {
    true
}

fn default_theme() -> String {
    "dark".to_string()
}

fn default_language() -> String {
    "ko".to_string()
}

fn default_autonomy() -> String {
    "auto".to_string()
}

fn default_auto() -> String {
    "auto".to_string()
}

fn default_worktree_days() -> u32 {
    7
}

fn default_image_size() -> String {
    "1024x1024".to_string()
}

fn default_image_cap() -> u32 {
    50
}

fn default_dictation_engine() -> String {
    "browser".to_string()
}

fn default_whisper_model() -> String {
    "base.en".to_string()
}

fn default_read_aloud_content() -> String {
    "summary".to_string()
}

fn default_response_style_preset() -> String {
    "default".to_string()
}

fn deserialize_response_style_preset<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    Ok(opt
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(default_response_style_preset))
}

pub const MAX_RESPONSE_STYLE_CUSTOM_CHARS: usize = 4000;
pub const IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT: u8 = 50;
pub const IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR: u8 = 40;
pub const IDLE_COMPACTION_MIN_USED_PERCENT_CEILING: u8 = 90;

pub const RESPONSE_STYLE_PRESETS: &[(&str, &str, &str)] = &[
    (
        "default",
        "쉬운 설명 · 간결체",
        "기본 · 쉬운 말(ELI5)과 간결한 문장(ASD-STE100)으로 답변합니다.",
    ),
    (
        "concise",
        "실용 · 핵심형",
        "결론·근거·다음 행동만 군더더기 없이 짧게 답변합니다.",
    ),
    (
        "friendly",
        "친근 · 협업형",
        "부드럽고 협력적인 말투로 맥락과 선택지를 함께 안내합니다.",
    ),
    (
        "custom",
        "직접 입력",
        "아래 입력 칸에 적은 말투 규칙을 모든 에이전트에 적용합니다.",
    ),
    (
        "none",
        "사용 안 함",
        "별도 말투 지침 없이 모델 기본 말투와 공통 지침만 사용합니다.",
    ),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseStyleSettings {
    #[serde(
        default = "default_response_style_preset",
        deserialize_with = "deserialize_response_style_preset"
    )]
    pub preset: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub custom_text: String,
}

impl Default for ResponseStyleSettings {
    fn default() -> Self {
        Self {
            preset: default_response_style_preset(),
            custom_text: String::new(),
        }
    }
}

impl ResponseStyleSettings {
    pub fn normalized_preset(&self) -> &'static str {
        match self.preset.trim().to_ascii_lowercase().as_str() {
            "concise" => "concise",
            "friendly" => "friendly",
            "custom" => "custom",
            "none" => "none",
            _ => "default",
        }
    }

    pub fn label_ko(&self) -> &'static str {
        let id = self.normalized_preset();
        RESPONSE_STYLE_PRESETS
            .iter()
            .find(|(preset_id, _, _)| *preset_id == id)
            .map(|(_, label, _)| *label)
            .unwrap_or("쉬운 설명 · 간결체")
    }

    pub fn description_ko(&self) -> &'static str {
        let id = self.normalized_preset();
        RESPONSE_STYLE_PRESETS
            .iter()
            .find(|(preset_id, _, _)| *preset_id == id)
            .map(|(_, _, desc)| *desc)
            .unwrap_or("기본 · 쉬운 말(ELI5)과 간결한 문장(ASD-STE100)으로 답변합니다.")
    }
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    let opt = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

fn deserialize_null_true<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(true))
}

/// Appearance preferences under `settings.appearance`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppearanceSettings {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_language")]
    pub language: String,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            language: default_language(),
        }
    }
}

/// Global autonomy defaults under `settings.autonomy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutonomySettings {
    #[serde(default = "default_autonomy")]
    pub default: String,
    #[serde(default, rename = "ownerCap", skip_serializing_if = "Option::is_none")]
    pub owner_cap: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unattended_cap: Option<String>,
}

impl Default for AutonomySettings {
    fn default() -> Self {
        Self {
            default: default_autonomy(),
            owner_cap: None,
            unattended_cap: None,
        }
    }
}

fn normalize_autonomy_cap(raw: Option<&str>) -> &str {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some("read_only") => "read_only",
        Some("supervised") => "supervised",
        Some("auto") => "auto",
        _ => "full",
    }
}

impl AutonomySettings {
    pub fn effective_owner_cap(&self) -> &str {
        normalize_autonomy_cap(self.owner_cap.as_deref())
    }

    pub fn effective_unattended_cap(&self) -> &str {
        normalize_autonomy_cap(self.unattended_cap.as_deref())
    }
}

/// Default provider, model, and effort for a single agent role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleDefaults {
    #[serde(default = "default_auto")]
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
}

impl Default for RoleDefaults {
    fn default() -> Self {
        Self {
            provider: default_auto(),
            model: None,
            effort: None,
        }
    }
}

/// User-added custom model entry under `settings.models.custom`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomModelEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteModelEntry {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
}

/// Model picker visibility and custom model lists under `settings.models`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPickerSettings {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub favorites: Vec<FavoriteModelEntry>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub hidden: BTreeMap<String, Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub custom: BTreeMap<String, Vec<CustomModelEntry>>,
}

pub const ACCOUNT_FAILOVER_MIN_PROACTIVE_PCT: u8 = 1;
pub const ACCOUNT_FAILOVER_MAX_PROACTIVE_PCT: u8 = 50;
pub const PROACTIVE_SWITCH_PRESET_PCTS: &[Option<u8>] = &[None, Some(10), Some(15), Some(20)];

pub fn is_valid_proactive_switch_remaining_pct(pct: u8) -> bool {
    (ACCOUNT_FAILOVER_MIN_PROACTIVE_PCT..=ACCOUNT_FAILOVER_MAX_PROACTIVE_PCT).contains(&pct)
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
    af_protocol::normalize_provider_key(raw) == raw
}

fn parse_fail_closed_proactive_pct(value: &Value) -> Option<u8> {
    value
        .as_u64()
        .and_then(|n| u8::try_from(n).ok())
        .filter(|&pct| is_valid_proactive_switch_remaining_pct(pct))
}

fn deserialize_fail_closed_bool<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(value.as_bool().unwrap_or(false))
}

fn deserialize_proactive_switch_remaining_pct<'de, D>(
    deserializer: D,
) -> Result<Option<u8>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(parse_fail_closed_proactive_pct(&value))
}

fn is_legacy_account_failover_key(key: &str) -> bool {
    matches!(
        key,
        "autoSwitchOnLimit" | "autoDowngradeModelOnLimit" | "fallbackModels"
    )
}

fn parse_account_failover_policy(value: &Value) -> Option<ProviderAccountFailoverPolicy> {
    let obj = value.as_object()?;
    let owner_auto_rotate = obj
        .get("ownerAutoRotate")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let proactive_switch_remaining_pct = obj
        .get("proactiveSwitchRemainingPct")
        .and_then(parse_fail_closed_proactive_pct);
    let backup_account_ids = if owner_auto_rotate {
        obj.get("backupAccountIds")
            .and_then(Value::as_array)
            .map(|arr| {
                let mut out = Vec::new();
                for id in arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if !out.iter().any(|existing: &String| existing == id) {
                        out.push(id.to_string());
                    }
                }
                out
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut extra = BTreeMap::new();
    for (k, v) in obj {
        if matches!(
            k.as_str(),
            "ownerAutoRotate" | "proactiveSwitchRemainingPct" | "backupAccountIds"
        ) || is_legacy_account_failover_key(k)
        {
            continue;
        }
        extra.insert(k.clone(), v.clone());
    }
    let policy = ProviderAccountFailoverPolicy {
        owner_auto_rotate,
        proactive_switch_remaining_pct,
        backup_account_ids,
        extra,
    };
    policy.has_active_content().then_some(policy)
}

fn deserialize_account_failover_map<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, ProviderAccountFailoverPolicy>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    let Some(map) = value.as_object() else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    for (raw_key, raw_val) in map {
        if !is_valid_account_failover_provider_key(raw_key) {
            continue;
        }
        if let Some(policy) = parse_account_failover_policy(raw_val) {
            out.insert(raw_key.clone(), policy);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountFailoverPolicy {
    #[serde(default, deserialize_with = "deserialize_fail_closed_bool")]
    pub owner_auto_rotate: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_proactive_switch_remaining_pct"
    )]
    pub proactive_switch_remaining_pct: Option<u8>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backup_account_ids: Vec<String>,
    #[serde(flatten, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

impl ProviderAccountFailoverPolicy {
    pub fn has_active_content(&self) -> bool {
        self.owner_auto_rotate
            || self.proactive_switch_remaining_pct.is_some()
            || !self.backup_account_ids.is_empty()
            || !self.extra.is_empty()
    }
}

pub fn build_account_failover_settings_patch(
    _existing_providers: Option<&Value>,
    provider: &str,
    owner_auto_rotate: bool,
    proactive_switch_remaining_pct: Option<u8>,
) -> Result<Value, String> {
    if !is_valid_account_failover_provider_key(provider) {
        return Err(format!("Unsupported provider '{provider}'"));
    }
    if let Some(pct) = proactive_switch_remaining_pct
        && !is_valid_proactive_switch_remaining_pct(pct)
    {
        return Err(format!(
            "proactiveSwitchRemainingPct must be null or {ACCOUNT_FAILOVER_MIN_PROACTIVE_PCT}..={ACCOUNT_FAILOVER_MAX_PROACTIVE_PCT}"
        ));
    }
    let mut entry = serde_json::Map::new();
    entry.insert(
        "ownerAutoRotate".to_string(),
        Value::Bool(owner_auto_rotate),
    );
    entry.insert(
        "proactiveSwitchRemainingPct".to_string(),
        match proactive_switch_remaining_pct {
            Some(pct) => Value::Number(pct.into()),
            None => Value::Null,
        },
    );
    let mut failover_map = serde_json::Map::new();
    failover_map.insert(provider.to_string(), Value::Object(entry));
    let mut providers_map = serde_json::Map::new();
    providers_map.insert("accountFailover".to_string(), Value::Object(failover_map));
    Ok(json!({ "providers": Value::Object(providers_map) }))
}

pub fn build_account_failover_proactive_pct_patch(
    provider: &str,
    proactive_switch_remaining_pct: Option<u8>,
) -> Result<Value, String> {
    if !is_valid_account_failover_provider_key(provider) {
        return Err(format!("Unsupported provider '{provider}'"));
    }
    if let Some(pct) = proactive_switch_remaining_pct
        && !is_valid_proactive_switch_remaining_pct(pct)
    {
        return Err(format!(
            "proactiveSwitchRemainingPct must be null or {ACCOUNT_FAILOVER_MIN_PROACTIVE_PCT}..={ACCOUNT_FAILOVER_MAX_PROACTIVE_PCT}"
        ));
    }
    let mut entry = serde_json::Map::new();
    entry.insert(
        "proactiveSwitchRemainingPct".to_string(),
        match proactive_switch_remaining_pct {
            Some(pct) => Value::Number(pct.into()),
            None => Value::Null,
        },
    );
    let mut failover_map = serde_json::Map::new();
    failover_map.insert(provider.to_string(), Value::Object(entry));
    let mut providers_map = serde_json::Map::new();
    providers_map.insert("accountFailover".to_string(), Value::Object(failover_map));
    Ok(json!({ "providers": Value::Object(providers_map) }))
}

/// Provider routing, disabled list, and HTTP endpoint allowlist under `settings.providers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvidersSettings {
    #[serde(default)]
    pub orchestrator: RoleDefaults,
    #[serde(default)]
    pub pm: RoleDefaults,
    #[serde(default)]
    pub agent: RoleDefaults,
    #[serde(default)]
    pub reviewer: RoleDefaults,
    #[serde(default)]
    pub proposer: RoleDefaults,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub roles: BTreeMap<String, RoleDefaults>,
    #[serde(default = "default_auto")]
    pub default: String,
    #[serde(default)]
    pub auto_switch_on_limit: bool,
    #[serde(default)]
    pub return_on_reset: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub disabled: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub http_endpoint_hosts: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "deserialize_account_failover_map"
    )]
    pub account_failover: BTreeMap<String, ProviderAccountFailoverPolicy>,
}

impl Default for ProvidersSettings {
    fn default() -> Self {
        Self {
            orchestrator: RoleDefaults::default(),
            pm: RoleDefaults::default(),
            agent: RoleDefaults::default(),
            reviewer: RoleDefaults::default(),
            proposer: RoleDefaults::default(),
            roles: BTreeMap::new(),
            default: default_auto(),
            auto_switch_on_limit: false,
            return_on_reset: false,
            disabled: Vec::new(),
            http_endpoint_hosts: Vec::new(),
            account_failover: BTreeMap::new(),
        }
    }
}

impl ProvidersSettings {
    /// Returns the effective defaults for `orchestrator`, `pm`, or `agent`.
    pub fn role_defaults(&self, role: &str) -> RoleDefaults {
        let primary = match role {
            "orchestrator" => &self.orchestrator,
            "pm" => &self.pm,
            "agent" => &self.agent,
            "reviewer" => &self.reviewer,
            "proposer" => &self.proposer,
            _ => &self.agent,
        };
        if primary.provider != "auto" || primary.model.is_some() || primary.effort.is_some() {
            return primary.clone();
        }
        if let Some(legacy) = self.roles.get(role) {
            return legacy.clone();
        }
        primary.clone()
    }

    pub fn account_failover_for(&self, provider: &str) -> Option<&ProviderAccountFailoverPolicy> {
        let canonical = af_protocol::normalize_provider_key(provider);
        self.account_failover.get(&canonical)
    }

    pub fn owner_auto_rotate_for(&self, provider: &str) -> bool {
        self.account_failover_for(provider)
            .is_some_and(|policy| policy.owner_auto_rotate)
    }

    pub fn proactive_switch_remaining_pct_for(&self, provider: &str) -> Option<u8> {
        self.account_failover_for(provider)
            .and_then(|policy| policy.proactive_switch_remaining_pct)
            .filter(|&pct| is_valid_proactive_switch_remaining_pct(pct))
    }
}

/// Background side-job toggles under `settings.utilityModel.jobs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UtilityJobsSettings {
    #[serde(default = "default_true")]
    pub followups: bool,
    #[serde(default = "default_true")]
    pub session_titles: bool,
    #[serde(default = "default_true")]
    pub notice_summaries: bool,
    #[serde(default = "default_true")]
    pub handoff_summaries: bool,
}

impl Default for UtilityJobsSettings {
    fn default() -> Self {
        Self {
            followups: true,
            session_titles: true,
            notice_summaries: true,
            handoff_summaries: true,
        }
    }
}

/// Utility model selection and side-job toggles under `settings.utilityModel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UtilityModelSettings {
    #[serde(default = "default_auto")]
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub jobs: UtilityJobsSettings,
}

impl Default for UtilityModelSettings {
    fn default() -> Self {
        Self {
            provider: default_auto(),
            model: None,
            jobs: UtilityJobsSettings::default(),
        }
    }
}

/// Follow-up suggestion chip behavior under `settings.followups`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowupsSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub send_on_click: bool,
}

impl Default for FollowupsSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            send_on_click: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitResumeMode {
    Manual,
    Notify,
    AutoResume,
}

impl LimitResumeMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Notify => "notify",
            Self::AutoResume => "auto_resume",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "manual" => Some(Self::Manual),
            "notify" => Some(Self::Notify),
            "auto_resume" => Some(Self::AutoResume),
            _ => None,
        }
    }
}

fn deserialize_opt_limit_resume_mode<'de, D>(
    deserializer: D,
) -> Result<Option<LimitResumeMode>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    let Some(Value::String(raw)) = value else {
        return Ok(None);
    };
    Ok(LimitResumeMode::parse(&raw))
}

/// Session recovery and PR feedback behavior under `settings.sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionBehaviorSettings {
    #[serde(default = "default_true")]
    pub pr_feedback: bool,
    #[serde(default = "default_true")]
    pub auto_retry: bool,
    #[serde(
        default,
        deserialize_with = "deserialize_opt_limit_resume_mode",
        skip_serializing_if = "Option::is_none"
    )]
    pub limit_resume_mode: Option<LimitResumeMode>,
    #[serde(default)]
    pub conversation_quote: bool,
    #[serde(default)]
    pub approved_recall: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continue_after_restart: Option<bool>,
}

impl Default for SessionBehaviorSettings {
    fn default() -> Self {
        Self {
            pr_feedback: true,
            auto_retry: true,
            limit_resume_mode: None,
            conversation_quote: false,
            approved_recall: false,
            continue_after_restart: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillsSettings {
    #[serde(default = "default_true", deserialize_with = "deserialize_null_true")]
    pub auto_load: bool,
}

impl Default for SkillsSettings {
    fn default() -> Self {
        Self { auto_load: true }
    }
}

/// Prompt compaction strength for token-saver mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenSaverLevel {
    #[default]
    Off,
    Lite,
    Full,
    Ultra,
}

impl TokenSaverLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Lite => "lite",
            Self::Full => "full",
            Self::Ultra => "ultra",
        }
    }
}

/// Per-role token-saver overrides under `settings.tokenSaver.roles`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenSaverRoleDefaults {
    #[serde(default)]
    pub orchestrator: Option<TokenSaverLevel>,
    #[serde(default)]
    pub pm: Option<TokenSaverLevel>,
    #[serde(default)]
    pub agent: Option<TokenSaverLevel>,
}

/// Per-project token-saver override entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenSaverProjectOverride {
    pub level: TokenSaverLevel,
}

/// Token-saver preferences under `settings.tokenSaver`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenSaverSettings {
    #[serde(default)]
    pub default: TokenSaverLevel,
    #[serde(default)]
    pub roles: TokenSaverRoleDefaults,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub projects: BTreeMap<String, TokenSaverProjectOverride>,
}

/// Master automations switch under `settings.automations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationsSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl Default for AutomationsSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Worktree cleanup preferences under `settings.worktrees`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeSettings {
    #[serde(default = "default_true")]
    pub cleanup: bool,
    #[serde(default = "default_worktree_days")]
    pub after_days: u32,
}

impl Default for WorktreeSettings {
    fn default() -> Self {
        Self {
            cleanup: true,
            after_days: default_worktree_days(),
        }
    }
}

/// Self-update check mode under `settings.updates.mode`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    Off,
    #[default]
    Notify,
    Auto,
}

impl UpdateMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Notify => "notify",
            Self::Auto => "auto",
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawUpdateModeSettings {
    #[serde(default)]
    mode: Option<UpdateMode>,
    #[serde(default)]
    check: Option<bool>,
}

impl From<RawUpdateModeSettings> for UpdateModeSettings {
    fn from(raw: RawUpdateModeSettings) -> Self {
        match raw.mode {
            Some(mode) => Self { mode, check: None },
            None if raw.check == Some(false) => Self {
                mode: UpdateMode::Off,
                check: Some(false),
            },
            None => Self {
                mode: UpdateMode::Notify,
                check: raw.check,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "RawUpdateModeSettings")]
pub struct UpdateModeSettings {
    pub mode: UpdateMode,
    pub check: Option<bool>,
}

impl Default for UpdateModeSettings {
    fn default() -> Self {
        Self {
            mode: UpdateMode::Notify,
            check: None,
        }
    }
}

impl UpdateModeSettings {
    /// Returns the effective update mode honoring legacy `check: false`.
    pub fn effective_mode(&self) -> UpdateMode {
        if self.check == Some(false) {
            UpdateMode::Off
        } else {
            self.mode
        }
    }
}

/// Inbox category notification toggles under `settings.notifications.categories`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationCategories {
    #[serde(default = "default_true")]
    pub needs_you: bool,
    #[serde(default = "default_true")]
    pub failure: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_completed: Option<bool>,
    #[serde(default)]
    pub factory: bool,
    #[serde(default = "default_true")]
    pub automation: bool,
}

impl Default for NotificationCategories {
    fn default() -> Self {
        Self {
            needs_you: true,
            failure: true,
            turn_completed: None,
            factory: false,
            automation: true,
        }
    }
}

/// Desktop and toast notification preferences under `settings.notifications`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationSettings {
    #[serde(default = "default_true")]
    pub toasts: bool,
    #[serde(default)]
    pub browser: bool,
    #[serde(default = "default_true")]
    pub sound: bool,
    #[serde(default)]
    pub categories: NotificationCategories,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            toasts: true,
            browser: false,
            sound: true,
            categories: NotificationCategories::default(),
        }
    }
}

/// Per-project image generation override under `settings.imageGeneration.projects`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageGenerationOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_size: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_cap: Option<u32>,
}

/// Global image generation settings under `settings.imageGeneration`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageGenerationSettings {
    #[serde(default = "default_auto")]
    pub engine: String,
    #[serde(default = "default_image_size")]
    pub default_size: String,
    #[serde(default = "default_auto")]
    pub quality: String,
    #[serde(default = "default_image_cap")]
    pub daily_cap: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub projects: BTreeMap<String, ImageGenerationOverride>,
}

impl Default for ImageGenerationSettings {
    fn default() -> Self {
        Self {
            engine: default_auto(),
            default_size: default_image_size(),
            quality: default_auto(),
            daily_cap: default_image_cap(),
            projects: BTreeMap::new(),
        }
    }
}

/// Local dictation model settings under `settings.voice.dictation.local`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalDictationSettings {
    #[serde(default = "default_whisper_model")]
    pub model: String,
}

impl Default for LocalDictationSettings {
    fn default() -> Self {
        Self {
            model: default_whisper_model(),
        }
    }
}

/// Dictation settings under `settings.voice.dictation`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationSettings {
    #[serde(default = "default_dictation_engine")]
    pub engine: String,
    #[serde(default)]
    pub push_to_talk_shortcut: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub local: LocalDictationSettings,
}

impl Default for DictationSettings {
    fn default() -> Self {
        Self {
            engine: default_dictation_engine(),
            push_to_talk_shortcut: None,
            language: None,
            local: LocalDictationSettings::default(),
        }
    }
}

/// Quiet hours window under `settings.voice.readAloud.quietHours`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietHoursWindow {
    pub start: String,
    pub end: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
}

/// Read-aloud settings under `settings.voice.readAloud`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadAloudSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_dictation_engine")]
    pub engine: String,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default = "default_read_aloud_content")]
    pub content: String,
    #[serde(default = "default_true")]
    pub announce_speaker: bool,
    #[serde(default)]
    pub only_when_unfocused: bool,
    #[serde(default)]
    pub quiet_hours: Option<QuietHoursWindow>,
}

impl Default for ReadAloudSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            engine: default_dictation_engine(),
            voice: None,
            content: default_read_aloud_content(),
            announce_speaker: true,
            only_when_unfocused: false,
            quiet_hours: None,
        }
    }
}

/// Voice settings under `settings.voice`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSettings {
    #[serde(default)]
    pub dictation: DictationSettings,
    #[serde(default)]
    pub read_aloud: ReadAloudSettings,
}

/// Full typed representation of `GET /api/settings` and `PATCH /api/settings` responses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionSettings {
    #[serde(default)]
    pub auto_compact_threshold_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_compact_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_compact_min_used_percent: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileSettings {
    #[serde(default)]
    pub allow_conversation_account_switch: bool,
    #[serde(default)]
    pub allow_account_management: bool,
    #[serde(default, deserialize_with = "deserialize_fail_closed_bool")]
    pub allow_secret_requests: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDocument {
    #[serde(default)]
    pub appearance: AppearanceSettings,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub autonomy: AutonomySettings,
    #[serde(default)]
    pub providers: ProvidersSettings,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub mobile: MobileSettings,
    #[serde(default)]
    pub models: ModelPickerSettings,
    #[serde(default)]
    pub utility_model: UtilityModelSettings,
    #[serde(default)]
    pub followups: FollowupsSettings,
    #[serde(default)]
    pub sessions: SessionBehaviorSettings,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub skills: SkillsSettings,
    #[serde(default)]
    pub compaction: CompactionSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_compact_threshold_percent: Option<u8>,
    #[serde(default)]
    pub token_saver: TokenSaverSettings,
    #[serde(default)]
    pub automations: AutomationsSettings,
    #[serde(default)]
    pub worktrees: WorktreeSettings,
    #[serde(default)]
    pub updates: UpdateModeSettings,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub factory: FactorySettings,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub self_improvement: SelfImprovementSettings,
    #[serde(default)]
    pub notifications: NotificationSettings,
    #[serde(default)]
    pub image_generation: ImageGenerationSettings,
    #[serde(default)]
    pub voice: VoiceSettings,
    #[serde(
        rename = "responseStyle",
        default,
        deserialize_with = "deserialize_null_default"
    )]
    pub response_style: ResponseStyleSettings,
    #[serde(default)]
    pub setup: SetupSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_completed: Option<bool>,
}

impl SettingsDocument {
    /// Parses a `Snapshot.settings` JSON value into a normalized `SettingsDocument`.
    pub fn from_snapshot_value(value: &Value) -> Self {
        serde_json::from_value(value.clone()).unwrap_or_default()
    }

    pub fn is_setup_completed(&self) -> bool {
        self.setup.completed || self.setup_completed.unwrap_or(false)
    }

    pub fn effective_auto_compact_threshold_percent(&self) -> Option<u8> {
        self.compaction
            .auto_compact_threshold_percent
            .or(self.auto_compact_threshold_percent)
            .filter(|&pct| (1..=100).contains(&pct))
    }

    pub fn supports_idle_compaction(&self) -> bool {
        self.compaction.idle_compact_enabled.is_some()
    }

    pub fn effective_idle_compaction_enabled(&self) -> Option<bool> {
        self.compaction.idle_compact_enabled
    }

    pub fn effective_idle_compaction_min_used_percent(&self) -> Option<u8> {
        let valid = self
            .compaction
            .idle_compact_min_used_percent
            .filter(|&pct| {
                (IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR..=IDLE_COMPACTION_MIN_USED_PERCENT_CEILING)
                    .contains(&pct)
            });
        if self.supports_idle_compaction() {
            valid.or(Some(IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT))
        } else {
            valid
        }
    }

    /// Returns the effective UI language (`"ko"` or `"en"`).
    pub fn effective_language(&self) -> &str {
        if self.appearance.language == "en" || self.appearance.language == "ko" {
            if self.locale.as_deref() == Some("en") && self.appearance.language == "ko" {
                return "en";
            }
            return &self.appearance.language;
        }
        self.locale.as_deref().unwrap_or("ko")
    }
}

/// Patch payload for `PATCH /api/projects/{id}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_ci_env: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub default_provider: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub default_model: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub default_effort: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy_mode: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub autonomy: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_mode: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "double_option"
    )]
    pub code_scope_globs: Option<Option<Vec<String>>>,
}

mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T, S>(value: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        T: Serialize,
        S: Serializer,
    {
        match value {
            Some(Some(inner)) => inner.serialize(serializer),
            Some(None) => serializer.serialize_none(),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        T: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Option::<T>::deserialize(deserializer).map(Some)
    }
}

/// Response from `PATCH /api/projects/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPatchResult {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub default_provider: Option<String>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    #[serde(default)]
    pub autonomy: Option<String>,
    #[serde(default)]
    pub autonomy_mode: String,
    #[serde(default)]
    pub agent_ci_env: Option<bool>,
    #[serde(default, deserialize_with = "crate::types::deserialize_project_mode")]
    pub project_mode: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub code_scope_globs: Vec<String>,
}

/// Secret status entry returned by `GET /api/secrets`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretEntryStatus {
    pub key: String,
    #[serde(default)]
    pub configured: Option<bool>,
    #[serde(default)]
    pub set: Option<bool>,
}

impl SecretEntryStatus {
    /// Returns whether this secret key has a stored value.
    pub fn is_configured(&self) -> bool {
        self.configured.or(self.set).unwrap_or(false)
    }
}

/// Response from `GET /api/secrets`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretsListResponse {
    #[serde(default)]
    pub secrets: Vec<SecretEntryStatus>,
    #[serde(default)]
    pub keys: Vec<SecretEntryStatus>,
    #[serde(default)]
    pub provider_keys: Vec<SecretEntryStatus>,
    #[serde(default)]
    pub backend: Option<String>,
}

impl SecretsListResponse {
    /// Merges both `server-rs` (`secrets`) and contract (`keys`, `providerKeys`) arrays cleanly.
    pub fn all_entries(&self) -> Vec<SecretEntryStatus> {
        let mut out: Vec<SecretEntryStatus> = Vec::new();
        for entry in self
            .secrets
            .iter()
            .chain(self.keys.iter())
            .chain(self.provider_keys.iter())
        {
            if let Some(existing) = out.iter_mut().find(|item| item.key == entry.key) {
                if !existing.is_configured() && entry.is_configured() {
                    *existing = entry.clone();
                }
            } else {
                out.push(entry.clone());
            }
        }
        out
    }
}

/// Response from `PUT /api/secrets/{key}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutSecretResponse {
    pub key: String,
    #[serde(default)]
    pub configured: bool,
}

/// Response from `DELETE /api/secrets/{key}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSecretResponse {
    #[serde(default)]
    pub ok: bool,
    pub key: String,
}

/// Response from `POST /api/factory/kill-switch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KillSwitchResponse {
    pub ok: bool,
    pub kill_switch: bool,
    pub revision: u64,
}

/// Side-by-side installed Desk version entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledVersionInfo {
    pub version: String,
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub valid: bool,
}

/// Response from `GET /api/updates` supporting both `server-rs` and full contract fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatusResponse {
    #[serde(default)]
    pub current: Option<String>,
    #[serde(default)]
    pub current_version: Option<String>,
    #[serde(default)]
    pub latest: Option<String>,
    #[serde(default)]
    pub update_available: Option<bool>,
    #[serde(default)]
    pub available: Option<bool>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub mode: Option<UpdateMode>,
    #[serde(default)]
    pub checked_at: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub progress: Option<String>,
    #[serde(default)]
    pub install_error: Option<String>,
    #[serde(default)]
    pub can_restart: Option<bool>,
    #[serde(default)]
    pub restart_command: Option<String>,
    #[serde(default)]
    pub installed: Vec<InstalledVersionInfo>,
    #[serde(default)]
    pub rollback_to: Option<String>,
    #[serde(default)]
    pub can_rollback: Option<bool>,
    #[serde(default)]
    pub warning: Option<String>,
    #[serde(default)]
    pub check_configured: Option<bool>,
    #[serde(default)]
    pub cli_update_summary: Vec<af_protocol::provider_cli_update::ProviderCliUpdateSummaryItem>,
}

impl UpdateStatusResponse {
    /// Returns the running version regardless of wire key (`current` or `currentVersion`).
    pub fn effective_current_version(&self) -> Option<&str> {
        self.current
            .as_deref()
            .or(self.current_version.as_deref())
            .filter(|s| !s.trim().is_empty())
    }

    /// Returns whether a newer update is available.
    pub fn is_update_available(&self) -> bool {
        self.update_available.or(self.available).unwrap_or(false)
    }
}

/// Response from `GET /api/updates/notes`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNotesResponse {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub notes: Vec<Value>,
}

/// Response from `POST /api/updates/{install,restart,rollback}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateActionResponse {
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub install_error: Option<String>,
}

/// Response from `POST /api/providers/{id}/refresh-models`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshProviderModelsResponse {
    pub id: String,
    #[serde(default)]
    pub models: Vec<Value>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub fetched_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_failure_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted_model_count: Option<usize>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::types::deserialize_optional_omitted_model_reasons"
    )]
    pub omitted_model_reasons: Vec<crate::OmittedModelReasonSummary>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::deserialize_optional_dropped_models"
    )]
    pub dropped_models: Option<crate::DroppedModelsSummary>,
}

impl RefreshProviderModelsResponse {
    pub fn dropped_models_summary(&self) -> crate::DroppedModelsSummary {
        self.dropped_models
            .as_ref()
            .map(crate::DroppedModelsSummary::normalized)
            .unwrap_or_default()
    }
}

/// Image engine descriptor returned by `GET /api/images/engines`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageEngineInfo {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub default_model: Option<String>,
}

/// Active image engine summary returned by `GET /api/images/engines`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveImageEngine {
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Daily image generation usage counters returned by `GET /api/images/engines`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageUsageSummary {
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub by_project: BTreeMap<String, u32>,
}

/// Response from `GET /api/images/engines`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageEnginesResponse {
    #[serde(default)]
    pub engines: Vec<ImageEngineInfo>,
    #[serde(default)]
    pub active: Option<ActiveImageEngine>,
    #[serde(default)]
    pub daily_cap: Option<u32>,
    #[serde(default)]
    pub usage: Option<ImageUsageSummary>,
}

/// Artifact reference produced by `POST /api/images/test`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageArtifactRef {
    pub id: String,
}

/// Structured error returned by `POST /api/images/test`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageTestError {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub message: String,
}

/// Response from `POST /api/images/test`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageTestResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub artifact: Option<ImageArtifactRef>,
    #[serde(default)]
    pub error: Option<ImageTestError>,
}

/// Voice entry returned by `GET /api/voice/voices` and `GET /api/voice/local`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceEntry {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// Local voice model entry returned by `GET /api/voice/local`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalVoiceModel {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub hint: Option<String>,
    #[serde(default)]
    pub recommended: bool,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub received_bytes: Option<u64>,
    #[serde(default)]
    pub size_on_disk: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
}

/// Response from `GET /api/voice/local` and `GET /api/voice/voices`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceInventoryResponse {
    #[serde(default)]
    pub supported: Option<bool>,
    #[serde(default)]
    pub unsupported_reason: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub runtime: Option<Value>,
    #[serde(default)]
    pub voices: Vec<VoiceEntry>,
    #[serde(default)]
    pub models: Vec<LocalVoiceModel>,
}

/// Response from `GET /api/github/connection`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubConnectionResponse {
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub account: Option<Value>,
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

impl GitHubConnectionResponse {
    /// Extracts the signed-in GitHub handle from either `login` or `account.login`.
    pub fn effective_login(&self) -> Option<&str> {
        self.login
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.account
                    .as_ref()
                    .and_then(|v| v.get("login"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            })
    }
}

/// Payload for `PUT /api/network` restricted to server-allowed keys.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkPutRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale: Option<Value>,
}

/// Response from `PUT /api/network`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSettingsResponse {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub has_password: bool,
    #[serde(default)]
    pub bind_host: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub devices: Vec<Value>,
    #[serde(default)]
    pub tailscale: Option<Value>,
}

/// Validates a secret key matching `server-rs` `/api/secrets/:key` path rules.
pub fn validate_secret_key(key: &str) -> Result<&str, DeskError> {
    let trimmed = key.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(DeskError::InvalidConfig(
            "secret key must be non-empty and use only ASCII letters, digits, '_', '-', or '.'"
                .to_string(),
        ));
    }
    Ok(trimmed)
}

/// Validates a strict lowercase public DNS hostname for `providers.httpEndpointHosts`.
pub fn is_valid_http_endpoint_host(raw: &str) -> bool {
    let host = raw.trim();
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let forbidden = [
        ".local",
        ".localhost",
        ".ts.net",
        ".home.arpa",
        ".internal",
        ".lan",
    ];
    if forbidden.iter().any(|suffix| host.ends_with(suffix)) {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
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
    let valid_alpha_tld = tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_lowercase());
    let valid_punycode_tld = tld.starts_with("xn--") && tld.len() >= 6 && tld.len() <= 63;
    valid_alpha_tld || valid_punycode_tld
}

/// Validates a network password matching `server-rs` minimum length (>= 8 characters).
pub fn validate_network_password(password: &str) -> Result<(), &'static str> {
    if password.chars().count() < 8 {
        return Err("네트워크 비밀번호는 최소 8자 이상이어야 합니다.");
    }
    Ok(())
}

fn validate_single_segment_id<'a>(raw: &'a str, label: &str) -> Result<&'a str, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must be a single non-empty path segment"
        )));
    }
    Ok(trimmed)
}

impl DeskClient {
    /// Calls `GET /api/settings` and parses the full settings document.
    pub async fn get_settings_document(&self) -> Result<SettingsDocument, DeskError> {
        self.get_json("api/settings").await
    }

    /// Calls `PATCH /api/settings` with an arbitrary JSON patch and parses the updated settings document.
    pub async fn patch_settings_document(
        &self,
        patch: &Value,
    ) -> Result<SettingsDocument, DeskError> {
        if !patch.is_object() {
            return Err(DeskError::InvalidConfig(
                "settings patch must be a JSON object".to_string(),
            ));
        }
        let url = self.config().http_url("api/settings")?;
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(patch)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `PATCH /api/projects/{id}` to update project-level agent environment, defaults, or autonomy.
    pub async fn patch_project_settings(
        &self,
        project_id: &str,
        patch: &ProjectSettingsPatch,
    ) -> Result<ProjectPatchResult, DeskError> {
        let clean_id = validate_single_segment_id(project_id, "project_id")?;
        let mut url = self.config().http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(patch)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `GET /api/secrets` to list configured secret keys without exposing values.
    pub async fn list_secrets(&self) -> Result<SecretsListResponse, DeskError> {
        self.get_json("api/secrets").await
    }

    /// Calls `PUT /api/secrets/{key}` to store or replace a non-empty secret value.
    pub async fn put_secret(&self, key: &str, value: &str) -> Result<PutSecretResponse, DeskError> {
        let clean_key = validate_secret_key(key)?;
        if value.is_empty() {
            return Err(DeskError::InvalidConfig(
                "secret value must not be empty".to_string(),
            ));
        }
        let mut url = self.config().http_url("api/secrets")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_key);
        let response = self
            .authorized_request(Method::PUT, url)?
            .json(&json!({ "value": value }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Calls `DELETE /api/secrets/{key}` to remove a stored secret.
    pub async fn delete_secret(&self, key: &str) -> Result<DeleteSecretResponse, DeskError> {
        let clean_key = validate_secret_key(key)?;
        let mut url = self.config().http_url("api/secrets")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_key);
        let response = self
            .authorized_request(Method::DELETE, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn get_global_kill_switch(&self) -> Result<KillSwitchResponse, DeskError> {
        self.get_json("api/factory/kill-switch").await
    }

    pub async fn stop_global_factory(&self) -> Result<KillSwitchResponse, DeskError> {
        self.post_url_json(
            self.config().http_url("api/factory/kill-switch")?,
            &json!({ "active": true }),
        )
        .await
    }

    pub async fn resume_global_factory(
        &self,
        expected_revision: u64,
    ) -> Result<KillSwitchResponse, DeskError> {
        self.post_url_json(
            self.config().http_url("api/factory/kill-switch")?,
            &json!({ "active": false, "expectedRevision": expected_revision }),
        )
        .await
    }

    /// Calls `GET /api/af/state` to inspect the current AgentFlow state root and board status.
    pub async fn get_af_state(&self) -> Result<AfState, DeskError> {
        self.get_json("api/af/state").await
    }

    /// Calls `GET /api/updates` (optionally with `?refresh=1`).
    pub async fn get_updates(&self, refresh: bool) -> Result<UpdateStatusResponse, DeskError> {
        let mut url = self.config().http_url("api/updates")?;
        if refresh {
            url.query_pairs_mut().append_pair("refresh", "1");
        }
        self.get_url_json(url).await
    }

    /// Calls `GET /api/updates/notes` (optionally with `?version=...`).
    pub async fn get_update_notes(
        &self,
        version: Option<&str>,
    ) -> Result<UpdateNotesResponse, DeskError> {
        let mut url = self.config().http_url("api/updates/notes")?;
        if let Some(v) = version.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("version", v);
        }
        self.get_url_json(url).await
    }

    /// Calls `POST /api/updates/install`.
    pub async fn install_update(
        &self,
        version: Option<&str>,
        restart: Option<bool>,
    ) -> Result<UpdateActionResponse, DeskError> {
        let mut body = serde_json::Map::new();
        if let Some(v) = version.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("version".to_string(), Value::String(v.to_string()));
        }
        if let Some(r) = restart {
            body.insert("restart".to_string(), Value::Bool(r));
        }
        self.post_url_json(
            self.config().http_url("api/updates/install")?,
            &Value::Object(body),
        )
        .await
    }

    /// Calls `POST /api/updates/restart`.
    pub async fn restart_for_update(&self) -> Result<UpdateActionResponse, DeskError> {
        self.post_url_json(self.config().http_url("api/updates/restart")?, &json!({}))
            .await
    }

    /// Calls `POST /api/updates/rollback`.
    pub async fn rollback_update(&self) -> Result<UpdateActionResponse, DeskError> {
        self.post_url_json(self.config().http_url("api/updates/rollback")?, &json!({}))
            .await
    }

    /// Calls `POST /api/providers/{id}/refresh-models` and decodes the structured refresh result.
    pub async fn refresh_provider_models_detail(
        &self,
        provider_id: &str,
    ) -> Result<RefreshProviderModelsResponse, DeskError> {
        let clean_id = validate_single_segment_id(provider_id, "provider_id")?;
        let mut url = self.config().http_url("api/providers")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_id)
            .push("refresh-models");
        self.post_url_json(url, &json!({})).await
    }

    /// Calls `GET /api/images/engines` (optionally scoped to `projectId`).
    pub async fn get_image_engines(
        &self,
        project_id: Option<&str>,
    ) -> Result<ImageEnginesResponse, DeskError> {
        let mut url = self.config().http_url("api/images/engines")?;
        if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("projectId", pid);
        }
        self.get_url_json(url).await
    }

    /// Calls `POST /api/images/test` (optionally scoped to `projectId`).
    pub async fn test_image_generation(
        &self,
        project_id: Option<&str>,
    ) -> Result<ImageTestResponse, DeskError> {
        let mut body = serde_json::Map::new();
        if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("projectId".to_string(), Value::String(pid.to_string()));
        }
        self.post_url_json(
            self.config().http_url("api/images/test")?,
            &Value::Object(body),
        )
        .await
    }

    /// Calls `GET /api/voice/local` to inspect local voice models and availability.
    pub async fn get_local_voice_status(&self) -> Result<VoiceInventoryResponse, DeskError> {
        self.get_json("api/voice/local").await
    }

    /// Calls `GET /api/voice/voices` to list available TTS voices.
    pub async fn get_voices(&self) -> Result<VoiceInventoryResponse, DeskError> {
        self.get_json("api/voice/voices").await
    }

    /// Calls `GET /api/github/connection` to inspect runtime `gh` authentication status.
    pub async fn get_github_connection(&self) -> Result<GitHubConnectionResponse, DeskError> {
        self.get_json("api/github/connection").await
    }

    /// Calls `PUT /api/network` to update allowed remote network settings.
    pub async fn update_network_settings(
        &self,
        req: &NetworkPutRequest,
    ) -> Result<NetworkSettingsResponse, DeskError> {
        let url = self.config().http_url("api/network")?;
        let response = self
            .authorized_request(Method::PUT, url)?
            .json(req)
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
    use crate::config::DeskConfig;

    #[test]
    fn settings_document_deserializes_server_rs_and_full_contract_shapes() {
        let server_rs_default = json!({
            "version": 1,
            "setupCompleted": false,
            "theme": "system",
            "locale": "ko",
            "providers": {
                "disabled": ["cursor"],
                "default": "claude",
                "roles": {
                    "orchestrator": { "provider": "codex", "model": "gpt-6.2", "effort": "high" }
                }
            },
            "factory": { "enabled": true }
        });
        let parsed = SettingsDocument::from_snapshot_value(&server_rs_default);
        assert_eq!(parsed.effective_language(), "ko");
        assert_eq!(parsed.autonomy.default, "auto");
        assert_eq!(parsed.providers.disabled, vec!["cursor"]);
        assert_eq!(
            parsed.providers.role_defaults("orchestrator").provider,
            "codex"
        );
        assert!(parsed.factory.enabled);

        let full = json!({
            "appearance": { "theme": "light", "language": "en" },
            "autonomy": { "default": "auto" },
            "providers": {
                "orchestrator": { "provider": "claude", "model": "opus", "effort": "high" },
                "pm": { "provider": "auto", "model": null, "effort": null },
                "agent": { "provider": "codex", "model": "gpt-6.2", "effort": "medium" },
                "httpEndpointHosts": ["api.example.com"],
                "disabled": []
            },
            "models": {
                "hidden": { "claude": ["haiku"] },
                "custom": { "claude": [{ "id": "claude-custom", "label": "Custom Opus" }] }
            },
            "utilityModel": {
                "provider": "claude",
                "model": "haiku",
                "jobs": {
                    "followups": false,
                    "sessionTitles": true,
                    "noticeSummaries": false,
                    "handoffSummaries": true
                }
            },
            "followups": { "enabled": true, "sendOnClick": true },
            "sessions": { "prFeedback": false, "autoRetry": true },
            "tokenSaver": {
                "default": "lite",
                "roles": { "orchestrator": "full", "pm": null, "agent": "ultra" }
            },
            "automations": { "enabled": false },
            "worktrees": { "cleanup": true, "afterDays": 14 },
            "updates": { "mode": "auto" },
            "notifications": {
                "toasts": true,
                "browser": true,
                "sound": false,
                "categories": { "needs_you": true, "failure": true, "factory": true, "automation": false }
            },
            "imageGeneration": {
                "engine": "openai",
                "defaultSize": "1536x1024",
                "quality": "high",
                "dailyCap": 25
            },
            "voice": {
                "dictation": {
                    "engine": "local",
                    "language": "ko-KR",
                    "local": { "model": "small" }
                },
                "readAloud": {
                    "enabled": true,
                    "engine": "elevenlabs",
                    "voice": "voice-1",
                    "content": "full",
                    "announceSpeaker": false,
                    "onlyWhenUnfocused": true
                }
            }
        });
        let full_doc = SettingsDocument::from_snapshot_value(&full);
        assert_eq!(full_doc.effective_language(), "en");
        assert_eq!(full_doc.autonomy.default, "auto");
        assert_eq!(
            full_doc.providers.http_endpoint_hosts,
            vec!["api.example.com"]
        );
        assert_eq!(full_doc.models.hidden["claude"], vec!["haiku"]);
        assert_eq!(full_doc.models.custom["claude"][0].id, "claude-custom");
        assert_eq!(full_doc.token_saver.default, TokenSaverLevel::Lite);
        assert_eq!(
            full_doc.token_saver.roles.agent,
            Some(TokenSaverLevel::Ultra)
        );
        assert_eq!(full_doc.worktrees.after_days, 14);
        assert_eq!(full_doc.updates.effective_mode(), UpdateMode::Auto);
        let legacy_off = SettingsDocument::from_snapshot_value(&json!({
            "updates": { "check": false }
        }));
        assert_eq!(legacy_off.updates.effective_mode(), UpdateMode::Off);
        let explicit_auto_over_legacy = SettingsDocument::from_snapshot_value(&json!({
            "updates": { "mode": "auto", "check": false }
        }));
        assert_eq!(
            explicit_auto_over_legacy.updates.effective_mode(),
            UpdateMode::Auto
        );
        let explicit_notify_over_legacy = SettingsDocument::from_snapshot_value(&json!({
            "updates": { "mode": "notify", "check": false }
        }));
        assert_eq!(
            explicit_notify_over_legacy.updates.effective_mode(),
            UpdateMode::Notify
        );
        let default_mode = SettingsDocument::from_snapshot_value(&json!({}));
        assert_eq!(default_mode.updates.effective_mode(), UpdateMode::Notify);
        assert!(full_doc.notifications.categories.factory);
        assert_eq!(full_doc.image_generation.daily_cap, 25);
        assert_eq!(full_doc.voice.dictation.local.model, "small");
        assert!(full_doc.voice.read_aloud.enabled);
        assert_eq!(full_doc.response_style.preset, "default");
        assert!(full_doc.response_style.custom_text.is_empty());
    }

    #[test]
    fn response_style_settings_roundtrip_and_legacy_defaults() {
        let legacy = json!({
            "appearance": { "theme": "dark", "language": "ko" }
        });
        let legacy_doc = SettingsDocument::from_snapshot_value(&legacy);
        assert_eq!(legacy_doc.response_style.preset, "default");
        assert_eq!(legacy_doc.response_style.custom_text, "");
        assert_eq!(legacy_doc.response_style.normalized_preset(), "default");
        assert_eq!(legacy_doc.response_style.label_ko(), "쉬운 설명 · 간결체");

        let null_style = json!({ "responseStyle": null });
        let null_doc = SettingsDocument::from_snapshot_value(&null_style);
        assert_eq!(null_doc.response_style, ResponseStyleSettings::default());

        let empty_style = json!({ "responseStyle": {} });
        let empty_doc = SettingsDocument::from_snapshot_value(&empty_style);
        assert_eq!(empty_doc.response_style, ResponseStyleSettings::default());

        for (preset, expected_label, _) in RESPONSE_STYLE_PRESETS {
            let input = json!({
                "responseStyle": {
                    "preset": preset,
                    "customText": "핵심만 먼저 말해 주세요."
                }
            });
            let parsed = SettingsDocument::from_snapshot_value(&input);
            assert_eq!(parsed.response_style.preset, *preset);
            assert_eq!(parsed.response_style.normalized_preset(), *preset);
            assert_eq!(parsed.response_style.label_ko(), *expected_label);
            assert_eq!(
                parsed.response_style.custom_text,
                "핵심만 먼저 말해 주세요."
            );

            let serialized = serde_json::to_value(&parsed).unwrap();
            assert_eq!(serialized["responseStyle"]["preset"], *preset);
            assert_eq!(
                serialized["responseStyle"]["customText"],
                "핵심만 먼저 말해 주세요."
            );
            let roundtripped: SettingsDocument = serde_json::from_value(serialized).unwrap();
            assert_eq!(roundtripped.response_style, parsed.response_style);
        }
    }

    #[test]
    fn compaction_settings_parses_nested_and_top_level_threshold() {
        let nested = SettingsDocument::from_snapshot_value(&json!({
            "compaction": { "autoCompactThresholdPercent": 60 }
        }));
        assert_eq!(nested.effective_auto_compact_threshold_percent(), Some(60));

        let legacy = SettingsDocument::from_snapshot_value(&json!({
            "autoCompactThresholdPercent": 45
        }));
        assert_eq!(legacy.effective_auto_compact_threshold_percent(), Some(45));

        let empty = SettingsDocument::from_snapshot_value(&json!({
            "compaction": { "autoCompactThresholdPercent": null }
        }));
        assert_eq!(empty.effective_auto_compact_threshold_percent(), None);
        assert!(!empty.supports_idle_compaction());
        assert_eq!(empty.effective_idle_compaction_enabled(), None);
        assert_eq!(empty.effective_idle_compaction_min_used_percent(), None);
    }

    #[test]
    fn idle_compaction_settings_respect_presence_and_bounds() {
        let omitted = SettingsDocument::from_snapshot_value(&json!({ "compaction": {} }));
        assert!(!omitted.supports_idle_compaction());
        assert_eq!(omitted.effective_idle_compaction_enabled(), None);
        assert_eq!(omitted.effective_idle_compaction_min_used_percent(), None);

        let nulled = SettingsDocument::from_snapshot_value(&json!({
            "compaction": {
                "idleCompactEnabled": null,
                "idleCompactMinUsedPercent": null
            }
        }));
        assert!(!nulled.supports_idle_compaction());
        assert_eq!(nulled.effective_idle_compaction_enabled(), None);

        let disabled_default = SettingsDocument::from_snapshot_value(&json!({
            "compaction": { "idleCompactEnabled": false }
        }));
        assert!(disabled_default.supports_idle_compaction());
        assert_eq!(
            disabled_default.effective_idle_compaction_enabled(),
            Some(false)
        );
        assert_eq!(
            disabled_default.effective_idle_compaction_min_used_percent(),
            Some(IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT)
        );

        let configured = SettingsDocument::from_snapshot_value(&json!({
            "compaction": {
                "idleCompactEnabled": true,
                "idleCompactMinUsedPercent": 70
            }
        }));
        assert!(configured.supports_idle_compaction());
        assert_eq!(configured.effective_idle_compaction_enabled(), Some(true));
        assert_eq!(
            configured.effective_idle_compaction_min_used_percent(),
            Some(70)
        );

        for invalid in [39, 91] {
            let doc = SettingsDocument::from_snapshot_value(&json!({
                "compaction": {
                    "idleCompactEnabled": true,
                    "idleCompactMinUsedPercent": invalid
                }
            }));
            assert_eq!(
                doc.effective_idle_compaction_min_used_percent(),
                Some(IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT)
            );
        }
    }

    #[test]
    fn validators_enforce_server_rs_and_contract_rules() {
        assert!(is_valid_http_endpoint_host("api.example.com"));
        assert!(is_valid_http_endpoint_host("models.sub.example.org"));
        assert!(!is_valid_http_endpoint_host("https://api.example.com"));
        assert!(!is_valid_http_endpoint_host("api.example.com:8443"));
        assert!(!is_valid_http_endpoint_host("host.local"));
        assert!(!is_valid_http_endpoint_host("node.ts.net"));
        assert!(!is_valid_http_endpoint_host("API.EXAMPLE.COM"));

        assert!(validate_secret_key("openai.apiKey").is_ok());
        assert!(validate_secret_key("provider.my_llm.apiKey").is_ok());
        assert!(validate_secret_key("").is_err());
        assert!(validate_secret_key("bad/key").is_err());

        assert!(validate_network_password("1234567").is_err());
        assert!(validate_network_password("12345678").is_ok());
    }

    #[tokio::test]
    async fn settings_ext_endpoints_roundtrip_wire_formats() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let responses: Vec<(&str, String)> = vec![
                (
                    "GET /api/settings ",
                    json!({ "appearance": { "theme": "dark", "language": "ko" } }).to_string(),
                ),
                (
                    "PATCH /api/settings ",
                    json!({ "appearance": { "theme": "light", "language": "en" } }).to_string(),
                ),
                (
                    "PATCH /api/projects/proj-1 ",
                    json!({
                        "id": "proj-1",
                        "name": "Repo",
                        "autonomyMode": "auto",
                        "agentCiEnv": false
                    })
                    .to_string(),
                ),
                (
                    "GET /api/secrets ",
                    json!({ "secrets": [{ "key": "openai.apiKey", "configured": true }] })
                        .to_string(),
                ),
                (
                    "PUT /api/secrets/openai.apiKey ",
                    json!({ "key": "openai.apiKey", "configured": true }).to_string(),
                ),
                (
                    "DELETE /api/secrets/openai.apiKey ",
                    json!({ "ok": true, "key": "openai.apiKey" }).to_string(),
                ),
                (
                    "POST /api/factory/kill-switch ",
                    json!({ "ok": true, "killSwitch": true, "revision": 7 }).to_string(),
                ),
                (
                    "GET /api/factory/kill-switch ",
                    json!({ "ok": true, "killSwitch": true, "revision": 8 }).to_string(),
                ),
                (
                    "POST /api/factory/kill-switch ",
                    json!({ "ok": true, "killSwitch": false, "revision": 9 }).to_string(),
                ),
                (
                    "GET /api/af/state ",
                    json!({ "state_root": "/tmp/af-state", "projects": [], "runs": [] })
                        .to_string(),
                ),
                (
                    "GET /api/updates?refresh=1 ",
                    json!({ "currentVersion": "0.1.0", "available": false }).to_string(),
                ),
                (
                    "GET /api/updates/notes ",
                    json!({ "notes": [] }).to_string(),
                ),
                (
                    "POST /api/updates/install ",
                    json!({ "ok": true }).to_string(),
                ),
                (
                    "POST /api/updates/restart ",
                    json!({ "ok": true }).to_string(),
                ),
                (
                    "POST /api/updates/rollback ",
                    json!({ "ok": true }).to_string(),
                ),
                (
                    "POST /api/providers/claude/refresh-models ",
                    json!({ "id": "claude", "models": [], "status": "ok" }).to_string(),
                ),
                (
                    "GET /api/images/engines ",
                    json!({ "engines": [] }).to_string(),
                ),
                ("POST /api/images/test ", json!({ "ok": true }).to_string()),
                (
                    "GET /api/voice/local ",
                    json!({ "voices": [], "models": [] }).to_string(),
                ),
                (
                    "GET /api/voice/voices ",
                    json!({ "voices": [], "models": [] }).to_string(),
                ),
                (
                    "GET /api/github/connection ",
                    json!({ "connected": false, "account": null }).to_string(),
                ),
                (
                    "POST /api/network/password ",
                    json!({ "ok": true, "hasPassword": true }).to_string(),
                ),
                (
                    "PUT /api/network ",
                    json!({ "enabled": true, "port": 7474, "hasPassword": true, "devices": [] })
                        .to_string(),
                ),
            ];

            for (expected_prefix, payload) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                assert!(
                    req.starts_with(expected_prefix),
                    "expected `{expected_prefix}`, got `{req}`"
                );
                let http = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                stream.write_all(http.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let doc = client.get_settings_document().await.unwrap();
        assert_eq!(doc.effective_language(), "ko");

        let patched = client
            .patch_settings_document(&json!({ "appearance": { "language": "en" } }))
            .await
            .unwrap();
        assert_eq!(patched.effective_language(), "en");

        let proj = client
            .patch_project_settings(
                "proj-1",
                &ProjectSettingsPatch {
                    agent_ci_env: Some(false),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(proj.agent_ci_env, Some(false));

        let secrets = client.list_secrets().await.unwrap();
        assert_eq!(secrets.all_entries().len(), 1);
        assert!(secrets.all_entries()[0].is_configured());

        let put = client.put_secret("openai.apiKey", "sk-test").await.unwrap();
        assert!(put.configured);

        let del = client.delete_secret("openai.apiKey").await.unwrap();
        assert!(del.ok);

        let ks = client.stop_global_factory().await.unwrap();
        assert!(ks.kill_switch);
        assert_eq!(ks.revision, 7);
        let current = client.get_global_kill_switch().await.unwrap();
        assert!(current.kill_switch);
        assert_eq!(current.revision, 8);
        let released = client
            .resume_global_factory(current.revision)
            .await
            .unwrap();
        assert!(!released.kill_switch);
        assert_eq!(released.revision, 9);

        let af = client.get_af_state().await.unwrap();
        assert_eq!(af.state_root.as_deref(), Some("/tmp/af-state"));

        let upd = client.get_updates(true).await.unwrap();
        assert_eq!(upd.effective_current_version(), Some("0.1.0"));
        assert!(!upd.is_update_available());

        let notes = client.get_update_notes(None).await.unwrap();
        assert!(notes.notes.is_empty());

        assert_eq!(
            client.install_update(None, None).await.unwrap().ok,
            Some(true)
        );
        assert_eq!(client.restart_for_update().await.unwrap().ok, Some(true));
        assert_eq!(client.rollback_update().await.unwrap().ok, Some(true));

        let ref_res = client
            .refresh_provider_models_detail("claude")
            .await
            .unwrap();
        assert_eq!(ref_res.id, "claude");

        let img_eng = client.get_image_engines(None).await.unwrap();
        assert!(img_eng.engines.is_empty());

        let img_test = client.test_image_generation(None).await.unwrap();
        assert!(img_test.ok);

        let local_voice = client.get_local_voice_status().await.unwrap();
        assert!(local_voice.models.is_empty());

        let voices = client.get_voices().await.unwrap();
        assert!(voices.voices.is_empty());

        let gh = client.get_github_connection().await.unwrap();
        assert!(!gh.connected);

        let pw = client
            .set_network_password(&crate::SetNetworkPasswordRequest::Password {
                password: "correct-horse-battery".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(pw.has_password, Some(true));

        let net = client
            .update_network_settings(&NetworkPutRequest {
                enabled: Some(true),
                port: Some(7474),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(net.enabled);
        assert_eq!(net.port, 7474);

        server.await.unwrap();
    }

    #[test]
    fn settings_document_treats_explicit_null_factory_and_self_improvement_as_defaults() {
        let doc: SettingsDocument = serde_json::from_value(json!({
            "factory": null,
            "selfImprovement": null
        }))
        .expect("SettingsDocument should accept explicit null factory/selfImprovement");
        assert_eq!(doc.factory, FactorySettings::default());
        assert_eq!(doc.self_improvement, SelfImprovementSettings::default());
    }

    #[test]
    fn settings_document_treats_explicit_null_skills_and_auto_load_as_true() {
        let null_skills: SettingsDocument = serde_json::from_value(json!({
            "appearance": { "language": "en" },
            "sessions": { "conversationQuote": true, "approvedRecall": true },
            "skills": null
        }))
        .expect("SettingsDocument should accept explicit null skills");
        assert!(null_skills.skills.auto_load);
        assert_eq!(null_skills.appearance.language, "en");
        assert!(null_skills.sessions.conversation_quote);
        assert!(null_skills.sessions.approved_recall);

        let null_auto_load: SettingsDocument = serde_json::from_value(json!({
            "appearance": { "language": "en" },
            "sessions": { "conversationQuote": true, "approvedRecall": false },
            "skills": { "autoLoad": null }
        }))
        .expect("SettingsDocument should accept explicit null skills.autoLoad");
        assert!(null_auto_load.skills.auto_load);
        assert_eq!(null_auto_load.appearance.language, "en");
        assert!(null_auto_load.sessions.conversation_quote);
        assert!(!null_auto_load.sessions.approved_recall);
    }

    #[test]
    fn mobile_settings_allow_account_management_defaults_and_roundtrips() {
        let defaults = SettingsDocument::default();
        assert!(!defaults.mobile.allow_account_management);

        let omitted = SettingsDocument::from_snapshot_value(&json!({
            "mobile": {}
        }));
        assert!(!omitted.mobile.allow_account_management);

        let enabled = SettingsDocument::from_snapshot_value(&json!({
            "mobile": {
                "allowAccountManagement": true
            }
        }));
        assert!(enabled.mobile.allow_account_management);
        let serialized_enabled = serde_json::to_value(&enabled).expect("serialize enabled");
        assert_eq!(
            serialized_enabled["mobile"]["allowAccountManagement"],
            json!(true)
        );
        let roundtripped_enabled: SettingsDocument =
            serde_json::from_value(serialized_enabled).expect("deserialize enabled");
        assert!(roundtripped_enabled.mobile.allow_account_management);

        let disabled = SettingsDocument::from_snapshot_value(&json!({
            "mobile": {
                "allowAccountManagement": false
            }
        }));
        assert!(!disabled.mobile.allow_account_management);
    }

    #[test]
    fn mobile_settings_allow_secret_requests_stays_off_until_the_server_says_on() {
        for (snapshot, expected) in [
            (json!({}), false),
            (
                json!({ "mobile": { "allowAccountManagement": true } }),
                false,
            ),
            (json!({ "mobile": { "allowSecretRequests": false } }), false),
            (json!({ "mobile": { "allowSecretRequests": true } }), true),
        ] {
            let doc = SettingsDocument::from_snapshot_value(&snapshot);
            assert_eq!(doc.mobile.allow_secret_requests, expected, "{snapshot}");
            let sent = serde_json::to_value(&doc).expect("serialize settings");
            assert_eq!(sent["mobile"]["allowSecretRequests"], json!(expected));
        }

        for (mobile, account_management) in [
            (json!(null), false),
            (
                json!({ "allowAccountManagement": true, "allowSecretRequests": null }),
                true,
            ),
        ] {
            let snapshot = json!({ "theme": "dark", "locale": "ko", "mobile": mobile });
            let doc = SettingsDocument::from_snapshot_value(&snapshot);
            assert!(!doc.mobile.allow_secret_requests, "{snapshot}");
            assert_eq!(doc.mobile.allow_account_management, account_management);
            assert_eq!(doc.theme.as_deref(), Some("dark"), "{snapshot}");
            assert_eq!(doc.locale.as_deref(), Some("ko"), "{snapshot}");
        }
    }

    #[test]
    fn account_failover_owner_opt_in_roundtrips_and_fails_closed() {
        let doc = SettingsDocument::from_snapshot_value(&json!({
            "providers": {
                "default": "codex",
                "accountFailover": {
                    "claude": {
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": ["legacy-1"]
                    },
                    "codex": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 15,
                        "backupAccountIds": ["c2", "c2", " c3 ", ""],
                        "futureFlag": "keep"
                    },
                    "fourth_cli": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 20
                    },
                    "bad_pct_zero": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 0
                    },
                    "bad_pct_high": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 51
                    },
                    "bad_pct_neg": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": -5
                    },
                    "bad_pct_str": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": "15"
                    },
                    "bad_pct_float": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 15.5
                    },
                    "bad_bool": {
                        "ownerAutoRotate": "yes",
                        "proactiveSwitchRemainingPct": 10
                    },
                    "BadKey": {
                        "ownerAutoRotate": true
                    }
                }
            }
        }));

        assert!(!doc.providers.owner_auto_rotate_for("claude"));
        assert_eq!(doc.providers.account_failover_for("claude"), None);

        assert!(doc.providers.owner_auto_rotate_for("codex"));
        assert_eq!(
            doc.providers.proactive_switch_remaining_pct_for("codex"),
            Some(15)
        );
        let codex = doc.providers.account_failover_for("codex").unwrap();
        assert_eq!(codex.backup_account_ids, vec!["c2", "c3"]);
        assert_eq!(codex.extra.get("futureFlag"), Some(&json!("keep")));

        assert!(doc.providers.owner_auto_rotate_for("fourth_cli"));
        assert_eq!(
            doc.providers
                .proactive_switch_remaining_pct_for("fourth_cli"),
            Some(20)
        );

        for key in [
            "bad_pct_zero",
            "bad_pct_high",
            "bad_pct_neg",
            "bad_pct_str",
            "bad_pct_float",
        ] {
            assert!(doc.providers.owner_auto_rotate_for(key), "{key}");
            assert_eq!(
                doc.providers.proactive_switch_remaining_pct_for(key),
                None,
                "{key}"
            );
        }

        assert!(!doc.providers.owner_auto_rotate_for("bad_bool"));
        assert_eq!(
            doc.providers
                .account_failover_for("bad_bool")
                .unwrap()
                .backup_account_ids,
            Vec::<String>::new()
        );
        assert_eq!(doc.providers.account_failover_for("BadKey"), None);

        let serialized = serde_json::to_value(&doc).unwrap();
        let roundtripped: SettingsDocument = serde_json::from_value(serialized).unwrap();
        assert_eq!(
            roundtripped.providers.account_failover,
            doc.providers.account_failover
        );
    }

    #[test]
    fn build_account_failover_settings_patch_omits_unknown_and_legacy_keys_and_validates_inputs() {
        let existing = json!({
            "default": "claude",
            "accountFailover": {
                "fourth_cli": {
                    "ownerAutoRotate": true,
                    "autoSwitchOnLimit": true,
                    "backupAccountIds": ["b1"],
                    "futureField": { "v": 1 }
                },
                "codex": {
                    "ownerAutoRotate": true,
                    "proactiveSwitchRemainingPct": 10
                }
            }
        });

        let patch_on =
            build_account_failover_settings_patch(Some(&existing), "fourth_cli", true, Some(15))
                .unwrap();
        let entry = &patch_on["providers"]["accountFailover"]["fourth_cli"];
        assert_eq!(entry["ownerAutoRotate"], json!(true));
        assert_eq!(entry["proactiveSwitchRemainingPct"], json!(15));
        assert!(entry.get("backupAccountIds").is_none());
        assert!(entry.get("futureField").is_none());
        assert!(entry.get("autoSwitchOnLimit").is_none());
        assert!(
            patch_on["providers"]["accountFailover"]
                .get("codex")
                .is_none()
        );

        let patch_pct_only =
            build_account_failover_proactive_pct_patch("fourth_cli", Some(20)).unwrap();
        let pct_entry = &patch_pct_only["providers"]["accountFailover"]["fourth_cli"];
        assert_eq!(pct_entry["proactiveSwitchRemainingPct"], json!(20));
        assert!(pct_entry.get("ownerAutoRotate").is_none());

        let patch_null =
            build_account_failover_settings_patch(Some(&existing), "fourth_cli", false, None)
                .unwrap();
        let off_entry = &patch_null["providers"]["accountFailover"]["fourth_cli"];
        assert_eq!(off_entry["ownerAutoRotate"], json!(false));
        assert_eq!(off_entry["proactiveSwitchRemainingPct"], Value::Null);
        assert!(off_entry.get("backupAccountIds").is_none());
        assert!(off_entry.get("futureField").is_none());

        assert!(build_account_failover_settings_patch(None, "BadKey", true, Some(10)).is_err());
        assert!(build_account_failover_settings_patch(None, "fourth_cli", true, Some(0)).is_err());
        assert!(build_account_failover_settings_patch(None, "fourth_cli", true, Some(51)).is_err());
        assert!(build_account_failover_proactive_pct_patch("BadKey", Some(10)).is_err());
        assert!(build_account_failover_proactive_pct_patch("fourth_cli", Some(0)).is_err());
        assert!(build_account_failover_proactive_pct_patch("fourth_cli", Some(51)).is_err());
    }

    #[test]
    fn update_status_distinguishes_unconfigured_configured_and_older_servers() {
        for (wire, expected) in [
            (json!({ "checkConfigured": false }), Some(false)),
            (json!({ "checkConfigured": true }), Some(true)),
            (json!({ "current": "1.2.0", "error": null }), None),
        ] {
            let status: UpdateStatusResponse =
                serde_json::from_value(wire).expect("decode update status");
            assert_eq!(status.check_configured, expected);
        }
    }

    #[test]
    fn providers_settings_defaults_to_auto_and_accepts_unknown_provider() {
        let defaults = ProvidersSettings::default();
        assert_eq!(defaults.default, "auto");
        let parsed: ProvidersSettings =
            serde_json::from_value(json!({})).expect("default providers settings");
        assert_eq!(parsed.default, "auto");
        let custom: ProvidersSettings = serde_json::from_value(json!({ "default": "acme-ai" }))
            .expect("custom provider default");
        assert_eq!(custom.default, "acme-ai");
    }

    #[test]
    fn autonomy_settings_parses_unattended_cap_and_defaults_to_full() {
        let empty: AutonomySettings = serde_json::from_value(json!({})).expect("empty");
        assert_eq!(empty.unattended_cap, None);
        assert_eq!(empty.effective_unattended_cap(), "full");

        let nulled: AutonomySettings =
            serde_json::from_value(json!({ "default": "auto", "unattendedCap": null }))
                .expect("null");
        assert_eq!(nulled.unattended_cap, None);
        assert_eq!(nulled.effective_unattended_cap(), "full");

        let capped: AutonomySettings =
            serde_json::from_value(json!({ "default": "auto", "unattendedCap": "supervised" }))
                .expect("supervised");
        assert_eq!(capped.unattended_cap.as_deref(), Some("supervised"));
        assert_eq!(capped.effective_unattended_cap(), "supervised");
        let serialized = serde_json::to_value(&capped).expect("serialize");
        assert_eq!(serialized["unattendedCap"], json!("supervised"));
    }

    #[test]
    fn autonomy_settings_reads_owner_cap_distinct_from_unattended_cap() {
        let owner_capped: AutonomySettings = serde_json::from_value(json!({
            "default": "full",
            "ownerCap": "supervised",
            "unattendedCap": "full"
        }))
        .expect("owner capped");
        assert_eq!(owner_capped.owner_cap.as_deref(), Some("supervised"));
        assert_eq!(owner_capped.effective_owner_cap(), "supervised");
        assert_eq!(owner_capped.effective_unattended_cap(), "full");

        let unattended_only: AutonomySettings = serde_json::from_value(json!({
            "default": "full",
            "ownerCap": "full",
            "unattendedCap": "supervised"
        }))
        .expect("unattended capped");
        assert_eq!(unattended_only.effective_owner_cap(), "full");
        assert_eq!(unattended_only.effective_unattended_cap(), "supervised");
        let serialized = serde_json::to_value(&unattended_only).expect("serialize");
        assert_eq!(serialized["ownerCap"], json!("full"));
        assert_eq!(serialized["unattendedCap"], json!("supervised"));
    }

    #[test]
    fn project_settings_patch_serializes_autonomy_clear_as_null() {
        let omitted = serde_json::to_value(ProjectSettingsPatch::default()).expect("omitted");
        assert!(omitted.get("autonomy").is_none());

        let cleared = serde_json::to_value(ProjectSettingsPatch {
            autonomy: Some(None),
            ..Default::default()
        })
        .expect("cleared");
        assert_eq!(cleared.get("autonomy"), Some(&Value::Null));

        let overridden = serde_json::to_value(ProjectSettingsPatch {
            autonomy: Some(Some("supervised".to_string())),
            ..Default::default()
        })
        .expect("overridden");
        assert_eq!(overridden.get("autonomy"), Some(&json!("supervised")));
    }
}
