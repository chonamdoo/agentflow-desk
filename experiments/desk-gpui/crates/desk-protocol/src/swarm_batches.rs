use std::collections::{BTreeSet, HashSet};

use reqwest::Method;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::inbox::{InboxItem, InboxItemKind, InboxItemStatus, InboxNotify, RuntimeResponse};
use crate::session_question::{
    MAX_SESSION_QUESTION_ANSWER_BYTES, MAX_SESSION_QUESTION_ANSWER_VALUES,
    MAX_SESSION_QUESTION_ID_LEN, UserQuestionOption, UserQuestionPrompt, validate_question_schema,
    validate_session_question_answers, validate_session_question_identifier,
};

pub const MAX_SWARM_BATCH_LIMIT: usize = 200;
pub const MAX_SWARM_SLICE_REF_LEN: usize = 64;
const SWARM_DECISION_PROMPT_ID: &str = "decision";
pub const MAX_SWARM_ACTION_KEY_LEN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmBatchState {
    Proposed,
    Active,
    PartialFailure,
    Conflict,
    Completed,
    Rejected,
    #[serde(other)]
    Unknown,
}

impl SwarmBatchState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Active => "active",
            Self::PartialFailure => "partial_failure",
            Self::Conflict => "conflict",
            Self::Completed => "completed",
            Self::Rejected => "rejected",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse_known(raw: &str) -> Option<Self> {
        match raw.trim() {
            "proposed" => Some(Self::Proposed),
            "active" => Some(Self::Active),
            "partial_failure" => Some(Self::PartialFailure),
            "conflict" => Some(Self::Conflict),
            "completed" => Some(Self::Completed),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }

    pub fn is_visible_in_review(self) -> bool {
        matches!(
            self,
            Self::Proposed
                | Self::Active
                | Self::PartialFailure
                | Self::Conflict
                | Self::Completed
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmBatchStateFilter {
    All,
    Proposed,
    Active,
    PartialFailure,
    Conflict,
    Completed,
    Rejected,
}

impl SwarmBatchStateFilter {
    pub fn as_query_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Proposed => "proposed",
            Self::Active => "active",
            Self::PartialFailure => "partial_failure",
            Self::Conflict => "conflict",
            Self::Completed => "completed",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmBatchSliceStatus {
    Proposed,
    Running,
    Done,
    Merged,
    Failed,
    Withdrawn,
    Cancelled,
    Unknown,
    #[serde(other)]
    Other,
}

impl SwarmBatchSliceStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Running => "running",
            Self::Done => "done",
            Self::Merged => "merged",
            Self::Failed => "failed",
            Self::Withdrawn => "withdrawn",
            Self::Cancelled => "cancelled",
            Self::Unknown => "unknown",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmBatchDecisionAction {
    Approve,
    Reject,
}

impl SwarmBatchDecisionAction {
    pub fn as_path_segment(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Reject => "reject",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedWorkflow {
    pub selector: String,
    pub label: String,
    #[serde(default)]
    pub disposition: Option<String>,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchSliceDetail {
    #[serde(rename = "ref")]
    pub slice_ref: String,
    #[serde(default)]
    pub slice_id: String,
    #[serde(default)]
    pub attempt_count: u32,
    #[serde(default)]
    pub state: String,
    #[serde(default = "default_slice_status")]
    pub status: SwarmBatchSliceStatus,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub owned_paths: Vec<String>,
    #[serde(default)]
    pub acceptance_command: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub observed_model: Option<String>,
    #[serde(default)]
    pub model_observation_status: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub composition: Option<PlannedWorkflow>,
    #[serde(default)]
    pub af_run_id: Option<String>,
    #[serde(default)]
    pub board_provider: Option<String>,
    #[serde(default)]
    pub board_card_state: Option<String>,
    #[serde(default)]
    pub board_desired: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
    #[serde(default)]
    pub declared_owned_paths: Vec<String>,
    #[serde(default)]
    pub actual_changed_paths: Vec<String>,
    #[serde(default)]
    pub scope_matches_approved: Option<bool>,
    #[serde(default)]
    pub scope_drift: Vec<Value>,
    #[serde(default)]
    pub included_in_integration: Option<bool>,
    #[serde(default)]
    pub retryable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmDecision {
    pub inbox_id: String,
    pub project_id: String,
    pub run_id: String,
    pub action_key: String,
    pub prompt: UserQuestionPrompt,
}

fn optional_action_str<'a>(action: &'a Map<String, Value>, key: &str) -> Option<Option<&'a str>> {
    match action.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.as_str())),
        Some(_) => None,
    }
}

pub fn validate_swarm_action_key(raw: &str) -> Option<&str> {
    if raw.is_empty()
        || raw != raw.trim()
        || raw.len() > MAX_SWARM_ACTION_KEY_LEN
        || raw.chars().any(char::is_control)
    {
        return None;
    }
    Some(raw)
}

fn is_valid_action_key_consistency(
    action_key: &str,
    expected_decision: Option<&str>,
    is_text: bool,
) -> bool {
    if validate_swarm_action_key(action_key).is_none() {
        return false;
    }
    if action_key.starts_with('[') {
        let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(action_key) else {
            return false;
        };
        if arr.first().and_then(Value::as_str) != Some("decide") {
            return false;
        }
        if let Some(expected) = expected_decision
            && arr.get(4).and_then(Value::as_str) != Some(expected)
        {
            return false;
        }
        if is_text {
            if arr.len() != 7 || arr.get(6).and_then(Value::as_str) != Some("text") {
                return false;
            }
        } else if arr.len() != 6 {
            return false;
        }
    }
    true
}

fn parse_swarm_decision_inbox_id<'a>(
    inbox_id: &'a str,
    project_id: &str,
) -> Option<(&'a str, usize)> {
    validate_session_question_identifier(inbox_id, "inboxId").ok()?;
    let after_af = inbox_id.strip_prefix("af:")?;
    let after_project = after_af.strip_prefix(project_id)?.strip_prefix(':')?;
    let (card_key, index_raw) = after_project.rsplit_once(":question:")?;
    if card_key.is_empty()
        || card_key != card_key.trim()
        || card_key.len() > MAX_SESSION_QUESTION_ID_LEN
        || card_key.chars().any(char::is_control)
    {
        return None;
    }
    if index_raw.is_empty() || !index_raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let index = index_raw.parse::<usize>().ok()?;
    if index.to_string() != index_raw {
        return None;
    }
    Some((card_key, index))
}

impl SwarmDecision {
    pub fn from_inbox(item: &InboxItem) -> Option<Self> {
        if !item.is_af_managed()
            || item.kind != InboxItemKind::Question
            || item.status != InboxItemStatus::Open
            || item.notify != InboxNotify::NeedsYou
            || item.resolved_at.is_some()
            || item.session_id.is_some()
            || item.thread_id.is_some()
            || item.item_id.is_some()
            || !item.questions.is_empty()
        {
            return None;
        }

        validate_session_question_identifier(&item.id, "inboxId").ok()?;
        let item_project = item.project_id.as_deref()?;
        if validate_swarm_segment(item_project, "project_id").ok()? != item_project
            || validate_session_question_identifier(item_project, "projectId").is_err()
        {
            return None;
        }

        let af = item.resolution.as_ref()?.as_object()?.get("af")?.as_object()?;
        if af.get("op").and_then(Value::as_str) != Some("act")
            || af.get("endpoint").and_then(Value::as_str) != Some("/api/af/act")
        {
            return None;
        }

        let af_project = af.get("project").and_then(Value::as_str)?;
        if af_project != item_project {
            return None;
        }

        let card_key = af.get("cardKey").and_then(Value::as_str)?;
        if card_key.is_empty()
            || card_key != card_key.trim()
            || card_key.len() > MAX_SESSION_QUESTION_ID_LEN
            || card_key.chars().any(char::is_control)
        {
            return None;
        }

        let af_run = af.get("run").and_then(Value::as_str)?;
        if validate_swarm_segment(af_run, "run_id").ok()? != af_run
            || validate_session_question_identifier(af_run, "runId").is_err()
        {
            return None;
        }

        let body = af.get("body")?.as_object()?;
        if body.len() != 5 {
            return None;
        }
        if body.get("op").and_then(Value::as_str) != Some("decide")
            || body.get("project").and_then(Value::as_str) != Some(af_project)
            || body.get("run").and_then(Value::as_str) != Some(af_run)
        {
            return None;
        }
        let body_index = body
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())?;
        let action_key = body.get("action_key").and_then(Value::as_str)?;

        let expected_inbox_id = format!("af:{af_project}:{card_key}:question:{body_index}");
        if item.id != expected_inbox_id {
            return None;
        }
        let (parsed_card_key, parsed_index) = parse_swarm_decision_inbox_id(&item.id, af_project)?;
        if parsed_card_key != card_key || parsed_index != body_index {
            return None;
        }

        let action = af.get("action")?.as_object()?;
        if action.get("op").and_then(Value::as_str) != Some("decide") {
            return None;
        }
        let decision_id = action.get("decision").and_then(Value::as_str)?;
        if decision_id.is_empty()
            || decision_id != decision_id.trim()
            || decision_id.chars().any(char::is_control)
        {
            return None;
        }

        let is_text = match action.get("input") {
            None | Some(Value::Null) => false,
            Some(Value::String(s)) if s == "text" => true,
            Some(_) => return None,
        };
        if !is_valid_action_key_consistency(action_key, Some(decision_id), is_text) {
            return None;
        }

        let options = if is_text {
            if action.get("choices").is_some_and(|v| !v.is_null()) {
                return None;
            }
            Vec::new()
        } else {
            let raw_choices = action.get("choices")?.as_array()?;
            if raw_choices.is_empty() || raw_choices.len() > MAX_SESSION_QUESTION_ANSWER_VALUES {
                return None;
            }
            let mut parsed_options = Vec::with_capacity(raw_choices.len());
            let mut seen_labels = HashSet::with_capacity(raw_choices.len());
            for (idx, raw_choice) in raw_choices.iter().enumerate() {
                let choice_obj = raw_choice.as_object()?;
                let label = choice_obj.get("label").and_then(Value::as_str)?;
                if label.trim().is_empty()
                    || label.chars().any(char::is_control)
                    || label.len() > MAX_SESSION_QUESTION_ANSWER_BYTES
                    || !seen_labels.insert(label)
                {
                    return None;
                }
                if let Some(val) = choice_obj.get("value")
                    && !val.is_null()
                    && !val.is_string()
                {
                    return None;
                }
                let description = match choice_obj.get("description") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) => {
                        let trimmed = s.trim();
                        if trimmed.is_empty() {
                            None
                        } else if trimmed.chars().any(char::is_control) {
                            return None;
                        } else {
                            Some(trimmed.to_string())
                        }
                    }
                    Some(_) => return None,
                };
                parsed_options.push(UserQuestionOption {
                    id: format!("choice-{idx}"),
                    label: label.to_string(),
                    description,
                });
            }
            parsed_options
        };

        let action_label = optional_action_str(action, "label")?;
        let action_question = optional_action_str(action, "question")?;
        let action_delta = optional_action_str(action, "delta")?;

        let header = action_label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let title = item.title.trim();
                (!title.is_empty()).then_some(title)
            })
            .map(ToString::to_string);
        if header.as_deref().is_some_and(|h| h.contains('\0')) {
            return None;
        }

        let question = action_question
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| action_delta.map(str::trim).filter(|s| !s.is_empty()))
            .or_else(|| item.body.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .or_else(|| action_label.map(str::trim).filter(|s| !s.is_empty()))
            .or_else(|| {
                let title = item.title.trim();
                (!title.is_empty()).then_some(title)
            })?
            .to_string();
        if question.contains('\0') {
            return None;
        }

        let prompt = UserQuestionPrompt {
            id: SWARM_DECISION_PROMPT_ID.to_string(),
            header,
            question,
            options,
            multi_select: false,
            allow_free_text: is_text,
        };
        validate_question_schema(std::slice::from_ref(&prompt)).ok()?;

        Some(Self {
            inbox_id: item.id.clone(),
            project_id: af_project.to_string(),
            run_id: af_run.to_string(),
            action_key: action_key.to_string(),
            prompt,
        })
    }
}

