use std::collections::BTreeMap;

pub use af_protocol::factory::{SPOT_CHECK_NOTE_MAX, SpotCheckVerdict, normalize_spot_check_note};
use af_protocol::factory::{
    filter_known_factory_limit_keys, filter_known_factory_tuning_keys, pending_spot_check_sample,
};
pub use af_protocol::{FactoryStartThrottle, FactoryThrottleReason, FactoryWorkerRefusal};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bots::{null_as_default, percent_encode_path_segment};
use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::sessions::StartSessionOutcome;

fn validate_segment(raw: &str, label: &str) -> Result<String, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed == "."
        || trimmed == ".."
    {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must be a non-empty safe identifier"
        )));
    }
    Ok(percent_encode_path_segment(trimmed))
}

/// Full automation definition record returned by `/api/automations`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRecord {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub source: String,
    #[serde(default)]
    pub template_id: Option<String>,
    #[serde(default)]
    pub trigger: Value,
    #[serde(default)]
    pub action: Value,
    #[serde(default)]
    pub target: Value,
    #[serde(default)]
    pub guards: Value,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub created_by: Option<String>,
    #[serde(default)]
    pub approved_autonomy: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: String,
}

/// Request payload for `POST /api/automations`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAutomationRequest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub trigger: Value,
    #[serde(default)]
    pub action: Value,
    #[serde(default)]
    pub target: Value,
    #[serde(default)]
    pub guards: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_key: Option<String>,
}

/// Request payload for `PATCH /api/automations/:id`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAutomationRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guards: Option<Value>,
}

/// Automation execution run record returned by `/api/automations/runs`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRunRecord {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub automation_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub status: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub triggered_by: String,
    #[serde(default)]
    pub started_by: Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub purpose: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub work_key: String,
    #[serde(default)]
    pub scope: Value,
    #[serde(default)]
    pub progress: Option<Value>,
    #[serde(default)]
    pub skip_reason: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub issue_number: Option<i64>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub started_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub error: Option<Value>,
}

/// Project-level automation enablement settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAutomationSettings {
    #[serde(default, deserialize_with = "null_as_default")]
    pub project_id: String,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationExportFile {
    pub file_name: String,
    pub count: usize,
    pub zip_base64: String,
    #[serde(default)]
    pub skipped: Vec<SkippedAutomation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedAutomation {
    pub name: String,
    pub reason: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AutomationsWire {
    Direct(Vec<AutomationRecord>),
    Envelope {
        #[serde(default, deserialize_with = "null_as_default")]
        automations: Vec<Value>,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AutomationRunsWire {
    Direct(Vec<AutomationRunRecord>),
    Envelope {
        #[serde(default, deserialize_with = "null_as_default")]
        runs: Vec<AutomationRunRecord>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum RunAutomationOutcome {
    Started {
        run: AutomationRunRecord,
        #[serde(rename = "sessionId", default)]
        session_id: Option<String>,
    },
    Queued {
        run: AutomationRunRecord,
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default)]
        behind: Vec<String>,
    },
    Skipped {
        run: AutomationRunRecord,
    },
    Joined {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    Conflict {
        #[serde(default)]
        existing: Vec<Value>,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TriggerAutomationRunWire {
    Envelope(RunAutomationOutcome),
    Bare(AutomationRunRecord),
}

/// Canonical project-level Dark Factory autonomy modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactoryAutonomyMode {
    Manual,
    #[default]
    Assisted,
    SoftwareFactory,
    DarkFactory,
}

impl FactoryAutonomyMode {
    /// All supported Dark Factory autonomy modes in ascending autonomy order.
    pub const ALL: [Self; 4] = [
        Self::Manual,
        Self::Assisted,
        Self::SoftwareFactory,
        Self::DarkFactory,
    ];

    /// Canonical wire string used by `PUT /api/projects/:id/autonomy` and `projects.autonomy_mode`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Assisted => "assisted",
            Self::SoftwareFactory => "software_factory",
            Self::DarkFactory => "dark_factory",
        }
    }

    /// Parses a wire string into a canonical [`FactoryAutonomyMode`].
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "manual" => Some(Self::Manual),
            "assisted" => Some(Self::Assisted),
            "software_factory" | "autopilot" => Some(Self::SoftwareFactory),
            "dark_factory" => Some(Self::DarkFactory),
            _ => None,
        }
    }

    /// Plain Korean label displayed on Dark Factory controls.
    pub const fn label_ko(self) -> &'static str {
        match self {
            Self::Manual => "수동",
            Self::Assisted => "보조",
            Self::SoftwareFactory => "소프트웨어 팩토리",
            Self::DarkFactory => "다크 팩토리",
        }
    }
}

/// Factory loop state returned in `/api/projects/:id/factory`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryLoopRecord {
    #[serde(default, deserialize_with = "null_as_default")]
    pub project_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default, rename = "loop")]
    pub loop_data: Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: String,
}

pub const DEFAULT_MAX_CONCURRENT_BUILDS: u32 = 1;
pub const MAX_FACTORY_FIX_ATTEMPTS: u32 = 2;
pub const DEFAULT_MAX_FIX_ATTEMPTS: u32 = MAX_FACTORY_FIX_ATTEMPTS;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryTuningSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spot_check_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learn_from_reviews: Option<bool>,
}

impl FactoryTuningSettings {
    pub fn from_loop_data(loop_data: &Value) -> Self {
        let Some(tuning) = loop_data.get("tuning").and_then(Value::as_object) else {
            return Self::default();
        };
        let spot_check_percent = tuning
            .get("spotCheckPercent")
            .and_then(Value::as_u64)
            .filter(|n| *n <= 100)
            .map(|n| n as u8);
        let learn_from_reviews = tuning.get("learnFromReviews").and_then(Value::as_bool);
        Self {
            spot_check_percent,
            learn_from_reviews,
        }
    }

    pub fn effective_learn_from_reviews(&self) -> bool {
        self.learn_from_reviews.unwrap_or(true)
    }

    pub fn is_empty(&self) -> bool {
        self.spot_check_percent.is_none() && self.learn_from_reviews.is_none()
    }
}

pub fn sanitize_factory_limits_payload(raw: &Value) -> Value {
    let mut filtered = filter_known_factory_limit_keys(raw);
    if let Some(map) = filtered.as_object_mut() {
        map.remove("autoMerge");
    }
    filtered
}

pub fn build_factory_autonomy_patch(
    mode: FactoryAutonomyMode,
    limits: Option<&Value>,
    tuning: Option<&FactoryTuningSettings>,
) -> Result<Value, DeskError> {
    let mut body = serde_json::Map::new();
    body.insert("mode".to_string(), Value::String(mode.as_str().to_string()));
    if let Some(raw_limits) = limits
        && !raw_limits.is_null()
    {
        let Some(raw_map) = raw_limits.as_object() else {
            return Err(DeskError::InvalidConfig(
                "limits must be an object".to_string(),
            ));
        };
        if let Some(value) = raw_map.get("maxFixAttempts").filter(|v| !v.is_null())
            && !value
                .as_u64()
                .is_some_and(|n| n <= u64::from(MAX_FACTORY_FIX_ATTEMPTS))
        {
            return Err(DeskError::InvalidConfig(format!(
                "maxFixAttempts must be an integer between 0 and {MAX_FACTORY_FIX_ATTEMPTS}"
            )));
        }
        if let Some(value) = raw_map.get("maxConcurrentBuilds").filter(|v| !v.is_null())
            && !value
                .as_u64()
                .is_some_and(|n| n >= 1 && u32::try_from(n).is_ok())
        {
            return Err(DeskError::InvalidConfig(
                "maxConcurrentBuilds must be a positive integer".to_string(),
            ));
        }
        let sanitized = sanitize_factory_limits_payload(raw_limits);
        if sanitized.as_object().is_some_and(|m| !m.is_empty()) {
            body.insert("limits".to_string(), sanitized);
        }
    }
    if let Some(tuning_settings) = tuning
        && !tuning_settings.is_empty()
    {
        if let Some(percent) = tuning_settings.spot_check_percent
            && percent > 100
        {
            return Err(DeskError::InvalidConfig(
                "tuning.spotCheckPercent must be an integer between 0 and 100".to_string(),
            ));
        }
        let raw_tuning = serde_json::to_value(tuning_settings)
            .map_err(|err| DeskError::InvalidConfig(err.to_string()))?;
        let sanitized = filter_known_factory_tuning_keys(&raw_tuning);
        if sanitized.as_object().is_some_and(|m| !m.is_empty()) {
            body.insert("tuning".to_string(), sanitized);
        }
    }
    Ok(Value::Object(body))
}

impl FactoryLoopRecord {
    pub fn spend_today_usd(&self) -> Option<f64> {
        self.loop_data
            .get("spendToday")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| if v == 0.0 { 0.0 } else { v })
    }

    pub fn paused_reason(&self) -> Option<&str> {
        self.loop_data
            .get("pausedReason")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn limits(&self) -> Option<&Value> {
        self.loop_data.get("limits").filter(|v| v.is_object())
    }

    pub fn tuning(&self) -> FactoryTuningSettings {
        FactoryTuningSettings::from_loop_data(&self.loop_data)
    }
}

/// Factory work item record returned in `/api/projects/:id/factory`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryItemRecord {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub stage: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub work_key: String,
    #[serde(default)]
    pub item: Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: String,
}

