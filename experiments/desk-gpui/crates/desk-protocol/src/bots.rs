use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use url::Url;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

pub(crate) fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::<T>::deserialize(deserializer)?))
}

/// Global Bot Workspace runtime status from `GET /api/bots/status` and `POST /api/bots/estop`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotsStatus {
    #[serde(default, deserialize_with = "null_as_default")]
    pub estop: bool,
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
    #[serde(default)]
    pub soul_sha256: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub autonomy_level: u8,
    #[serde(default)]
    pub approval_mode: Option<String>,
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
}

/// Provider preference override attached to a [`BotDetail`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotProviderPreference {
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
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
    #[serde(default)]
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
    pub soul_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy_level: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_mode: Option<String>,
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
}

impl BotPatchRequest {
    /// Returns true when no update fields are set.
    pub fn is_empty(&self) -> bool {
        self.display_name.is_none()
            && self.role.is_none()
            && self.soul_sha256.is_none()
            && self.autonomy_level.is_none()
            && self.approval_mode.is_none()
            && self.exec_tier.is_none()
            && self.binding_id.is_none()
            && self.state.is_none()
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
}

/// Single node in a bot architecture [`WalkthroughGraph`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalkthroughNode {
    pub node_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub label: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub layer: u8,
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub file_paths: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub summary: String,
}

/// Directed edge between two [`WalkthroughNode`] entries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalkthroughEdge {
    pub from: String,
    pub to: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub relation: String,
}

/// Architecture walkthrough graph for a bot or worktree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalkthroughGraph {
    #[serde(default, deserialize_with = "null_as_default")]
    pub nodes: Vec<WalkthroughNode>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub edges: Vec<WalkthroughEdge>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub total_node_count: usize,
}

/// Envelope returned by `GET /api/bots/:id/walkthrough`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalkthroughResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub bot_id: String,
    #[serde(default)]
    pub worktree_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub graph: WalkthroughGraph,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBotRequest {
    pub slug: String,
    pub display_name: String,
    pub kind: String,
    pub role: String,
    pub autonomy_level: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions_md: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_template_id: Option<String>,
}

impl DeskClient {
    /// Calls `GET /api/bots/status` to read E-Stop, run driver, and bridge status.
    pub async fn get_bots_status(&self) -> Result<BotsStatus, DeskError> {
        let url = self.config().http_url("api/bots/status")?;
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
        if req.slug.trim().is_empty() || req.display_name.trim().is_empty() || req.role.trim().is_empty() {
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

    /// Calls `GET /api/bots/:id/walkthrough` to fetch the bot architecture walkthrough graph.
    pub async fn get_bot_walkthrough(&self, bot_id: &str) -> Result<WalkthroughGraph, DeskError> {
        let url = self.bot_scoped_url(bot_id, Some("walkthrough"))?;
        let response: WalkthroughResponse = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(response.graph)
    }

    /// Calls `GET /api/bots/:id/messages` to fetch persistent multi-turn chat messages.
    pub async fn list_bot_messages(&self, bot_id: &str) -> Result<Vec<BotChatMessage>, DeskError> {
        let url = self.bot_scoped_url(bot_id, Some("messages"))?;
        let envelope: BotMessagesEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.messages)
    }

    /// Calls `POST /api/bots/:id/messages` to send a persistent multi-turn chat message.
    pub async fn send_bot_message(
        &self,
        bot_id: &str,
        content: &str,
        client_message_id: Option<&str>,
    ) -> Result<BotChatSendResponse, DeskError> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Err(DeskError::InvalidConfig(
                "message content must not be empty".to_string(),
            ));
        }
        let url = self.bot_scoped_url(bot_id, Some("messages"))?;
        let body = BotChatSendRequest {
            content: trimmed.to_string(),
            prompt: Some(trimmed.to_string()),
            text: None,
            conversation_id: None,
            client_message_id: client_message_id
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
        };
        self.bots_send_json(Method::POST, url, Some(&body)).await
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
        let envelope: BotRoutineEnvelope = self.bots_send_json(Method::POST, url, Some(req)).await?;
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
    pub async fn delete_bot_routine(&self, bot_id: &str, routine_id: &str) -> Result<bool, DeskError> {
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
        let mut request = self.authorized_request(method, url)?;
        if let Some(payload) = body {
            request = request.json(payload);
        }
        let response = request
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }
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
            instructions_md: None,
            origin_template_id: None,
        };
        let value = serde_json::to_value(&req).expect("serialize");
        assert_eq!(value["slug"], "research-brief-12ab");
        assert_eq!(value["displayName"], "리서치 브리프 봇");
        assert_eq!(value["kind"], "specialist");
        assert_eq!(value["autonomyLevel"], 1);
        assert!(value.get("instructionsMd").is_none());
        assert!(value.get("originTemplateId").is_none());
    }
}
