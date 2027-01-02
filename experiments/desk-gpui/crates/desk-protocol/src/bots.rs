use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use url::Url;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::sessions::MessageAttachment;

pub(crate) fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn normalize_weekday_value(value: &Value) -> Option<String> {
    let raw = match value {
        Value::Number(n) => {
            let num = n.as_u64()?;
            return match num {
                0 | 7 => Some("sun".to_string()),
                1 => Some("mon".to_string()),
                2 => Some("tue".to_string()),
                3 => Some("wed".to_string()),
                4 => Some("thu".to_string()),
                5 => Some("fri".to_string()),
                6 => Some("sat".to_string()),
                _ => None,
            };
        }
        Value::String(s) => s.trim().to_ascii_lowercase(),
        _ => return None,
    };
    if raw.is_empty() {
        return None;
    }
    let normalized = match raw.as_str() {
        "0" | "7" | "sun" | "sunday" | "일" | "일요일" => "sun",
        "1" | "mon" | "monday" | "월" | "월요일" => "mon",
        "2" | "tue" | "tuesday" | "화" | "화요일" => "tue",
        "3" | "wed" | "wednesday" | "수" | "수요일" => "wed",
        "4" | "thu" | "thursday" | "목" | "목요일" => "thu",
        "5" | "fri" | "friday" | "금" | "금요일" => "fri",
        "6" | "sat" | "saturday" | "토" | "토요일" => "sat",
        other => other,
    };
    Some(normalized.to_string())
}

fn parse_days_of_week_value(value: &Value) -> Option<Vec<String>> {
    let arr = value.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if let Some(day) = normalize_weekday_value(item)
            && !out.contains(&day)
        {
            out.push(day);
        }
    }
    Some(out)
}

fn deserialize_days_of_week<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.as_ref().and_then(parse_days_of_week_value))
}

pub(crate) fn deserialize_double_option<'de, D, T>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::<T>::deserialize(deserializer)?))
}

/// Direct-chat write scope of a bot, decoded leniently so one unknown value never fails a bot list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum EffectiveWriteScopeView {
    Known(af_protocol::bots::BotEffectiveWriteScope),
    Unrecognized(Value),
}

fn deserialize_effective_write_scope<'de, D>(
    deserializer: D,
) -> Result<Option<EffectiveWriteScopeView>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(Some(
        match af_protocol::bots::BotEffectiveWriteScope::deserialize(&value) {
            Ok(known) => EffectiveWriteScopeView::Known(known),
            Err(_) => EffectiveWriteScopeView::Unrecognized(value),
        },
    ))
}

/// Global Bot Workspace runtime status from `GET /api/bots/status` and `POST /api/bots/estop`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotsStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estop: Option<bool>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub estop_epoch: u64,
    #[serde(default)]
    pub policy_epoch: Option<u64>,
    #[serde(default)]
    pub guarantee_grade: Option<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub run_driver_running: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub class_b_enabled: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub class_b_disabled: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub loaded_extensions: Vec<String>,
    #[serde(default)]
    pub arbiter_owner: Option<String>,
    #[serde(default)]
    pub takeover_state: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub active_broker_grants: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub af_bridge_ready: bool,
}

impl BotsStatus {
    pub fn legacy_stop_active(&self) -> bool {
        self.estop == Some(true)
    }
}

/// Bot roster entry returned by `GET /api/bots`, `GET /api/bots/:id`, and `PATCH /api/bots/:id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSummary {
    pub bot_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub slug: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub display_name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_mode: Option<String>,
    #[serde(default)]
    pub soul_sha256: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub autonomy_level: u8,
    #[serde(default)]
    pub approval_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_mode: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub exec_tier: u8,
    #[serde(default)]
    pub binding_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub policy_epoch: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default)]
    pub exec_host_id: Option<String>,
    #[serde(default)]
    pub origin_template_id: Option<String>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default)]
    pub avatar_seed: Option<String>,
    #[serde(default)]
    pub parent_bot_id: Option<String>,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub created_at: Option<i64>,
    #[serde(default)]
    pub updated_at: Option<i64>,
    #[serde(default)]
    pub provider_preference: Option<BotProviderPreference>,
    #[serde(default)]
    pub provider_binding: Option<BotProviderBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_config: Option<BotSubagentConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions_md: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_effective_write_scope",
        skip_serializing_if = "Option::is_none"
    )]
    pub effective_write_scope: Option<EffectiveWriteScopeView>,
}

fn default_subagent_mode() -> String {
    "auto".to_string()
}

fn default_subagent_max_concurrency() -> u8 {
    2
}

fn default_true() -> bool {
    true
}

/// Multi-subscription auto sub-agent and explicit sub-agent routing configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSubagentConfig {
    #[serde(default = "default_subagent_mode")]
    pub mode: String,
    #[serde(default = "default_subagent_max_concurrency")]
    pub max_concurrency: u8,
    #[serde(default = "default_true")]
    pub failover_on_limit: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sub_agents: Vec<BotSubagentSpec>,
}

impl Default for BotSubagentConfig {
    fn default() -> Self {
        Self {
            mode: default_subagent_mode(),
            max_concurrency: default_subagent_max_concurrency(),
            failover_on_limit: true,
            sub_agents: Vec::new(),
        }
    }
}

impl BotSubagentConfig {
    /// Returns a normalized copy with valid mode, `1..=3` concurrency, and at most 3 trimmed slots.
    pub fn normalized(&self) -> Self {
        let mode = match self.mode.trim().to_ascii_lowercase().as_str() {
            "off" => "off",
            "manual" => "manual",
            _ => "auto",
        }
        .to_string();
        let max_concurrency = self.max_concurrency.clamp(1, 3);
        let sub_agents = self
            .sub_agents
            .iter()
            .filter_map(BotSubagentSpec::normalized)
            .take(3)
            .collect();
        Self {
            mode,
            max_concurrency,
            failover_on_limit: self.failover_on_limit,
            sub_agents,
        }
    }
}

/// Explicit sub-agent slot specification attached to [`BotSubagentConfig`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSubagentSpec {
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

impl BotSubagentSpec {
    /// Trims optional fields and returns `None` when `harness` is blank.
    pub fn normalized(&self) -> Option<Self> {
        let harness = self.harness.trim().to_ascii_lowercase();
        if harness.is_empty() {
            return None;
        }
        let clean = |opt: &Option<String>| -> Option<String> {
            opt.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        };
        let effort = clean(&self.effort).and_then(|raw| match raw.to_ascii_lowercase().as_str() {
            "low" | "medium" | "high" | "xhigh" => Some(raw.to_ascii_lowercase()),
            _ => None,
        });
        Some(Self {
            harness,
            model: clean(&self.model),
            effort,
            account_id: clean(&self.account_id),
            role: clean(&self.role),
        })
    }
}

impl BotSummary {
    /// Returns true when this bot is the primary workspace bot.
    pub fn is_primary(&self) -> bool {
        self.kind == "primary"
    }
}

/// Provider binding summary attached to a [`BotDetail`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotProviderBinding {
    #[serde(default)]
    pub binding_id: Option<String>,
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
}

/// Provider preference override attached to a [`BotDetail`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotProviderPreference {
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
}

/// Child ephemeral bot session linked to a parent bot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotEphemeralSession {
    pub bot_id: String,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub display_name: String,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub state: Option<String>,
}

/// Persisted bot memory note metadata returned in [`BotDetail`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotMemoryNote {
    pub note_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub title: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub provenance: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub status: String,
    #[serde(default)]
    pub expires_at: Option<Value>,
}

/// Guard mode entry configured on a bot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotGuard {
    pub guard: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub mode: String,
}

/// Granted capability entry configured on a bot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotCapability {
    pub capability: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub scope_json: String,
}

/// Capability entry written on `POST /api/bots` or `PATCH /api/bots/:id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotCapabilityInput {
    pub capability: String,
    pub scope_json: String,
}

/// Live bot browser step event (`bot.browser.step`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotBrowserStepEvent {
    pub bot_id: String,
    #[serde(default)]
    pub run_id: Option<String>,
    pub step_id: String,
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub url: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub origin: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub status: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub artifact_id: Option<String>,
    #[serde(default)]
    pub wall_kind: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub at: String,
}

/// Live bot browser screenshot artifact notification (`bot.browser.screenshot`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotBrowserScreenshotEvent {
    pub bot_id: String,
    #[serde(default)]
    pub run_id: Option<String>,
    pub artifact_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub url: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub origin: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub redacted: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub captured_at: String,
}

/// CAPTCHA / sign-in / 2FA wall notification (`bot.browser.wall`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotBrowserWallEvent {
    pub bot_id: String,
    #[serde(default)]
    pub run_id: Option<String>,
    pub wall_kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub url: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub origin: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub site_etld1: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub signal: String,
    #[serde(default)]
    pub artifact_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub message: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub at: String,
}

/// Payload for `POST /api/bots/:id/browser/wall/resolve`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotBrowserWallResolveRequest {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

/// Response from `POST /api/bots/:id/browser/wall/resolve`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotBrowserWallResolveResponse {
    pub ok: bool,
    pub bot_id: String,
    pub action: String,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub run_state: Option<String>,
}

/// Quiet hours window during which non-critical routine schedules skip triggers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineQuietHours {
    pub start: String,
    pub end: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
}

/// Routine summary returned in [`BotDetail`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotRoutineSummary {
    pub routine_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub trigger_kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub watch_disabled: bool,
    #[serde(default)]
    pub paused: Option<bool>,
    #[serde(default)]
    pub last_tick_result: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub prompt_md: Option<String>,
    #[serde(default)]
    pub cron: Option<String>,
    #[serde(default)]
    pub schedule_mode: Option<String>,
    #[serde(default)]
    pub time_of_day: Option<String>,
    #[serde(default, deserialize_with = "deserialize_days_of_week")]
    pub days_of_week: Option<Vec<String>>,
    #[serde(default)]
    pub day_of_month: Option<u8>,
    #[serde(default)]
    pub interval_minutes: Option<u32>,
    #[serde(default)]
    pub interval_hours: Option<u32>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub timezone_rule: Option<String>,
    #[serde(default)]
    pub next_run_at_ms: Option<i64>,
    #[serde(default)]
    pub missed_policy: Option<String>,
    #[serde(default)]
    pub max_catch_up: Option<u32>,
    #[serde(default)]
    pub overlap_policy: Option<String>,
    #[serde(default)]
    pub quiet_hours: Option<RoutineQuietHours>,
    #[serde(default)]
    pub critical: Option<bool>,
    #[serde(default)]
    pub skill_ids: Option<Vec<String>>,
    #[serde(default)]
    pub workflow_id: Option<String>,
    #[serde(default, skip_serializing)]
    pub meta: Option<serde_json::Value>,
}

impl BotRoutineSummary {
    pub fn resolve_meta_fields(mut self) -> Self {
        let Some(meta) = self.meta.take() else {
            return self;
        };
        let Some(obj) = meta.as_object() else {
            return self;
        };
        let get_str = |k: &str| {
            obj.get(k)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        };
        if self.title.is_none() {
            self.title = get_str("title");
        }
        if self.prompt_md.is_none() {
            self.prompt_md = get_str("promptMd").or_else(|| get_str("prompt_md"));
        }
        if self.cron.is_none() {
            self.cron = get_str("cron");
        }
        if self.schedule_mode.is_none() {
            self.schedule_mode = get_str("scheduleMode").or_else(|| get_str("schedule_mode"));
        }
        if self.time_of_day.is_none() {
            self.time_of_day = get_str("timeOfDay").or_else(|| get_str("time_of_day"));
        }
        if self.days_of_week.is_none() {
            self.days_of_week = obj
                .get("daysOfWeek")
                .or_else(|| obj.get("days_of_week"))
                .and_then(parse_days_of_week_value);
        }
        if self.day_of_month.is_none() {
            self.day_of_month = obj
                .get("dayOfMonth")
                .or_else(|| obj.get("day_of_month"))
                .and_then(|v| v.as_u64())
                .and_then(|n| u8::try_from(n).ok());
        }
        if self.interval_minutes.is_none() {
            self.interval_minutes = obj
                .get("intervalMinutes")
                .or_else(|| obj.get("interval_minutes"))
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok());
        }
        if self.interval_hours.is_none() {
            self.interval_hours = obj
                .get("intervalHours")
                .or_else(|| obj.get("interval_hours"))
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok());
        }
        if self.timezone.is_none() {
            self.timezone = get_str("timezone");
        }
        if self.timezone_rule.is_none() {
            self.timezone_rule = get_str("timezoneRule").or_else(|| get_str("timezone_rule"));
        }
        if self.missed_policy.is_none() {
            self.missed_policy = get_str("missedPolicy").or_else(|| get_str("missed_policy"));
        }
        if self.max_catch_up.is_none() {
            self.max_catch_up = obj
                .get("maxCatchUp")
                .or_else(|| obj.get("max_catch_up"))
                .and_then(|v| v.as_u64())
                .and_then(|n| u32::try_from(n).ok());
        }
        if self.overlap_policy.is_none() {
            self.overlap_policy = get_str("overlapPolicy").or_else(|| get_str("overlap_policy"));
        }
        if self.quiet_hours.is_none() {
            self.quiet_hours = obj
                .get("quietHours")
                .or_else(|| obj.get("quiet_hours"))
                .and_then(|v| serde_json::from_value(v.clone()).ok());
        }
        if self.critical.is_none() {
            self.critical = obj.get("critical").and_then(|v| v.as_bool());
        }
        if self.skill_ids.is_none() {
            self.skill_ids = obj
                .get("skillIds")
                .or_else(|| obj.get("skill_ids"))
                .and_then(|v| serde_json::from_value(v.clone()).ok());
        }
        if self.workflow_id.is_none() {
            self.workflow_id = get_str("workflowId").or_else(|| get_str("workflow_id"));
        }
        self
    }
}

/// Request payload for `POST /api/bots/:botId/routines`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBotRoutineRequest {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_md: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_of_day: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days_of_week: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_of_month: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_hours: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone_rule: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missed_policy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_catch_up: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlap_policy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<RoutineQuietHours>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub critical: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deep_drill: Option<bool>,
}

/// Request payload for `PATCH /api/bots/:botId/routines/:routineId`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchBotRoutineRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_md: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_of_day: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days_of_week: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_of_month: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval_hours: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone_rule: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missed_policy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_catch_up: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlap_policy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<Option<RoutineQuietHours>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub critical: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_id: Option<Option<String>>,
}