fn deserialize_strict_enum_str<'de, D, T>(
    deserializer: D,
    parse: fn(&str) -> T,
    fallback: T,
) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match Value::deserialize(deserializer)? {
        Value::String(s) => parse(&s),
        _ => fallback,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PostMergeResult {
    Watching,
    Passed,
    Failed,
    #[default]
    Unknown,
}

impl PostMergeResult {
    fn from_wire_str(raw: &str) -> Self {
        match raw {
            "watching" => Self::Watching,
            "passed" => Self::Passed,
            "failed" => Self::Failed,
            _ => Self::Unknown,
        }
    }
}

impl<'de> Deserialize<'de> for PostMergeResult {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_strict_enum_str(deserializer, Self::from_wire_str, Self::Unknown)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PostMergeSignalSource {
    Ci,
    Deployment,
    Health,
    #[default]
    Unknown,
}

impl PostMergeSignalSource {
    fn from_wire_str(raw: &str) -> Self {
        match raw {
            "ci" => Self::Ci,
            "deployment" => Self::Deployment,
            "health" => Self::Health,
            _ => Self::Unknown,
        }
    }
}

impl<'de> Deserialize<'de> for PostMergeSignalSource {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_strict_enum_str(deserializer, Self::from_wire_str, Self::Unknown)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PostMergeRevertCheck {
    Pending,
    Exact,
    Different,
    Conflict,
    #[default]
    Unknown,
}

impl PostMergeRevertCheck {
    fn from_wire_str(raw: &str) -> Self {
        match raw {
            "pending" => Self::Pending,
            "exact" => Self::Exact,
            "different" => Self::Different,
            "conflict" => Self::Conflict,
            _ => Self::Unknown,
        }
    }
}

impl<'de> Deserialize<'de> for PostMergeRevertCheck {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_strict_enum_str(deserializer, Self::from_wire_str, Self::Unknown)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PostMergeHumanReason {
    RepoChanged,
    PreviousNotGreen,
    LaterMerge,
    MigrationChanged,
    ProtectedPath,
    IsRevert,
    MultiCommitRebase,
    GhUnavailable,
    GhPermission,
    Conflict,
    CreateFailed,
    RevertClosed,
    #[default]
    Unknown,
}

impl PostMergeHumanReason {
    fn from_wire_str(raw: &str) -> Self {
        match raw {
            "repo_changed" => Self::RepoChanged,
            "previous_not_green" => Self::PreviousNotGreen,
            "later_merge" => Self::LaterMerge,
            "migration_changed" => Self::MigrationChanged,
            "protected_path" => Self::ProtectedPath,
            "is_revert" => Self::IsRevert,
            "multi_commit_rebase" => Self::MultiCommitRebase,
            "gh_unavailable" => Self::GhUnavailable,
            "gh_permission" => Self::GhPermission,
            "conflict" => Self::Conflict,
            "create_failed" => Self::CreateFailed,
            "revert_closed" => Self::RevertClosed,
            _ => Self::Unknown,
        }
    }
}

impl<'de> Deserialize<'de> for PostMergeHumanReason {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_strict_enum_str(deserializer, Self::from_wire_str, Self::Unknown)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostMergeRevert {
    pub number: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub url: String,
    #[serde(default)]
    pub check: PostMergeRevertCheck,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostMergeState {
    #[serde(default)]
    pub result: PostMergeResult,
    #[serde(default)]
    pub source: Option<PostMergeSignalSource>,
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub until: Option<String>,
    #[serde(default)]
    pub human_reason: Option<PostMergeHumanReason>,
    #[serde(default)]
    pub deployment_record: Option<String>,
    #[serde(default)]
    pub revert: Option<PostMergeRevert>,
}

impl PostMergeState {
    pub fn from_json_value(raw: &Value) -> Self {
        let Some(obj) = raw.as_object() else {
            return Self::default();
        };
        let result = match obj.get("result") {
            Some(Value::String(s)) => PostMergeResult::from_wire_str(s),
            _ => PostMergeResult::Unknown,
        };
        let source = match obj.get("source") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(PostMergeSignalSource::from_wire_str(s)),
            Some(_) => Some(PostMergeSignalSource::Unknown),
        };
        let human_reason = match obj.get("humanReason") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(PostMergeHumanReason::from_wire_str(s)),
            Some(_) => Some(PostMergeHumanReason::Unknown),
        };
        let since = obj
            .get("since")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let until = obj
            .get("until")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let deployment_record = obj
            .get("deploymentRecord")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let revert = match obj.get("revert") {
            Some(Value::Object(rev_obj)) => {
                rev_obj
                    .get("number")
                    .and_then(Value::as_u64)
                    .map(|number| PostMergeRevert {
                        number,
                        url: rev_obj
                            .get("url")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        check: match rev_obj.get("check") {
                            Some(Value::String(s)) => PostMergeRevertCheck::from_wire_str(s),
                            _ => PostMergeRevertCheck::Unknown,
                        },
                    })
            }
            _ => None,
        };
        Self {
            result,
            source,
            since,
            until,
            human_reason,
            deployment_record,
            revert,
        }
    }

    pub fn has_no_deployment_record(&self) -> bool {
        self.deployment_record.as_deref() == Some("none")
    }
}

impl<'de> Deserialize<'de> for PostMergeState {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        Ok(Self::from_json_value(&raw))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PostMergeWatchSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub environments: Vec<String>,
    #[serde(default)]
    pub health_url: Option<String>,
    #[serde(default)]
    pub migration_paths: Option<Vec<String>>,
}

impl PostMergeWatchSettings {
    pub fn from_limits(limits: Option<&Value>) -> Option<Self> {
        let raw = limits?.get("postMergeWatch")?;
        if !raw.is_object() {
            return None;
        }
        serde_json::from_value(raw.clone()).ok()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactorySpecApproval {
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub rounds: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactorySpecDecisionRequest {
    pub decision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

impl FactoryItemRecord {
    pub fn pending_spot_check_at(&self) -> Option<&str> {
        pending_spot_check_sample(&self.item["spotCheck"])
            .filter(|at| chrono::DateTime::parse_from_rfc3339(at).is_ok())
    }

    pub fn spec_approval(&self) -> Option<FactorySpecApproval> {
        let raw = self.item.get("specApproval")?;
        if !raw.is_object() {
            return None;
        }
        serde_json::from_value(raw.clone()).ok()
    }

    pub fn spec_decision_version(&self) -> Option<String> {
        self.spec_approval()
            .and_then(|spec| non_empty_trimmed(spec.requested_at.as_deref()))
            .or_else(|| non_empty_trimmed(Some(self.updated_at.as_str())))
    }

    pub fn post_merge(&self) -> Option<PostMergeState> {
        let raw = self.item.get("postMerge")?;
        if raw.is_null() {
            return None;
        }
        Some(PostMergeState::from_json_value(raw))
    }

    pub fn fix_attempts(&self) -> u32 {
        self.item
            .get("fixAttempts")
            .or_else(|| self.item.get("fix_attempts"))
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0)
    }

    pub fn max_fix_attempts(&self) -> Option<u32> {
        self.item
            .get("maxFixAttempts")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .map(|v| v.min(MAX_FACTORY_FIX_ATTEMPTS))
    }
}

/// Factory digest record returned in `/api/projects/:id/factory`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryDigestRecord {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub day: String,
    #[serde(default)]
    pub digest: Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub created_at: String,
}

/// Factory lesson record returned in `/api/projects/:id/factory`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryLessonRecord {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub key: String,
    #[serde(default)]
    pub lesson: Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub last_seen_at: String,
}

/// Combined Factory project state returned by `GET /api/projects/:id/factory`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryProjectState {
    pub start_throttle: Option<FactoryStartThrottle>,
    pub worker_refusal: Option<FactoryWorkerRefusal>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub project_id: String,
    #[serde(default, rename = "loop")]
    pub loop_state: Option<FactoryLoopRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub items: Vec<FactoryItemRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub held: Vec<FactoryItemRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub digests: Vec<FactoryDigestRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub lessons: Vec<FactoryLessonRecord>,
    #[serde(default)]
    pub worker: Option<FactoryWorkerStatus>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryWorkerStatus {
    #[serde(default)]
    pub attached: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub reason: String,
}

/// Builder or reviewer scorecard metrics row.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScorecardParticipantRow {
    #[serde(default, deserialize_with = "null_as_default")]
    pub key: String,
    #[serde(default)]
    pub finished: i64,
    #[serde(default)]
    pub merged: i64,
    #[serde(default)]
    pub failed: i64,
}

/// Factory scorecard returned by `GET /api/projects/:id/factory/scorecard`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryScorecardStageDuration {
    #[serde(default, deserialize_with = "null_as_default")]
    pub stage: String,
    #[serde(default)]
    pub item_count: i64,
    #[serde(default)]
    pub total_duration_ms: i64,
    #[serde(default)]
    pub avg_duration_ms: i64,
    #[serde(default)]
    pub median_duration_ms: i64,
    #[serde(default)]
    pub max_duration_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryScorecard {
    #[serde(default, deserialize_with = "null_as_default")]
    pub project_id: String,
    #[serde(default)]
    pub days: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub since: String,
    #[serde(default)]
    pub finished: i64,
    #[serde(default)]
    pub merged: i64,
    #[serde(default)]
    pub failed: i64,
    #[serde(default)]
    pub first_pass: i64,
    #[serde(default)]
    pub revise_rounds: i64,
    #[serde(default)]
    pub reverted: i64,
    #[serde(default)]
    pub spot_checked: i64,
    #[serde(default)]
    pub spot_problems: i64,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub builders: Vec<ScorecardParticipantRow>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub reviewers: Vec<ScorecardParticipantRow>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub stage_durations: Vec<FactoryScorecardStageDuration>,
}

/// Project vision document payload returned by `GET/PUT /api/projects/:id/vision`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectVisionResponse {
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub project_id: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub exists: Option<bool>,
    #[serde(default)]
    pub vision: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProjectVisionSave {
    Saved(ProjectVisionResponse),
    NotSaved(ProjectVisionResponse),
}

pub fn parse_vision_conflict(err: &DeskError) -> Option<ProjectVisionResponse> {
    let DeskError::HttpStatus {
        status: 409,
        message,
    } = err
    else {
        return None;
    };
    if err.api_error_code().as_deref() != Some("vision_conflict") {
        return None;
    }
    serde_json::from_str::<ProjectVisionResponse>(message).ok()
}

impl ProjectVisionResponse {
    /// Extracts plain markdown text from either a string or nested object vision payload.
    pub fn vision_text(&self) -> String {
        if let Some(text) = self.vision.as_str() {
            return text.to_string();
        }
        if let Some(text) = self
            .vision
            .get("vision")
            .or_else(|| self.vision.get("markdown"))
            .or_else(|| self.vision.get("content"))
            .and_then(Value::as_str)
        {
            return text.to_string();
        }
        String::new()
    }
}

/// Request payload for `POST /api/projects/:id/factory/admit`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryAdmitRequest {
    pub work_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Incident draft or triage action record persisted under `/api/af/incidents`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentRecordEntry {
    #[serde(default, alias = "draft_id", deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub action: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: String,
    #[serde(default)]
    pub data: Value,
}

fn non_empty_trimmed_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn entry_from_incident_value(val: &Value) -> Option<IncidentRecordEntry> {
    let id = non_empty_trimmed_str(val.get("id"))
        .or_else(|| non_empty_trimmed_str(val.get("draftId")))
        .or_else(|| non_empty_trimmed_str(val.get("draft_id")))?
        .to_string();
    let action = non_empty_trimmed_str(val.get("action"))
        .unwrap_or_default()
        .to_string();
    let updated_at = non_empty_trimmed_str(val.get("updatedAt"))
        .or_else(|| non_empty_trimmed_str(val.get("updated_at")))
        .unwrap_or_default()
        .to_string();
    let mut data_map = val
        .get("data")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for key in [
        "summary",
        "title",
        "description",
        "body",
        "target",
        "projectId",
        "linkedIssue",
    ] {
        if non_empty_trimmed_str(data_map.get(key)).is_none()
            && let Some(text) = non_empty_trimmed_str(val.get(key))
        {
            data_map.insert(key.to_string(), Value::String(text.to_string()));
        }
    }
    Some(IncidentRecordEntry {
        id,
        action,
        updated_at,
        data: Value::Object(data_map),
    })
}

fn merge_incident_record(base: &mut IncidentRecordEntry, extra: &IncidentRecordEntry) {
    if base.action.trim().is_empty() && !extra.action.trim().is_empty() {
        base.action = extra.action.clone();
    }
    if base.updated_at.trim().is_empty() && !extra.updated_at.trim().is_empty() {
        base.updated_at = extra.updated_at.clone();
    }
    if let Some(extra_obj) = extra.data.as_object() {
        if !base.data.is_object() {
            base.data = Value::Object(serde_json::Map::new());
        }
        if let Some(base_obj) = base.data.as_object_mut() {
            for (k, v) in extra_obj {
                if non_empty_trimmed_str(base_obj.get(k)).is_none() && !v.is_null() {
                    let is_empty_str = v.as_str().is_some_and(|s| s.trim().is_empty());
                    if !is_empty_str || !base_obj.contains_key(k) {
                        base_obj.insert(k.clone(), v.clone());
                    }
                }
            }
        }
    }
}

impl IncidentRecordEntry {
    pub fn resolved_summary(&self) -> Option<&str> {
        ["summary", "title", "description", "body", "target"]
            .into_iter()
            .find_map(|key| non_empty_trimmed_str(self.data.get(key)))
            .or_else(|| self.data.as_str().map(str::trim).filter(|s| !s.is_empty()))
    }

    pub fn resolved_target(&self) -> Option<&str> {
        non_empty_trimmed_str(self.data.get("target"))
            .or_else(|| non_empty_trimmed_str(self.data.get("linkedIssue")))
    }
}

fn deserialize_incident_drafts<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, IncidentRecordEntry>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<Value>::deserialize(deserializer)?;
    let mut out = BTreeMap::new();
    match raw {
        None | Some(Value::Null) => Ok(out),
        Some(Value::Object(map)) => {
            for (key, val) in map {
                if let Some(mut entry) = entry_from_incident_value(&val) {
                    if entry.id.trim().is_empty() {
                        entry.id = key.clone();
                    }
                    out.insert(key, entry);
                } else {
                    let mut entry: IncidentRecordEntry =
                        serde_json::from_value(val).map_err(serde::de::Error::custom)?;
                    if entry.id.trim().is_empty() {
                        entry.id = key.clone();
                    }
                    out.insert(key, entry);
                }
            }
            Ok(out)
        }
        Some(Value::Array(items)) => {
            for val in items {
                if let Some(entry) = entry_from_incident_value(&val) {
                    out.insert(entry.id.clone(), entry);
                } else {
                    let entry: IncidentRecordEntry =
                        serde_json::from_value(val).map_err(serde::de::Error::custom)?;
                    if !entry.id.trim().is_empty() {
                        out.insert(entry.id.clone(), entry);
                    }
                }
            }
            Ok(out)
        }
        Some(_) => Err(serde::de::Error::custom(
            "drafts must be a JSON object, array, or null",
        )),
    }
}

/// Incidents store response returned by `GET /api/af/incidents`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentsStoreResponse {
    #[serde(default, deserialize_with = "null_as_default")]
    pub incidents: Vec<Value>,
    #[serde(default, deserialize_with = "deserialize_incident_drafts")]
    pub drafts: BTreeMap<String, IncidentRecordEntry>,
    #[serde(default)]
    pub publish_supported: bool,
}

impl IncidentsStoreResponse {
    pub fn merged_records(&self) -> Vec<IncidentRecordEntry> {
        let mut by_id = BTreeMap::new();
        for (key, entry) in &self.drafts {
            let mut normalized = entry.clone();
            if normalized.id.trim().is_empty() {
                normalized.id = key.clone();
            }
            if !normalized.id.trim().is_empty() {
                by_id.insert(normalized.id.clone(), normalized);
            }
        }
        for raw in &self.incidents {
            let Some(inc_entry) = entry_from_incident_value(raw) else {
                continue;
            };
            match by_id.get_mut(&inc_entry.id) {
                Some(existing) => merge_incident_record(existing, &inc_entry),
                None => {
                    by_id.insert(inc_entry.id.clone(), inc_entry);
                }
            }
        }
        by_id.into_values().collect()
    }

    pub fn upsert_record_value(&mut self, val: &Value) {
        if let Some(entry) = entry_from_incident_value(val) {
            let id = entry.id.clone();
            let existing_pos = self.incidents.iter().position(|item| {
                non_empty_trimmed_str(item.get("id"))
                    .or_else(|| non_empty_trimmed_str(item.get("draftId")))
                    .or_else(|| non_empty_trimmed_str(item.get("draft_id")))
                    == Some(id.as_str())
            });
            if let Some(pos) = existing_pos
                && let Some(inc_entry) = entry_from_incident_value(&self.incidents[pos])
            {
                match self.drafts.get_mut(&id) {
                    Some(existing) => merge_incident_record(existing, &inc_entry),
                    None => {
                        self.drafts.insert(id.clone(), inc_entry);
                    }
                }
            }
            match self.drafts.get_mut(&id) {
                Some(existing) => {
                    if !entry.action.trim().is_empty() {
                        existing.action = entry.action.clone();
                    }
                    if !entry.updated_at.trim().is_empty() {
                        existing.updated_at = entry.updated_at.clone();
                    }
                    if let Some(new_obj) = entry.data.as_object() {
                        if !existing.data.is_object() {
                            existing.data = Value::Object(serde_json::Map::new());
                        }
                        if let Some(old_obj) = existing.data.as_object_mut() {
                            for (k, v) in new_obj {
                                if !v.is_null() && !v.as_str().is_some_and(|s| s.trim().is_empty())
                                {
                                    old_obj.insert(k.clone(), v.clone());
                                }
                            }
                        }
                    }
                }
                None => {
                    self.drafts.insert(id.clone(), entry);
                }
            }
            let synced_val = self
                .drafts
                .get(&id)
                .and_then(|merged| serde_json::to_value(merged).ok())
                .unwrap_or_else(|| val.clone());
            if let Some(pos) = existing_pos {
                self.incidents[pos] = synced_val;
            } else {
                self.incidents.push(synced_val);
            }
        }
    }
}

/// Response returned by `POST /api/af/incidents/:action`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentActionResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default)]
    pub record: Value,
}

/// Studio record returned by `/api/studios`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioRecord {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub tags: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub sessions: Vec<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub deliverables: Vec<StudioDeliverableRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: String,
}