fn default_slice_status() -> SwarmBatchSliceStatus {
    SwarmBatchSliceStatus::Proposed
}

impl SwarmBatchSliceDetail {
    pub fn effective_owned_paths(&self) -> &[String] {
        if !self.owned_paths.is_empty() {
            &self.owned_paths
        } else {
            &self.declared_owned_paths
        }
    }

    pub fn has_non_empty_task(&self) -> bool {
        self.task
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty())
    }

    pub fn is_known_failed_retryable(&self) -> bool {
        self.retryable
            && matches!(
                self.status,
                SwarmBatchSliceStatus::Failed | SwarmBatchSliceStatus::Withdrawn
            )
    }

    pub fn is_retry_eligible(&self) -> bool {
        self.is_known_failed_retryable()
            || (self.retryable && self.status == SwarmBatchSliceStatus::Unknown)
    }

    pub fn trimmed_af_run_id(&self) -> Option<&str> {
        self.af_run_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchScope {
    #[serde(default)]
    pub conflicts: Vec<Value>,
    #[serde(default)]
    pub scope_drift: Vec<Value>,
    #[serde(default)]
    pub completion_withheld: bool,
    #[serde(default)]
    pub degraded: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchIntegration {
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub completion_withheld: bool,
    #[serde(default)]
    pub included_slice_ids: Vec<String>,
    #[serde(default)]
    pub excluded_cancelled_slice_ids: Vec<String>,
    #[serde(default)]
    pub running_slice_ids: Vec<String>,
    #[serde(default)]
    pub failed_slice_ids: Vec<String>,
    #[serde(default)]
    pub unknown_slice_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchDetail {
    pub batch_id: String,
    pub plan_sha: String,
    pub state: SwarmBatchState,
    #[serde(default)]
    pub base_oid: String,
    #[serde(default)]
    pub board_available: Option<bool>,
    #[serde(default)]
    pub approved_at: Option<String>,
    #[serde(default)]
    pub consumed_at: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub slices: Vec<SwarmBatchSliceDetail>,
    #[serde(default)]
    pub scope: Option<SwarmBatchScope>,
    #[serde(default)]
    pub integration: Option<SwarmBatchIntegration>,
    #[serde(default)]
    pub warnings: Vec<SwarmBatchWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchWarning {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub unblock: Option<String>,
}

impl SwarmBatchDetail {
    pub fn unknown_slice_count(&self) -> usize {
        let from_slices = self
            .slices
            .iter()
            .filter(|s| s.status == SwarmBatchSliceStatus::Unknown)
            .count();
        let from_integration = self
            .integration
            .as_ref()
            .map(|i| i.unknown_slice_ids.len())
            .unwrap_or(0);
        from_slices.max(from_integration)
    }

    pub fn excluded_cancelled_count(&self) -> usize {
        let from_slices = self
            .slices
            .iter()
            .filter(|s| s.status == SwarmBatchSliceStatus::Cancelled)
            .count();
        let from_integration = self
            .integration
            .as_ref()
            .map(|i| i.excluded_cancelled_slice_ids.len())
            .unwrap_or(0);
        from_slices.max(from_integration)
    }

    pub fn known_failed_retry_refs(&self) -> Vec<String> {
        if matches!(
            self.state,
            SwarmBatchState::Proposed
                | SwarmBatchState::Completed
                | SwarmBatchState::Rejected
                | SwarmBatchState::Unknown
        ) {
            return Vec::new();
        }
        self.slices
            .iter()
            .filter(|s| s.is_known_failed_retryable())
            .filter_map(|s| {
                let trimmed = s.slice_ref.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            })
            .collect()
    }

    pub fn has_completion_withheld(&self) -> bool {
        self.state == SwarmBatchState::Conflict
            || self
                .scope
                .as_ref()
                .is_some_and(|scope| {
                    scope.completion_withheld
                        || scope.degraded.as_deref().is_some_and(|d| !d.trim().is_empty())
                        || !scope.conflicts.is_empty()
                        || !scope.scope_drift.is_empty()
                })
            || self
                .integration
                .as_ref()
                .is_some_and(|i| i.completion_withheld)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchListResponse {
    #[serde(default)]
    pub batches: Vec<SwarmBatchDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchDispatchError {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchSliceOutcome {
    #[serde(default)]
    pub slice_id: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub af_run_id: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
}

fn deserialize_compact_outcomes<'de, D>(
    deserializer: D,
) -> Result<Vec<SwarmBatchSliceOutcome>, D::Error>
where
    D: Deserializer<'de>,
{
    let items: Vec<Option<SwarmBatchSliceOutcome>> = Vec::deserialize(deserializer)?;
    Ok(items.into_iter().flatten().collect())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchDecisionResponse {
    #[serde(default, deserialize_with = "deserialize_compact_outcomes")]
    pub slices: Vec<SwarmBatchSliceOutcome>,
    #[serde(default)]
    pub dispatch_error: Option<SwarmBatchDispatchError>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchRetryResponse {
    #[serde(default, deserialize_with = "deserialize_compact_outcomes")]
    pub slices: Vec<SwarmBatchSliceOutcome>,
    #[serde(default)]
    pub retried: Vec<SwarmBatchSliceOutcome>,
    #[serde(default)]
    pub preserved: Vec<SwarmBatchSliceOutcome>,
    #[serde(default)]
    pub unknown: Vec<SwarmBatchSliceOutcome>,
    #[serde(default)]
    pub excluded_cancelled: Vec<SwarmBatchSliceOutcome>,
    #[serde(default)]
    pub dispatch_error: Option<SwarmBatchDispatchError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchRealtimeEvent {
    pub action: String,
    pub project_id: String,
    pub batch_id: String,
    pub plan_sha: String,
    pub state: SwarmBatchState,
    pub at: String,
}

impl SwarmBatchRealtimeEvent {
    pub fn parse_trusted(
        action: &str,
        project_id: &str,
        batch_id: &str,
        plan_sha: &str,
        state: &str,
        at: &str,
    ) -> Option<Self> {
        let clean_action = action.trim();
        let clean_project = validate_swarm_segment(project_id, "project_id").ok()?;
        let clean_batch = validate_swarm_segment(batch_id, "batch_id").ok()?;
        let clean_sha = plan_sha.trim();
        if clean_action.is_empty() || clean_sha.is_empty() {
            return None;
        }
        let parsed_state = SwarmBatchState::parse_known(state).or_else(|| {
            (clean_action == "rejected").then_some(SwarmBatchState::Rejected)
        })?;
        Some(Self {
            action: clean_action.to_string(),
            project_id: clean_project.to_string(),
            batch_id: clean_batch.to_string(),
            plan_sha: clean_sha.to_string(),
            state: parsed_state,
            at: at.trim().to_string(),
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SwarmBatchDecisionBody<'a> {
    plan_sha: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    compositions_shown: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SwarmBatchRetryBody<'a> {
    plan_sha: &'a str,
    slice_refs: &'a [String],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchReviseSliceRequest {
    #[serde(rename = "ref")]
    pub slice_ref: String,
    pub task: String,
    pub owned_paths: Vec<String>,
    pub acceptance_command: String,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchReviseRequest {
    pub plan_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_oid: Option<String>,
    pub slices: Vec<SwarmBatchReviseSliceRequest>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmBatchReviseResponse {
    #[serde(default)]
    pub batch_id: String,
    #[serde(default)]
    pub plan_sha: String,
    #[serde(default)]
    pub previous_plan_sha: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub base_oid: Option<String>,
    #[serde(default)]
    pub slices: Vec<SwarmBatchSliceDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct SwarmDecisionActBody {
    project: String,
    run: String,
    op: &'static str,
    index: usize,
    action_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    choice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SwarmDecisionActResponse {
    #[serde(default)]
    code: Option<i32>,
    #[serde(default, rename = "timedOut")]
    timed_out: Option<bool>,
    #[serde(default, rename = "timed_out")]
    timed_out_snake: Option<bool>,
    #[serde(default)]
    stdout: String,
    #[serde(default)]
    stderr: String,
}

fn build_swarm_decision_act_body(
    decision: &SwarmDecision,
    response: &RuntimeResponse,
) -> Result<SwarmDecisionActBody, DeskError> {
    let clean_project = validate_swarm_segment(&decision.project_id, "project_id")?;
    if clean_project != decision.project_id
        || validate_session_question_identifier(&decision.project_id, "projectId").is_err()
    {
        return Err(DeskError::InvalidConfig(
            "swarm decision project_id is invalid".to_string(),
        ));
    }
    let clean_run = validate_swarm_segment(&decision.run_id, "run_id")?;
    if clean_run != decision.run_id
        || validate_session_question_identifier(&decision.run_id, "runId").is_err()
    {
        return Err(DeskError::InvalidConfig(
            "swarm decision run_id is invalid".to_string(),
        ));
    }
    let (_card_key, index) = parse_swarm_decision_inbox_id(&decision.inbox_id, clean_project)
        .ok_or_else(|| {
            DeskError::InvalidConfig(
                "swarm decision inbox_id is invalid or does not match project_id".to_string(),
            )
        })?;

    if decision.prompt.id != SWARM_DECISION_PROMPT_ID {
        return Err(DeskError::InvalidConfig(
            "swarm decision prompt id must be 'decision'".to_string(),
        ));
    }
    if decision.prompt.multi_select {
        return Err(DeskError::InvalidConfig(
            "swarm decision does not support multi-select prompts".to_string(),
        ));
    }
    validate_question_schema(std::slice::from_ref(&decision.prompt))
        .map_err(|err| DeskError::InvalidConfig(err.to_string()))?;

    let is_text = decision.prompt.allow_free_text;
    if is_text && !decision.prompt.options.is_empty() {
        return Err(DeskError::InvalidConfig(
            "swarm decision cannot mix text input and choice options".to_string(),
        ));
    }
    if !is_text && decision.prompt.options.is_empty() {
        return Err(DeskError::InvalidConfig(
            "swarm decision choice prompt must have at least one choice".to_string(),
        ));
    }
    if !is_valid_action_key_consistency(&decision.action_key, None, is_text) {
        return Err(DeskError::InvalidConfig(
            "swarm decision action_key is invalid".to_string(),
        ));
    }

    if !is_text {
        if decision.prompt.options.len() > MAX_SESSION_QUESTION_ANSWER_VALUES {
            return Err(DeskError::InvalidConfig(
                "swarm decision exceeds maximum choice count".to_string(),
            ));
        }
        let mut seen_labels = HashSet::with_capacity(decision.prompt.options.len());
        for (idx, opt) in decision.prompt.options.iter().enumerate() {
            if opt.id != format!("choice-{idx}") {
                return Err(DeskError::InvalidConfig(
                    "swarm decision choice option id must follow choice-<index>".to_string(),
                ));
            }
            if opt.label.trim().is_empty()
                || opt.label.chars().any(char::is_control)
                || opt.label.len() > MAX_SESSION_QUESTION_ANSWER_BYTES
                || !seen_labels.insert(opt.label.as_str())
            {
                return Err(DeskError::InvalidConfig(
                    "swarm decision choice labels must be valid and unique".to_string(),
                ));
            }
        }
    }

    let RuntimeResponse::Answer { answers } = response else {
        return Err(DeskError::InvalidConfig(
            "swarm decision requires an Answer runtime response".to_string(),
        ));
    };
    let validated = validate_session_question_answers(
        std::slice::from_ref(&decision.prompt),
        answers,
    )
    .map_err(|err| DeskError::InvalidConfig(err.to_string()))?;
    let values = validated
        .get(SWARM_DECISION_PROMPT_ID)
        .ok_or_else(|| DeskError::InvalidConfig("missing decision answer".to_string()))?;
    if validated.len() != 1 || values.len() != 1 {
        return Err(DeskError::InvalidConfig(
            "swarm decision requires a single answer value".to_string(),
        ));
    }
    let answer = &values[0];

    if is_text {
        Ok(SwarmDecisionActBody {
            project: decision.project_id.clone(),
            run: decision.run_id.clone(),
            op: "decide",
            index,
            action_key: decision.action_key.clone(),
            choice: None,
            text: Some(answer.clone()),
        })
    } else {
        let selected = decision
            .prompt
            .options
            .iter()
            .find(|opt| opt.id == *answer)
            .ok_or_else(|| {
                DeskError::InvalidConfig(
                    "swarm decision choice must match a registered choice id".to_string(),
                )
            })?;
        Ok(SwarmDecisionActBody {
            project: decision.project_id.clone(),
            run: decision.run_id.clone(),
            op: "decide",
            index,
            action_key: decision.action_key.clone(),
            choice: Some(selected.label.clone()),
            text: None,
        })
    }
}

fn validate_swarm_decision_act_response(
    response: SwarmDecisionActResponse,
) -> Result<(), DeskError> {
    if response.timed_out == Some(true) || response.timed_out_snake == Some(true) {
        return Err(DeskError::Protocol(
            "swarm decision act timed out".to_string(),
        ));
    }
    if response.timed_out != Some(false) {
        return Err(DeskError::Protocol(
            "swarm decision act response missing timedOut status".to_string(),
        ));
    }
    match response.code {
        Some(0) => Ok(()),
        Some(exit_code) => {
            let detail = response.stderr.trim();
            let detail = if detail.is_empty() {
                response.stdout.trim()
            } else {
                detail
            };
            if detail.is_empty() {
                Err(DeskError::Protocol(format!(
                    "swarm decision act exited with code {exit_code}"
                )))
            } else {
                Err(DeskError::Protocol(format!(
                    "swarm decision act exited with code {exit_code}: {detail}"
                )))
            }
        }
        None => Err(DeskError::Protocol(
            "swarm decision act response missing CLI exit code".to_string(),
        )),
    }
}

pub(crate) fn validate_swarm_segment<'a>(raw: &'a str, label: &str) -> Result<&'a str, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || matches!(trimmed, "." | "..")
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must be a valid single path segment"
        )));
    }
    Ok(trimmed)
}

fn validate_plan_sha(raw: &str) -> Result<&str, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(DeskError::InvalidConfig(
            "plan_sha must not be empty".to_string(),
        ));
    }
    Ok(trimmed)
}

pub fn normalize_retry_slice_refs(slice_refs: &[String]) -> Result<Vec<String>, DeskError> {
    if slice_refs.is_empty() {
        return Err(DeskError::InvalidConfig(
            "slice_refs must contain at least one slice ref".to_string(),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(slice_refs.len());
    for raw in slice_refs {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.len() > MAX_SWARM_SLICE_REF_LEN
            || trimmed.contains('\0')
        {
            return Err(DeskError::InvalidConfig(
                "each slice ref must be 1..=64 non-empty characters".to_string(),
            ));
        }
        if seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    Ok(out)
}

impl DeskClient {
    pub async fn list_swarm_batches(
        &self,
        project_id: &str,
        state: SwarmBatchStateFilter,
        limit: Option<usize>,
    ) -> Result<SwarmBatchListResponse, DeskError> {
        let clean_project = validate_swarm_segment(project_id, "project_id")?;
        let mut url = self.config().http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_project)
            .push("swarm")
            .push("batches");
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("state", state.as_query_str());
            if let Some(raw_limit) = limit {
                let clamped = raw_limit.clamp(1, MAX_SWARM_BATCH_LIMIT);
                query.append_pair("limit", &clamped.to_string());
            }
        }
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn inspect_swarm_batch(
        &self,
        project_id: &str,
        batch_id: &str,
    ) -> Result<SwarmBatchDetail, DeskError> {
        let clean_project = validate_swarm_segment(project_id, "project_id")?;
        let clean_batch = validate_swarm_segment(batch_id, "batch_id")?;
        let mut url = self.config().http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_project)
            .push("swarm")
            .push("batches")
            .push(clean_batch);
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn decide_swarm_batch(
        &self,
        project_id: &str,
        batch_id: &str,
        plan_sha: &str,
        action: SwarmBatchDecisionAction,
    ) -> Result<SwarmBatchDecisionResponse, DeskError> {
        self.decide_shown_swarm_batch(project_id, batch_id, plan_sha, action, false)
            .await
    }

    pub async fn decide_shown_swarm_batch(
        &self,
        project_id: &str,
        batch_id: &str,
        plan_sha: &str,
        action: SwarmBatchDecisionAction,
        compositions_shown: bool,
    ) -> Result<SwarmBatchDecisionResponse, DeskError> {
        let clean_project = validate_swarm_segment(project_id, "project_id")?;
        let clean_batch = validate_swarm_segment(batch_id, "batch_id")?;
        let clean_sha = validate_plan_sha(plan_sha)?;
        let mut url = self.config().http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_project)
            .push("swarm")
            .push("batches")
            .push(clean_batch)
            .push(action.as_path_segment());
        let body = SwarmBatchDecisionBody {
            plan_sha: clean_sha,
            compositions_shown: compositions_shown.then_some(true),
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn retry_swarm_batch(
        &self,
        project_id: &str,
        batch_id: &str,
        plan_sha: &str,
        slice_refs: &[String],
    ) -> Result<SwarmBatchRetryResponse, DeskError> {
        let clean_project = validate_swarm_segment(project_id, "project_id")?;
        let clean_batch = validate_swarm_segment(batch_id, "batch_id")?;
        let clean_sha = validate_plan_sha(plan_sha)?;
        let cleaned_refs = normalize_retry_slice_refs(slice_refs)?;
        let mut url = self.config().http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_project)
            .push("swarm")
            .push("batches")
            .push(clean_batch)
            .push("retry");
        let body = SwarmBatchRetryBody {
            plan_sha: clean_sha,
            slice_refs: &cleaned_refs,
        };
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn revise_swarm_batch(
        &self,
        project_id: &str,
        batch_id: &str,
        req: &SwarmBatchReviseRequest,
    ) -> Result<SwarmBatchReviseResponse, DeskError> {
        let clean_project = validate_swarm_segment(project_id, "project_id")?;
        let clean_batch = validate_swarm_segment(batch_id, "batch_id")?;
        let _ = validate_plan_sha(&req.plan_sha)?;
        if req.slices.is_empty() {
            return Err(DeskError::InvalidConfig(
                "A revised batch requires at least one slice".to_string(),
            ));
        }
        let mut url = self.config().http_url("api/projects")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(clean_project)
            .push("swarm")
            .push("batches")
            .push(clean_batch);
        let response = self
            .authorized_request(Method::PATCH, url)?
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn answer_swarm_decision(
        &self,
        decision: &SwarmDecision,
        response: &RuntimeResponse,
    ) -> Result<(), DeskError> {
        let body = build_swarm_decision_act_body(decision, response)?;
        let url = self.config().http_url("api/af/act")?;
        let http_response = self
            .authorized_request(Method::POST, url)?
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let outcome: SwarmDecisionActResponse = decode_json_response(http_response).await?;
        validate_swarm_decision_act_response(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deserializes_full_batch_detail_view_and_helpers() {
        let raw = json!({
            "batches": [{
                "batchId": "plan-1",
                "planSha": "sha-1",
                "state": "partial_failure",
                "baseOid": "abc123",
                "boardAvailable": true,
                "approvedAt": "2026-12-21T00:00:00Z",
                "consumedAt": "2026-12-21T00:00:00Z",
                "slices": [
                    {
                        "ref": "s1",
                        "sliceId": "sl-1",
                        "attemptCount": 1,
                        "state": "submitted",
                        "status": "done",
                        "task": "인증 모듈 수정",
                        "ownedPaths": ["src/auth/**"],
                        "acceptanceCommand": "cargo test auth",
                        "provider": "claude",
                        "model": "claude-sonnet",
                        "effort": "medium",
                        "afRunId": "run-1",
                        "declaredOwnedPaths": ["src/auth/**"],
                        "actualChangedPaths": ["src/auth/mod.rs"],
                        "scopeMatchesApproved": true,
                        "scopeDrift": [],
                        "includedInIntegration": true,
                        "retryable": false
                    },
                    {
                        "ref": "s2",
                        "sliceId": "sl-2",
                        "attemptCount": 2,
                        "state": "submitted",
                        "status": "failed",
                        "task": "API 응답 처리",
                        "ownedPaths": ["src/api/**"],
                        "acceptanceCommand": "cargo test api",
                        "provider": "codex",
                        "model": "gpt-5",
                        "afRunId": "run-2",
                        "retryable": true
                    },
                    {
                        "ref": "s3",
                        "sliceId": "sl-3",
                        "attemptCount": 1,
                        "state": "unknown",
                        "status": "unknown",
                        "task": "설정 변경",
                        "ownedPaths": ["src/config/**"],
                        "acceptanceCommand": "cargo test config",
                        "provider": "claude",
                        "model": "claude-sonnet",
                        "retryable": false
                    }
                ],
                "scope": {
                    "conflicts": [],
                    "scopeDrift": [],
                    "completionWithheld": false,
                    "degraded": null
                },
                "integration": {
                    "ready": false,
                    "completionWithheld": false,
                    "includedSliceIds": ["sl-1"],
                    "excludedCancelledSliceIds": ["sl-cancel"],
                    "runningSliceIds": [],
                    "failedSliceIds": ["sl-2"],
                    "unknownSliceIds": ["sl-3"]
                }
            }]
        });
        let parsed: SwarmBatchListResponse = serde_json::from_value(raw).expect("parse list");
        assert_eq!(parsed.batches.len(), 1);
        let batch = &parsed.batches[0];
        assert_eq!(batch.state, SwarmBatchState::PartialFailure);
        assert_eq!(batch.known_failed_retry_refs(), vec!["s2".to_string()]);
        assert_eq!(batch.unknown_slice_count(), 1);
        assert_eq!(batch.excluded_cancelled_count(), 1);
        assert!(!batch.slices[2].is_retry_eligible());
        assert!(batch.slices[1].is_retry_eligible());
    }

    #[test]
    fn realtime_event_rejects_malformed_or_forged_fields() {
        assert!(
            SwarmBatchRealtimeEvent::parse_trusted(
                "approved",
                "proj-1",
                "plan-1",
                "sha-1",
                "active",
                "2026-12-21T00:00:00Z"
            )
            .is_some()
        );
        assert!(
            SwarmBatchRealtimeEvent::parse_trusted(
                "approved",
                "../escape",
                "plan-1",
                "sha-1",
                "active",
                ""
            )
            .is_none()
        );
        assert!(
            SwarmBatchRealtimeEvent::parse_trusted(
                "approved",
                "proj-1",
                "plan-1",
                "",
                "active",
                ""
            )
            .is_none()
        );
        assert!(
            SwarmBatchRealtimeEvent::parse_trusted(
                "approved",
                "proj-1",
                "plan-1",
                "sha-1",
                "forged_state",
                ""
            )
            .is_none()
        );
    }

    #[test]
    fn approval_says_workflows_were_shown_only_when_asked_to() {
        let body = |compositions_shown| {
            serde_json::to_value(SwarmBatchDecisionBody {
                plan_sha: "sha-1",
                compositions_shown,
            })
            .expect("body")
        };
        assert_eq!(body(None), json!({"planSha": "sha-1"}));
        assert_eq!(
            body(Some(true)),
            json!({"planSha": "sha-1", "compositionsShown": true})
        );
    }

    #[test]
    fn retry_slice_refs_validation_deduplicates_and_rejects_empty() {
        assert!(normalize_retry_slice_refs(&[]).is_err());
        assert!(normalize_retry_slice_refs(&["   ".to_string()]).is_err());
        let refs = normalize_retry_slice_refs(&[
            " s2 ".to_string(),
            "s2".to_string(),
            "s3".to_string(),
        ])
        .expect("valid refs");
        assert_eq!(refs, vec!["s2".to_string(), "s3".to_string()]);
    }

    #[test]
    fn wire_slice_detail_ignores_legacy_linked_questions_field() {
        let raw = json!({
            "batches": [{
                "batchId": "plan-lq",
                "planSha": "sha-lq",
                "state": "active",
                "slices": [
                    {
                        "ref": "s1",
                        "sliceId": "sl-1",
                        "attemptCount": 1,
                        "state": "submitted",
                        "status": "running",
                        "afRunId": "run-1",
                        "linkedQuestions": [
                            { "sessionId": "sess-1", "requestId": "req-1" }
                        ]
                    },
                    {
                        "ref": "s2",
                        "sliceId": "sl-2",
                        "attemptCount": 1,
                        "state": "submitted",
                        "status": "running",
                        "afRunId": "run-2",
                        "linkedQuestions": null
                    }
                ]
            }]
        });
        let parsed: SwarmBatchListResponse = serde_json::from_value(raw).expect("parse list");
        assert_eq!(parsed.batches.len(), 1);
        assert_eq!(parsed.batches[0].slices.len(), 2);
        assert_eq!(parsed.batches[0].slices[0].trimmed_af_run_id(), Some("run-1"));
        assert_eq!(parsed.batches[0].slices[1].trimmed_af_run_id(), Some("run-2"));
    }

    #[test]
    fn completed_state_is_visible_in_review_and_forbids_retry_refs() {
        assert!(SwarmBatchState::Proposed.is_visible_in_review());
        assert!(SwarmBatchState::Active.is_visible_in_review());
        assert!(SwarmBatchState::PartialFailure.is_visible_in_review());
        assert!(SwarmBatchState::Conflict.is_visible_in_review());
        assert!(SwarmBatchState::Completed.is_visible_in_review());
        assert!(!SwarmBatchState::Rejected.is_visible_in_review());
        assert!(!SwarmBatchState::Unknown.is_visible_in_review());
        assert_eq!(SwarmBatchStateFilter::All.as_query_str(), "all");

        let raw = json!({
            "batchId": "plan-completed",
            "planSha": "sha-completed",
            "state": "completed",
            "slices": [
                {
                    "ref": "s1",
                    "sliceId": "sl-1",
                    "attemptCount": 1,
                    "state": "submitted",
                    "status": "failed",
                    "retryable": true
                }
            ]
        });
        let parsed: SwarmBatchDetail = serde_json::from_value(raw).expect("parse completed");
        assert!(parsed.known_failed_retry_refs().is_empty());
    }

    fn sample_choice_af_inbox_json() -> Value {
        let action_key = serde_json::to_string(&json!([
            "decide",
            Value::Null,
            Value::Null,
            Value::Null,
            "config-policy",
            Value::Null
        ]))
        .expect("action key");
        json!({
            "id": "af:proj-1:card:sl-3:question:0",
            "kind": "question",
            "status": "open",
            "priority": "high",
            "notify": "needs_you",
            "title": "설정 변경",
            "body": "기존 설정을 유지할까요?",
            "projectId": "proj-1",
            "sessionId": null,
            "threadId": null,
            "itemId": null,
            "requestId": "req-s3-config",
            "createdAt": "2026-12-21T00:00:00Z",
            "updatedAt": "2026-12-21T00:00:00Z",
            "resolvedAt": null,
            "resolution": {
                "af": {
                    "op": "act",
                    "endpoint": "/api/af/act",
                    "project": "proj-1",
                    "cardKey": "card:sl-3",
                    "run": "run-3",
                    "body": {
                        "project": "proj-1",
                        "run": "run-3",
                        "op": "decide",
                        "index": 0,
                        "action_key": action_key
                    },
                    "action": {
                        "op": "decide",
                        "label": "설정 변경",
                        "question": "기존 설정을 유지할까요?",
                        "decision": "config-policy",
                        "choices": [
                            {
                                "label": "유지",
                                "value": "keep",
                                "argv": [
                                    "decision", "answer", "--worktree", "/tmp/wt-forged",
                                    "--run", "run-forged", "--option", "99", "--if-unanswered", "--", "forged"
                                ]
                            },
                            {
                                "label": "변경",
                                "value": "change",
                                "argv": [
                                    "decision", "answer", "--worktree", "/tmp/wt-3",
                                    "--run", "run-3", "--option", "2", "--if-unanswered", "--", "config-policy"
                                ]
                            }
                        ]
                    }
                }
            }
        })
    }

    fn sample_text_af_inbox_json() -> Value {
        let long_wt = format!("/private/tmp/{}/wt-3", "a".repeat(240));
        let argv = [
            "decision",
            "answer",
            "--worktree",
            long_wt.as_str(),
            "--run",
            "run-3",
            "--id",
            "config-policy",
            "--text-stdin",
        ];
        let action_key = serde_json::to_string(&json!([
            "decide",
            Value::Null,
            Value::Null,
            Value::Null,
            "config-policy",
            argv,
            "text"
        ]))
        .expect("text action key");
        json!({
            "id": "af:proj-1:card:sl-3:question:1",
            "kind": "question",
            "status": "open",
            "priority": "high",
            "notify": "needs_you",
            "title": "직접 답변",
            "body": "원하는 설정을 입력하세요",
            "projectId": "proj-1",
            "sessionId": null,
            "threadId": null,
            "itemId": null,
            "requestId": "req-s3-config",
            "createdAt": "2026-12-21T00:00:00Z",
            "updatedAt": "2026-12-21T00:00:00Z",
            "resolvedAt": null,
            "resolution": {
                "af": {
                    "op": "act",
                    "endpoint": "/api/af/act",
                    "project": "proj-1",
                    "cardKey": "card:sl-3",
                    "run": "run-3",
                    "argv": ["poisoned", "--run", "run-other"],
                    "body": {
                        "project": "proj-1",
                        "run": "run-3",
                        "op": "decide",
                        "index": 1,
                        "action_key": action_key
                    },
                    "action": {
                        "op": "decide",
                        "label": "직접 답변",
                        "question": "원하는 설정을 입력하세요",
                        "decision": "config-policy",
                        "input": "text",
                        "argv": ["poisoned", "--run", "run-other"]
                    }
                }
            }
        })
    }

    #[test]
    fn swarm_decision_from_inbox_parses_real_wire_choice_and_text_actions() {
        let choice_item: InboxItem =
            serde_json::from_value(sample_choice_af_inbox_json()).expect("choice inbox item");
        let choice_decision =
            SwarmDecision::from_inbox(&choice_item).expect("parse choice decision");
        assert_eq!(choice_decision.inbox_id, "af:proj-1:card:sl-3:question:0");
        assert_eq!(choice_decision.project_id, "proj-1");
        assert_eq!(choice_decision.run_id, "run-3");
        assert_eq!(choice_decision.prompt.id, "decision");
        assert_eq!(choice_decision.prompt.header.as_deref(), Some("설정 변경"));
        assert_eq!(choice_decision.prompt.question, "기존 설정을 유지할까요?");
        assert!(!choice_decision.prompt.multi_select);
        assert!(!choice_decision.prompt.allow_free_text);
        assert_eq!(
            choice_decision.prompt.options,
            vec![
                UserQuestionOption {
                    id: "choice-0".to_string(),
                    label: "유지".to_string(),
                    description: None,
                },
                UserQuestionOption {
                    id: "choice-1".to_string(),
                    label: "변경".to_string(),
                    description: None,
                },
            ]
        );

        let text_item: InboxItem =
            serde_json::from_value(sample_text_af_inbox_json()).expect("text inbox item");
        let text_decision = SwarmDecision::from_inbox(&text_item).expect("parse text decision");
        assert_eq!(text_decision.inbox_id, "af:proj-1:card:sl-3:question:1");
        assert_eq!(text_decision.project_id, "proj-1");
        assert_eq!(text_decision.run_id, "run-3");
        assert!(text_decision.action_key.len() > MAX_SESSION_QUESTION_ID_LEN);
        assert_eq!(text_decision.prompt.id, "decision");
        assert_eq!(text_decision.prompt.header.as_deref(), Some("직접 답변"));
        assert_eq!(text_decision.prompt.question, "원하는 설정을 입력하세요");
        assert!(!text_decision.prompt.multi_select);
        assert!(text_decision.prompt.allow_free_text);
        assert!(text_decision.prompt.options.is_empty());
    }

    #[test]
    fn swarm_decision_from_inbox_rejects_forged_mismatched_and_ambiguous_items() {
        let mut cases: Vec<(&str, Value)> = Vec::new();

        let mut non_af = sample_choice_af_inbox_json();
        non_af["id"] = json!("inb-1");
        cases.push(("non_af_id", non_af));

        let mut wrong_kind = sample_choice_af_inbox_json();
        wrong_kind["kind"] = json!("approval");
        cases.push(("wrong_kind", wrong_kind));

        let mut closed_status = sample_choice_af_inbox_json();
        closed_status["status"] = json!("resolved");
        cases.push(("resolved_status", closed_status));

        let mut resolved_at = sample_choice_af_inbox_json();
        resolved_at["resolvedAt"] = json!("2026-12-21T00:01:00Z");
        cases.push(("resolved_at_present", resolved_at));

        let mut wrong_notify = sample_choice_af_inbox_json();
        wrong_notify["notify"] = json!("failure");
        cases.push(("wrong_notify", wrong_notify));

        let mut has_session_id = sample_choice_af_inbox_json();
        has_session_id["sessionId"] = json!("sess-1");
        cases.push(("session_id_present", has_session_id));

        let mut has_thread_id = sample_choice_af_inbox_json();
        has_thread_id["threadId"] = json!("thread-1");
        cases.push(("thread_id_present", has_thread_id));

        let mut has_item_id = sample_choice_af_inbox_json();
        has_item_id["itemId"] = json!("item-1");
        cases.push(("item_id_present", has_item_id));

        let mut has_questions = sample_choice_af_inbox_json();
        has_questions["questions"] = json!([{
            "id": "decision",
            "question": "forged",
            "options": [{ "id": "choice-0", "label": "유지" }]
        }]);
        cases.push(("session_questions_present", has_questions));

        let mut wrong_endpoint = sample_choice_af_inbox_json();
        wrong_endpoint["resolution"]["af"]["endpoint"] = json!("/api/sessions/s1/respond");
        cases.push(("wrong_endpoint", wrong_endpoint));

        let mut wrong_af_op = sample_choice_af_inbox_json();
        wrong_af_op["resolution"]["af"]["op"] = json!("approve");
        cases.push(("wrong_af_op", wrong_af_op));

        let mut null_body = sample_choice_af_inbox_json();
        null_body["resolution"]["af"]["body"] = Value::Null;
        cases.push(("null_body", null_body));

        let mut body_with_argv = sample_choice_af_inbox_json();
        body_with_argv["resolution"]["af"]["body"]["argv"] = json!(["decision", "answer"]);
        cases.push(("body_with_argv", body_with_argv));

        let mut body_with_choice = sample_choice_af_inbox_json();
        body_with_choice["resolution"]["af"]["body"]["choice"] = json!("유지");
        cases.push(("body_with_prebaked_choice", body_with_choice));

        let mut proj_mismatch_af = sample_choice_af_inbox_json();
        proj_mismatch_af["resolution"]["af"]["project"] = json!("proj-other");
        cases.push(("project_mismatch_af", proj_mismatch_af));

        let mut proj_mismatch_body = sample_choice_af_inbox_json();
        proj_mismatch_body["resolution"]["af"]["body"]["project"] = json!("proj-other");
        cases.push(("project_mismatch_body", proj_mismatch_body));

        let mut run_mismatch_body = sample_choice_af_inbox_json();
        run_mismatch_body["resolution"]["af"]["body"]["run"] = json!("run-other");
        cases.push(("run_mismatch_body", run_mismatch_body));

        let mut card_key_mismatch = sample_choice_af_inbox_json();
        card_key_mismatch["resolution"]["af"]["cardKey"] = json!("card:sl-other");
        cases.push(("card_key_mismatch", card_key_mismatch));

        let mut index_mismatch = sample_choice_af_inbox_json();
        index_mismatch["resolution"]["af"]["body"]["index"] = json!(2);
        cases.push(("index_mismatch", index_mismatch));

        let mut leading_zero_id = sample_choice_af_inbox_json();
        leading_zero_id["id"] = json!("af:proj-1:card:sl-3:question:00");
        cases.push(("leading_zero_id", leading_zero_id));

        let mut wrong_body_op = sample_choice_af_inbox_json();
        wrong_body_op["resolution"]["af"]["body"]["op"] = json!("approve");
        cases.push(("wrong_body_op", wrong_body_op));

        let mut wrong_action_op = sample_choice_af_inbox_json();
        wrong_action_op["resolution"]["af"]["action"]["op"] = json!("approve");
        cases.push(("wrong_action_op", wrong_action_op));

        let mut missing_decision = sample_choice_af_inbox_json();
        missing_decision["resolution"]["af"]["action"]["decision"] = json!("");
        cases.push(("empty_decision", missing_decision));

        let mut mixed_text_and_choices = sample_text_af_inbox_json();
        mixed_text_and_choices["resolution"]["af"]["action"]["choices"] =
            json!([{ "label": "유지" }]);
        cases.push(("mixed_text_and_choices", mixed_text_and_choices));

        let mut mixed_text_and_empty_choices = sample_text_af_inbox_json();
        mixed_text_and_empty_choices["resolution"]["af"]["action"]["choices"] = json!([]);
        cases.push(("mixed_text_and_empty_choices", mixed_text_and_empty_choices));

        let mut unknown_input = sample_choice_af_inbox_json();
        unknown_input["resolution"]["af"]["action"]["input"] = json!("number");
        cases.push(("unknown_input_kind", unknown_input));

        let mut empty_choices = sample_choice_af_inbox_json();
        empty_choices["resolution"]["af"]["action"]["choices"] = json!([]);
        cases.push(("empty_choices", empty_choices));

        let mut dup_choice_labels = sample_choice_af_inbox_json();
        dup_choice_labels["resolution"]["af"]["action"]["choices"] = json!([
            { "label": "유지", "value": "a" },
            { "label": "유지", "value": "b" }
        ]);
        cases.push(("duplicate_choice_labels", dup_choice_labels));

        let mut blank_choice_label = sample_choice_af_inbox_json();
        blank_choice_label["resolution"]["af"]["action"]["choices"] =
            json!([{ "label": "   " }]);
        cases.push(("blank_choice_label", blank_choice_label));

        let mut text_key_on_choice = sample_choice_af_inbox_json();
        text_key_on_choice["resolution"]["af"]["body"]["action_key"] = json!(
            serde_json::to_string(&json!([
                "decide",
                Value::Null,
                Value::Null,
                Value::Null,
                "config-policy",
                Value::Null,
                "text"
            ]))
            .expect("key")
        );
        cases.push(("text_action_key_on_choice", text_key_on_choice));

        let mut choice_key_on_text = sample_text_af_inbox_json();
        choice_key_on_text["resolution"]["af"]["body"]["action_key"] = json!(
            serde_json::to_string(&json!([
                "decide",
                Value::Null,
                Value::Null,
                Value::Null,
                "config-policy",
                Value::Null
            ]))
            .expect("key")
        );
        cases.push(("choice_action_key_on_text", choice_key_on_text));

        let mut approve_action_key = sample_choice_af_inbox_json();
        approve_action_key["resolution"]["af"]["body"]["action_key"] = json!(
            serde_json::to_string(&json!([
                "approve",
                Value::Null,
                Value::Null,
                Value::Null,
                "config-policy",
                Value::Null
            ]))
            .expect("key")
        );
        cases.push(("approve_action_key_on_decide", approve_action_key));

        let mut decision_key_mismatch = sample_choice_af_inbox_json();
        decision_key_mismatch["resolution"]["af"]["body"]["action_key"] = json!(
            serde_json::to_string(&json!([
                "decide",
                Value::Null,
                Value::Null,
                Value::Null,
                "other-decision",
                Value::Null
            ]))
            .expect("key")
        );
        cases.push(("decision_mismatch_in_action_key", decision_key_mismatch));

        for (label, raw) in cases {
            let item: InboxItem = serde_json::from_value(raw).expect("valid inbox json");
            assert!(
                SwarmDecision::from_inbox(&item).is_none(),
                "expected case '{label}' to be rejected"
            );
        }
    }

    #[test]
    fn swarm_decision_act_body_maps_choice_id_to_exact_label_and_rejects_forged_inputs() {
        use std::collections::BTreeMap;

        let choice_item: InboxItem =
            serde_json::from_value(sample_choice_af_inbox_json()).expect("choice item");
        let choice_decision = SwarmDecision::from_inbox(&choice_item).expect("choice decision");

        let choice_resp = RuntimeResponse::Answer {
            answers: BTreeMap::from([("decision".to_string(), vec!["choice-0".to_string()])]),
        };
        let body = build_swarm_decision_act_body(&choice_decision, &choice_resp)
            .expect("choice act body");
        let wire = serde_json::to_value(&body).expect("serialize choice body");
        assert_eq!(
            wire,
            json!({
                "project": "proj-1",
                "run": "run-3",
                "op": "decide",
                "index": 0,
                "action_key": choice_decision.action_key,
                "choice": "유지"
            })
        );
        assert!(wire.get("argv").is_none());
        assert!(wire.get("text").is_none());
        assert!(wire.get("choice_key").is_none());

        let label_instead_of_id = RuntimeResponse::Answer {
            answers: BTreeMap::from([("decision".to_string(), vec!["유지".to_string()])]),
        };
        assert!(build_swarm_decision_act_body(&choice_decision, &label_instead_of_id).is_err());

        let custom_on_choice = RuntimeResponse::Answer {
            answers: BTreeMap::from([("decision".to_string(), vec!["직접 입력".to_string()])]),
        };
        assert!(build_swarm_decision_act_body(&choice_decision, &custom_on_choice).is_err());

        let extra_key = RuntimeResponse::Answer {
            answers: BTreeMap::from([
                ("decision".to_string(), vec!["choice-0".to_string()]),
                ("other".to_string(), vec!["x".to_string()]),
            ]),
        };
        assert!(build_swarm_decision_act_body(&choice_decision, &extra_key).is_err());

        assert!(build_swarm_decision_act_body(&choice_decision, &RuntimeResponse::Cancel).is_err());

        let text_item: InboxItem =
            serde_json::from_value(sample_text_af_inbox_json()).expect("text item");
        let text_decision = SwarmDecision::from_inbox(&text_item).expect("text decision");
        let text_resp = RuntimeResponse::Answer {
            answers: BTreeMap::from([(
                "decision".to_string(),
                vec!["커스텀 첫 줄\n둘째 줄".to_string()],
            )]),
        };
        let text_body =
            build_swarm_decision_act_body(&text_decision, &text_resp).expect("text act body");
        let text_wire = serde_json::to_value(&text_body).expect("serialize text body");
        assert_eq!(
            text_wire,
            json!({
                "project": "proj-1",
                "run": "run-3",
                "op": "decide",
                "index": 1,
                "action_key": text_decision.action_key,
                "text": "커스텀 첫 줄\n둘째 줄"
            })
        );
        assert!(text_wire.get("argv").is_none());
        assert!(text_wire.get("choice").is_none());

        let blank_text = RuntimeResponse::Answer {
            answers: BTreeMap::from([("decision".to_string(), vec!["   \n\t ".to_string()])]),
        };
        assert!(build_swarm_decision_act_body(&text_decision, &blank_text).is_err());

        let mut mixed_decision = choice_decision.clone();
        mixed_decision.prompt.allow_free_text = true;
        assert!(build_swarm_decision_act_body(&mixed_decision, &choice_resp).is_err());

        let mut forged_inbox_proj = choice_decision.clone();
        forged_inbox_proj.inbox_id = "af:proj-other:card:sl-3:question:0".to_string();
        assert!(build_swarm_decision_act_body(&forged_inbox_proj, &choice_resp).is_err());

        let mut forged_opt_id = choice_decision;
        forged_opt_id.prompt.options[0].id = "custom-id".to_string();
        let bad_id_resp = RuntimeResponse::Answer {
            answers: BTreeMap::from([("decision".to_string(), vec!["custom-id".to_string()])]),
        };
        assert!(build_swarm_decision_act_body(&forged_opt_id, &bad_id_resp).is_err());
    }

    #[test]
    fn swarm_decision_act_response_requires_genuine_zero_exit_and_no_timeout() {
        let ok: SwarmDecisionActResponse = serde_json::from_value(json!({
            "code": 0,
            "stdout": "",
            "stderr": "",
            "timedOut": false
        }))
        .expect("ok response");
        assert!(validate_swarm_decision_act_response(ok).is_ok());

        for bad in [
            json!({ "code": 1, "stdout": "", "stderr": "already answered", "timedOut": false }),
            json!({ "code": null, "stdout": "", "stderr": "killed", "timedOut": false }),
            json!({ "code": 0, "stdout": "", "stderr": "", "timedOut": true }),
            json!({ "code": 0, "stdout": "", "stderr": "", "timedOut": false, "timed_out": true }),
            json!({ "code": 0, "stdout": "", "stderr": "" }),
            json!({ "timedOut": false }),
            json!({ "ok": true }),
        ] {
            let parsed: SwarmDecisionActResponse = serde_json::from_value(bad).expect("parse bad");
            assert!(validate_swarm_decision_act_response(parsed).is_err());
        }
    }

    #[tokio::test]
    async fn answer_swarm_decision_posts_minimal_wire_body_and_never_retries_failures() {
        use std::collections::BTreeMap;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        use crate::config::DeskConfig;

        async fn read_http_request(stream: &mut tokio::net::TcpStream) -> String {
            let mut raw = Vec::new();
            let mut buf = [0u8; 2048];
            let mut header_end = None;
            let mut content_len = 0usize;
            loop {
                let n = stream.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none()
                    && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let headers = String::from_utf8_lossy(&raw[..pos]);
                    for line in headers.lines() {
                        if let Some((k, v)) = line.split_once(':')
                            && k.eq_ignore_ascii_case("content-length")
                        {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                if let Some(end) = header_end
                    && raw.len() >= end + content_len
                {
                    break;
                }
            }
            String::from_utf8_lossy(&raw).into_owned()
        }

        async fn run_one_shot(
            decision: &SwarmDecision,
            response: &RuntimeResponse,
            status_line: &'static str,
            resp_body: Value,
        ) -> (Result<(), DeskError>, Value, usize) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let hits = Arc::new(AtomicUsize::new(0));
            let hits_srv = Arc::clone(&hits);
            let resp_text = resp_body.to_string();

            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let req = read_http_request(&mut stream).await;
                assert!(
                    req.starts_with("POST /api/af/act HTTP/1.1"),
                    "unexpected request: {req}"
                );
                let body_str = req.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
                let parsed_body: Value = serde_json::from_str(body_str).unwrap();
                let http_resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_text.len(),
                    resp_text
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
                parsed_body
            });

            let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
            let client = DeskClient::new(cfg).unwrap();
            let res = client.answer_swarm_decision(decision, response).await;
            let captured = server.await.unwrap();
            (res, captured, hits.load(Ordering::SeqCst))
        }

        let choice_item: InboxItem =
            serde_json::from_value(sample_choice_af_inbox_json()).expect("choice item");
        let choice_decision = SwarmDecision::from_inbox(&choice_item).expect("choice decision");
        let choice_answer = RuntimeResponse::Answer {
            answers: BTreeMap::from([("decision".to_string(), vec!["choice-1".to_string()])]),
        };

        let (ok_res, wire_choice, hits) = run_one_shot(
            &choice_decision,
            &choice_answer,
            "200 OK",
            json!({ "code": 0, "stdout": "", "stderr": "", "timedOut": false }),
        )
        .await;
        assert!(ok_res.is_ok());
        assert_eq!(hits, 1);
        assert_eq!(
            wire_choice,
            json!({
                "project": "proj-1",
                "run": "run-3",
                "op": "decide",
                "index": 0,
                "action_key": choice_decision.action_key,
                "choice": "변경"
            })
        );

        let text_item: InboxItem =
            serde_json::from_value(sample_text_af_inbox_json()).expect("text item");
        let text_decision = SwarmDecision::from_inbox(&text_item).expect("text decision");
        let text_answer = RuntimeResponse::Answer {
            answers: BTreeMap::from([("decision".to_string(), vec!["새 설정 값".to_string()])]),
        };
        let (ok_text, wire_text, hits_text) = run_one_shot(
            &text_decision,
            &text_answer,
            "200 OK",
            json!({ "code": 0, "stdout": "", "stderr": "", "timedOut": false }),
        )
        .await;
        assert!(ok_text.is_ok());
        assert_eq!(hits_text, 1);
        assert_eq!(
            wire_text,
            json!({
                "project": "proj-1",
                "run": "run-3",
                "op": "decide",
                "index": 1,
                "action_key": text_decision.action_key,
                "text": "새 설정 값"
            })
        );

        let (nonzero_err, _, nonzero_hits) = run_one_shot(
            &choice_decision,
            &choice_answer,
            "200 OK",
            json!({ "code": 1, "stdout": "", "stderr": "already answered", "timedOut": false }),
        )
        .await;
        assert!(matches!(nonzero_err, Err(DeskError::Protocol(_))));
        assert_eq!(nonzero_hits, 1);

        let (timeout_err, _, timeout_hits) = run_one_shot(
            &choice_decision,
            &choice_answer,
            "200 OK",
            json!({ "code": 0, "stdout": "", "stderr": "", "timedOut": true }),
        )
        .await;
        assert!(matches!(timeout_err, Err(DeskError::Protocol(_))));
        assert_eq!(timeout_hits, 1);

        let (conflict_err, _, conflict_hits) = run_one_shot(
            &choice_decision,
            &choice_answer,
            "409 Conflict",
            json!({ "error": { "code": "action_unavailable", "message": "stale" } }),
        )
        .await;
        assert!(matches!(
            conflict_err,
            Err(DeskError::HttpStatus { status: 409, .. })
        ));
        assert_eq!(conflict_hits, 1);

        let (gw_err, _, gw_hits) = run_one_shot(
            &choice_decision,
            &choice_answer,
            "504 Gateway Timeout",
            json!({ "code": null, "stdout": "", "stderr": "", "timedOut": true }),
        )
        .await;
        assert!(matches!(
            gw_err,
            Err(DeskError::HttpStatus { status: 504, .. })
        ));
        assert_eq!(gw_hits, 1);
    }

    #[test]
    fn revise_batch_request_serializes_ref_and_camel_case_fields() {
        let req = SwarmBatchReviseRequest {
            plan_sha: "abc123def456".to_string(),
            base_oid: None,
            slices: vec![SwarmBatchReviseSliceRequest {
                slice_ref: "s1".to_string(),
                task: "Update parser".to_string(),
                owned_paths: vec!["src/lib.rs".to_string()],
                acceptance_command: "cargo test".to_string(),
                provider: "provider-a".to_string(),
                model: "model-x".to_string(),
                effort: None,
                composition: None,
            }],
        };
        let encoded = serde_json::to_value(req).expect("serialize");
        assert_eq!(encoded["planSha"], "abc123def456");
        assert!(encoded.get("baseOid").is_none());
        assert_eq!(encoded["slices"][0]["ref"], "s1");
        assert_eq!(encoded["slices"][0]["ownedPaths"][0], "src/lib.rs");
        assert_eq!(encoded["slices"][0]["acceptanceCommand"], "cargo test");
    }

    #[test]
    fn revise_batch_allows_non_coding_slice_without_paths_or_command_and_decodes_work_fields() {
        let req = SwarmBatchReviseRequest {
            plan_sha: "abc123def456".to_string(),
            base_oid: None,
            slices: vec![
                SwarmBatchReviseSliceRequest {
                    slice_ref: "copy".to_string(),
                    task: "Draft announcement".to_string(),
                    owned_paths: Vec::new(),
                    acceptance_command: String::new(),
                    provider: "provider-a".to_string(),
                    model: "model-x".to_string(),
                    effort: None,
                    composition: None,
                },
                SwarmBatchReviseSliceRequest {
                    slice_ref: "page".to_string(),
                    task: "Build signup page".to_string(),
                    owned_paths: vec!["src/page.tsx".to_string()],
                    acceptance_command: "npm test".to_string(),
                    provider: "provider-a".to_string(),
                    model: "model-x".to_string(),
                    effort: None,
                    composition: None,
                },
            ],
        };
        let encoded = serde_json::to_value(req).expect("serialize");
        assert_eq!(encoded["slices"][0]["ownedPaths"], json!([]));
        assert_eq!(encoded["slices"][0]["acceptanceCommand"], "");

        let slice: SwarmBatchSliceDetail = serde_json::from_value(json!({
            "ref": "copy",
            "sliceId": "slice-copy",
            "attemptCount": 1,
            "state": "scoped",
            "status": "proposed",
            "task": "Draft announcement",
            "ownedPaths": [],
            "acceptanceCommand": "",
            "provider": "provider-a",
            "model": "model-x",
            "kind": "ad",
            "title": "Announcement copy",
            "completion": "human_approval",
            "dependsOn": []
        }))
        .expect("deserialize slice with work fields");
        assert_eq!(slice.slice_ref, "copy");
        assert!(slice.owned_paths.is_empty());
        assert!(slice.acceptance_command.is_empty());
    }
}