#[derive(Deserialize)]
struct BotRoutineEnvelope {
    routine: Option<BotRoutineSummary>,
}

#[derive(Deserialize)]
struct BotRoutineDeleteEnvelope {
    #[serde(default)]
    ok: bool,
}

fn deserialize_optional_quiet_hours<'de, D>(
    deserializer: D,
) -> Result<Option<RoutineQuietHours>, D::Error>
where
    D: Deserializer<'de>,
{
    let Some(val) = Option::<Value>::deserialize(deserializer)? else {
        return Ok(None);
    };
    let Some(obj) = val.as_object() else {
        return Ok(None);
    };
    let Some(start) = obj
        .get("start")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let Some(end) = obj
        .get("end")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let timezone = match obj.get("timezone") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(_) => return Ok(None),
    };
    Ok(Some(RoutineQuietHours {
        start: start.to_string(),
        end: end.to_string(),
        timezone,
    }))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotRoutineDryRunPreview {
    #[serde(default, deserialize_with = "null_as_default")]
    pub result: String,
    #[serde(default)]
    pub valid: bool,
    #[serde(default)]
    pub would_execute: bool,
    #[serde(default)]
    pub side_effects: bool,
    #[serde(default)]
    pub bot_run_created: bool,
    #[serde(default)]
    pub provider_invoked: bool,
    #[serde(default)]
    pub estop_active: bool,
    #[serde(default)]
    pub bot_archived: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub active_run_exists: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub schedule_mode: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub schedule_summary: String,
    #[serde(default)]
    pub cron: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub timezone: String,
    #[serde(default)]
    pub next_run_at_ms: Option<i64>,
    #[serde(default)]
    pub next_scheduled_slot_ms: Option<i64>,
    #[serde(default)]
    pub next_run_label: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub missed_policy: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub overlap_policy: String,
    #[serde(default, deserialize_with = "deserialize_optional_quiet_hours")]
    pub quiet_hours: Option<RoutineQuietHours>,
    #[serde(default)]
    pub deep_drill: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub prompt_preview: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub warnings: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotRoutineDryRunResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bot_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub routine_id: String,
    #[serde(default)]
    pub routine_remained_paused: bool,
    #[serde(default)]
    pub external_writes_attempted: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub summary: String,
    pub dry_run: BotRoutineDryRunPreview,
}

/// Deliverable artifact summary returned in [`BotDetail`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotDeliverableSummary {
    pub deliverable_id: String,
    #[serde(default, rename = "type", deserialize_with = "null_as_default")]
    pub deliverable_type: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub receipt_state: String,
    #[serde(default)]
    pub vault_ref: Option<String>,
}

/// Vault credential reference attached to a bot connection or provider binding.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotVaultCredentialRef {
    pub ref_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub connector_id: String,
}

/// 24-hour usage metrics returned in [`BotDetail`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotUsageSummary {
    #[serde(default)]
    pub window_hours: Option<u32>,
    #[serde(default, rename = "tokens24h", deserialize_with = "null_as_default")]
    pub tokens_24h: u64,
    #[serde(default, rename = "runCount24h", deserialize_with = "null_as_default")]
    pub run_count_24h: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub active_run_count: u64,
    #[serde(
        default,
        rename = "failedRunCount24h",
        deserialize_with = "null_as_default"
    )]
    pub failed_run_count_24h: u64,
    #[serde(default, rename = "costUsd24h", deserialize_with = "null_as_default")]
    pub cost_usd_24h: f64,
    #[serde(default)]
    pub detector_alert: Option<String>,
}

/// Pinned skill summary returned by `GET /api/bots/:id/skills` (`Bot G-4`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSkillWithdrawn {
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSkillItem {
    #[serde(default)]
    pub bot_id: String,
    pub skill_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub tree_sha256: String,
    #[serde(default)]
    pub instructions_bytes: i64,
    #[serde(default)]
    pub pinned_at: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub triggers: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub allowed_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn: Option<BotSkillWithdrawn>,
}

/// Request payload for `POST /api/bots/:id/skills/import` (`Bot G-4`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportBotSkillZipRequest {
    pub zip_base64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_id: Option<String>,
}

/// Response returned by `POST /api/bots/:id/skills/import`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportBotSkillZipResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub bot_id: String,
    pub skill: BotSkillItem,
}

/// Response returned by `DELETE /api/bots/:id/skills/:skillId`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnpinBotSkillResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub skill_id: String,
    #[serde(default)]
    pub unpinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallBotSkillReleaseRequest {
    pub id: String,
    pub version: String,
    pub expected_tree_sha256: String,
}

impl InstallBotSkillReleaseRequest {
    pub fn normalized(&self) -> Self {
        Self {
            id: self.id.trim().to_string(),
            version: self.version.trim().to_string(),
            expected_tree_sha256: self.expected_tree_sha256.trim().to_ascii_lowercase(),
        }
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        let clean = self.normalized();
        if clean.id.is_empty() {
            return Err("id must not be empty");
        }
        if clean.version.is_empty() {
            return Err("version must not be empty");
        }
        if clean.expected_tree_sha256.len() != 64
            || !clean
                .expected_tree_sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err("expectedTreeSha256 must be a 64-character hex string");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallBotSkillReleaseResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub skill_id: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub tree_sha256: String,
    #[serde(default)]
    pub tool_policy: Option<Value>,
    #[serde(default)]
    pub installed_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSkillScriptFile {
    #[serde(default, deserialize_with = "null_as_default")]
    pub rel_path: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub sha256: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSkillScriptInfo {
    #[serde(default, deserialize_with = "null_as_default")]
    pub skill_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub skill_name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub tree_sha256: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub files: Vec<BotSkillScriptFile>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub kept_until: String,
}

/// Per-bot tone guidance file persisted via `/api/bots/:id/tone` (`Bot G-1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotToneFile {
    pub file_name: String,
    pub content: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub bytes: usize,
    #[serde(default)]
    pub updated_at: i64,
}

/// Request payload for `PUT`/`POST /api/bots/:id/tone` (`Bot G-1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadBotToneRequest {
    pub file_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_base64: Option<String>,
}

/// Response returned by `PUT`/`POST /api/bots/:id/tone`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadBotToneResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub bot_id: String,
    pub tone: BotToneFile,
}

/// Response returned by `DELETE /api/bots/:id/tone`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveBotToneResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub removed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BotSkillsEnvelope {
    #[serde(default)]
    skills: Vec<BotSkillItem>,
}

/// Full bot detail payload returned by `GET /api/bots/:id`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotDetail {
    pub bot: BotSummary,
    #[serde(default)]
    pub provider_binding: Option<BotProviderBinding>,
    #[serde(default)]
    pub provider_preference: Option<BotProviderPreference>,
    #[serde(default)]
    pub instructions_md: Option<String>,
    #[serde(default)]
    pub tone_file: Option<BotToneFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_mode: Option<String>,
    #[serde(default)]
    pub current_run_id: Option<String>,
    #[serde(default)]
    pub computer_state: Option<String>,
    #[serde(default)]
    pub guarantee_grade: Option<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub estop_active: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub estop_epoch: u64,
    #[serde(default)]
    pub active_stop_reason: Option<Value>,
    #[serde(default)]
    pub review_receipt: Option<Value>,
    #[serde(default)]
    pub first_chat_proposal: Option<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub ephemeral_sessions: Vec<BotEphemeralSession>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub memory_notes: Vec<BotMemoryNote>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub guards: Vec<BotGuard>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub capabilities: Vec<BotCapability>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub connections: Vec<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub routines: Vec<BotRoutineSummary>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub deliverables: Vec<BotDeliverableSummary>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub vault_credential_refs: Vec<BotVaultCredentialRef>,
    #[serde(default)]
    pub usage_summary: Option<BotUsageSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_config: Option<BotSubagentConfig>,
    #[serde(
        default,
        deserialize_with = "deserialize_effective_write_scope",
        skip_serializing_if = "Option::is_none"
    )]
    pub effective_write_scope: Option<EffectiveWriteScopeView>,
}

/// Authentication mechanism for a bot integration returned by `GET /api/bots/:id/integrations`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotIntegrationAuthKind {
    Oauth,
    HeaderOrKey,
    None,
    #[default]
    #[serde(other)]
    Unknown,
}

impl BotIntegrationAuthKind {
    /// Returns the plain Korean label for the integration authentication kind.
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Oauth => "OAuth 연결",
            Self::HeaderOrKey => "헤더 · API 키",
            Self::None => "인증 없음",
            Self::Unknown => "기타 연동",
        }
    }
}

/// Single integration entry (OAuth connector or header/key MCP server) for a bot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotIntegrationRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub slot: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub auth_kind: BotIntegrationAuthKind,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub connected: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub has_vault_ref: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub verified_read_only: bool,
    #[serde(default)]
    pub transport: Option<String>,
}

impl BotIntegrationRecord {
    /// Returns the human-friendly label for display in the bot inspector.
    pub fn resolved_label(&self) -> &str {
        self.display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                self.slot
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or(&self.id)
    }
}

/// Response returned by `GET /api/bots/:id/integrations`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotIntegrationsResponse {
    #[serde(default)]
    pub bot_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub integrations: Vec<BotIntegrationRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub mcp_servers: Vec<BotIntegrationRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub connectors: Vec<BotIntegrationRecord>,
}

impl BotIntegrationsResponse {
    /// Combines OAuth connectors and header/key MCP servers without duplicates.
    pub fn merged_entries(&self) -> Vec<BotIntegrationRecord> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for item in self
            .integrations
            .iter()
            .chain(self.mcp_servers.iter())
            .chain(self.connectors.iter())
        {
            let key = if item.id.trim().is_empty() {
                format!(
                    "{}:{}",
                    item.slot.as_deref().unwrap_or(""),
                    item.resolved_label()
                )
            } else {
                item.id.clone()
            };
            if seen.insert(key) {
                out.push(item.clone());
            }
        }
        out
    }
}

/// Bot run record returned by `GET /api/bots/:id/runs` and `POST /api/bots/:id/runs`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotRunSummary {
    pub run_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bot_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub prompt: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub status_code: Option<String>,
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub created_at: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: i64,
}

/// Optional linked work card attached to a persistent multi-turn bot chat message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotChatWorkRef {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default, alias = "sessionId")]
    pub task_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub status_code: Option<String>,
    #[serde(default)]
    pub read_source: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BotMessagePhase {
    Pending,
    Pass1,
    Pass2,
    Done,
    Failed,
    #[default]
    Unknown,
}

impl BotMessagePhase {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pending" => Self::Pending,
            "pass1" => Self::Pass1,
            "pass2" => Self::Pass2,
            "done" => Self::Done,
            "failed" => Self::Failed,
            _ => Self::Unknown,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Pass1 => "pass1",
            Self::Pass2 => "pass2",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }

    pub const fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }
}

impl<'de> Deserialize<'de> for BotMessagePhase {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = Option::<Value>::deserialize(deserializer)?;
        Ok(raw
            .as_ref()
            .and_then(Value::as_str)
            .map(Self::parse)
            .unwrap_or(Self::Unknown))
    }
}

pub fn is_final_phase(phase: BotMessagePhase, _is_final: Option<bool>) -> bool {
    phase.is_final()
}

/// Persistent multi-turn bot chat message from Stage 1 `GET/POST /api/bots/:id/messages`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotChatMessage {
    #[serde(default, alias = "id", deserialize_with = "null_as_default")]
    pub message_id: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub bot_id: Option<String>,
    #[serde(default)]
    pub seq: Option<u64>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub role: String,
    #[serde(default, alias = "text", deserialize_with = "null_as_default")]
    pub content: String,
    #[serde(default)]
    pub client_message_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub status_code: Option<String>,
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default)]
    pub linked_run_id: Option<String>,
    #[serde(default, alias = "linkedApprovalId")]
    pub approval_id: Option<String>,
    #[serde(default)]
    pub linked_project_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub work_refs: Vec<BotChatWorkRef>,
    #[serde(default, alias = "toolEvents", deserialize_with = "null_as_default")]
    pub tool_calls: Vec<Value>,
    #[serde(default)]
    pub created_at: Option<Value>,
    #[serde(
        default,
        deserialize_with = "crate::rooms::deserialize_opt_cursor_string"
    )]
    pub page_seq: Option<String>,
    #[serde(default)]
    pub content_revision: Option<u64>,
    #[serde(default)]
    pub phase: BotMessagePhase,
    #[serde(default, rename = "isFinal")]
    pub is_final: Option<bool>,
    #[serde(default, alias = "blobRef")]
    pub tool_output_blob_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub truncated: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BotMessagesPageWire {
    #[serde(default)]
    conversation_id: Option<String>,
    #[serde(default)]
    messages: Option<Vec<BotChatMessage>>,
    #[serde(default)]
    items: Option<Vec<BotChatMessage>>,
    #[serde(default)]
    has_more: Option<bool>,
    #[serde(default)]
    has_more_before: Option<bool>,
    #[serde(
        default,
        deserialize_with = "crate::rooms::deserialize_opt_cursor_string"
    )]
    next_before_seq: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::rooms::deserialize_opt_cursor_string"
    )]
    oldest_seq: Option<String>,
}

/// Paginated response from `GET /api/bots/:id/messages`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "BotMessagesPageWire")]
pub struct BotMessagesPage {
    #[serde(default)]
    pub conversation_id: Option<String>,
    pub messages: Vec<BotChatMessage>,
    pub has_more: bool,
    pub next_before_seq: Option<String>,
}

impl From<BotMessagesPageWire> for BotMessagesPage {
    fn from(wire: BotMessagesPageWire) -> Self {
        let conversation_id = wire
            .conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let messages = match (wire.messages, wire.items) {
            (Some(msgs), Some(items)) => {
                if !msgs.is_empty() || items.is_empty() {
                    msgs
                } else {
                    items
                }
            }
            (Some(msgs), None) => msgs,
            (None, Some(items)) => items,
            (None, None) => Vec::new(),
        };
        Self {
            conversation_id,
            messages,
            has_more: wire.has_more.or(wire.has_more_before).unwrap_or(false),
            next_before_seq: wire.next_before_seq.or(wire.oldest_seq),
        }
    }
}

/// Full tool output payload returned by `GET /api/bots/tool-output/:blobId`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOutputBlobResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub blob_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub content: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub byte_len: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub truncated: bool,
}