/// Studio deliverable artifact returned in `/api/studios/:id/deliverables` and `/api/studios/vault`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioDeliverableRecord {
    #[serde(default, deserialize_with = "null_as_default")]
    pub artifact_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub studio_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub verification_status: String,
    #[serde(default)]
    pub sign_off: Option<Value>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: String,
}

impl StudioDeliverableRecord {
    /// Returns the canonical artifact identifier regardless of whether `artifactId` or `id` was set.
    pub fn resolved_id(&self) -> &str {
        if !self.artifact_id.is_empty() {
            &self.artifact_id
        } else {
            &self.id
        }
    }

    /// Returns a human-readable deliverable display name.
    pub fn display_name(&self) -> &str {
        self.title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.filename.as_deref().filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| self.resolved_id())
    }
}

/// Studio recipe record returned by `/api/studios/recipes`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioRecipeRecord {
    #[serde(default, deserialize_with = "null_as_default")]
    pub recipe_id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cloned_from: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub created_at: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: String,
}

impl StudioRecipeRecord {
    /// Returns the recipe display title.
    pub fn display_title(&self) -> &str {
        self.title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.name.as_deref().filter(|s| !s.trim().is_empty()))
            .unwrap_or(&self.recipe_id)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StudiosListEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    studios: Vec<StudioRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecipesListEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    recipes: Vec<StudioRecipeRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecipeEnvelope {
    recipe: StudioRecipeRecord,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StudioDeliverablesEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    deliverables: Vec<StudioDeliverableRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeliverableEnvelope {
    deliverable: StudioDeliverableRecord,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VaultEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    items: Vec<StudioDeliverableRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkSessionMode {
    Ideation,
    General,
    Doc,
}

impl ThinkSessionMode {
    pub const ALL: [Self; 3] = [Self::Ideation, Self::General, Self::Doc];

    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ideation" => Some(Self::Ideation),
            "general" => Some(Self::General),
            "doc" => Some(Self::Doc),
            _ => None,
        }
    }

    pub const fn as_wire_str(self) -> &'static str {
        match self {
            Self::Ideation => "ideation",
            Self::General => "general",
            Self::Doc => "doc",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkLensKind {
    FreeBrainstorm,
    DevilsAdvocate,
    Decision2x2,
    WritingPlanning,
    LifeCareerOps,
}

impl ThinkLensKind {
    pub const ALL: [Self; 5] = [
        Self::FreeBrainstorm,
        Self::DevilsAdvocate,
        Self::Decision2x2,
        Self::WritingPlanning,
        Self::LifeCareerOps,
    ];

    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "free_brainstorm" => Some(Self::FreeBrainstorm),
            "devils_advocate" => Some(Self::DevilsAdvocate),
            "decision_2x2" => Some(Self::Decision2x2),
            "writing_planning" => Some(Self::WritingPlanning),
            "life_career_ops" => Some(Self::LifeCareerOps),
            _ => None,
        }
    }

    pub const fn as_wire_str(self) -> &'static str {
        match self {
            Self::FreeBrainstorm => "free_brainstorm",
            Self::DevilsAdvocate => "devils_advocate",
            Self::Decision2x2 => "decision_2x2",
            Self::WritingPlanning => "writing_planning",
            Self::LifeCareerOps => "life_career_ops",
        }
    }
}

/// Request payload for starting a Think-mode everyday session via `POST /api/sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartThinkSessionRequest {
    pub session_mode: String,
    pub lens: String,
    pub text: String,
}

#[derive(Serialize)]
struct ThinkInput<'a> {
    text: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StartThinkSessionWire<'a> {
    project_id: Option<&'a str>,
    role: &'a str,
    session_mode: &'a str,
    lens: &'a str,
    input: ThinkInput<'a>,
}

/// Request payload for `POST /api/sessions/:id/git/commit`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitRequest {
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_all: Option<bool>,
}

/// Response returned by `POST /api/sessions/:id/git/commit`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub sha: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub commit_sha: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub message: String,
}

/// Request payload for `POST /api/sessions/:id/git/push`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPushRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force_with_lease: Option<bool>,
}

/// Response returned by `POST /api/sessions/:id/git/push`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPushResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    pub remote: String,
    #[serde(default)]
    pub branch: Option<String>,
}

/// Project GitHub issue record returned by `GET /api/projects/:id/github/issues`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubIssueRecord {
    #[serde(default, deserialize_with = "null_as_default")]
    pub project_id: String,
    #[serde(default)]
    pub number: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub title: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub url: String,
    #[serde(default)]
    pub labels: Value,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub comments: i64,
    #[serde(default)]
    pub updated_at: String,
}

/// Project GitHub pull request record returned by `GET /api/projects/:id/github/prs`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubPrRecord {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub project_id: String,
    #[serde(default)]
    pub number: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub title: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub url: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub head_branch: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub base_branch: String,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub checks: Option<Value>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub review_decision: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub mergeable: String,
    #[serde(default)]
    pub updated_at: String,
}

/// Request payload for `POST /api/projects/:id/github/issues`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertGithubIssueRequest {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<i64>,
}

/// GitHub connection status returned by `GET /api/github/connection`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubConnectionStatus {
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub account: Option<Value>,
    #[serde(default)]
    pub message: Option<String>,
}

/// Sync state metadata returned by `POST /api/projects/:id/github/sync` and list endpoints.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubSyncStatusRecord {
    #[serde(default, deserialize_with = "null_as_default")]
    pub project_id: String,
    #[serde(default)]
    pub last_sync_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub interval_ms: i64,
    #[serde(default)]
    pub next_sync_at: Option<String>,
}

/// Response returned by `POST /api/prs/:id/merge`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeGithubPrResponse {
    #[serde(default)]
    pub merged: bool,
    #[serde(default)]
    pub sha: Option<String>,
    #[serde(default)]
    pub pr: Option<GithubPrRecord>,
}

/// Project GitHub issues envelope returned by `GET /api/projects/:id/github/issues`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubIssuesResponse {
    #[serde(default)]
    pub connection: Option<GithubConnectionStatus>,
    #[serde(default)]
    pub sync: Option<GithubSyncStatusRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub issues: Vec<GithubIssueRecord>,
}

/// Project GitHub PRs envelope returned by `GET /api/projects/:id/github/prs`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubPrsResponse {
    #[serde(default)]
    pub connection: Option<GithubConnectionStatus>,
    #[serde(default)]
    pub sync: Option<GithubSyncStatusRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub prs: Vec<GithubPrRecord>,
}

impl DeskClient {
    /// Lists all automations via `GET /api/automations`, decoding both direct array and envelope shapes.
    pub async fn list_all_automations(
        &self,
        bot_id: Option<&str>,
    ) -> Result<Vec<AutomationRecord>, DeskError> {
        let mut url = self.config().http_url("api/automations")?;
        if let Some(bid) = bot_id.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("botId", bid);
        }
        let wire: AutomationsWire = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        match wire {
            AutomationsWire::Direct(items) => Ok(items),
            AutomationsWire::Envelope { automations } => {
                let mut out = Vec::with_capacity(automations.len());
                for item in automations {
                    if let Some(inner) = item.get("automation") {
                        out.push(serde_json::from_value(inner.clone())?);
                    } else {
                        out.push(serde_json::from_value(item)?);
                    }
                }
                Ok(out)
            }
        }
    }

    /// Creates an automation via `POST /api/automations`.
    pub async fn create_automation(
        &self,
        request: &CreateAutomationRequest,
    ) -> Result<AutomationRecord, DeskError> {
        let url = self.config().http_url("api/automations")?;
        self.bots_send_json(Method::POST, url, Some(request)).await
    }

    /// Fetches a single automation via `GET /api/automations/:id`.
    pub async fn get_automation(&self, automation_id: &str) -> Result<AutomationRecord, DeskError> {
        let encoded = validate_segment(automation_id, "automation_id")?;
        let url = self
            .config()
            .http_url(&format!("api/automations/{encoded}"))?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Updates an automation via `PATCH /api/automations/:id`.
    pub async fn update_automation(
        &self,
        automation_id: &str,
        patch: &UpdateAutomationRequest,
    ) -> Result<AutomationRecord, DeskError> {
        let encoded = validate_segment(automation_id, "automation_id")?;
        let url = self
            .config()
            .http_url(&format!("api/automations/{encoded}"))?;
        self.bots_send_json(Method::PATCH, url, Some(patch)).await
    }

    /// Deletes an automation via `DELETE /api/automations/:id`.
    pub async fn delete_automation(&self, automation_id: &str) -> Result<Value, DeskError> {
        let encoded = validate_segment(automation_id, "automation_id")?;
        let url = self
            .config()
            .http_url(&format!("api/automations/{encoded}"))?;
        self.bots_send_json(Method::DELETE, url, Option::<&()>::None)
            .await
    }

    /// Enables or disables an automation via `POST /api/automations/:id/{enable|disable}`.
    pub async fn toggle_automation_enabled(
        &self,
        automation_id: &str,
        enabled: bool,
    ) -> Result<AutomationRecord, DeskError> {
        let encoded = validate_segment(automation_id, "automation_id")?;
        let action = if enabled { "enable" } else { "disable" };
        let url = self
            .config()
            .http_url(&format!("api/automations/{encoded}/{action}"))?;
        let body = json!({});
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Duplicates an automation via `POST /api/automations/:id/duplicate`.
    pub async fn duplicate_automation(
        &self,
        automation_id: &str,
    ) -> Result<AutomationRecord, DeskError> {
        let encoded = validate_segment(automation_id, "automation_id")?;
        let url = self
            .config()
            .http_url(&format!("api/automations/{encoded}/duplicate"))?;
        let body = json!({});
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Triggers an automation run via `POST /api/automations/:id/run`.
    pub async fn trigger_automation_run(
        &self,
        automation_id: &str,
        project_id: Option<&str>,
    ) -> Result<RunAutomationOutcome, DeskError> {
        let encoded = validate_segment(automation_id, "automation_id")?;
        let url = self
            .config()
            .http_url(&format!("api/automations/{encoded}/run"))?;
        let body = match project_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(pid) => json!({ "projectId": pid }),
            None => json!({}),
        };
        let wire: TriggerAutomationRunWire =
            self.bots_send_json(Method::POST, url, Some(&body)).await?;
        Ok(match wire {
            TriggerAutomationRunWire::Envelope(outcome) => outcome,
            TriggerAutomationRunWire::Bare(run) => {
                let session_id = run.session_id.clone();
                RunAutomationOutcome::Started { run, session_id }
            }
        })
    }

    /// Lists automation run history via `GET /api/automations/runs`.
    pub async fn list_automation_runs(
        &self,
        limit: usize,
    ) -> Result<Vec<AutomationRunRecord>, DeskError> {
        let mut url = self.config().http_url("api/automations/runs")?;
        url.query_pairs_mut()
            .append_pair("limit", &limit.max(1).to_string());
        let wire: AutomationRunsWire = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        match wire {
            AutomationRunsWire::Direct(runs) => Ok(runs),
            AutomationRunsWire::Envelope { runs } => Ok(runs),
        }
    }

    /// Cancels a queued or active automation run via `POST /api/automations/runs/:id/cancel`.
    pub async fn cancel_automation_run(
        &self,
        run_id: &str,
    ) -> Result<AutomationRunRecord, DeskError> {
        let encoded = validate_segment(run_id, "run_id")?;
        let url = self
            .config()
            .http_url(&format!("api/automations/runs/{encoded}/cancel"))?;
        let body = json!({});
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Exports all automations via `GET /api/automations/export`.
    pub async fn export_automations(&self) -> Result<AutomationExportFile, DeskError> {
        let url = self.config().http_url("api/automations/export")?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Calls `POST /api/automations/import` with an arbitrary JSON bundle or payload.
    pub async fn import_automations(&self, payload: &Value) -> Result<Value, DeskError> {
        let url = self.config().http_url("api/automations/import")?;
        self.bots_send_json(Method::POST, url, Some(payload)).await
    }

    /// Fetches project automation settings via `GET /api/projects/:id/automations/settings`.
    pub async fn get_project_automation_settings(
        &self,
        project_id: &str,
    ) -> Result<ProjectAutomationSettings, DeskError> {
        let encoded = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{encoded}/automations/settings"))?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Updates project automation settings via `PATCH /api/projects/:id/automations/settings`.
    pub async fn set_project_automation_settings(
        &self,
        project_id: &str,
        enabled: bool,
    ) -> Result<ProjectAutomationSettings, DeskError> {
        let encoded = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{encoded}/automations/settings"))?;
        let body = json!({ "enabled": enabled });
        self.bots_send_json(Method::PATCH, url, Some(&body)).await
    }

    /// Fetches Factory project state via `GET /api/projects/:id/factory`.
    pub async fn get_factory_state(
        &self,
        project_id: &str,
    ) -> Result<FactoryProjectState, DeskError> {
        let encoded = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{encoded}/factory"))?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Fetches Factory scorecard via `GET /api/projects/:id/factory/scorecard`.
    pub async fn get_factory_scorecard(
        &self,
        project_id: &str,
        days: i64,
    ) -> Result<FactoryScorecard, DeskError> {
        let encoded = validate_segment(project_id, "project_id")?;
        let mut url = self
            .config()
            .http_url(&format!("api/projects/{encoded}/factory/scorecard"))?;
        url.query_pairs_mut()
            .append_pair("days", &days.clamp(1, 365).to_string());
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Updates project autonomy settings via `PUT /api/projects/:id/autonomy`.
    pub async fn set_project_autonomy(
        &self,
        project_id: &str,
        payload: &Value,
    ) -> Result<FactoryLoopRecord, DeskError> {
        let encoded = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{encoded}/autonomy"))?;
        self.bots_send_json(Method::PUT, url, Some(payload)).await
    }

    /// Triggers a Factory loop control action (`kill-switch`, `factory/resume`, `factory/tick`, `factory/scout`).
    pub async fn trigger_factory_control(
        &self,
        project_id: &str,
        action: &str,
        payload: Option<&Value>,
    ) -> Result<FactoryLoopRecord, DeskError> {
        let encoded = validate_segment(project_id, "project_id")?;
        let clean_action = match action {
            "kill-switch" | "factory/resume" | "factory/tick" | "factory/scout" => action,
            _ => {
                return Err(DeskError::InvalidConfig(format!(
                    "unsupported factory control action: {action}"
                )));
            }
        };
        let url = self
            .config()
            .http_url(&format!("api/projects/{encoded}/{clean_action}"))?;
        let default_body = json!({});
        self.bots_send_json(Method::POST, url, Some(payload.unwrap_or(&default_body)))
            .await
    }

    /// Admits a new Factory work item via `POST /api/projects/:id/factory/admit`.
    pub async fn admit_factory_item(
        &self,
        project_id: &str,
        request: &FactoryAdmitRequest,
    ) -> Result<FactoryItemRecord, DeskError> {
        let encoded = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{encoded}/factory/admit"))?;
        self.bots_send_json(Method::POST, url, Some(request)).await
    }

    /// Generates a Factory digest via `POST /api/projects/:id/factory/digest`.
    pub async fn create_factory_digest(
        &self,
        project_id: &str,
        day: Option<&str>,
    ) -> Result<FactoryDigestRecord, DeskError> {
        let encoded = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{encoded}/factory/digest"))?;
        let body = match day.map(str::trim).filter(|s| !s.is_empty()) {
            Some(d) => json!({ "day": d }),
            None => json!({}),
        };
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Retries a Factory item via `POST /api/projects/:id/factory/items/:itemId/retry`.
    pub async fn retry_factory_item(
        &self,
        project_id: &str,
        item_id: &str,
        mode: &str,
    ) -> Result<FactoryItemRecord, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let iid = validate_segment(item_id, "item_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{pid}/factory/items/{iid}/retry"))?;
        let body = json!({ "mode": mode });
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Dismisses a Factory item via `POST /api/projects/:id/factory/items/:itemId/dismiss`.
    pub async fn dismiss_factory_item(
        &self,
        project_id: &str,
        item_id: &str,
        reason: Option<&str>,
    ) -> Result<FactoryItemRecord, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let iid = validate_segment(item_id, "item_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{pid}/factory/items/{iid}/dismiss"))?;
        let body = match reason.map(str::trim).filter(|s| !s.is_empty()) {
            Some(r) => json!({ "reason": r }),
            None => json!({}),
        };
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Approves or requests changes on a Factory item spec via `POST /api/projects/:id/factory/items/:itemId/spec`.
    pub async fn decide_factory_item_spec(
        &self,
        project_id: &str,
        item_id: &str,
        decision: &str,
        feedback: Option<&str>,
        version: Option<&str>,
    ) -> Result<FactoryItemRecord, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let iid = validate_segment(item_id, "item_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{pid}/factory/items/{iid}/spec"))?;
        let body = FactorySpecDecisionRequest {
            decision: decision.to_string(),
            feedback: non_empty_trimmed(feedback),
            version: non_empty_trimmed(version),
        };
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Records a Factory spot-check outcome via `POST /api/projects/:id/factory/items/:itemId/spot-check`.
    pub async fn spot_check_factory_item(
        &self,
        project_id: &str,
        item_id: &str,
        state: &str,
        note: Option<&str>,
    ) -> Result<Value, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let iid = validate_segment(item_id, "item_id")?;
        let verdict = match state {
            "looks_good" => SpotCheckVerdict::LooksGood,
            "problem" => SpotCheckVerdict::Problem,
            _ => return Err(DeskError::InvalidConfig("Invalid spot-check state".into())),
        };
        let note = verdict
            .validated_note(note)
            .map_err(|message| DeskError::InvalidConfig(message.to_string()))?;
        let url = self.config().http_url(&format!(
            "api/projects/{pid}/factory/items/{iid}/spot-check"
        ))?;
        let body = json!({
            "state": verdict,
            "note": note,
        });
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Removes a Factory lesson via `DELETE /api/projects/:id/factory/lessons/:lessonId`.
    pub async fn delete_factory_lesson(
        &self,
        project_id: &str,
        lesson_id: &str,
    ) -> Result<Value, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let lid = validate_segment(lesson_id, "lesson_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{pid}/factory/lessons/{lid}"))?;
        self.bots_send_json(Method::DELETE, url, Option::<&()>::None)
            .await
    }

    /// Fetches project Vision document via `GET /api/projects/:id/vision`.
    pub async fn get_project_vision(
        &self,
        project_id: &str,
    ) -> Result<ProjectVisionResponse, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{pid}/vision"))?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Saves project Vision document via `PUT /api/projects/:id/vision`.
    pub async fn update_project_vision(
        &self,
        project_id: &str,
        vision: &str,
        expected_rev: Option<&str>,
    ) -> Result<ProjectVisionResponse, DeskError> {
        self.update_project_vision_with_rev(project_id, vision, expected_rev)
            .await
    }

    pub async fn update_project_vision_with_rev(
        &self,
        project_id: &str,
        vision: &str,
        expected_rev: Option<&str>,
    ) -> Result<ProjectVisionResponse, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{pid}/vision"))?;
        let clean_rev = expected_rev.map(str::trim).filter(|s| !s.is_empty());
        let body = match clean_rev {
            Some(rev) => json!({ "vision": vision, "expectedRev": rev }),
            None => json!({ "vision": vision }),
        };
        let mut request = self.authorized_request(Method::PUT, url)?;
        if let Some(rev) = clean_rev {
            let quoted = format!("\"{}\"", rev.trim_matches('"'));
            request = request.header(reqwest::header::IF_MATCH, quoted);
        }
        let response = request
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn save_project_vision(
        &self,
        project_id: &str,
        vision: &str,
        read: Option<&ProjectVisionResponse>,
    ) -> Result<ProjectVisionSave, DeskError> {
        let mut read = read.cloned();
        for _ in 0..2 {
            let Some(seen) = read else {
                break;
            };
            let saved = self
                .update_project_vision(project_id, vision, seen.rev.as_deref())
                .await;
            match saved {
                Err(err) if err.api_error_code().as_deref() == Some("vision_conflict") => {}
                saved => return saved.map(ProjectVisionSave::Saved),
            }
            let latest = self.get_project_vision(project_id).await?;
            if latest.vision_text() != seen.vision_text() {
                return Ok(ProjectVisionSave::NotSaved(latest));
            }
            read = Some(latest);
        }
        self.get_project_vision(project_id)
            .await
            .map(ProjectVisionSave::NotSaved)
    }

    /// Fetches incidents store via `GET /api/af/incidents`.
    pub async fn get_incidents_store(&self) -> Result<IncidentsStoreResponse, DeskError> {
        let url = self.config().http_url("api/af/incidents")?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Fetches a specific incident draft via `GET /api/af/incidents/drafts/:id`.
    pub async fn get_incident_draft(&self, draft_id: &str) -> Result<Value, DeskError> {
        let did = validate_segment(draft_id, "draft_id")?;
        let url = self
            .config()
            .http_url(&format!("api/af/incidents/drafts/{did}"))?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Posts an incident lifecycle or triage action to `POST /api/af/incidents/:action`.
    pub async fn post_incident_action(
        &self,
        action: &str,
        payload: &Value,
    ) -> Result<IncidentActionResponse, DeskError> {
        let valid = matches!(
            action,
            "report"
                | "forward-diagnostic"
                | "reassign"
                | "merge"
                | "split"
                | "link"
                | "publish-config"
                | "approve"
                | "publish"
                | "evaluate-reopen"
                | "tracking"
        );
        if !valid {
            return Err(DeskError::InvalidConfig(format!(
                "unsupported incident action: {action}"
            )));
        }
        let url = self
            .config()
            .http_url(&format!("api/af/incidents/{action}"))?;
        self.bots_send_json(Method::POST, url, Some(payload)).await
    }

    /// Lists studios via `GET /api/studios`.
    pub async fn list_studios(&self) -> Result<Vec<StudioRecord>, DeskError> {
        let url = self.config().http_url("api/studios")?;
        let env: StudiosListEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(env.studios)
    }

    /// Creates a studio via `POST /api/studios`.
    pub async fn create_studio(&self, payload: &Value) -> Result<StudioRecord, DeskError> {
        let url = self.config().http_url("api/studios")?;
        self.bots_send_json(Method::POST, url, Some(payload)).await
    }

    /// Fetches a studio's deliverables via `GET /api/studios/:id/deliverables`.
    pub async fn list_studio_deliverables(
        &self,
        studio_id: &str,
    ) -> Result<Vec<StudioDeliverableRecord>, DeskError> {
        let sid = validate_segment(studio_id, "studio_id")?;
        let url = self
            .config()
            .http_url(&format!("api/studios/{sid}/deliverables"))?;
        let env: StudioDeliverablesEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(env.deliverables)
    }

    /// Registers a deliverable in a studio via `POST /api/studios/:id/deliverables`.
    pub async fn create_studio_deliverable(
        &self,
        studio_id: &str,
        payload: &Value,
    ) -> Result<StudioDeliverableRecord, DeskError> {
        let sid = validate_segment(studio_id, "studio_id")?;
        let url = self
            .config()
            .http_url(&format!("api/studios/{sid}/deliverables"))?;
        let env: DeliverableEnvelope = self
            .bots_send_json(Method::POST, url, Some(payload))
            .await?;
        Ok(env.deliverable)
    }

    /// Signs off a studio deliverable via `POST /api/studios/:id/deliverables/:artifactId/sign-off`.
    pub async fn sign_off_studio_deliverable(
        &self,
        studio_id: &str,
        artifact_id: &str,
        reviewer: &str,
        note: Option<&str>,
    ) -> Result<StudioDeliverableRecord, DeskError> {
        let sid = validate_segment(studio_id, "studio_id")?;
        let aid = validate_segment(artifact_id, "artifact_id")?;
        let url = self
            .config()
            .http_url(&format!("api/studios/{sid}/deliverables/{aid}/sign-off"))?;
        let body = json!({
            "confirmedHuman": true,
            "reviewer": reviewer,
            "note": note,
        });
        let env: DeliverableEnvelope = self.bots_send_json(Method::POST, url, Some(&body)).await?;
        Ok(env.deliverable)
    }

    /// Lists studio recipes via `GET /api/studios/recipes`.
    pub async fn list_studio_recipes(&self) -> Result<Vec<StudioRecipeRecord>, DeskError> {
        let url = self.config().http_url("api/studios/recipes")?;
        let env: RecipesListEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(env.recipes)
    }

    /// Creates a studio recipe via `POST /api/studios/recipes`.
    pub async fn create_studio_recipe(
        &self,
        payload: &Value,
    ) -> Result<StudioRecipeRecord, DeskError> {
        let url = self.config().http_url("api/studios/recipes")?;
        self.bots_send_json(Method::POST, url, Some(payload)).await
    }

    /// Clones a studio recipe via `POST /api/studios/recipes/:id/clone`.
    pub async fn clone_studio_recipe(
        &self,
        recipe_id: &str,
        name: Option<&str>,
    ) -> Result<StudioRecipeRecord, DeskError> {
        let rid = validate_segment(recipe_id, "recipe_id")?;
        let url = self
            .config()
            .http_url(&format!("api/studios/recipes/{rid}/clone"))?;
        let body = match name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(n) => json!({ "name": n, "title": n }),
            None => json!({}),
        };
        let env: RecipeEnvelope = self.bots_send_json(Method::POST, url, Some(&body)).await?;
        Ok(env.recipe)
    }

    /// Fetches all vaulted studio deliverables via `GET /api/studios/vault`.
    pub async fn list_studio_vault(&self) -> Result<Vec<StudioDeliverableRecord>, DeskError> {
        let url = self.config().http_url("api/studios/vault")?;
        let env: VaultEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(env.items)
    }

    /// Starts a Think-mode everyday session via `POST /api/sessions`.
    pub async fn start_think_session(
        &self,
        request: &StartThinkSessionRequest,
    ) -> Result<StartSessionOutcome, DeskError> {
        let trimmed = request.text.trim();
        if trimmed.is_empty() {
            return Err(DeskError::InvalidConfig(
                "think prompt text must not be empty".to_string(),
            ));
        }
        let session_mode =
            ThinkSessionMode::from_wire_str(&request.session_mode).ok_or_else(|| {
                DeskError::InvalidConfig(format!(
                    "invalid think sessionMode: {}",
                    request.session_mode.trim()
                ))
            })?;
        let lens = ThinkLensKind::from_wire_str(&request.lens).ok_or_else(|| {
            DeskError::InvalidConfig(format!("invalid think lens: {}", request.lens.trim()))
        })?;
        let url = self.config().http_url("api/sessions")?;
        let wire = StartThinkSessionWire {
            project_id: None,
            role: "agent",
            session_mode: session_mode.as_wire_str(),
            lens: lens.as_wire_str(),
            input: ThinkInput { text: trimmed },
        };
        self.bots_send_json(Method::POST, url, Some(&wire)).await
    }

    /// Commits changes in a session workspace via `POST /api/sessions/:id/git/commit`.
    pub async fn git_commit_session(
        &self,
        session_id: &str,
        request: &GitCommitRequest,
    ) -> Result<GitCommitResponse, DeskError> {
        let sid = validate_segment(session_id, "session_id")?;
        if request.message.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "commit message must not be empty".to_string(),
            ));
        }
        let url = self
            .config()
            .http_url(&format!("api/sessions/{sid}/git/commit"))?;
        self.bots_send_json(Method::POST, url, Some(request)).await
    }

    /// Pushes commits in a session workspace via `POST /api/sessions/:id/git/push`.
    pub async fn git_push_session(
        &self,
        session_id: &str,
        request: &GitPushRequest,
    ) -> Result<GitPushResponse, DeskError> {
        let sid = validate_segment(session_id, "session_id")?;
        let url = self
            .config()
            .http_url(&format!("api/sessions/{sid}/git/push"))?;
        self.bots_send_json(Method::POST, url, Some(request)).await
    }

    /// Queries global GitHub connection status via `GET /api/github/connection`.
    pub async fn get_github_connection_status(&self) -> Result<GithubConnectionStatus, DeskError> {
        let url = self.config().http_url("api/github/connection")?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Lists GitHub issues for a project via `GET /api/projects/:id/github/issues`.
    pub async fn list_project_github_issues(
        &self,
        project_id: &str,
    ) -> Result<Vec<GithubIssueRecord>, DeskError> {
        Ok(self
            .list_project_github_issues_response(project_id)
            .await?
            .issues)
    }

    /// Lists GitHub issues with `connection` and `sync` metadata via `GET /api/projects/:id/github/issues`.
    pub async fn list_project_github_issues_response(
        &self,
        project_id: &str,
    ) -> Result<GithubIssuesResponse, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{pid}/github/issues"))?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Creates or updates a project GitHub issue via `POST /api/projects/:id/github/issues`.
    pub async fn upsert_project_github_issue(
        &self,
        project_id: &str,
        request: &UpsertGithubIssueRequest,
    ) -> Result<GithubIssueRecord, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{pid}/github/issues"))?;
        self.bots_send_json(Method::POST, url, Some(request)).await
    }

    /// Lists GitHub PRs for a project via `GET /api/projects/:id/github/prs`.
    pub async fn list_project_github_prs(
        &self,
        project_id: &str,
    ) -> Result<Vec<GithubPrRecord>, DeskError> {
        Ok(self.list_project_github_prs_response(project_id).await?.prs)
    }

    /// Lists GitHub PRs with `connection` and `sync` metadata via `GET /api/projects/:id/github/prs`.
    pub async fn list_project_github_prs_response(
        &self,
        project_id: &str,
    ) -> Result<GithubPrsResponse, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{pid}/github/prs"))?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Synchronizes project GitHub issues & PRs via `POST /api/projects/:id/github/sync`.
    pub async fn sync_project_github(
        &self,
        project_id: &str,
    ) -> Result<GithubSyncStatusRecord, DeskError> {
        let pid = validate_segment(project_id, "project_id")?;
        let url = self
            .config()
            .http_url(&format!("api/projects/{pid}/github/sync"))?;
        let body = json!({});
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Merges a pull request via `POST /api/prs/:id/merge`.
    pub async fn merge_github_pr(&self, pr_id: &str) -> Result<Value, DeskError> {
        self.merge_github_pr_for_project(pr_id, None, None).await
    }

    /// Merges a pull request scoped by optional `projectId` and `method`.
    pub async fn merge_github_pr_for_project(
        &self,
        pr_id: &str,
        project_id: Option<&str>,
        method: Option<&str>,
    ) -> Result<Value, DeskError> {
        let body = build_merge_pr_body(project_id, method, None);
        let id = validate_segment(pr_id, "pr_id")?;
        let url = self.config().http_url(&format!("api/prs/{id}/merge"))?;
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Merges a pull request with optimistic `sha` head guard and structured response decoding.
    pub async fn merge_github_pr_with_sha(
        &self,
        pr_id: &str,
        project_id: Option<&str>,
        method: Option<&str>,
        sha: Option<&str>,
    ) -> Result<MergeGithubPrResponse, DeskError> {
        let body = build_merge_pr_body(project_id, method, sha);
        let id = validate_segment(pr_id, "pr_id")?;
        let url = self.config().http_url(&format!("api/prs/{id}/merge"))?;
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }
}

fn build_merge_pr_body(project_id: Option<&str>, method: Option<&str>, sha: Option<&str>) -> Value {
    let mut body = serde_json::Map::new();
    for (k, val) in [("projectId", project_id), ("method", method), ("sha", sha)] {
        if let Some(trimmed) = val.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert(k.to_string(), Value::String(trimmed.to_string()));
        }
    }
    Value::Object(body)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::config::DeskConfig;

    use super::*;

    async fn serve_once(
        expected_prefix: &'static str,
        status: &'static str,
        body: String,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req.starts_with(expected_prefix),
                "unexpected request line: {req}"
            );
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });
        format!("http://{addr}")
    }

    async fn vision_server(
        current: &'static str,
    ) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut puts = Vec::new();
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let put = req.starts_with("PUT ");
                if put {
                    puts.push(req.split_once("\r\n\r\n").unwrap().1.to_string());
                }
                let fresh = puts.last().is_some_and(|body| body.contains("rev-new"));
                let (status, body) = if put && !fresh {
                    (
                        "409 Conflict",
                        json!({"error": {"code": "vision_conflict", "message": "stale"}}),
                    )
                } else {
                    ("200 OK", json!({"vision": current, "rev": "rev-new"}))
                };
                let body = body.to_string();
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(resp.as_bytes()).await.unwrap();
                if put && fresh || !put && current != "읽은 글" {
                    return puts;
                }
            }
        });
        (format!("http://{addr}"), server)
    }

    #[tokio::test]
    async fn a_new_revision_of_the_same_vision_is_not_a_change_made_elsewhere() {
        let read = ProjectVisionResponse {
            vision: json!("읽은 글"),
            rev: Some("rev-old".to_string()),
            ..Default::default()
        };
        for (current, sent) in [("읽은 글", 2), ("다른 곳에서 고친 글", 1)] {
            let (url, server) = vision_server(current).await;
            let client = DeskClient::new(DeskConfig::new(url, "tok").unwrap()).unwrap();
            let outcome = client
                .save_project_vision("p1", "내 글", Some(&read))
                .await
                .unwrap();
            assert_eq!(matches!(outcome, ProjectVisionSave::Saved(_)), sent == 2);
            assert_eq!(server.await.unwrap().len(), sent);
        }
    }

    #[tokio::test]
    async fn list_all_automations_decodes_direct_array_from_server() {
        let body = json!([{
            "id": "auto-1",
            "name": "Nightly Check",
            "description": "Checks CI",
            "enabled": true,
            "source": "user",
            "templateId": null,
            "trigger": { "type": "cron", "cron": "0 9 * * *" },
            "action": { "type": "prompt", "text": "check" },
            "target": { "projectId": "p1" },
            "guards": {},
            "createdAt": "2026-11-30T00:00:00Z",
            "updatedAt": "2026-11-30T00:00:00Z"
        }])
        .to_string();
        let url = serve_once("GET /api/automations HTTP/1.1", "200 OK", body).await;
        let client = DeskClient::new(DeskConfig::new(url, "tok").unwrap()).unwrap();
        let list = client.list_all_automations(None).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "auto-1");
        assert!(list[0].enabled);
    }

    #[tokio::test]
    async fn factory_scorecard_and_incidents_decode_server_shapes() {
        let scorecard_body = json!({
            "projectId": "p1",
            "days": 30,
            "since": "2026-10-31T00:00:00Z",
            "finished": 4,
            "merged": 3,
            "failed": 1,
            "firstPass": 2,
            "reviseRounds": 2,
            "reverted": 0,
            "spotChecked": 2,
            "spotProblems": 0,
            "costUsd": 1.25,
            "builders": [{ "key": "claude", "finished": 4, "merged": 3, "failed": 1 }],
            "reviewers": []
        })
        .to_string();
        let url = serve_once(
            "GET /api/projects/p1/factory/scorecard?days=30 HTTP/1.1",
            "200 OK",
            scorecard_body,
        )
        .await;
        let client = DeskClient::new(DeskConfig::new(url, "tok").unwrap()).unwrap();
        let sc = client.get_factory_scorecard("p1", 30).await.unwrap();
        assert_eq!(sc.merged, 3);
        assert_eq!(sc.builders.len(), 1);

        let inc_body = json!({
            "incidents": [],
            "drafts": {
                "d1": {
                    "id": "d1",
                    "action": "report",
                    "updatedAt": "2026-11-30T00:00:00Z",
                    "data": { "summary": "Timeout" }
                }
            }
        })
        .to_string();
        let inc_url = serve_once("GET /api/af/incidents HTTP/1.1", "200 OK", inc_body).await;
        let inc_client = DeskClient::new(DeskConfig::new(inc_url, "tok").unwrap()).unwrap();
        let store = inc_client.get_incidents_store().await.unwrap();
        assert_eq!(store.drafts.get("d1").unwrap().action, "report");

        let inc_array_body = json!({
            "drafts": [
                {
                    "schema": 1,
                    "draft_id": "d2",
                    "id": "d2",
                    "action": "tracking",
                    "updatedAt": "2026-12-13T00:00:00Z",
                    "contract_id": "desk_projection_parity",
                    "observation_point_id": "desk_surface_parity_check",
                    "reason_code": "desk_surface_mismatch",
                    "owner_repo": "desk",
                    "status": "confirmed",
                    "visibility": "shareable",
                    "unique_occurrence_count": 2,
                    "body": "{}",
                    "data": { "summary": "Array wire payload" }
                }
            ],
            "privateDrafts": [],
            "unobserved": [],
            "envOnly": [],
            "publishSupported": true,
            "incidents": []
        })
        .to_string();
        let inc_array_url =
            serve_once("GET /api/af/incidents HTTP/1.1", "200 OK", inc_array_body).await;
        let inc_array_client =
            DeskClient::new(DeskConfig::new(inc_array_url, "tok").unwrap()).unwrap();
        let array_store = inc_array_client.get_incidents_store().await.unwrap();
        assert_eq!(array_store.drafts.get("d2").unwrap().action, "tracking");
        assert_eq!(
            array_store.drafts.get("d2").unwrap().resolved_summary(),
            Some("Array wire payload")
        );
        assert_eq!(array_store.merged_records().len(), 1);
        assert!(array_store.publish_supported);

        let null_store: IncidentsStoreResponse =
            serde_json::from_value(json!({ "incidents": [], "drafts": null })).unwrap();
        assert!(null_store.drafts.is_empty());
        assert!(!null_store.publish_supported);

        assert!(
            serde_json::from_value::<IncidentsStoreResponse>(
                json!({ "incidents": [], "drafts": 123 })
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn studios_sign_off_and_think_session_wire_contracts() {
        let signoff_body = json!({
            "deliverable": {
                "artifactId": "a1",
                "id": "a1",
                "studioId": "s1",
                "verificationStatus": "signed_off",
                "createdAt": "2026-11-30T00:00:00Z",
                "updatedAt": "2026-11-30T00:00:00Z"
            }
        })
        .to_string();
        let url = serve_once(
            "POST /api/studios/s1/deliverables/a1/sign-off HTTP/1.1",
            "200 OK",
            signoff_body,
        )
        .await;
        let client = DeskClient::new(DeskConfig::new(url, "tok").unwrap()).unwrap();
        let deliv = client
            .sign_off_studio_deliverable("s1", "a1", "kim", Some("LGTM"))
            .await
            .unwrap();
        assert_eq!(deliv.verification_status, "signed_off");

        let think_body = json!({
            "status": "started",
            "sessionId": "sess-99",
            "seq": 1
        })
        .to_string();
        let think_url = serve_once("POST /api/sessions HTTP/1.1", "201 Created", think_body).await;
        let think_client = DeskClient::new(DeskConfig::new(think_url, "tok").unwrap()).unwrap();
        let outcome = think_client
            .start_think_session(&StartThinkSessionRequest {
                session_mode: "ideation".to_string(),
                lens: "decision_2x2".to_string(),
                text: "Compare deployment options".to_string(),
            })
            .await
            .unwrap();
        assert!(matches!(
            outcome,
            StartSessionOutcome::Started { session_id, .. } if session_id == "sess-99"
        ));
    }

    #[tokio::test]
    async fn git_commit_and_github_prs_wire_contracts() {
        let commit_body = json!({
            "ok": true,
            "sha": "abc1234",
            "commitSha": "abc1234",
            "message": "feat: add ops"
        })
        .to_string();
        let url = serve_once(
            "POST /api/sessions/sess-1/git/commit HTTP/1.1",
            "200 OK",
            commit_body,
        )
        .await;
        let client = DeskClient::new(DeskConfig::new(url, "tok").unwrap()).unwrap();
        let res = client
            .git_commit_session(
                "sess-1",
                &GitCommitRequest {
                    message: "feat: add ops".to_string(),
                    paths: vec![],
                    stage_all: Some(true),
                },
            )
            .await
            .unwrap();
        assert_eq!(res.sha, "abc1234");

        let sync_url = serve_once(
            "POST /api/projects/p1/github/sync HTTP/1.1",
            "200 OK",
            json!({
                "ok": true,
                "projectId": "p1",
                "lastSyncAt": "2026-12-07T00:00:00Z",
                "lastError": null,
                "intervalMs": 60000,
                "nextSyncAt": "2026-12-07T00:01:00Z"
            })
            .to_string(),
        )
        .await;
        let sync_client = DeskClient::new(DeskConfig::new(sync_url, "tok").unwrap()).unwrap();
        let sync_res = sync_client.sync_project_github("p1").await.unwrap();
        assert_eq!(sync_res.project_id, "p1");
        assert_eq!(sync_res.interval_ms, 60000);
        assert_eq!(sync_res.last_error, None);

        let prs_url = serve_once(
            "GET /api/projects/p1/github/prs HTTP/1.1",
            "200 OK",
            json!({
                "connection": { "connected": true, "source": "gh", "login": "octocat" },
                "sync": { "projectId": "p1", "intervalMs": 60000 },
                "prs": [{
                    "id": "p1:7",
                    "projectId": "p1",
                    "number": 7,
                    "title": "Fix PR",
                    "state": "open",
                    "url": "https://github.com/acme/demo/pull/7",
                    "headBranch": "feat/fix",
                    "baseBranch": "main",
                    "headSha": "deadbeef1234",
                    "checks": { "state": "success", "total": 1, "passed": 1, "failed": 0, "pending": 0, "checks": [] },
                    "reviewDecision": "approved",
                    "mergeable": "mergeable",
                    "updatedAt": "2026-12-07T00:00:00Z"
                }]
            })
            .to_string(),
        )
        .await;
        let prs_client = DeskClient::new(DeskConfig::new(prs_url, "tok").unwrap()).unwrap();
        let prs_resp = prs_client
            .list_project_github_prs_response("p1")
            .await
            .unwrap();
        assert_eq!(
            prs_resp
                .connection
                .as_ref()
                .and_then(|c| c.login.as_deref()),
            Some("octocat")
        );
        assert_eq!(prs_resp.sync.as_ref().map(|s| s.interval_ms), Some(60000));
        assert_eq!(prs_resp.prs.len(), 1);
        assert_eq!(prs_resp.prs[0].id.as_deref(), Some("p1:7"));
        assert_eq!(prs_resp.prs[0].head_sha.as_deref(), Some("deadbeef1234"));

        let merge_url = serve_once(
            "POST /api/prs/p1%3A7/merge HTTP/1.1",
            "200 OK",
            json!({ "ok": true, "merged": true, "sha": null, "pr": null }).to_string(),
        )
        .await;
        let merge_client = DeskClient::new(DeskConfig::new(merge_url, "tok").unwrap()).unwrap();
        let merged = merge_client
            .merge_github_pr_with_sha("p1:7", Some("p1"), Some("squash"), Some("deadbeef1234"))
            .await
            .unwrap();
        assert!(merged.merged);
        assert_eq!(merged.sha, None);
    }

    #[test]
    fn factory_autonomy_mode_parses_canonical_wire_values_and_labels() {
        let cases = [
            (FactoryAutonomyMode::Manual, "manual", "수동"),
            (FactoryAutonomyMode::Assisted, "assisted", "보조"),
            (
                FactoryAutonomyMode::SoftwareFactory,
                "software_factory",
                "소프트웨어 팩토리",
            ),
            (
                FactoryAutonomyMode::DarkFactory,
                "dark_factory",
                "다크 팩토리",
            ),
        ];
        assert_eq!(FactoryAutonomyMode::ALL.len(), cases.len());
        for (mode, wire, label) in cases {
            assert_eq!(mode.as_str(), wire);
            assert_eq!(mode.label_ko(), label);
            assert_eq!(FactoryAutonomyMode::parse(wire), Some(mode));
            let encoded = serde_json::to_value(mode).expect("serialize mode");
            assert_eq!(encoded, json!(wire));
            let decoded: FactoryAutonomyMode =
                serde_json::from_value(encoded).expect("deserialize mode");
            assert_eq!(decoded, mode);
        }
        assert_eq!(
            FactoryAutonomyMode::parse("autopilot"),
            Some(FactoryAutonomyMode::SoftwareFactory)
        );
        assert_eq!(FactoryAutonomyMode::parse("supervised"), None);
        assert_eq!(FactoryAutonomyMode::parse(""), None);

        let state: FactoryProjectState = serde_json::from_value(json!({
            "projectId": "p1",
            "items": [{ "id": "i1", "stage": "held", "workKey": "k1" }],
            "held": [{ "id": "i1", "stage": "held", "workKey": "k1" }]
        }))
        .expect("deserialize state with held");
        assert_eq!(state.held.len(), 1);
        assert_eq!(state.held[0].id, "i1");

        let vis: ProjectVisionResponse = serde_json::from_value(json!({
            "projectId": "p1",
            "path": ".agent-flow/VISION.md",
            "exists": true,
            "vision": "# Goals"
        }))
        .expect("deserialize vision");
        assert_eq!(vis.path.as_deref(), Some(".agent-flow/VISION.md"));
        assert_eq!(vis.exists, Some(true));
        assert_eq!(vis.vision_text(), "# Goals");
    }

    #[test]
    fn factory_loop_record_parses_scalar_spend_today_and_paused_reason() {
        let paused: FactoryProjectState = serde_json::from_value(json!({
            "projectId": "p1",
            "loop": {
                "projectId": "p1",
                "state": "paused",
                "loop": {
                    "mode": "software_factory",
                    "pausedReason": "daily_budget",
                    "spendToday": 22.5,
                    "consecutiveFailures": 0
                },
                "updatedAt": "2026-12-07T00:00:00Z"
            }
        }))
        .expect("deserialize factory state with spendToday");
        let loop_rec = paused.loop_state.as_ref().expect("loop record");
        assert_eq!(loop_rec.spend_today_usd(), Some(22.5));
        assert_eq!(loop_rec.paused_reason(), Some("daily_budget"));

        let zero_int: FactoryLoopRecord = serde_json::from_value(json!({
            "projectId": "p1",
            "state": "idle",
            "loop": { "spendToday": 0, "pausedReason": null }
        }))
        .expect("deserialize zero spendToday");
        assert_eq!(zero_int.spend_today_usd(), Some(0.0));
        assert_eq!(zero_int.paused_reason(), None);

        let neg_zero = FactoryLoopRecord {
            project_id: "p1".to_string(),
            state: "idle".to_string(),
            loop_data: json!({ "spendToday": -0.0 }),
            updated_at: String::new(),
        };
        assert!(
            neg_zero
                .spend_today_usd()
                .is_some_and(|v| v == 0.0 && v.is_sign_positive())
        );

        for invalid in [
            json!({ "projectId": "p1", "state": "idle", "loop": {} }),
            json!({ "projectId": "p1", "state": "idle", "loop": { "spendToday": -1.0 } }),
            json!({ "projectId": "p1", "state": "idle", "loop": { "spendToday": "22.5" } }),
            json!({ "projectId": "p1", "state": "idle", "loop": { "spendToday": { "usd": 22.5 } } }),
        ] {
            let rec: FactoryLoopRecord =
                serde_json::from_value(invalid).expect("deserialize invalid spendToday");
            assert_eq!(rec.spend_today_usd(), None);
        }
    }

    #[tokio::test]
    async fn spot_check_problem_rejects_empty_and_bom_only_notes_before_sending() {
        let client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:9999", "tok").unwrap()).unwrap();
        for note in [
            None,
            Some(""),
            Some(" \t\n"),
            Some("\u{FEFF}"),
            Some("\u{FEFF} \u{200B}\t"),
        ] {
            let result = client
                .spot_check_factory_item("p1", "item", "problem", note)
                .await;
            assert!(matches!(result, Err(DeskError::InvalidConfig(_))));
        }
    }

    #[test]
    fn spot_check_actions_require_a_pending_sample_without_an_issue() {
        let mut row = FactoryItemRecord::default();
        assert_eq!(row.pending_spot_check_at(), None);
        let at = "2026-12-08T00:00:00Z";
        row.item = json!({ "spotCheck": { "state": "pending", "reason": "sampled" } });
        assert_eq!(row.pending_spot_check_at(), None);
        row.item["spotCheck"]["sampledAt"] = json!(at);
        assert_eq!(row.pending_spot_check_at(), Some(at));
        row.item["spotCheck"]["issue"] = json!({ "number": 42 });
        assert_eq!(row.pending_spot_check_at(), None);
        row.item["spotCheck"]["issue"] = Value::Null;
        row.item["spotCheck"]["state"] = json!("looks_good");
        assert_eq!(row.pending_spot_check_at(), None);
    }

    #[tokio::test]
    async fn start_think_session_rejects_invalid_mode_and_lens_fail_closed() {
        let client =
            DeskClient::new(DeskConfig::new("http://127.0.0.1:9999", "tok").unwrap()).unwrap();
        let bad_mode = client
            .start_think_session(&StartThinkSessionRequest {
                session_mode: "code".to_string(),
                lens: "decision_2x2".to_string(),
                text: "Compare deployment options".to_string(),
            })
            .await;
        assert!(matches!(bad_mode, Err(DeskError::InvalidConfig(_))));

        let empty_mode = client
            .start_think_session(&StartThinkSessionRequest {
                session_mode: "   ".to_string(),
                lens: "free_brainstorm".to_string(),
                text: "Compare deployment options".to_string(),
            })
            .await;
        assert!(matches!(empty_mode, Err(DeskError::InvalidConfig(_))));

        let bad_lens = client
            .start_think_session(&StartThinkSessionRequest {
                session_mode: "ideation".to_string(),
                lens: "unknown_lens".to_string(),
                text: "Compare deployment options".to_string(),
            })
            .await;
        assert!(matches!(bad_lens, Err(DeskError::InvalidConfig(_))));

        let empty_text = client
            .start_think_session(&StartThinkSessionRequest {
                session_mode: "doc".to_string(),
                lens: "writing_planning".to_string(),
                text: "   ".to_string(),
            })
            .await;
        assert!(matches!(empty_text, Err(DeskError::InvalidConfig(_))));
    }

    #[tokio::test]
    async fn start_think_session_emits_top_level_mode_and_all_five_lenses() {
        for mode in ThinkSessionMode::ALL {
            for lens in ThinkLensKind::ALL {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                let server = tokio::spawn(async move {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let mut buf = vec![0u8; 8192];
                    let n = stream.read(&mut buf).await.unwrap();
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let (_, raw_body) = req.split_once("\r\n\r\n").unwrap();
                    let body_json: Value = serde_json::from_str(raw_body.trim()).unwrap();
                    let resp_body = json!({
                        "status": "started",
                        "sessionId": "sess-think-1",
                        "seq": 1
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    stream.write_all(resp.as_bytes()).await.unwrap();
                    body_json
                });
                let client =
                    DeskClient::new(DeskConfig::new(format!("http://{addr}"), "tok").unwrap())
                        .unwrap();
                let outcome = client
                    .start_think_session(&StartThinkSessionRequest {
                        session_mode: format!(" {} ", mode.as_wire_str().to_ascii_uppercase()),
                        lens: format!(" {} ", lens.as_wire_str().to_ascii_uppercase()),
                        text: "  Explore strategy  ".to_string(),
                    })
                    .await
                    .unwrap();
                assert!(matches!(
                    outcome,
                    StartSessionOutcome::Started { session_id, .. } if session_id == "sess-think-1"
                ));
                let sent = server.await.unwrap();
                assert_eq!(sent["projectId"], Value::Null);
                assert_eq!(sent["role"], json!("agent"));
                assert_eq!(sent["sessionMode"], json!(mode.as_wire_str()));
                assert_eq!(sent["lens"], json!(lens.as_wire_str()));
                assert_eq!(sent["input"]["text"], json!("Explore strategy"));
            }
        }
    }

    #[test]
    fn incidents_store_merges_drafts_and_incidents_and_resolves_summary() {
        let mut store = IncidentsStoreResponse {
            incidents: vec![
                json!({
                    "id": "inc-1",
                    "action": "approve",
                    "updatedAt": "2026-12-07T01:00:00Z",
                    "summary": "Top-level summary preserved",
                    "data": { "target": "org/repo#12" }
                }),
                json!({
                    "id": "inc-2",
                    "action": "report",
                    "updatedAt": "2026-12-07T02:00:00Z",
                    "data": { "summary": "", "title": "Fallback title", "description": "Detail" }
                }),
            ],
            drafts: BTreeMap::from([(
                "inc-1".to_string(),
                IncidentRecordEntry {
                    id: "inc-1".to_string(),
                    action: "approve".to_string(),
                    updated_at: "2026-12-07T01:00:00Z".to_string(),
                    data: json!({ "target": "org/repo#12" }),
                },
            )]),
            publish_supported: false,
        };

        let merged = store.merged_records();
        assert_eq!(merged.len(), 2);
        assert_eq!(
            merged[0].resolved_summary(),
            Some("Top-level summary preserved")
        );
        assert_eq!(merged[0].resolved_target(), Some("org/repo#12"));
        assert_eq!(merged[1].id, "inc-2");
        assert_eq!(merged[1].resolved_summary(), Some("Fallback title"));

        store.upsert_record_value(&json!({
            "id": "inc-1",
            "action": "publish",
            "updatedAt": "2026-12-07T03:00:00Z",
            "data": { "published": true }
        }));
        let updated = store.merged_records();
        assert_eq!(updated[0].action, "publish");
        assert_eq!(
            updated[0].resolved_summary(),
            Some("Top-level summary preserved")
        );
        assert_eq!(updated[0].resolved_target(), Some("org/repo#12"));
    }

    #[test]
    fn trigger_automation_run_wire_accepts_envelopes_and_bare_run() {
        let run_json = json!({
            "id": "run-1",
            "automationId": "auto-1",
            "projectId": "proj-1",
            "status": "running",
            "triggeredBy": "manual",
            "startedBy": { "kind": "user" },
            "purpose": "Daily check",
            "workKey": "automation:daily",
            "scope": { "projectId": "proj-1" },
            "progress": null,
            "skipReason": null,
            "sessionId": "sess-1",
            "issueNumber": null,
            "startedAt": "2026-12-08T00:00:00Z",
            "finishedAt": null,
            "error": null
        });

        let started: TriggerAutomationRunWire = serde_json::from_value(json!({
            "status": "started",
            "run": run_json.clone(),
            "sessionId": "sess-1"
        }))
        .expect("started envelope");
        assert!(matches!(
            started,
            TriggerAutomationRunWire::Envelope(RunAutomationOutcome::Started {
                ref run,
                session_id: Some(ref sid),
            }) if run.id == "run-1" && sid == "sess-1"
        ));

        let queued: TriggerAutomationRunWire = serde_json::from_value(json!({
            "status": "queued",
            "run": run_json.clone(),
            "sessionId": "sess-2",
            "behind": ["run-0"]
        }))
        .expect("queued envelope");
        assert!(matches!(
            queued,
            TriggerAutomationRunWire::Envelope(RunAutomationOutcome::Queued {
                ref session_id,
                ref behind,
                ..
            }) if session_id == "sess-2" && behind == &vec!["run-0".to_string()]
        ));

        let skipped: TriggerAutomationRunWire = serde_json::from_value(json!({
            "status": "skipped",
            "run": { "id": "run-skip", "status": "skipped", "skipReason": "conflict_skip" }
        }))
        .expect("skipped envelope");
        assert!(matches!(
            skipped,
            TriggerAutomationRunWire::Envelope(RunAutomationOutcome::Skipped { ref run })
                if run.id == "run-skip"
        ));

        let joined: TriggerAutomationRunWire = serde_json::from_value(json!({
            "status": "joined",
            "sessionId": "sess-1"
        }))
        .expect("joined envelope");
        assert!(matches!(
            joined,
            TriggerAutomationRunWire::Envelope(RunAutomationOutcome::Joined { ref session_id })
                if session_id == "sess-1"
        ));

        let conflict: TriggerAutomationRunWire = serde_json::from_value(json!({
            "status": "conflict",
            "existing": [{ "id": "run-1" }]
        }))
        .expect("conflict envelope");
        assert!(matches!(
            conflict,
            TriggerAutomationRunWire::Envelope(RunAutomationOutcome::Conflict { ref existing })
                if existing.len() == 1
        ));

        let bare: TriggerAutomationRunWire =
            serde_json::from_value(run_json).expect("bare AutomationRunRecord");
        assert!(matches!(
            bare,
            TriggerAutomationRunWire::Bare(ref run) if run.id == "run-1"
        ));
    }

    #[test]
    fn vision_conflict_parses_latest_doc_and_rev_and_rejects_other_conflicts() {
        let err = DeskError::HttpStatus {
            status: 409,
            message: json!({
                "error": { "code": "vision_conflict", "message": "conflict" },
                "projectId": "p1",
                "path": ".agent-flow/VISION.md",
                "exists": true,
                "vision": "# Latest",
                "rev": "v1:boot:2:1:abc"
            })
            .to_string(),
        };
        let parsed = parse_vision_conflict(&err).expect("parsed vision_conflict");
        assert_eq!(parsed.rev.as_deref(), Some("v1:boot:2:1:abc"));
        assert_eq!(parsed.vision_text(), "# Latest");

        let other = DeskError::HttpStatus {
            status: 409,
            message: json!({
                "error": { "code": "other_conflict", "message": "conflict" },
                "vision": "# Wrong"
            })
            .to_string(),
        };
        assert_eq!(parse_vision_conflict(&other), None);
    }

    #[test]
    fn post_merge_state_decodes_known_and_unknown_values_fail_closed() {
        let watching: FactoryItemRecord = serde_json::from_value(json!({
            "id": "item-950",
            "stage": "watching",
            "workKey": "issue:950",
            "item": {
                "postMerge": {
                    "result": "watching",
                    "source": null,
                    "since": "2026-12-27T00:00:00Z",
                    "until": "2026-12-27T02:00:00Z",
                    "humanReason": null,
                    "deploymentRecord": null,
                    "revert": null
                }
            }
        }))
        .expect("deserialize watching item");
        let pm = watching.post_merge().expect("postMerge");
        assert_eq!(pm.result, PostMergeResult::Watching);
        assert_eq!(pm.source, None);
        assert!(!pm.has_no_deployment_record());
        assert_eq!(pm.revert, None);

        let failed: FactoryItemRecord = serde_json::from_value(json!({
            "id": "item-951",
            "stage": "watching",
            "item": {
                "postMerge": {
                    "result": "failed",
                    "source": "deployment",
                    "since": "2026-12-27T00:00:00Z",
                    "until": "2026-12-27T02:00:00Z",
                    "humanReason": "conflict",
                    "deploymentRecord": "none",
                    "revert": {
                        "number": 42,
                        "url": "https://github.com/org/repo/pull/42",
                        "check": "exact"
                    }
                }
            }
        }))
        .expect("deserialize failed item");
        let pm_failed = failed.post_merge().expect("postMerge failed");
        assert_eq!(pm_failed.result, PostMergeResult::Failed);
        assert_eq!(pm_failed.source, Some(PostMergeSignalSource::Deployment));
        assert_eq!(pm_failed.human_reason, Some(PostMergeHumanReason::Conflict));
        assert!(pm_failed.has_no_deployment_record());
        let revert = pm_failed.revert.expect("revert");
        assert_eq!(revert.number, 42);
        assert_eq!(revert.check, PostMergeRevertCheck::Exact);

        let unknown: FactoryItemRecord = serde_json::from_value(json!({
            "id": "item-952",
            "stage": "merged",
            "item": {
                "postMerge": {
                    "result": "future_state",
                    "source": "future_signal",
                    "humanReason": "future_reason",
                    "deploymentRecord": "future_record",
                    "revert": {
                        "number": 9,
                        "url": "https://github.com/org/repo/pull/9",
                        "check": "future_check"
                    }
                }
            }
        }))
        .expect("deserialize unknown item");
        let pm_unknown = unknown.post_merge().expect("postMerge unknown");
        assert_eq!(pm_unknown.result, PostMergeResult::Unknown);
        assert_eq!(pm_unknown.source, Some(PostMergeSignalSource::Unknown));
        assert_eq!(pm_unknown.human_reason, Some(PostMergeHumanReason::Unknown));
        assert!(!pm_unknown.has_no_deployment_record());
        assert_eq!(
            pm_unknown.revert.expect("revert").check,
            PostMergeRevertCheck::Unknown
        );

        let absent: FactoryItemRecord = serde_json::from_value(json!({
            "id": "item-953",
            "stage": "merged",
            "item": {}
        }))
        .expect("deserialize absent item");
        assert_eq!(absent.post_merge(), None);

        let null_field: FactoryItemRecord = serde_json::from_value(json!({
            "id": "item-954",
            "stage": "merged",
            "item": { "postMerge": null }
        }))
        .expect("deserialize null postMerge item");
        assert_eq!(null_field.post_merge(), None);

        let malformed: FactoryItemRecord = serde_json::from_value(json!({
            "id": "item-955",
            "stage": "watching",
            "item": { "postMerge": "corrupt" }
        }))
        .expect("deserialize malformed postMerge item");
        assert_eq!(
            malformed.post_merge().expect("fail-closed unknown").result,
            PostMergeResult::Unknown
        );

        let legacy_no_record_field: FactoryItemRecord = serde_json::from_value(json!({
            "id": "item-956",
            "stage": "merged",
            "item": { "postMerge": { "result": "unknown" } }
        }))
        .expect("deserialize legacy postMerge");
        let legacy = legacy_no_record_field.post_merge().expect("legacy");
        assert_eq!(legacy.result, PostMergeResult::Unknown);
        assert!(!legacy.has_no_deployment_record());

        let array_shape: FactoryItemRecord = serde_json::from_value(json!({
            "id": "item-957",
            "stage": "watching",
            "item": { "postMerge": ["passed"] }
        }))
        .expect("deserialize array postMerge");
        assert_eq!(
            array_shape.post_merge().expect("array fail-closed").result,
            PostMergeResult::Unknown
        );
        assert_eq!(
            serde_json::from_value::<PostMergeState>(json!(["passed"]))
                .expect("direct array postMerge")
                .result,
            PostMergeResult::Unknown
        );

        let map_enums: FactoryItemRecord = serde_json::from_value(json!({
            "id": "item-958",
            "stage": "watching",
            "item": {
                "postMerge": {
                    "result": { "passed": null },
                    "source": { "ci": null },
                    "humanReason": { "conflict": null },
                    "deploymentRecord": ["none"],
                    "revert": {
                        "number": 12,
                        "url": "https://github.com/org/repo/pull/12",
                        "check": { "exact": null }
                    }
                }
            }
        }))
        .expect("deserialize map-enum postMerge");
        let pm_map = map_enums.post_merge().expect("map-enum fail-closed");
        assert_eq!(pm_map.result, PostMergeResult::Unknown);
        assert_eq!(pm_map.source, Some(PostMergeSignalSource::Unknown));
        assert_eq!(pm_map.human_reason, Some(PostMergeHumanReason::Unknown));
        assert!(!pm_map.has_no_deployment_record());
        assert_eq!(
            pm_map.revert.expect("revert").check,
            PostMergeRevertCheck::Unknown
        );
        assert_eq!(
            serde_json::from_value::<PostMergeResult>(json!({ "passed": null }))
                .expect("direct map result"),
            PostMergeResult::Unknown
        );
    }

    #[test]
    fn post_merge_watch_settings_distinguishes_null_and_empty_migration_paths() {
        let unknown_paths = json!({
            "postMergeWatch": {
                "enabled": true,
                "environments": ["production"],
                "healthUrl": "https://example.com/healthz",
                "migrationPaths": null
            }
        });
        let parsed = PostMergeWatchSettings::from_limits(Some(&unknown_paths)).expect("settings");
        assert!(parsed.enabled);
        assert_eq!(parsed.environments, vec!["production".to_string()]);
        assert_eq!(
            parsed.health_url.as_deref(),
            Some("https://example.com/healthz")
        );
        assert_eq!(parsed.migration_paths, None);

        let no_migrations = json!({
            "postMergeWatch": {
                "enabled": true,
                "environments": [],
                "healthUrl": null,
                "migrationPaths": []
            }
        });
        let parsed_empty =
            PostMergeWatchSettings::from_limits(Some(&no_migrations)).expect("settings empty");
        assert_eq!(parsed_empty.migration_paths, Some(Vec::new()));

        let omitted_envs = json!({
            "postMergeWatch": { "enabled": true }
        });
        let parsed_omitted =
            PostMergeWatchSettings::from_limits(Some(&omitted_envs)).expect("omitted envs");
        assert!(parsed_omitted.enabled);
        assert!(parsed_omitted.environments.is_empty());

        let unknown_field = json!({
            "postMergeWatch": { "enabled": true, "later": 1 }
        });
        assert_eq!(
            PostMergeWatchSettings::from_limits(Some(&unknown_field)),
            None
        );

        let null_envs = json!({
            "postMergeWatch": { "enabled": true, "environments": null }
        });
        assert_eq!(PostMergeWatchSettings::from_limits(Some(&null_envs)), None);

        assert_eq!(
            PostMergeWatchSettings::from_limits(Some(&json!({ "postMergeWatch": ["enabled"] }))),
            None
        );

        assert_eq!(PostMergeWatchSettings::from_limits(None), None);
        assert_eq!(
            PostMergeWatchSettings::from_limits(Some(&json!({ "dailyBudgetUsd": 10 }))),
            None
        );
    }

    #[test]
    fn spec_approval_decodes_sent_at_and_serializes_decision_version() {
        let with_requested = FactoryItemRecord {
            id: "fi-1".to_string(),
            stage: "building".to_string(),
            work_key: "issue:10".to_string(),
            item: json!({
                "specApproval": {
                    "state": "pending",
                    "requestedAt": "2026-12-27T10:00:00Z",
                    "sentAt": "2026-12-27T10:00:05Z",
                    "rounds": 1,
                    "feedback": "fix edge case"
                }
            }),
            created_at: "2026-12-27T09:00:00Z".to_string(),
            updated_at: "2026-12-27T09:59:00Z".to_string(),
        };
        let decoded = with_requested.spec_approval().expect("spec approval");
        assert_eq!(decoded.state, "pending");
        assert_eq!(
            decoded.requested_at.as_deref(),
            Some("2026-12-27T10:00:00Z")
        );
        assert_eq!(decoded.sent_at.as_deref(), Some("2026-12-27T10:00:05Z"));
        assert_eq!(decoded.rounds, 1);
        assert_eq!(
            with_requested.spec_decision_version().as_deref(),
            Some("2026-12-27T10:00:00Z")
        );

        let fallback_updated = FactoryItemRecord {
            id: "fi-2".to_string(),
            stage: "building".to_string(),
            work_key: "issue:11".to_string(),
            item: json!({
                "specApproval": {
                    "state": "pending",
                    "requestedAt": null
                }
            }),
            created_at: "2026-12-27T09:00:00Z".to_string(),
            updated_at: "2026-12-27T11:30:00Z".to_string(),
        };
        let decoded_legacy = fallback_updated.spec_approval().expect("legacy spec");
        assert_eq!(decoded_legacy.sent_at, None);
        assert_eq!(decoded_legacy.rounds, 0);
        assert_eq!(
            fallback_updated.spec_decision_version().as_deref(),
            Some("2026-12-27T11:30:00Z")
        );

        let null_rounds = FactoryItemRecord {
            id: "fi-null-rounds".to_string(),
            stage: "building".to_string(),
            work_key: "issue:13".to_string(),
            item: json!({
                "specApproval": {
                    "state": "pending",
                    "requestedAt": "2026-12-27T12:00:00Z",
                    "rounds": null,
                    "sentAt": null
                }
            }),
            created_at: String::new(),
            updated_at: "2026-12-27T11:00:00Z".to_string(),
        };
        let decoded_null_rounds = null_rounds.spec_approval().expect("null rounds spec");
        assert_eq!(decoded_null_rounds.rounds, 0);
        assert_eq!(decoded_null_rounds.sent_at, None);
        assert_eq!(
            null_rounds.spec_decision_version().as_deref(),
            Some("2026-12-27T12:00:00Z")
        );

        let empty_version = FactoryItemRecord {
            id: "fi-3".to_string(),
            stage: "building".to_string(),
            work_key: "issue:12".to_string(),
            item: json!({ "specApproval": { "state": "pending", "requestedAt": "   " } }),
            created_at: String::new(),
            updated_at: String::new(),
        };
        assert_eq!(empty_version.spec_decision_version(), None);

        let with_version_json = serde_json::to_value(FactorySpecDecisionRequest {
            decision: "approve".to_string(),
            feedback: None,
            version: with_requested.spec_decision_version(),
        })
        .expect("serialize with version");
        assert_eq!(
            with_version_json,
            json!({
                "decision": "approve",
                "version": "2026-12-27T10:00:00Z"
            })
        );

        let without_version_json = serde_json::to_value(FactorySpecDecisionRequest {
            decision: "changes_requested".to_string(),
            feedback: Some("clarify error path".to_string()),
            version: None,
        })
        .expect("serialize without version");
        assert_eq!(
            without_version_json,
            json!({
                "decision": "changes_requested",
                "feedback": "clarify error path"
            })
        );
        assert!(without_version_json.get("version").is_none());
    }

    #[test]
    fn factory_item_preserves_fix_attempts_without_clobbering_retry_count() {
        let camel: FactoryItemRecord = serde_json::from_value(json!({
            "id": "fi-fix-1",
            "stage": "building",
            "workKey": "issue:acme/demo#1",
            "item": {
                "retry_count": 3,
                "fixAttempts": 2,
                "maxFixAttempts": 2
            }
        }))
        .expect("deserialize camelCase fixAttempts");
        assert_eq!(camel.fix_attempts(), 2);
        assert_eq!(camel.max_fix_attempts(), Some(2));
        assert_eq!(camel.item["retry_count"], 3);

        let snake: FactoryItemRecord = serde_json::from_value(json!({
            "id": "fi-fix-2",
            "stage": "building",
            "workKey": "issue:acme/demo#2",
            "item": {
                "retry_count": 1,
                "fix_attempts": 1,
                "maxFixAttempts": 9
            }
        }))
        .expect("deserialize snake_case fix_attempts");
        assert_eq!(snake.fix_attempts(), 1);
        assert_eq!(snake.max_fix_attempts(), Some(MAX_FACTORY_FIX_ATTEMPTS));
        assert_eq!(snake.item["retry_count"], 1);

        let absent: FactoryItemRecord = serde_json::from_value(json!({
            "id": "fi-fix-3",
            "stage": "candidate",
            "workKey": "issue:acme/demo#3",
            "item": { "retry_count": 4 }
        }))
        .expect("deserialize absent fixAttempts");
        assert_eq!(absent.fix_attempts(), 0);
        assert_eq!(absent.max_fix_attempts(), None);
        assert_eq!(absent.item["retry_count"], 4);
    }

    #[test]
    fn factory_tuning_and_autonomy_patch_round_trip_and_strip_legacy_keys() {
        let rec: FactoryLoopRecord = serde_json::from_value(json!({
            "projectId": "p1",
            "state": "idle",
            "loop": {
                "mode": "software_factory",
                "limits": {
                    "dailyBudgetUsd": 25.0,
                    "maxConcurrentBuilds": 3,
                    "maxFixAttempts": 1,
                    "specApproval": true
                },
                "tuning": {
                    "spotCheckPercent": 20,
                    "learnFromReviews": false
                }
            }
        }))
        .expect("deserialize loop record with tuning");
        let tuning = rec.tuning();
        assert_eq!(tuning.spot_check_percent, Some(20));
        assert_eq!(tuning.learn_from_reviews, Some(false));
        assert!(!tuning.effective_learn_from_reviews());
        assert_eq!(rec.limits().unwrap()["maxConcurrentBuilds"], 3);
        assert_eq!(rec.limits().unwrap()["maxFixAttempts"], 1);

        let default_loop: FactoryLoopRecord = serde_json::from_value(json!({
            "projectId": "p1",
            "state": "idle",
            "loop": { "mode": "manual" }
        }))
        .expect("deserialize loop record without tuning");
        assert!(default_loop.tuning().effective_learn_from_reviews());
        assert_eq!(default_loop.tuning().spot_check_percent, None);

        let patch = build_factory_autonomy_patch(
            FactoryAutonomyMode::SoftwareFactory,
            Some(&json!({
                "dailyBudgetUsd": 25.0,
                "maxConcurrentBuilds": 2,
                "maxFixAttempts": 1,
                "specApproval": true,
                "maxOpenPrs": 4,
                "maxReviewableLines": 800,
                "maxReviewableFiles": 30,
                "autoMerge": false,
                "allowDeploy": true,
                "unknownKey": "drop-me"
            })),
            Some(&FactoryTuningSettings {
                spot_check_percent: Some(15),
                learn_from_reviews: Some(false),
            }),
        )
        .expect("valid autonomy patch");
        assert_eq!(patch["mode"], "software_factory");
        assert_eq!(patch["limits"]["dailyBudgetUsd"], 25.0);
        assert_eq!(patch["limits"]["maxConcurrentBuilds"], 2);
        assert_eq!(patch["limits"]["maxFixAttempts"], 1);
        assert_eq!(patch["limits"]["specApproval"], true);
        assert_eq!(patch["limits"]["maxOpenPrs"], 4);
        assert_eq!(patch["limits"]["maxReviewableLines"], 800);
        assert_eq!(patch["limits"]["maxReviewableFiles"], 30);
        assert!(patch["limits"].get("autoMerge").is_none());
        assert!(patch["limits"].get("allowDeploy").is_none());
        assert!(patch["limits"].get("unknownKey").is_none());
        assert_eq!(patch["tuning"]["spotCheckPercent"], 15);
        assert_eq!(patch["tuning"]["learnFromReviews"], false);

        assert!(
            build_factory_autonomy_patch(
                FactoryAutonomyMode::SoftwareFactory,
                Some(&json!({ "maxFixAttempts": 3 })),
                None,
            )
            .is_err()
        );
        assert!(
            build_factory_autonomy_patch(
                FactoryAutonomyMode::SoftwareFactory,
                Some(&json!({ "maxConcurrentBuilds": 0 })),
                None,
            )
            .is_err()
        );
        assert!(
            build_factory_autonomy_patch(
                FactoryAutonomyMode::SoftwareFactory,
                None,
                Some(&FactoryTuningSettings {
                    spot_check_percent: Some(101),
                    learn_from_reviews: None,
                }),
            )
            .is_err()
        );
    }
}