fn bot_message_order_key(msg: &BotChatMessage) -> Option<(u128, u64)> {
    if let Some(ps) = msg
        .page_seq
        .as_deref()
        .and_then(|s| s.trim().parse::<u128>().ok())
    {
        return Some((ps, msg.seq.unwrap_or(0)));
    }
    msg.seq.map(|s| (u128::from(s), s))
}

/// Returns `true` when `incoming` is at least as fresh as `existing` according to `contentRevision`.
/// Prevents stale older GET responses from overwriting newer streamed revisions.
pub fn should_replace_bot_message(existing: &BotChatMessage, incoming: &BotChatMessage) -> bool {
    let old_rev = existing.content_revision.unwrap_or(0);
    let new_rev = incoming.content_revision.unwrap_or(0);
    if new_rev != old_rev {
        return new_rev > old_rev;
    }
    if is_final_phase(existing.phase, existing.is_final)
        && !is_final_phase(incoming.phase, incoming.is_final)
    {
        return false;
    }
    true
}

/// Merges a 1:1 bot chat page into existing messages while guarding against stale `contentRevision` overwrites.
/// Returns `(merged_messages, prepended_count)` for scroll-anchor-preserving `ListState::splice`.
pub fn merge_bot_chat_messages_preserving_revision(
    existing: &[BotChatMessage],
    incoming: &[BotChatMessage],
    incoming_is_older_page: bool,
) -> (Vec<BotChatMessage>, usize) {
    let first_existing_key = existing.iter().filter_map(bot_message_order_key).min();
    let mut existing_ids: std::collections::HashSet<String> =
        std::collections::HashSet::with_capacity(existing.len());
    let mut merged: Vec<BotChatMessage> = Vec::with_capacity(existing.len() + incoming.len());
    let mut index_by_id: std::collections::HashMap<String, usize> =
        std::collections::HashMap::with_capacity(existing.len() + incoming.len());

    let mut prepended_prefix: Vec<BotChatMessage> = Vec::new();
    let mut trailing_suffix: Vec<BotChatMessage> = Vec::new();

    for msg in existing {
        existing_ids.insert(msg.message_id.clone());
        let ix = merged.len();
        index_by_id.insert(msg.message_id.clone(), ix);
        merged.push(msg.clone());
    }

    let mut prepended_count = 0usize;
    let mut seen_new_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    for msg in incoming {
        if let Some(&ix) = index_by_id.get(&msg.message_id) {
            if should_replace_bot_message(&merged[ix], msg) {
                let mut next = msg.clone();
                if next.page_seq.is_none() {
                    next.page_seq = merged[ix].page_seq.clone();
                }
                if next.tool_output_blob_id.is_none() {
                    next.tool_output_blob_id = merged[ix].tool_output_blob_id.clone();
                }
                next.truncated = next.truncated || merged[ix].truncated;
                merged[ix] = next;
            } else {
                if merged[ix].page_seq.is_none() && msg.page_seq.is_some() {
                    merged[ix].page_seq = msg.page_seq.clone();
                }
                if merged[ix].tool_output_blob_id.is_none() && msg.tool_output_blob_id.is_some() {
                    merged[ix].tool_output_blob_id = msg.tool_output_blob_id.clone();
                }
                merged[ix].truncated = merged[ix].truncated || msg.truncated;
            }
            continue;
        }
        if !seen_new_ids.insert(msg.message_id.clone()) {
            continue;
        }
        let is_before_existing = match (bot_message_order_key(msg), first_existing_key) {
            (Some(in_key), Some(first_key)) => in_key < first_key,
            _ => incoming_is_older_page && !existing.is_empty(),
        };
        if is_before_existing {
            prepended_count += 1;
            prepended_prefix.push(msg.clone());
        } else {
            trailing_suffix.push(msg.clone());
        }
    }

    let mut combined =
        Vec::with_capacity(prepended_prefix.len() + merged.len() + trailing_suffix.len());
    combined.extend(prepended_prefix);
    combined.extend(merged);
    combined.extend(trailing_suffix);

    let all_have_order_key = combined.iter().all(|m| bot_message_order_key(m).is_some());
    if all_have_order_key {
        combined.sort_by(|a, b| {
            bot_message_order_key(a)
                .cmp(&bot_message_order_key(b))
                .then_with(|| a.message_id.cmp(&b.message_id))
        });
    }

    (combined, prepended_count)
}

/// Request payload for `POST /api/bots/:id/messages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotChatSendRequest {
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep_drill: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<MessageAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_ref: Option<crate::parity::ProjectMaterialRef>,
}

/// Response payload for `POST /api/bots/:id/messages`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotChatSendResponse {
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub duplicate: Option<bool>,
    #[serde(default)]
    pub deduplicated: Option<bool>,
    #[serde(default)]
    pub user_message: Option<BotChatMessage>,
    #[serde(default)]
    pub assistant_message: Option<BotChatMessage>,
    #[serde(default)]
    pub status_code: Option<String>,
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default)]
    pub pending_approval: Option<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub pending_approvals: Vec<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub tool_events: Vec<Value>,
    #[serde(default)]
    pub message: Option<BotChatMessage>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub messages: Vec<BotChatMessage>,
    #[serde(default)]
    pub run: Option<BotRunSummary>,
}

/// Request payload for `POST /api/bots/:id/approvals/:approvalId/execute`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotApprovalExecuteRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_payload_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_policy_epoch: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotDelegateAfRequest {
    pub task: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
}

impl BotDelegateAfRequest {
    pub fn normalized(&self) -> Result<Self, DeskError> {
        let task = self.task.trim();
        if task.is_empty() {
            return Err(DeskError::InvalidConfig(
                "task must not be empty".to_string(),
            ));
        }
        let project_id = self.project_id.trim();
        if project_id.is_empty() {
            return Err(DeskError::InvalidConfig(
                "project_id must not be empty".to_string(),
            ));
        }
        Ok(Self {
            task: task.to_string(),
            project_id: project_id.to_string(),
            composition: self
                .composition
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            conversation_id: self
                .conversation_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomDelegateAfRequest {
    pub task: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
}

impl RoomDelegateAfRequest {
    pub fn normalized(&self) -> Result<Self, DeskError> {
        let task = self.task.trim();
        if task.is_empty() {
            return Err(DeskError::InvalidConfig(
                "task must not be empty".to_string(),
            ));
        }
        let project_id = self.project_id.trim();
        if project_id.is_empty() {
            return Err(DeskError::InvalidConfig(
                "project_id must not be empty".to_string(),
            ));
        }
        Ok(Self {
            task: task.to_string(),
            project_id: project_id.to_string(),
            composition: self
                .composition
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            bot_id: self
                .bot_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DelegateAfResponse {
    pub delegated: bool,
    #[serde(default)]
    pub af_run_id: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DelegateAfOutcome {
    Delegated {
        af_run_id: Option<String>,
        branch: String,
    },
    NotDelegated {
        reason: String,
    },
    Refused {
        status: u16,
        code: Option<String>,
        message: String,
    },
}

fn parse_delegate_af_error_body(status: u16, bytes: &[u8]) -> (Option<String>, String) {
    let parsed = serde_json::from_slice::<Value>(bytes).ok();
    let code = parsed
        .as_ref()
        .and_then(|v| v.pointer("/error/code").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let message = parsed
        .as_ref()
        .and_then(|v| v.pointer("/error/message").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            let raw = String::from_utf8_lossy(bytes).trim().to_string();
            if raw.is_empty() {
                format!("HTTP {status}")
            } else {
                raw
            }
        });
    (code, message)
}

fn map_delegate_transport_err(err: reqwest::Error) -> DeskError {
    if err.is_timeout() {
        DeskError::Transport(format!("request timed out: {err}"))
    } else {
        DeskError::Transport(err.to_string())
    }
}

fn decode_delegate_af_response(status: u16, bytes: &[u8]) -> Result<DelegateAfOutcome, DeskError> {
    if (200..300).contains(&status) {
        let done: DelegateAfResponse = serde_json::from_slice(bytes)?;
        return Ok(if done.delegated {
            DelegateAfOutcome::Delegated {
                af_run_id: done
                    .af_run_id
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                branch: done.branch.unwrap_or_default(),
            }
        } else {
            DelegateAfOutcome::NotDelegated {
                reason: done.reason.unwrap_or_default(),
            }
        });
    }
    let (code, message) = parse_delegate_af_error_body(status, bytes);
    Ok(DelegateAfOutcome::Refused {
        status,
        code,
        message,
    })
}

/// Request payload for `POST /api/bots/:id/runs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotRunRequest {
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dry_run: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// Partial update payload for `PATCH /api/bots/:id`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotPatchRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions_md: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soul_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy_level: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_tier: Option<u8>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub binding_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<BotCapabilityInput>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_seed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_host_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub agent_harness: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub model: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub account_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_config: Option<BotSubagentConfig>,
}

impl BotPatchRequest {
    /// Returns true when no update fields are set.
    pub fn is_empty(&self) -> bool {
        self.display_name.is_none()
            && self.role.is_none()
            && self.instructions_md.is_none()
            && self.execution_mode.is_none()
            && self.soul_sha256.is_none()
            && self.autonomy_level.is_none()
            && self.approval_mode.is_none()
            && self.write_mode.is_none()
            && self.exec_tier.is_none()
            && self.binding_id.is_none()
            && self.state.is_none()
            && self.capabilities.is_none()
            && self.avatar_seed.is_none()
            && self.exec_host_id.is_none()
            && self.agent_harness.is_none()
            && self.model.is_none()
            && self.account_id.is_none()
            && self.subagent_config.is_none()
    }
}

/// Structured action target descriptor inside a [`BotApprovalCard`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotApprovalDescriptor {
    #[serde(default, deserialize_with = "null_as_default")]
    pub tool: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub action_class: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub target: String,
    #[serde(default)]
    pub amount_label: Option<String>,
    #[serde(default)]
    pub recipient_count: Option<u64>,
    #[serde(default)]
    pub artifact_filename: Option<String>,
    #[serde(default)]
    pub wall_kind: Option<String>,
}

/// Action button specification attached to a [`BotApprovalCard`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotApprovalAction {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub action: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub label: String,
    #[serde(default)]
    pub variant: Option<String>,
}

/// Pending Needs-You card returned in `cards` by `GET /api/bots/approvals`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotApprovalCard {
    pub card_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub approval_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bot_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bot_name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub run_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub action_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub descriptor: BotApprovalDescriptor,
    #[serde(default)]
    pub bot_explanation: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub payload_sha256: String,
    #[serde(default)]
    pub summary: Option<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub policy_epoch: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub expires_at: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub actions: Vec<BotApprovalAction>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub source: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub is_af_item: bool,
    #[serde(default)]
    pub af_workflow_href: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub question_options: Vec<String>,
    #[serde(default)]
    pub send_preview: Option<crate::connectors::OutboundSendPreview>,
    #[serde(default)]
    pub skill_script: Option<BotSkillScriptInfo>,
}

impl BotApprovalCard {
    pub fn is_skill_script(&self) -> bool {
        self.skill_script.is_some() || self.action_id.starts_with("skill_script:")
    }
}

impl BotApprovalCard {
    pub fn is_stopped_run(&self) -> bool {
        self.source == "needs_you_run" && self.descriptor.action_class == "resume_run"
    }
}

#[derive(Deserialize)]
struct BotsListEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    bots: Vec<BotSummary>,
}

#[derive(Deserialize)]
struct BotRunsEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    runs: Vec<BotRunSummary>,
}

#[derive(Deserialize)]
struct BotRunSingleEnvelope {
    run: Option<BotRunSummary>,
}

#[derive(Deserialize)]
struct BotSingleEnvelope {
    bot: Option<BotSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkBoardBucket {
    NeedsYou,
    InProgress,
    Planned,
    Closed,
    Automations,
}

impl WorkBoardBucket {
    pub const ALL: [Self; 5] = [
        Self::NeedsYou,
        Self::InProgress,
        Self::Planned,
        Self::Closed,
        Self::Automations,
    ];

    pub fn as_wire(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs_you",
            Self::InProgress => "in_progress",
            Self::Planned => "planned",
            Self::Closed => "closed",
            Self::Automations => "automations",
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::NeedsYou => "확인 필요",
            Self::InProgress => "진행 중",
            Self::Planned => "예정",
            Self::Closed => "완료",
            Self::Automations => "자동",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkBoardQuery {
    pub bot_id: Option<String>,
    pub bucket: Option<WorkBoardBucket>,
    pub search: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkBoardStopReason {
    #[serde(rename_all = "camelCase")]
    ProviderBackoff {
        #[serde(default)]
        retry_at: Option<u64>,
        #[serde(default)]
        auto_resume_eligible: bool,
    },
    #[serde(rename_all = "camelCase")]
    BudgetHalt {
        message_ko: String,
    },
    HumanHold {
        mode: String,
    },
    #[serde(rename_all = "camelCase")]
    Estop {
        estop_epoch: u64,
    },
    CapabilityUnavailable {
        capability: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "truth", rename_all = "snake_case")]
pub enum WorkBoardRow {
    #[serde(rename_all = "camelCase")]
    Af {
        row_id: String,
        bucket: WorkBoardBucket,
        #[serde(default)]
        bot_id: Option<String>,
        #[serde(default)]
        delegation_id: Option<String>,
        project_id: String,
        #[serde(default)]
        af_run_id: Option<String>,
        card_key: String,
        card_state: String,
        title: String,
        #[serde(default)]
        unread: bool,
        updated_at: u64,
        #[serde(default)]
        stop_reason: Option<WorkBoardStopReason>,
    },
    #[serde(rename_all = "camelCase")]
    Bot {
        row_id: String,
        bucket: WorkBoardBucket,
        bot_id: String,
        run_id: String,
        bot_run_state: String,
        #[serde(default)]
        deliverable_sealed: bool,
        title: String,
        #[serde(default)]
        unread: bool,
        updated_at: u64,
        #[serde(default)]
        stop_reason: Option<WorkBoardStopReason>,
    },
}

impl WorkBoardRow {
    pub fn row_id(&self) -> &str {
        match self {
            Self::Af { row_id, .. } | Self::Bot { row_id, .. } => row_id,
        }
    }

    pub fn bucket(&self) -> WorkBoardBucket {
        match self {
            Self::Af { bucket, .. } | Self::Bot { bucket, .. } => *bucket,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Af { title, .. } | Self::Bot { title, .. } => title,
        }
    }

    pub fn state_code(&self) -> &str {
        match self {
            Self::Af { card_state, .. } => card_state,
            Self::Bot { bot_run_state, .. } => bot_run_state,
        }
    }

    pub fn stop_reason(&self) -> Option<&WorkBoardStopReason> {
        match self {
            Self::Af { stop_reason, .. } | Self::Bot { stop_reason, .. } => stop_reason.as_ref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkBoardBotSummary {
    pub bot_id: String,
    pub display_name: String,
    pub working_count: u64,
    pub needs_you_count: u64,
    #[serde(default)]
    pub active_ring: bool,
    #[serde(default)]
    pub estopped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkBoardSnapshot {
    pub kind: String,
    pub epoch: u64,
    pub seq: u64,
    pub as_of: u64,
    pub working_count: u64,
    pub needs_you_count: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bots: Vec<WorkBoardBotSummary>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub rows: Vec<WorkBoardRow>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct BotApprovalsEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    cards: Vec<BotApprovalCard>,
}

#[derive(Deserialize)]
struct BotMessagesEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    messages: Vec<BotChatMessage>,
}

#[derive(Serialize)]
struct EstopToggleBody {
    active: bool,
}

/// Request payload for `POST /api/bots` to create a new workspace bot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBotRequest {
    pub slug: String,
    pub display_name: String,
    pub kind: String,
    pub role: String,
    pub autonomy_level: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions_md: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_template_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exec_host_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<BotCapabilityInput>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_seed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_config: Option<BotSubagentConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotExecHostOption {
    pub host_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub selectable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotCreateImportCandidate {
    pub source_id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub detected: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotCreateOptionsResponse {
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub autonomy_levels: Vec<u8>,
    #[serde(default)]
    pub hosts: Vec<BotExecHostOption>,
    #[serde(default)]
    pub import_candidates: Vec<BotCreateImportCandidate>,
}

impl DeskClient {
    /// Calls `GET /api/bots/status` to read E-Stop, run driver, and bridge status.
    pub async fn get_bots_status(&self) -> Result<BotsStatus, DeskError> {
        let url = self.config().http_url("api/bots/status")?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    pub async fn get_bot_create_options(&self) -> Result<BotCreateOptionsResponse, DeskError> {
        let url = self.config().http_url("api/bots/create-options")?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `GET /api/bots` to list non-archived bots in the workspace.
    pub async fn list_bots(&self) -> Result<Vec<BotSummary>, DeskError> {
        let url = self.config().http_url("api/bots")?;
        let envelope: BotsListEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.bots)
    }

    /// Calls `POST /api/bots` to create a new bot and return its summary record.
    pub async fn create_bot(&self, req: &CreateBotRequest) -> Result<BotSummary, DeskError> {
        if req.slug.trim().is_empty()
            || req.display_name.trim().is_empty()
            || req.role.trim().is_empty()
        {
            return Err(DeskError::InvalidConfig(
                "bot slug, display_name, and role must not be empty".to_string(),
            ));
        }
        let url = self.config().http_url("api/bots")?;
        let envelope: BotSingleEnvelope = self.bots_send_json(Method::POST, url, Some(req)).await?;
        envelope
            .bot
            .ok_or_else(|| DeskError::Protocol("bot record missing from response".to_string()))
    }

    /// Calls `GET /api/bots/:id` to load detailed bot metadata, guards, routines, and usage.
    pub async fn get_bot_detail(&self, bot_id: &str) -> Result<BotDetail, DeskError> {
        let url = self.bot_scoped_url(bot_id, None)?;
        let mut detail: BotDetail = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        detail.routines = detail
            .routines
            .into_iter()
            .map(BotRoutineSummary::resolve_meta_fields)
            .collect();
        Ok(detail)
    }

    /// Calls `GET /api/bots/:id/skills` to list pinned skills for a bot.
    pub async fn list_bot_skills(&self, bot_id: &str) -> Result<Vec<BotSkillItem>, DeskError> {
        let url = self.bot_scoped_url(bot_id, Some("skills"))?;
        let envelope: BotSkillsEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.skills)
    }

    /// Calls `POST /api/bots/:id/skills/import` to import and pin a skill ZIP bundle (`Bot G-4`).
    pub async fn import_bot_skill_zip(
        &self,
        bot_id: &str,
        req: &ImportBotSkillZipRequest,
    ) -> Result<ImportBotSkillZipResponse, DeskError> {
        if req.zip_base64.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "zip_base64 must not be empty".to_string(),
            ));
        }
        let url = self.bot_scoped_url(bot_id, Some("skills/import"))?;
        self.bots_send_json(Method::POST, url, Some(req)).await
    }

    /// Calls `DELETE /api/bots/:id/skills/:skillId` to unpin a skill from a bot (`Bot G-4`).
    pub async fn unpin_bot_skill(
        &self,
        bot_id: &str,
        skill_id: &str,
    ) -> Result<UnpinBotSkillResponse, DeskError> {
        let trimmed = skill_id.trim();
        if trimmed.is_empty() {
            return Err(DeskError::InvalidConfig(
                "skill_id must not be empty".to_string(),
            ));
        }
        let encoded_skill = percent_encode_path_segment(trimmed);
        let tail = format!("skills/{encoded_skill}");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        self.bots_send_json(Method::DELETE, url, Option::<&()>::None)
            .await
    }

    pub async fn install_bot_skill_release(
        &self,
        bot_id: &str,
        req: &InstallBotSkillReleaseRequest,
    ) -> Result<InstallBotSkillReleaseResponse, DeskError> {
        let normalized = req.normalized();
        if let Err(reason) = normalized.validate() {
            return Err(DeskError::InvalidConfig(reason.to_string()));
        }
        let url = self.bot_scoped_url(bot_id, Some("skills/install-release"))?;
        self.bots_send_json(Method::POST, url, Some(&normalized))
            .await
    }

    /// Calls `PUT /api/bots/:id/tone` to upload or replace a bot tone file (`Bot G-1`).
    pub async fn upload_bot_tone(
        &self,
        bot_id: &str,
        req: &UploadBotToneRequest,
    ) -> Result<UploadBotToneResult, DeskError> {
        if req.file_name.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "file_name must not be empty".to_string(),
            ));
        }
        let url = self.bot_scoped_url(bot_id, Some("tone"))?;
        self.bots_send_json(Method::PUT, url, Some(req)).await
    }

    /// Calls `DELETE /api/bots/:id/tone` to remove a bot tone file (`Bot G-1`).
    pub async fn remove_bot_tone(&self, bot_id: &str) -> Result<RemoveBotToneResponse, DeskError> {
        let url = self.bot_scoped_url(bot_id, Some("tone"))?;
        self.bots_send_json(Method::DELETE, url, Option::<&()>::None)
            .await
    }

    pub async fn delegate_bot_af(
        &self,
        bot_id: &str,
        req: &BotDelegateAfRequest,
    ) -> Result<DelegateAfOutcome, DeskError> {
        self.delegate_bot_af_with_timeout(bot_id, req, crate::af_ops::AF_START_RUN_TIMEOUT)
            .await
    }

    pub async fn delegate_bot_af_with_timeout(
        &self,
        bot_id: &str,
        req: &BotDelegateAfRequest,
        timeout: std::time::Duration,
    ) -> Result<DelegateAfOutcome, DeskError> {
        let normalized = req.normalized()?;
        let url = self.bot_scoped_url(bot_id, Some("delegate-af"))?;
        let response = self
            .authorized_request(Method::POST, url)?
            .timeout(timeout)
            .json(&normalized)
            .send()
            .await
            .map_err(map_delegate_transport_err)?;
        let status = response.status().as_u16();
        let bytes = response.bytes().await.map_err(map_delegate_transport_err)?;
        decode_delegate_af_response(status, &bytes)
    }

    pub async fn delegate_room_af(
        &self,
        room_id: &str,
        req: &RoomDelegateAfRequest,
    ) -> Result<DelegateAfOutcome, DeskError> {
        self.delegate_room_af_with_timeout(room_id, req, crate::af_ops::AF_START_RUN_TIMEOUT)
            .await
    }

    pub async fn delegate_room_af_with_timeout(
        &self,
        room_id: &str,
        req: &RoomDelegateAfRequest,
        timeout: std::time::Duration,
    ) -> Result<DelegateAfOutcome, DeskError> {
        let normalized = req.normalized()?;
        let url = self.build_room_url("api/rooms", Some(room_id), &["delegate-af"])?;
        let response = self
            .authorized_request(Method::POST, url)?
            .timeout(timeout)
            .json(&normalized)
            .send()
            .await
            .map_err(map_delegate_transport_err)?;
        let status = response.status().as_u16();
        let bytes = response.bytes().await.map_err(map_delegate_transport_err)?;
        decode_delegate_af_response(status, &bytes)
    }

    pub async fn list_bot_routines(
        &self,
        bot_id: &str,
    ) -> Result<Vec<BotRoutineSummary>, DeskError> {
        #[derive(Deserialize)]
        struct Envelope {
            #[serde(default)]
            routines: Vec<BotRoutineSummary>,
        }
        let url = self.bot_scoped_url(bot_id, Some("routines"))?;
        let envelope: Envelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope
            .routines
            .into_iter()
            .map(BotRoutineSummary::resolve_meta_fields)
            .collect())
    }

    /// Calls `GET /api/bots/:id/integrations` to fetch OAuth connectors and header/key MCP servers.
    pub async fn get_bot_integrations(
        &self,
        bot_id: &str,
    ) -> Result<BotIntegrationsResponse, DeskError> {
        let url = self.bot_scoped_url(bot_id, Some("integrations"))?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `GET /api/bots/:id/runs` to list recent runs for a bot.
    pub async fn list_bot_runs(&self, bot_id: &str) -> Result<Vec<BotRunSummary>, DeskError> {
        let url = self.bot_scoped_url(bot_id, Some("runs"))?;
        let envelope: BotRunsEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.runs)
    }

    /// Calls `POST /api/bots/:id/runs` to start a new bot run for the given prompt.
    pub async fn create_bot_run(
        &self,
        bot_id: &str,
        prompt: &str,
        project_id: Option<&str>,
    ) -> Result<BotRunSummary, DeskError> {
        let trimmed_prompt = prompt.trim();
        if trimmed_prompt.is_empty() {
            return Err(DeskError::InvalidConfig(
                "prompt must not be empty".to_string(),
            ));
        }
        let url = self.bot_scoped_url(bot_id, Some("runs"))?;
        let body = BotRunRequest {
            prompt: trimmed_prompt.to_string(),
            project_id: project_id
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            skill_name: None,
            dry_run: None,
            timeout_ms: None,
        };
        let envelope: BotRunSingleEnvelope =
            self.bots_send_json(Method::POST, url, Some(&body)).await?;
        envelope
            .run
            .ok_or_else(|| DeskError::Protocol("bot run record missing from response".to_string()))
    }

    /// Calls `PATCH /api/bots/:id` to update bot state, autonomy level, or metadata.
    pub async fn patch_bot(
        &self,
        bot_id: &str,
        patch: &BotPatchRequest,
    ) -> Result<BotSummary, DeskError> {
        if patch.is_empty() {
            return Err(DeskError::InvalidConfig(
                "bot patch must specify at least one field".to_string(),
            ));
        }
        let url = self.bot_scoped_url(bot_id, None)?;
        let envelope: BotSingleEnvelope =
            self.bots_send_json(Method::PATCH, url, Some(patch)).await?;
        envelope
            .bot
            .ok_or_else(|| DeskError::Protocol("bot record missing from response".to_string()))
    }

    /// Calls `DELETE /api/bots/:id` to archive and remove a bot from the active roster.
    pub async fn delete_bot(&self, bot_id: &str) -> Result<bool, DeskError> {
        let url = self.bot_scoped_url(bot_id, None)?;
        let envelope: BotRoutineDeleteEnvelope = self
            .bots_send_json(Method::DELETE, url, Option::<&()>::None)
            .await?;
        Ok(envelope.ok)
    }

    /// Calls `POST /api/bots/estop` to engage or release the workspace E-Stop.
    pub async fn set_bots_estop(&self, active: bool) -> Result<BotsStatus, DeskError> {
        let url = self.config().http_url("api/bots/estop")?;
        let body = EstopToggleBody { active };
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Calls `GET /api/bots/approvals` to list pending Needs-You approval cards.
    pub async fn list_bot_approvals(&self) -> Result<Vec<BotApprovalCard>, DeskError> {
        let url = self.config().http_url("api/bots/approvals")?;
        let envelope: BotApprovalsEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.cards)
    }

    pub async fn get_work_board_snapshot(
        &self,
        query: &WorkBoardQuery,
    ) -> Result<WorkBoardSnapshot, DeskError> {
        let mut url = self.config().http_url("api/bots/board")?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("view", "snapshot");
            if let Some(bot_id) = query
                .bot_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                pairs.append_pair("botId", bot_id);
            }
            if let Some(bucket) = query.bucket {
                pairs.append_pair("bucket", bucket.as_wire());
            }
            if let Some(search) = query
                .search
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                pairs.append_pair("search", search);
            }
            if let Some(cursor) = query
                .cursor
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                pairs.append_pair("cursor", cursor);
            }
            if let Some(limit) = query.limit {
                pairs.append_pair("limit", &limit.clamp(1, 200).to_string());
            }
        }
        let snapshot: WorkBoardSnapshot = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        if snapshot.kind != "snapshot" {
            return Err(DeskError::Protocol(format!(
                "expected work board kind='snapshot', got '{}'",
                snapshot.kind
            )));
        }
        Ok(snapshot)
    }

    /// Calls `GET /api/bots/:id/messages` to fetch persistent multi-turn chat messages.
    pub async fn list_bot_messages(&self, bot_id: &str) -> Result<Vec<BotChatMessage>, DeskError> {
        let url = self.bot_scoped_url(bot_id, Some("messages"))?;
        let envelope: BotMessagesEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.messages)
    }

    /// Calls `GET /api/bots/:id/messages?limit=&beforeSeq=&conversationId=` for cursor-paged history.
    pub async fn list_bot_messages_page(
        &self,
        bot_id: &str,
        conversation_id: Option<&str>,
        before_seq: Option<&str>,
        limit: usize,
    ) -> Result<BotMessagesPage, DeskError> {
        let clamped_limit = if limit == 0 { 40 } else { limit.clamp(1, 100) };
        let validated_cursor = match before_seq.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(crate::rooms::validate_decimal_cursor(raw)?),
            None => None,
        };
        let mut url = self.bot_scoped_url(bot_id, Some("messages"))?;
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("limit", &clamped_limit.to_string());
            if let Some(cursor) = validated_cursor.as_deref() {
                pairs.append_pair("beforeSeq", cursor);
            }
            if let Some(conv_id) = conversation_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("conversationId", conv_id);
            }
        }
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `GET /api/bots/tool-output/:blobId` to load a truncated tool output blob on demand.
    pub async fn get_tool_output_blob(
        &self,
        blob_id: &str,
    ) -> Result<ToolOutputBlobResponse, DeskError> {
        let trimmed = blob_id.trim();
        if trimmed.is_empty()
            || trimmed == "."
            || trimmed == ".."
            || trimmed.contains('/')
            || trimmed.contains('\\')
        {
            return Err(DeskError::InvalidConfig(
                "blob_id must be a non-empty single path segment".to_string(),
            ));
        }
        let encoded = percent_encode_path_segment(trimmed);
        let url = self
            .config()
            .http_url(&format!("api/bots/tool-output/{encoded}"))?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `POST /api/bots/:id/messages` to send a persistent multi-turn chat message.
    pub async fn send_bot_message(
        &self,
        bot_id: &str,
        content: &str,
        client_message_id: Option<&str>,
    ) -> Result<BotChatSendResponse, DeskError> {
        self.send_bot_message_with_options(bot_id, content, client_message_id, None)
            .await
    }

    /// Calls `POST /api/bots/:id/messages` with optional per-turn `deepDrill` override.
    pub async fn send_bot_message_with_options(
        &self,
        bot_id: &str,
        content: &str,
        client_message_id: Option<&str>,
        deep_drill: Option<bool>,
    ) -> Result<BotChatSendResponse, DeskError> {
        self.send_bot_message_with_attachments(
            bot_id,
            content,
            None,
            client_message_id,
            deep_drill,
            &[],
        )
        .await
    }

    pub async fn send_bot_message_with_attachments(
        &self,
        bot_id: &str,
        content: &str,
        conversation_id: Option<&str>,
        client_message_id: Option<&str>,
        deep_drill: Option<bool>,
        attachments: &[MessageAttachment],
    ) -> Result<BotChatSendResponse, DeskError> {
        let trimmed = content.trim();
        let body = BotChatSendRequest {
            content: trimmed.to_string(),
            prompt: (!trimmed.is_empty()).then(|| trimmed.to_string()),
            text: None,
            conversation_id: conversation_id
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
            client_message_id: client_message_id
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
            deep_drill,
            attachments: attachments.to_vec(),
            material_ref: None,
        };
        self.send_bot_message_request(bot_id, &body).await
    }

    pub async fn send_bot_message_request(
        &self,
        bot_id: &str,
        body: &BotChatSendRequest,
    ) -> Result<BotChatSendResponse, DeskError> {
        if body.content.trim().is_empty() && body.attachments.is_empty() {
            return Err(DeskError::InvalidConfig(
                "message content or attachments must not be empty".to_string(),
            ));
        }
        let url = self.bot_scoped_url(bot_id, Some("messages"))?;
        self.bots_send_json(Method::POST, url, Some(body)).await
    }

    pub async fn stop_bot_conversation(
        &self,
        bot_id: &str,
        conversation_id: &str,
    ) -> Result<Value, DeskError> {
        let trimmed_conv = conversation_id.trim();
        if trimmed_conv.is_empty() || trimmed_conv == "." || trimmed_conv == ".." {
            return Err(DeskError::InvalidConfig(
                "conversation_id must not be empty or relative".to_string(),
            ));
        }
        let encoded_conv = percent_encode_path_segment(trimmed_conv);
        let suffix = format!("conversations/{encoded_conv}/stop");
        let url = self.bot_scoped_url(bot_id, Some(&suffix))?;
        self.bots_send_json(Method::POST, url, Some(&serde_json::json!({})))
            .await
    }

    /// Calls `POST /api/bots/:id/approvals/:approvalId/execute` to consume and execute a parked approval.
    pub async fn execute_bot_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
        expected_payload_sha256: Option<&str>,
        expected_policy_epoch: Option<u64>,
    ) -> Result<Value, DeskError> {
        let trimmed_approval = approval_id.trim();
        if trimmed_approval.is_empty() || trimmed_approval == "." || trimmed_approval == ".." {
            return Err(DeskError::InvalidConfig(
                "approval_id must not be empty or relative".to_string(),
            ));
        }
        let encoded_approval = percent_encode_path_segment(trimmed_approval);
        let tail = format!("approvals/{encoded_approval}/execute");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let body = BotApprovalExecuteRequest {
            expected_payload_sha256: expected_payload_sha256
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
            expected_policy_epoch,
        };
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Lists curated built-in bot templates from `GET /api/bots/templates`.
    pub async fn list_bot_templates(
        &self,
        bot_id: Option<&str>,
    ) -> Result<BotTemplatesResponse, DeskError> {
        let mut url = self.config().http_url("api/bots/templates")?;
        if let Some(id) = bot_id.map(str::trim).filter(|id| !id.is_empty()) {
            url.query_pairs_mut().append_pair("botId", id);
        }
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    pub async fn list_bot_role_packs(
        &self,
        category: Option<&str>,
    ) -> Result<Vec<BotRolePack>, DeskError> {
        let mut url = self.config().http_url("api/bots/role-packs")?;
        if let Some(cat) = category
            .map(str::trim)
            .filter(|cat| !cat.is_empty() && *cat != "all")
        {
            url.query_pairs_mut().append_pair("category", cat);
        }
        let resp: BotTemplatesResponse = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(resp.effective_role_packs().to_vec())
    }

    /// Creates a safe `InstallIntentPreview` for a curated template via `POST /api/bots/templates/:templateId/preview`.
    pub async fn preview_bot_template(
        &self,
        template_id: &str,
        req: &BotTemplatePreviewRequest,
    ) -> Result<BotTemplatePreviewResponse, DeskError> {
        let trimmed = template_id.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            return Err(DeskError::InvalidConfig(
                "template_id must not be empty or relative".to_string(),
            ));
        }
        let encoded = percent_encode_path_segment(trimmed);
        let url = self
            .config()
            .http_url(&format!("api/bots/templates/{encoded}/preview"))?;
        self.bots_send_json(Method::POST, url, Some(req)).await
    }

    /// Previews a remote URL or commit-pinned GitHub link via `POST /api/bots/templates/link/preview`.
    pub async fn preview_link_import(
        &self,
        req: &BotLinkPreviewRequest,
    ) -> Result<BotImportPreviewResponse, DeskError> {
        let url = self.config().http_url("api/bots/templates/link/preview")?;
        self.bots_send_import_preview(url, req).await
    }

    /// Previews pasted YAML/Markdown or uploaded files/zip via `POST /api/bots/import/bundle/preview`.
    pub async fn preview_bundle_import(
        &self,
        req: &BotBundlePreviewRequest,
    ) -> Result<BotImportPreviewResponse, DeskError> {
        let url = self.config().http_url("api/bots/import/bundle/preview")?;
        self.bots_send_import_preview(url, req).await
    }

    /// Creates an owner install approval via `POST /api/bots/packs/install-approvals`.
    pub async fn create_pack_install_approval(
        &self,
        req: &CreateInstallApprovalRequest,
    ) -> Result<InstallApprovalCreateResponse, DeskError> {
        let url = self.config().http_url("api/bots/packs/install-approvals")?;
        self.bots_send_json(Method::POST, url, Some(req)).await
    }

    /// Approves a pending install approval via `POST /api/bots/packs/install-approvals/:approvalId/approve`.
    pub async fn approve_pack_install_approval(
        &self,
        approval_id: &str,
    ) -> Result<InstallApprovalApproveResponse, DeskError> {
        let trimmed = approval_id.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            return Err(DeskError::InvalidConfig(
                "approval_id must not be empty or relative".to_string(),
            ));
        }
        let encoded = percent_encode_path_segment(trimmed);
        let url = self.config().http_url(&format!(
            "api/bots/packs/install-approvals/{encoded}/approve"
        ))?;
        let empty = serde_json::Map::new();
        self.bots_send_json(Method::POST, url, Some(&empty)).await
    }

    /// Commits an approved install intent via `POST /api/bots/packs/commit`.
    pub async fn commit_pack_install(
        &self,
        req: &CommitPackInstallRequest,
    ) -> Result<CommitPackInstallResponse, DeskError> {
        let url = self.config().http_url("api/bots/packs/commit")?;
        self.bots_send_json(Method::POST, url, Some(req)).await
    }

    /// Runs 2-step `install-approvals -> approve -> commit` after verifying no blockers and forced safe defaults.
    pub async fn approve_and_commit_install(
        &self,
        preview: &InstallIntentPreview,
        files: Vec<ImportBundleFile>,
        policy_epoch: u64,
    ) -> Result<CommitPackInstallResponse, DeskError> {
        preview.validate_forced_t1()?;
        if files.is_empty() {
            return Err(DeskError::InvalidConfig(
                "install commit requires at least one verified file".to_string(),
            ));
        }
        let created = self
            .create_pack_install_approval(&CreateInstallApprovalRequest {
                intent_id: preview.intent_id.clone(),
                payload_sha256: preview.preview_sha256.clone(),
                policy_epoch: Some(policy_epoch),
            })
            .await?;
        let approved = self
            .approve_pack_install_approval(&created.approval.approval_id)
            .await?;
        if !approved.approved {
            return Err(DeskError::InvalidConfig(
                "install approval did not transition to approved".to_string(),
            ));
        }
        self.commit_pack_install(&CommitPackInstallRequest {
            intent_id: preview.intent_id.clone(),
            preview_sha256: preview.preview_sha256.clone(),
            approval_id: created.approval.approval_id,
            policy_epoch,
            files,
        })
        .await
    }

    async fn bots_send_import_preview<B: Serialize + ?Sized>(
        &self,
        url: Url,
        body: &B,
    ) -> Result<BotImportPreviewResponse, DeskError> {
        let response = self
            .authorized_request(Method::POST, url)?
            .json(body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        if response.status().as_u16() == 400 {
            let text = response
                .text()
                .await
                .map_err(|err| DeskError::Transport(err.to_string()))?;
            if let Ok(parsed) = serde_json::from_str::<BotImportPreviewResponse>(&text) {
                return Ok(parsed);
            }
            return Err(DeskError::Transport(format!(
                "import preview rejected (400): {text}"
            )));
        }
        decode_json_response(response).await
    }

    /// Fetches a masked bot browser screenshot PNG via `GET /api/bots/:id/browser/screenshots/:artifactId`.
    pub async fn get_bot_browser_screenshot(
        &self,
        bot_id: &str,
        artifact_id: &str,
    ) -> Result<Vec<u8>, DeskError> {
        let trimmed_artifact = artifact_id.trim();
        if trimmed_artifact.is_empty()
            || trimmed_artifact == "."
            || trimmed_artifact == ".."
            || trimmed_artifact.contains('/')
            || trimmed_artifact.contains('\\')
        {
            return Err(DeskError::InvalidConfig(
                "artifact_id must be a safe identifier".to_string(),
            ));
        }
        let encoded_artifact = percent_encode_path_segment(trimmed_artifact);
        let tail = format!("browser/screenshots/{encoded_artifact}");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let request = self.authorized_request(Method::GET, url)?;
        let response = request
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let status = response.status();
        if !status.is_success() {
            let message = response.text().await.unwrap_or_default();
            return Err(DeskError::HttpStatus {
                status: status.as_u16(),
                message,
            });
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        Ok(bytes.to_vec())
    }

    /// Resolves a CAPTCHA/human-wall pause via `POST /api/bots/:id/browser/wall/resolve`.
    pub async fn resolve_bot_browser_wall(
        &self,
        bot_id: &str,
        action: &str,
        run_id: Option<&str>,
    ) -> Result<BotBrowserWallResolveResponse, DeskError> {
        let url = self.bot_scoped_url(bot_id, Some("browser/wall/resolve"))?;
        let body = BotBrowserWallResolveRequest {
            action: action.trim().to_string(),
            run_id: run_id
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
        };
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Calls `POST /api/bots/:botId/routines` to create a bot schedule/routine.
    pub async fn create_bot_routine(
        &self,
        bot_id: &str,
        req: &CreateBotRoutineRequest,
    ) -> Result<BotRoutineSummary, DeskError> {
        if req.title.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "routine title must not be empty".to_string(),
            ));
        }
        let url = self.bot_scoped_url(bot_id, Some("routines"))?;
        let envelope: BotRoutineEnvelope =
            self.bots_send_json(Method::POST, url, Some(req)).await?;
        envelope
            .routine
            .ok_or_else(|| DeskError::Protocol("routine record missing from response".to_string()))
    }

    /// Calls `PATCH /api/bots/:botId/routines/:routineId` to edit or pause/resume a routine.
    pub async fn patch_bot_routine(
        &self,
        bot_id: &str,
        routine_id: &str,
        patch: &PatchBotRoutineRequest,
    ) -> Result<BotRoutineSummary, DeskError> {
        let trimmed_routine = routine_id.trim();
        if trimmed_routine.is_empty() || trimmed_routine == "." || trimmed_routine == ".." {
            return Err(DeskError::InvalidConfig(
                "routine_id must not be empty or relative".to_string(),
            ));
        }
        let encoded_routine = percent_encode_path_segment(trimmed_routine);
        let tail = format!("routines/{encoded_routine}");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let envelope: BotRoutineEnvelope =
            self.bots_send_json(Method::PATCH, url, Some(patch)).await?;
        envelope
            .routine
            .ok_or_else(|| DeskError::Protocol("routine record missing from response".to_string()))
    }

    /// Calls `DELETE /api/bots/:botId/routines/:routineId` to delete a bot routine.
    pub async fn delete_bot_routine(
        &self,
        bot_id: &str,
        routine_id: &str,
    ) -> Result<bool, DeskError> {
        let trimmed_routine = routine_id.trim();
        if trimmed_routine.is_empty() || trimmed_routine == "." || trimmed_routine == ".." {
            return Err(DeskError::InvalidConfig(
                "routine_id must not be empty or relative".to_string(),
            ));
        }
        let encoded_routine = percent_encode_path_segment(trimmed_routine);
        let tail = format!("routines/{encoded_routine}");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let envelope: BotRoutineDeleteEnvelope = self
            .bots_send_json(Method::DELETE, url, Option::<&()>::None)
            .await?;
        Ok(envelope.ok)
    }

    /// Calls `POST /api/bots/:botId/routines/:routineId/run` with safe dry-run mode enabled.
    pub async fn dry_run_bot_routine(
        &self,
        bot_id: &str,
        routine_id: &str,
    ) -> Result<Value, DeskError> {
        let trimmed_routine = routine_id.trim();
        if trimmed_routine.is_empty() || trimmed_routine == "." || trimmed_routine == ".." {
            return Err(DeskError::InvalidConfig(
                "routine_id must not be empty or relative".to_string(),
            ));
        }
        let encoded_routine = percent_encode_path_segment(trimmed_routine);
        let tail = format!("routines/{encoded_routine}/run");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let body = serde_json::json!({ "dryRun": true });
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    pub async fn dry_run_bot_routine_preview(
        &self,
        bot_id: &str,
        routine_id: &str,
    ) -> Result<BotRoutineDryRunResponse, DeskError> {
        let val = self.dry_run_bot_routine(bot_id, routine_id).await?;
        serde_json::from_value(val).map_err(DeskError::Decode)
    }

    /// Calls `POST /api/bots/:botId/routines/:routineId/run` to trigger an immediate live run.
    pub async fn run_bot_routine(
        &self,
        bot_id: &str,
        routine_id: &str,
    ) -> Result<Value, DeskError> {
        let trimmed_routine = routine_id.trim();
        if trimmed_routine.is_empty() || trimmed_routine == "." || trimmed_routine == ".." {
            return Err(DeskError::InvalidConfig(
                "routine_id must not be empty or relative".to_string(),
            ));
        }
        let encoded_routine = percent_encode_path_segment(trimmed_routine);
        let tail = format!("routines/{encoded_routine}/run");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let body = serde_json::json!({});
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    pub(crate) fn bot_scoped_url(
        &self,
        bot_id: &str,
        suffix: Option<&str>,
    ) -> Result<Url, DeskError> {
        let trimmed = bot_id.trim();
        if trimmed.is_empty() {
            return Err(DeskError::InvalidConfig(
                "bot_id must not be empty".to_string(),
            ));
        }
        if bot_id == "." || bot_id == ".." || trimmed == "." || trimmed == ".." {
            return Err(DeskError::InvalidConfig(
                "bot_id must not be a relative path segment".to_string(),
            ));
        }
        let encoded_id = percent_encode_path_segment(bot_id);
        let relative_path = match suffix {
            Some(tail) => format!("api/bots/{encoded_id}/{tail}"),
            None => format!("api/bots/{encoded_id}"),
        };
        let url = self.config().http_url(&relative_path)?;
        if !url.path().contains("/api/bots/") {
            return Err(DeskError::InvalidConfig(
                "resolved bot URL escaped /api/bots/ scope".to_string(),
            ));
        }
        Ok(url)
    }

    pub(crate) async fn bots_send_json<B, T>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
    ) -> Result<T, DeskError>
    where
        B: Serialize + ?Sized,
        T: DeserializeOwned,
    {
        self.send_json(method, url, body).await
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTemplateCategory {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub label_ko: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTemplateBundledSkill {
    #[serde(default, deserialize_with = "null_as_default")]
    pub skill_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name_ko: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTemplateTrigger {
    #[serde(default, deserialize_with = "null_as_default")]
    pub label: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub when_ko: String,
    #[serde(default)]
    pub routine_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTemplateIntegration {
    #[serde(default, deserialize_with = "null_as_default")]
    pub slot: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub display_name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub requirement: String,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTemplateListing {
    #[serde(default, deserialize_with = "null_as_default")]
    pub template_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub pack_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub pack_version: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub gallery_category: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub title_ko: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub summary_ko: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub sample_chat_md: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub first_steps_ko: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bundled_skills: Vec<BotTemplateBundledSkill>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub default_triggers: Vec<BotTemplateTrigger>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub integrations: Vec<BotTemplateIntegration>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub needs_setup: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotRolePackSkillSummary {
    #[serde(default, deserialize_with = "null_as_default")]
    pub skill_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default)]
    pub tree_sha256: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotRolePack {
    #[serde(default, deserialize_with = "null_as_default")]
    pub pack_id: String,
    #[serde(default)]
    pub pack_version: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub title: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub summary: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub category: String,
    #[serde(default)]
    pub autonomy_level: i32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub skills: Vec<BotRolePackSkillSummary>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub routines: Vec<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTemplatesResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub as_of: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub categories: Vec<BotTemplateCategory>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub templates: Vec<BotTemplateListing>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub role_packs: Vec<BotRolePack>,
    #[serde(default, deserialize_with = "null_as_default", skip_serializing)]
    pub packs: Vec<BotRolePack>,
}

impl BotTemplatesResponse {
    pub fn effective_role_packs(&self) -> &[BotRolePack] {
        if !self.role_packs.is_empty() {
            &self.role_packs
        } else {
            &self.packs
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportBundleFile {
    pub rel_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_utf8: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_base64: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPreviewFinding {
    #[serde(default, deserialize_with = "null_as_default")]
    pub code: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub severity: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub locator: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitAgentPreview {
    #[serde(default, deserialize_with = "null_as_default")]
    pub agent_slug: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub title: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub summary: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallLossReport {
    #[serde(default, deserialize_with = "null_as_default")]
    pub dropped_keys: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub dropped_multi_agent_topology: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub split_agent_previews: Vec<SplitAgentPreview>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpSlotMapping {
    #[serde(default, deserialize_with = "null_as_default")]
    pub slot: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub source_ref: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub marketplace_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub display_name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub vault_handles: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub requires_setup: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForcedInstallDefaults {
    #[serde(default, deserialize_with = "null_as_default")]
    pub autonomy_level: u8,
    #[serde(default)]
    pub provider_binding: Option<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub enabled_capabilities: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub routines_paused: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub scripts_inert: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPackPreviewPayload {
    #[serde(default, deserialize_with = "null_as_default")]
    pub pack_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub pack_version: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub title: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub summary: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub instructions_md: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub autonomy_level: u8,
    #[serde(default)]
    pub provider_binding: Option<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub enabled_capabilities: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallIntentPreview {
    #[serde(default, deserialize_with = "null_as_default")]
    pub intent_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub format: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bundle_sha256: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub preview_sha256: String,
    #[serde(default)]
    pub pack_sha256: Option<String>,
    #[serde(default)]
    pub pack: Option<InstallPackPreviewPayload>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub has_blockers: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub findings: Vec<InstallPreviewFinding>,
    #[serde(default)]
    pub loss_report: Option<InstallLossReport>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub mcp_slot_mappings: Vec<McpSlotMapping>,
    #[serde(default)]
    pub forced: Option<ForcedInstallDefaults>,
}

impl InstallIntentPreview {
    pub fn blocker_messages(&self) -> Vec<String> {
        self.findings
            .iter()
            .filter(|finding| finding.severity == "blocker")
            .map(|finding| format!("{}: {}", finding.code, finding.locator))
            .collect()
    }

    pub fn validate_forced_t1(&self) -> Result<(), DeskError> {
        if self.has_blockers || self.findings.iter().any(|f| f.severity == "blocker") {
            return Err(DeskError::InvalidConfig(
                "install preview contains security blockers".to_string(),
            ));
        }
        let forced = self.forced.as_ref().ok_or_else(|| {
            DeskError::InvalidConfig("install preview missing forced T1 metadata".to_string())
        })?;
        if forced.autonomy_level != 0
            || !forced.enabled_capabilities.is_empty()
            || forced.provider_binding.is_some()
            || !forced.routines_paused
            || !forced.scripts_inert
        {
            return Err(DeskError::InvalidConfig(
                "imported bot must enforce autonomyLevel=0, enabledCapabilities=[], providerBinding=null, routinesPaused=true, scriptsInert=true".to_string(),
            ));
        }
        if let Some(pack) = &self.pack
            && (pack.autonomy_level != 0
                || !pack.enabled_capabilities.is_empty()
                || pack.provider_binding.is_some())
        {
            return Err(DeskError::InvalidConfig(
                "imported pack payload violates T1 read-only defaults".to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTemplatePreviewRequest {
    pub pack_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTemplatePreviewResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub template_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub policy_epoch: u64,
    #[serde(default)]
    pub listing: BotTemplateListing,
    #[serde(default)]
    pub preview: InstallIntentPreview,
    #[serde(default, deserialize_with = "null_as_default")]
    pub files: Vec<ImportBundleFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotLinkPreviewRequest {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_agent_slug: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotBundlePreviewRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zip_base64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_agent_slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_commit: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotImportPreviewMeta {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub intent_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub pack_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub pack_version: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub bundle_sha256: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub preview_sha256: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub policy_epoch: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub title_ko: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub summary_ko: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotImportPreviewResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub ok: bool,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub message_ko: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub blockers: Vec<String>,
    #[serde(default)]
    pub result: Option<BotImportPreviewMeta>,
    #[serde(default)]
    pub title_ko: Option<String>,
    #[serde(default)]
    pub summary_ko: Option<String>,
    #[serde(default)]
    pub policy_epoch: Option<u64>,
    #[serde(default)]
    pub install_preview: Option<InstallIntentPreview>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub files: Vec<ImportBundleFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInstallApprovalRequest {
    pub intent_id: String,
    pub payload_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_epoch: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallApprovalRecord {
    #[serde(default, deserialize_with = "null_as_default")]
    pub approval_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub intent_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub policy_epoch: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallApprovalCreateResponse {
    pub approval: InstallApprovalRecord,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallApprovalApproveResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub approved: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub approval_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitPackInstallRequest {
    pub intent_id: String,
    pub preview_sha256: String,
    pub approval_id: String,
    pub policy_epoch: u64,
    pub files: Vec<ImportBundleFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitPackInstallResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub status: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub intent_id: String,
    #[serde(default)]
    pub bot_id: Option<String>,
    #[serde(default)]
    pub pack_sha256: Option<String>,
}

pub(crate) fn percent_encode_path_segment(segment: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(segment.len());
    for byte in segment.as_bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if is_unreserved {
            encoded.push(*byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    encoded
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_bot_request_serializes_strict_camel_case_fields() {
        let req = CreateBotRequest {
            slug: "research-brief-12ab".to_string(),
            display_name: "리서치 브리프 봇".to_string(),
            kind: "specialist".to_string(),
            role: "자료를 조사하고 핵심 브리프를 작성합니다.".to_string(),
            autonomy_level: 1,
            write_mode: Some("workspace_write".to_string()),
            instructions_md: None,
            execution_mode: None,
            origin_template_id: None,
            exec_host_id: None,
            agent_harness: None,
            account_id: None,
            capabilities: None,
            avatar_seed: None,
            subagent_config: None,
        };
        let value = serde_json::to_value(&req).expect("serialize");
        assert_eq!(value["slug"], "research-brief-12ab");
        assert_eq!(value["displayName"], "리서치 브리프 봇");
        assert_eq!(value["kind"], "specialist");
        assert_eq!(value["autonomyLevel"], 1);
        assert_eq!(value["writeMode"], "workspace_write");
        assert!(value.get("instructionsMd").is_none());
        assert!(value.get("executionMode").is_none());
        assert!(value.get("originTemplateId").is_none());
        assert!(value.get("capabilities").is_none());
        assert!(value.get("subagentConfig").is_none());
        assert_eq!(
            serde_json::from_value::<CreateBotRequest>(value).unwrap(),
            req
        );
    }

    #[test]
    fn execution_modes_and_instructions_round_trip() {
        for mode in ["single_pass", "rewrite_and_execute"] {
            let detail: BotDetail = serde_json::from_value(serde_json::json!({
                "bot": {"botId": "bot-1", "slug": "deep-drill", "executionMode": mode},
                "executionMode": mode,
                "instructionsMd": "첫 줄\n둘째 줄",
            }))
            .unwrap();
            assert_eq!(detail.execution_mode.as_deref(), Some(mode));
            assert_eq!(detail.bot.execution_mode.as_deref(), Some(mode));
            let detail_json = serde_json::to_value(&detail).unwrap();
            assert_eq!(detail_json["executionMode"], mode);
            assert_eq!(detail_json["bot"]["executionMode"], mode);
            assert_eq!(detail_json["instructionsMd"], "첫 줄\n둘째 줄");
            assert_eq!(
                serde_json::from_value::<BotDetail>(detail_json).unwrap(),
                detail
            );

            let create = CreateBotRequest {
                slug: "deep-drill".to_string(),
                display_name: "딥 드릴".to_string(),
                kind: "specialist".to_string(),
                role: "심화 실행".to_string(),
                autonomy_level: 0,
                write_mode: None,
                instructions_md: detail.instructions_md.clone(),
                execution_mode: Some(mode.to_string()),
                origin_template_id: None,
                exec_host_id: None,
                agent_harness: None,
                account_id: None,
                capabilities: None,
                avatar_seed: None,
                subagent_config: None,
            };
            let create_json = serde_json::to_value(&create).unwrap();
            assert_eq!(create_json["executionMode"], mode);
            assert_eq!(create_json["instructionsMd"], "첫 줄\n둘째 줄");
            assert_eq!(
                serde_json::from_value::<CreateBotRequest>(create_json).unwrap(),
                create
            );

            let patch_json = serde_json::json!({"executionMode": mode, "instructionsMd": ""});
            let patch: BotPatchRequest = serde_json::from_value(patch_json.clone()).unwrap();
            assert!(!patch.is_empty());
            assert_eq!(patch.execution_mode.as_deref(), Some(mode));
            assert_eq!(patch.instructions_md.as_deref(), Some(""));
            assert_eq!(serde_json::to_value(&patch).unwrap(), patch_json);
        }
    }

    #[test]
    fn legacy_bot_payloads_omit_execution_mode_and_empty_patch_fields() {
        let detail: BotDetail =
            serde_json::from_value(serde_json::json!({"bot": {"botId": "bot-1"}})).unwrap();
        assert_eq!(detail.execution_mode, None);
        assert_eq!(detail.bot.execution_mode, None);
        assert_eq!(detail.instructions_md, None);
        let detail_json = serde_json::to_value(detail).unwrap();
        assert!(detail_json.get("executionMode").is_none());
        assert!(detail_json["bot"].get("executionMode").is_none());

        let patch_json = serde_json::json!({});
        let patch: BotPatchRequest = serde_json::from_value(patch_json.clone()).unwrap();
        assert!(patch.is_empty());
        assert_eq!(serde_json::to_value(patch).unwrap(), patch_json);
        for patch_json in [
            serde_json::json!({"instructionsMd": ""}),
            serde_json::json!({"executionMode": "single_pass"}),
        ] {
            let patch: BotPatchRequest = serde_json::from_value(patch_json).unwrap();
            assert!(!patch.is_empty());
        }
    }

    #[test]
    fn browser_capability_patch_and_event_contracts_roundtrip() {
        let patch = BotPatchRequest {
            capabilities: Some(vec![
                BotCapabilityInput {
                    capability: "browser.read".to_string(),
                    scope_json: r#"{"enabled":true}"#.to_string(),
                },
                BotCapabilityInput {
                    capability: "browser.interact".to_string(),
                    scope_json: "{}".to_string(),
                },
            ]),
            ..Default::default()
        };
        assert!(!patch.is_empty());
        let val = serde_json::to_value(&patch).expect("serialize patch");
        assert_eq!(val["capabilities"][0]["capability"], "browser.read");
        assert_eq!(val["capabilities"][1]["capability"], "browser.interact");

        let model_patch = BotPatchRequest {
            agent_harness: Some(Some("claude".to_string())),
            model: Some(Some("opus".to_string())),
            ..Default::default()
        };
        assert!(!model_patch.is_empty());
        let model_val = serde_json::to_value(&model_patch).expect("serialize model patch");
        assert_eq!(model_val["agentHarness"], "claude");
        assert_eq!(model_val["model"], "opus");

        let reset_model_patch = BotPatchRequest {
            model: Some(None),
            ..Default::default()
        };
        let reset_val = serde_json::to_value(&reset_model_patch).expect("serialize reset patch");
        assert_eq!(reset_val, serde_json::json!({ "model": null }));

        let wall: BotBrowserWallEvent = serde_json::from_str(
            r#"{
                "botId":"bot_1",
                "runId":"run_1",
                "wallKind":"captcha",
                "url":"https://example.com/check",
                "origin":"https://example.com",
                "siteEtld1":"example.com",
                "signal":"turnstile",
                "artifactId":"shot_abc",
                "message":"CAPTCHA wall",
                "at":"2026-11-27T00:00:00.000Z"
            }"#,
        )
        .expect("deserialize wall");
        assert_eq!(wall.wall_kind, "captcha");
        assert_eq!(wall.site_etld1, "example.com");
        assert_eq!(wall.artifact_id.as_deref(), Some("shot_abc"));
    }

    #[test]
    fn bot_templates_response_parses_curated_pack_fields() {
        let json = serde_json::json!({
            "asOf": 1_732_600_000_000_u64,
            "categories": [{ "id": "dev_code", "labelKo": "개발·코드" }],
            "templates": [{
                "templateId": "tpl-web-research-brief",
                "packId": "web-research-brief",
                "packVersion": 1,
                "galleryCategory": "dev_code",
                "titleKo": "웹 조사 브리프",
                "summaryKo": "출처를 정리해 요약합니다.",
                "source": "openbot",
                "sampleChatMd": "조사 시작",
                "firstStepsKo": ["URL을 입력해 주세요."],
                "bundledSkills": [{ "skillId": "web-research-brief", "nameKo": "웹 조사" }],
                "defaultTriggers": [{ "label": "평일 브리프", "whenKo": "초기 일시정지" }],
                "integrations": [{ "slot": "search", "displayName": "웹 검색", "requirement": "optional" }],
                "needsSetup": true
            }]
        });
        let parsed: BotTemplatesResponse = serde_json::from_value(json).expect("templates parse");
        assert_eq!(parsed.categories[0].label_ko, "개발·코드");
        assert_eq!(parsed.templates.len(), 1);
        assert_eq!(parsed.templates[0].pack_id, "web-research-brief");
        assert!(parsed.templates[0].needs_setup);
    }

    #[test]
    fn bot_role_packs_and_install_release_validation() {
        let parsed: BotTemplatesResponse = serde_json::from_value(serde_json::json!({
            "asOf": 1_u64,
            "rolePacks": [{
                "packId": "qa_engineer",
                "packVersion": 2,
                "title": "QA Engineer",
                "summary": "Runs verification checklists",
                "category": "ops_incident",
                "autonomyLevel": 0,
                "skills": [{ "skillId": "qa-summary", "name": "QA Summary" }],
                "routines": [{ "name": "Daily" }]
            }]
        }))
        .expect("role packs parse");
        assert_eq!(parsed.role_packs.len(), 1);
        assert_eq!(parsed.role_packs[0].pack_id, "qa_engineer");
        assert_eq!(parsed.role_packs[0].skills.len(), 1);
        assert_eq!(parsed.role_packs[0].routines.len(), 1);

        let bad_sha = InstallBotSkillReleaseRequest {
            id: "qa-summary".to_string(),
            version: "1.0.0".to_string(),
            expected_tree_sha256: "abc".to_string(),
        };
        assert!(bad_sha.validate().is_err());

        let good = InstallBotSkillReleaseRequest {
            id: " qa-summary ".to_string(),
            version: " 1.0.0 ".to_string(),
            expected_tree_sha256: "A".repeat(64),
        };
        assert!(good.validate().is_ok());
        assert_eq!(good.normalized().expected_tree_sha256, "a".repeat(64));
    }

    #[test]
    fn install_preview_enforces_forced_t1_and_blocks_findings() {
        let safe: InstallIntentPreview = serde_json::from_value(serde_json::json!({
            "intentId": "intent-1",
            "format": "openbot_yaml_v1",
            "bundleSha256": "a".repeat(64),
            "previewSha256": "b".repeat(64),
            "hasBlockers": false,
            "findings": [],
            "mcpSlotMappings": [{
                "slot": "docs_drive",
                "sourceRef": "google-drive/search",
                "marketplaceId": "mcp-google-drive",
                "displayName": "Google Drive",
                "vaultHandles": ["vault:mcp.drive.token"],
                "requiresSetup": true
            }],
            "forced": {
                "autonomyLevel": 0,
                "providerBinding": null,
                "enabledCapabilities": [],
                "routinesPaused": true,
                "scriptsInert": true
            },
            "pack": {
                "packId": "research-desk",
                "packVersion": 1,
                "title": "리서치 데스크",
                "summary": "요약",
                "instructionsMd": "지침",
                "autonomyLevel": 0,
                "enabledCapabilities": []
            }
        }))
        .expect("safe preview");
        assert!(safe.validate_forced_t1().is_ok());

        let mut elevated = safe.clone();
        elevated
            .forced
            .as_mut()
            .expect("forced")
            .enabled_capabilities = vec!["shell.exec".to_string()];
        assert!(elevated.validate_forced_t1().is_err());

        let mut blocked = safe;
        blocked.has_blockers = true;
        blocked.findings.push(InstallPreviewFinding {
            code: "prompt_injection_approval_bypass".to_string(),
            severity: "blocker".to_string(),
            locator: "instructionsMd".to_string(),
        });
        assert!(blocked.validate_forced_t1().is_err());
    }

    #[test]
    fn bot_integrations_decodes_oauth_and_header_key_mcp_entries() {
        let raw = r#"{
            "botId": "bot-1",
            "integrations": [
                {
                    "id": "conn-gmail",
                    "displayName": "Gmail",
                    "kind": "oauth",
                    "authKind": "oauth",
                    "connected": true
                },
                {
                    "id": "mcp-linear",
                    "name": "Linear MCP",
                    "kind": "mcp",
                    "authKind": "header_or_key",
                    "connected": true,
                    "hasVaultRef": true,
                    "verifiedReadOnly": true,
                    "transport": "http"
                }
            ]
        }"#;
        let parsed: BotIntegrationsResponse = serde_json::from_str(raw).expect("integrations");
        let entries = parsed.merged_entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].auth_kind, BotIntegrationAuthKind::Oauth);
        assert_eq!(entries[0].auth_kind.label_ko(), "OAuth 연결");
        assert_eq!(entries[1].auth_kind, BotIntegrationAuthKind::HeaderOrKey);
        assert_eq!(entries[1].auth_kind.label_ko(), "헤더 · API 키");
        assert!(entries[1].has_vault_ref);
        assert!(entries[1].verified_read_only);
    }

    #[test]
    fn subagent_config_roundtrips_camel_case_across_summary_detail_create_and_patch() {
        let config = BotSubagentConfig {
            mode: "manual".to_string(),
            max_concurrency: 3,
            failover_on_limit: true,
            sub_agents: vec![
                BotSubagentSpec {
                    harness: "codex".to_string(),
                    model: Some("gpt-5.4".to_string()),
                    effort: Some("high".to_string()),
                    account_id: Some("acct-codex-1".to_string()),
                    role: Some("코드 구현 및 테스트".to_string()),
                },
                BotSubagentSpec {
                    harness: "gemini".to_string(),
                    model: None,
                    effort: None,
                    account_id: None,
                    role: None,
                },
            ],
        };

        let serialized_cfg = serde_json::to_value(&config).expect("serialize config");
        assert_eq!(serialized_cfg["mode"], "manual");
        assert_eq!(serialized_cfg["maxConcurrency"], 3);
        assert_eq!(serialized_cfg["failoverOnLimit"], true);
        assert_eq!(serialized_cfg["subAgents"][0]["harness"], "codex");
        assert_eq!(serialized_cfg["subAgents"][0]["model"], "gpt-5.4");
        assert_eq!(serialized_cfg["subAgents"][0]["effort"], "high");
        assert_eq!(serialized_cfg["subAgents"][0]["accountId"], "acct-codex-1");
        assert_eq!(
            serialized_cfg["subAgents"][0]["role"],
            "코드 구현 및 테스트"
        );
        assert!(serialized_cfg["subAgents"][1].get("model").is_none());
        assert_eq!(
            serde_json::from_value::<BotSubagentConfig>(serialized_cfg).unwrap(),
            config
        );

        let defaulted: BotSubagentConfig =
            serde_json::from_value(serde_json::json!({})).expect("defaults");
        assert_eq!(defaulted.mode, "auto");
        assert_eq!(defaulted.max_concurrency, 2);
        assert!(defaulted.failover_on_limit);
        assert!(defaulted.sub_agents.is_empty());

        let create = CreateBotRequest {
            slug: "multi-sub-bot".to_string(),
            display_name: "멀티 서브 봇".to_string(),
            kind: "specialist".to_string(),
            role: "협업 실행".to_string(),
            subagent_config: Some(config.clone()),
            ..Default::default()
        };
        let create_json = serde_json::to_value(&create).expect("create json");
        assert_eq!(create_json["subagentConfig"]["maxConcurrency"], 3);
        assert_eq!(
            serde_json::from_value::<CreateBotRequest>(create_json).unwrap(),
            create
        );

        let patch = BotPatchRequest {
            subagent_config: Some(config.clone()),
            ..Default::default()
        };
        assert!(!patch.is_empty());
        let patch_json = serde_json::to_value(&patch).expect("patch json");
        assert_eq!(patch_json["subagentConfig"]["mode"], "manual");
        assert_eq!(
            serde_json::from_value::<BotPatchRequest>(patch_json).unwrap(),
            patch
        );

        let summary_json = serde_json::json!({
            "botId": "bot-sub-1",
            "slug": "multi-sub-bot",
            "subagentConfig": {
                "mode": "auto",
                "maxConcurrency": 2,
                "failoverOnLimit": true
            }
        });
        let summary: BotSummary = serde_json::from_value(summary_json).expect("summary");
        assert_eq!(
            summary.subagent_config.as_ref().map(|c| c.mode.as_str()),
            Some("auto")
        );

        let detail_json = serde_json::json!({
            "bot": { "botId": "bot-sub-1" },
            "subagentConfig": config
        });
        let detail: BotDetail = serde_json::from_value(detail_json).expect("detail");
        assert_eq!(detail.subagent_config, Some(config));
    }

    #[test]
    fn bot_messages_page_cursors_tool_blob_and_content_revision_guard() {
        let page_str: BotMessagesPage = serde_json::from_value(serde_json::json!({
            "messages": [
                {
                    "messageId": "bm-1",
                    "role": "assistant",
                    "content": "초기 출력",
                    "pageSeq": "101",
                    "contentRevision": 2,
                    "toolOutputBlobId": "blob-abc",
                    "truncated": true
                }
            ],
            "hasMore": true,
            "nextBeforeSeq": "101"
        }))
        .expect("decode bot page string cursor");
        assert!(page_str.has_more);
        assert_eq!(page_str.next_before_seq.as_deref(), Some("101"));
        assert_eq!(page_str.messages[0].page_seq.as_deref(), Some("101"));
        assert_eq!(page_str.messages[0].content_revision, Some(2));
        assert_eq!(
            page_str.messages[0].tool_output_blob_id.as_deref(),
            Some("blob-abc")
        );
        assert!(page_str.messages[0].truncated);

        let page_int: BotMessagesPage = serde_json::from_value(serde_json::json!({
            "items": [
                { "messageId": "bm-2", "role": "user", "content": "질문", "pageSeq": 102 }
            ],
            "hasMoreBefore": false,
            "oldestSeq": 102
        }))
        .expect("decode bot page int cursor");
        assert!(!page_int.has_more);
        assert_eq!(page_int.next_before_seq.as_deref(), Some("102"));
        assert_eq!(page_int.messages[0].page_seq.as_deref(), Some("102"));

        let blob: ToolOutputBlobResponse = serde_json::from_value(serde_json::json!({
            "blobId": "blob-abc",
            "content": "전체 도구 출력 로그",
            "byteLen": 65536,
            "truncated": true
        }))
        .expect("decode tool output blob");
        assert_eq!(blob.blob_id, "blob-abc");
        assert_eq!(blob.byte_len, 65536);
        assert!(blob.truncated);

        let newer_streamed = vec![BotChatMessage {
            message_id: "bm-live".to_string(),
            role: "assistant".to_string(),
            content: "최신 스트리밍 본문 완료".to_string(),
            page_seq: Some("200".to_string()),
            content_revision: Some(5),
            ..Default::default()
        }];
        let stale_get = vec![
            BotChatMessage {
                message_id: "bm-old".to_string(),
                role: "user".to_string(),
                content: "이전 질문".to_string(),
                page_seq: Some("199".to_string()),
                content_revision: Some(1),
                ..Default::default()
            },
            BotChatMessage {
                message_id: "bm-live".to_string(),
                role: "assistant".to_string(),
                content: "오래된 초안".to_string(),
                page_seq: Some("200".to_string()),
                content_revision: Some(3),
                ..Default::default()
            },
        ];
        let (merged, prepended) =
            merge_bot_chat_messages_preserving_revision(&newer_streamed, &stale_get, true);
        assert_eq!(prepended, 1);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].message_id, "bm-old");
        assert_eq!(merged[1].content, "최신 스트리밍 본문 완료");
        assert_eq!(merged[1].content_revision, Some(5));

        let unversioned_stale = BotChatMessage {
            message_id: "bm-live".to_string(),
            role: "assistant".to_string(),
            content: "미버전 구 본문".to_string(),
            content_revision: None,
            ..Default::default()
        };
        assert!(!should_replace_bot_message(
            &newer_streamed[0],
            &unversioned_stale
        ));
    }

    #[test]
    fn bot_message_phase_deserialization_and_total_order_pick_contract() {
        let page: BotMessagesPage = serde_json::from_value(serde_json::json!({
            "conversationId": "conv-active",
            "messages": [
                {
                    "messageId": "m-pending",
                    "conversationId": "conv-active",
                    "role": "assistant",
                    "content": "초안",
                    "contentRevision": 1,
                    "phase": "pending",
                    "isFinal": false,
                    "futureServerField": "ignored"
                },
                {
                    "messageId": "m-pass1",
                    "conversationId": "conv-active",
                    "role": "assistant",
                    "content": "중간 응답 완료 문장",
                    "contentRevision": 2,
                    "phase": "pass1",
                    "isFinal": true
                },
                {
                    "messageId": "m-done-running-suffix",
                    "conversationId": "conv-active",
                    "role": "assistant",
                    "content": "실제 상태 보고: 현재 서버가 실행 중…",
                    "contentRevision": 4,
                    "phase": "done",
                    "isFinal": true
                },
                {
                    "messageId": "m-failed",
                    "conversationId": "conv-active",
                    "role": "assistant",
                    "content": "실패",
                    "contentRevision": 3,
                    "phase": "failed",
                    "isFinal": true
                },
                {
                    "messageId": "m-missing-phase",
                    "conversationId": "conv-active",
                    "role": "assistant",
                    "content": "구 서버 응답",
                    "contentRevision": 5
                },
                {
                    "messageId": "m-unknown-phase",
                    "conversationId": "conv-active",
                    "role": "assistant",
                    "content": "알 수 없는 phase",
                    "phase": "future_v9",
                    "isFinal": true
                }
            ],
            "hasMore": false,
            "unknownPageField": 42
        }))
        .expect("decode page with phases and unknown fields");

        assert_eq!(page.conversation_id.as_deref(), Some("conv-active"));
        assert_eq!(page.messages[0].phase, BotMessagePhase::Pending);
        assert!(!is_final_phase(
            page.messages[0].phase,
            page.messages[0].is_final
        ));
        assert_eq!(page.messages[1].phase, BotMessagePhase::Pass1);
        assert!(!is_final_phase(
            page.messages[1].phase,
            page.messages[1].is_final
        ));
        assert_eq!(page.messages[2].phase, BotMessagePhase::Done);
        assert!(is_final_phase(
            page.messages[2].phase,
            page.messages[2].is_final
        ));
        assert_eq!(page.messages[3].phase, BotMessagePhase::Failed);
        assert!(is_final_phase(
            page.messages[3].phase,
            page.messages[3].is_final
        ));
        assert_eq!(page.messages[4].phase, BotMessagePhase::Unknown);
        assert!(!is_final_phase(
            page.messages[4].phase,
            page.messages[4].is_final
        ));
        assert_eq!(page.messages[5].phase, BotMessagePhase::Unknown);
        assert!(!is_final_phase(
            page.messages[5].phase,
            page.messages[5].is_final
        ));

        let long_rev1 = BotChatMessage {
            message_id: "m-pick".to_string(),
            role: "assistant".to_string(),
            content: "아주 긴 1단계 초안 내용입니다. 이 내용은 2단계보다 훨씬 깁니다.".to_string(),
            content_revision: Some(1),
            phase: BotMessagePhase::Pass1,
            is_final: Some(false),
            ..Default::default()
        };
        let short_rev2 = BotChatMessage {
            message_id: "m-pick".to_string(),
            role: "assistant".to_string(),
            content: "짧은 완료".to_string(),
            content_revision: Some(2),
            phase: BotMessagePhase::Done,
            is_final: Some(true),
            ..Default::default()
        };
        assert!(should_replace_bot_message(&long_rev1, &short_rev2));
        assert!(!should_replace_bot_message(&short_rev2, &long_rev1));

        let same_rev_done = BotChatMessage {
            message_id: "m-tie".to_string(),
            role: "assistant".to_string(),
            content: "완료".to_string(),
            content_revision: Some(2),
            phase: BotMessagePhase::Done,
            is_final: Some(true),
            ..Default::default()
        };
        let same_rev_pass2 = BotChatMessage {
            message_id: "m-tie".to_string(),
            role: "assistant".to_string(),
            content: "훨씬 더 긴 2단계 초안이지만 이미 완료된 메시지와 동률 리비전".to_string(),
            content_revision: Some(2),
            phase: BotMessagePhase::Pass2,
            is_final: Some(false),
            ..Default::default()
        };
        assert!(!should_replace_bot_message(&same_rev_done, &same_rev_pass2));
        assert!(should_replace_bot_message(&same_rev_pass2, &same_rev_done));
    }

    #[test]
    fn bot_chat_send_request_serializes_conversation_id_when_present() {
        let with_conv = BotChatSendRequest {
            content: "확인해줘".to_string(),
            prompt: Some("확인해줘".to_string()),
            text: None,
            conversation_id: Some("conv-42".to_string()),
            client_message_id: Some("gpui-1".to_string()),
            deep_drill: None,
            attachments: Vec::new(),
            material_ref: None,
        };
        let v = serde_json::to_value(&with_conv).expect("serialize with conv");
        assert_eq!(
            v.get("conversationId").and_then(Value::as_str),
            Some("conv-42")
        );

        let without_conv = BotChatSendRequest {
            conversation_id: None,
            ..with_conv
        };
        let v_none = serde_json::to_value(&without_conv).expect("serialize without conv");
        assert!(v_none.get("conversationId").is_none());
        assert!(v_none.get("materialRef").is_none());

        let with_mat = BotChatSendRequest {
            material_ref: Some(crate::parity::ProjectMaterialRef {
                id: "mat-1".to_string(),
                project_id: "proj-1".to_string(),
                sha256: "a".repeat(64),
                kind: "document".to_string(),
            }),
            ..without_conv
        };
        let v_mat = serde_json::to_value(&with_mat).expect("serialize with materialRef");
        assert_eq!(
            v_mat.pointer("/materialRef/id").and_then(Value::as_str),
            Some("mat-1")
        );
        assert_eq!(
            v_mat
                .pointer("/materialRef/projectId")
                .and_then(Value::as_str),
            Some("proj-1")
        );
        assert_eq!(
            v_mat.pointer("/materialRef/kind").and_then(Value::as_str),
            Some("document")
        );
    }

    #[test]
    fn bot_skills_g4_dtos_roundtrip_camel_case() {
        let skill_json = serde_json::json!({
            "botId": "bot-1",
            "skillId": "tone-helper",
            "name": "Tone Helper",
            "description": "Formats release notes",
            "version": "1.0.0",
            "origin": "zip",
            "treeSha256": "abc123",
            "instructionsBytes": 240,
            "pinnedAt": 1700000000,
            "triggers": ["release"],
            "allowedTools": ["Read"]
        });
        let skill: BotSkillItem = serde_json::from_value(skill_json).expect("decode skill");
        assert_eq!(skill.skill_id, "tone-helper");
        assert_eq!(skill.origin, "zip");
        assert_eq!(skill.triggers, vec!["release".to_string()]);
        assert!(skill.withdrawn.is_none());

        let withdrawn_json = serde_json::json!({
            "botId": "bot-1",
            "skillId": "grilling",
            "name": "Grilling",
            "description": "Old review skill",
            "version": "1.0.0",
            "origin": "reviewed_release",
            "treeSha256": "def456",
            "instructionsBytes": 120,
            "pinnedAt": 1700000001,
            "withdrawn": {
                "reason": "replaced by integrated review policy",
                "replacement": "code-review-v2"
            }
        });
        let withdrawn_skill: BotSkillItem =
            serde_json::from_value(withdrawn_json).expect("decode withdrawn skill");
        let withdrawn = withdrawn_skill.withdrawn.expect("withdrawn metadata");
        assert_eq!(withdrawn.reason, "replaced by integrated review policy");
        assert_eq!(withdrawn.replacement.as_deref(), Some("code-review-v2"));

        let import_req = ImportBotSkillZipRequest {
            zip_base64: "UEsFBg==".to_string(),
            file_name: Some("skill.zip".to_string()),
            skill_id: None,
        };
        let encoded_req = serde_json::to_value(&import_req).expect("encode import req");
        assert_eq!(
            encoded_req.get("zipBase64").and_then(Value::as_str),
            Some("UEsFBg==")
        );
        assert_eq!(
            encoded_req.get("fileName").and_then(Value::as_str),
            Some("skill.zip")
        );
        assert!(encoded_req.get("skillId").is_none());
    }

    #[test]
    fn bot_tone_dtos_roundtrip_camel_case() {
        let tone_req = UploadBotToneRequest {
            file_name: "voice.md".to_string(),
            content: Some("짧고 분명하게 답하세요.".to_string()),
            content_base64: None,
        };
        let encoded = serde_json::to_value(&tone_req).expect("encode tone req");
        assert_eq!(
            encoded.get("fileName").and_then(Value::as_str),
            Some("voice.md")
        );
        assert!(encoded.get("contentBase64").is_none());

        let tone_res_json = serde_json::json!({
            "ok": true,
            "botId": "bot-1",
            "tone": {
                "fileName": "voice.md",
                "content": "짧고 분명하게 답하세요.",
                "sha256": "deadbeef",
                "bytes": 32,
                "updatedAt": 1700000100
            }
        });
        let tone_res: UploadBotToneResult =
            serde_json::from_value(tone_res_json).expect("decode tone result");
        assert!(tone_res.ok);
        assert_eq!(tone_res.tone.file_name, "voice.md");
        assert_eq!(tone_res.tone.bytes, 32);
    }

    #[test]
    fn bots_list_decodes_known_unknown_and_missing_write_scope() {
        use af_protocol::bots::{BotDirectWriteScope, BotEffectiveWriteScope, BotWriteScopeReason};
        let envelope: BotsListEnvelope = serde_json::from_value(serde_json::json!({
            "bots": [
                {
                    "botId": "known",
                    "effectiveWriteScope": {
                        "direct": { "mode": "read_only", "reason": "as_configured" }
                    }
                },
                {
                    "botId": "unknown-mode",
                    "effectiveWriteScope": { "direct": { "mode": "sandboxed" } }
                },
                {
                    "botId": "unknown-reason",
                    "effectiveWriteScope": {
                        "direct": { "mode": "read_only", "reason": "policy_hold" }
                    }
                },
                { "botId": "missing" },
                { "botId": "null-scope", "effectiveWriteScope": null }
            ]
        }))
        .expect("list with unknown scopes still decodes");
        let by_id = |id: &str| {
            envelope
                .bots
                .iter()
                .find(|b| b.bot_id == id)
                .unwrap_or_else(|| panic!("{id} missing"))
        };
        assert_eq!(
            by_id("known").effective_write_scope,
            Some(EffectiveWriteScopeView::Known(BotEffectiveWriteScope {
                direct: BotDirectWriteScope::ReadOnly {
                    reason: BotWriteScopeReason::AsConfigured
                }
            }))
        );
        assert_eq!(
            by_id("unknown-mode").effective_write_scope,
            Some(EffectiveWriteScopeView::Unrecognized(
                serde_json::json!({ "direct": { "mode": "sandboxed" } })
            ))
        );
        assert_eq!(
            by_id("unknown-reason").effective_write_scope,
            Some(EffectiveWriteScopeView::Unrecognized(serde_json::json!({
                "direct": { "mode": "read_only", "reason": "policy_hold" }
            })))
        );
        assert_eq!(by_id("missing").effective_write_scope, None);
        assert_eq!(
            by_id("null-scope").effective_write_scope,
            Some(EffectiveWriteScopeView::Unrecognized(Value::Null))
        );

        let detail: BotDetail = serde_json::from_value(serde_json::json!({
            "bot": { "botId": "d" },
            "effectiveWriteScope": { "direct": { "mode": "workspace_write" } }
        }))
        .expect("detail decodes");
        assert_eq!(
            detail.effective_write_scope,
            Some(EffectiveWriteScopeView::Known(BotEffectiveWriteScope {
                direct: BotDirectWriteScope::WorkspaceWrite
            }))
        );
    }

    #[test]
    fn bot_routine_summary_accepts_numeric_and_string_days_of_week() {
        let numeric: BotRoutineSummary = serde_json::from_value(serde_json::json!({
            "routineId": "rt-num",
            "daysOfWeek": [1, 2, 3, 4, 5],
        }))
        .expect("numeric daysOfWeek");
        assert_eq!(
            numeric.days_of_week,
            Some(vec![
                "mon".to_string(),
                "tue".to_string(),
                "wed".to_string(),
                "thu".to_string(),
                "fri".to_string(),
            ])
        );

        let mixed: BotRoutineSummary =
            serde_json::from_value::<BotRoutineSummary>(serde_json::json!({
                "routineId": "rt-mix",
                "meta": { "daysOfWeek": [0, 7, "WED", "fri", 1] },
            }))
            .expect("mixed meta daysOfWeek")
            .resolve_meta_fields();
        assert_eq!(
            mixed.days_of_week,
            Some(vec![
                "sun".to_string(),
                "wed".to_string(),
                "fri".to_string(),
                "mon".to_string(),
            ])
        );

        let korean: BotRoutineSummary = serde_json::from_value(serde_json::json!({
            "routineId": "rt-ko",
            "daysOfWeek": ["월", "수", "금", "일"],
        }))
        .expect("korean daysOfWeek");
        assert_eq!(
            korean.days_of_week,
            Some(vec![
                "mon".to_string(),
                "wed".to_string(),
                "fri".to_string(),
                "sun".to_string(),
            ])
        );

        let empty_null: BotRoutineSummary = serde_json::from_value(serde_json::json!({
            "routineId": "rt-null",
            "daysOfWeek": null,
        }))
        .expect("null daysOfWeek");
        assert_eq!(empty_null.days_of_week, None);
    }
}
