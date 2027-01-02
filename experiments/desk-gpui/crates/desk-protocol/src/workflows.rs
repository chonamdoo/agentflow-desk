use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bots::{null_as_default, percent_encode_path_segment};
use crate::client::DeskClient;
use crate::error::DeskError;

/// Trigger rule attached to a P4.5 multi-step workflow definition.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkflowTriggerSpec {
    #[default]
    Manual,
    Schedule {
        cron: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timezone: Option<String>,
    },
    Watch {
        #[serde(rename = "watchId")]
        watch_id: String,
    },
    Event {
        event: String,
    },
}

/// Canonical 10 step kinds supported by `@codeden/contracts` `WorkflowStepSpecSchema`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowStepKind {
    Check,
    File,
    TabularQuery,
    ConnectorRead,
    DecideRule,
    Code,
    Ai,
    Review,
    AskOwner,
    DelegateAf,
}

impl WorkflowStepKind {
    pub const ALL: [Self; 10] = [
        Self::Check,
        Self::File,
        Self::TabularQuery,
        Self::ConnectorRead,
        Self::DecideRule,
        Self::Code,
        Self::Ai,
        Self::Review,
        Self::AskOwner,
        Self::DelegateAf,
    ];

    pub fn wire_value(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::File => "file",
            Self::TabularQuery => "tabular_query",
            Self::ConnectorRead => "connector_read",
            Self::DecideRule => "decide_rule",
            Self::Code => "code",
            Self::Ai => "ai",
            Self::Review => "review",
            Self::AskOwner => "ask_owner",
            Self::DelegateAf => "delegate_af",
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Check => "사전 확인 (check)",
            Self::File => "파일 읽기/쓰기 (file)",
            Self::TabularQuery => "표 데이터 조회 (tabular_query)",
            Self::ConnectorRead => "커넥터 조회 (connector_read)",
            Self::DecideRule => "분기 규칙 (decide_rule)",
            Self::Code => "코드 실행 (code)",
            Self::Ai => "AI 단계 (ai)",
            Self::Review => "검토 (review)",
            Self::AskOwner => "사람에게 묻기 (ask_owner)",
            Self::DelegateAf => "코딩 작업 맡기기 (delegate_af)",
        }
    }

    pub fn requires_approval(self) -> bool {
        matches!(self, Self::Review | Self::AskOwner | Self::DelegateAf)
    }

    pub fn default_step_json(self, index: usize) -> Value {
        let ordinal = index + 1;
        let step_name = format!("{}_{}", self.wire_value(), ordinal);
        match self {
            Self::Check => json!({
                "kind": "check",
                "stepName": step_name,
                "predicate": { "stateKey": "ready", "op": "equals", "expected": true },
                "outputKey": format!("check_{ordinal}"),
            }),
            Self::File => json!({
                "kind": "file",
                "stepName": step_name,
                "relPath": "notes/summary.md",
                "mode": "read",
                "outputKey": format!("file_{ordinal}"),
            }),
            Self::TabularQuery => json!({
                "kind": "tabular_query",
                "stepName": step_name,
                "inputFormat": "csv",
                "sourceStateKey": "tableData",
                "sql": "SELECT COUNT(*) AS cnt FROM input",
                "outputKey": format!("query_{ordinal}"),
            }),
            Self::ConnectorRead => json!({
                "kind": "connector_read",
                "stepName": step_name,
                "connectorId": "github",
                "operation": "list_issues",
                "params": {},
                "outputKey": format!("conn_{ordinal}"),
            }),
            Self::DecideRule => json!({
                "kind": "decide_rule",
                "stepName": step_name,
                "predicate": { "stateKey": "ready", "op": "equals", "expected": true },
                "thenNextIndex": ordinal,
                "elseNextIndex": ordinal,
            }),
            Self::Code => json!({
                "kind": "code",
                "stepName": step_name,
                "command": "links.check",
                "sourceStateKey": "input",
                "outputKey": format!("code_{ordinal}"),
            }),
            Self::Ai => json!({
                "kind": "ai",
                "stepName": step_name,
                "goalPrompt": "입력 자료를 요약해 주세요.",
                "inputStateKeys": [],
                "outputKey": format!("ai_{ordinal}"),
            }),
            Self::Review => json!({
                "kind": "review",
                "stepName": step_name,
                "goalPrompt": "산출물이 기준에 맞는지 검토해 주세요.",
                "inputStateKeys": [],
                "outputKey": format!("review_{ordinal}"),
                "approvalLabel": "승인/거절 필요",
            }),
            Self::AskOwner => json!({
                "kind": "ask_owner",
                "stepName": step_name,
                "question": "다음 단계로 진행할까요?",
                "inputStateKeys": [],
                "outputKey": format!("owner_{ordinal}"),
                "approvalLabel": "승인/거절 필요",
            }),
            Self::DelegateAf => json!({
                "kind": "delegate_af",
                "stepName": step_name,
                "repoId": "default-repo",
                "taskSummary": "검증된 수정 사항을 af 코딩 작업으로 맡깁니다.",
                "inputStateKeys": [],
                "outputKey": format!("af_{ordinal}"),
                "approvalLabel": "run.done 완료 검증",
            }),
        }
    }
}

/// Embedded workflow definition payload inside [`WorkflowDefinitionRecord`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinitionBody {
    pub workflow_id: String,
    pub version: u32,
    pub bot_id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub trigger: Option<WorkflowTriggerSpec>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub skill_ids: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub steps: Vec<Value>,
}

/// Stored multi-step workflow definition record returned by `/api/bots/:botId/workflows`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDefinitionRecord {
    pub workflow_id: String,
    pub bot_id: String,
    pub version: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub definition_sha256: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub description: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub trigger: WorkflowTriggerSpec,
    #[serde(default, deserialize_with = "null_as_default")]
    pub skill_ids: Vec<String>,
    pub definition: WorkflowDefinitionBody,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// Request payload for `POST /api/bots/:botId/workflows`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBotWorkflowRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_id: Option<String>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    pub trigger: WorkflowTriggerSpec,
    #[serde(default)]
    pub skill_ids: Vec<String>,
    pub steps: Vec<Value>,
}

/// Request payload for `PATCH /api/bots/:botId/workflows/:workflowId`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchBotWorkflowRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<WorkflowTriggerSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<Value>>,
}

/// Planned step entry returned by safe dry-run of a bot workflow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowPlannedStep {
    pub step_index: usize,
    pub step_name: String,
    pub kind: String,
    #[serde(default)]
    pub requires_approval: bool,
    #[serde(default)]
    pub approval_label: Option<String>,
}

/// Safe dry-run response returned by `POST /api/bots/:botId/workflows/:workflowId/run`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDryRunResponse {
    pub dry_run: bool,
    pub workflow_id: String,
    pub bot_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub steps_planned: Vec<WorkflowPlannedStep>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub would_require_approval: Vec<WorkflowPlannedStep>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunRecord {
    pub workflow_run_id: String,
    pub workflow_id: String,
    #[serde(default)]
    pub run_number: Option<u64>,
    #[serde(default)]
    pub definition_version: u32,
    #[serde(default)]
    pub definition_sha256: Option<String>,
    #[serde(default)]
    pub bot_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub status: String,
    #[serde(default)]
    pub step_count: usize,
    #[serde(default)]
    pub completed_steps: usize,
    #[serde(default)]
    pub current_step_index: usize,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunSnapshotNode {
    #[serde(default)]
    pub node_id: String,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub step_name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub output_key: Option<String>,
    #[serde(default)]
    pub branch_count: usize,
    #[serde(default)]
    pub display_state: String,
    #[serde(default)]
    pub then_next_index: Option<usize>,
    #[serde(default)]
    pub else_next_index: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunSnapshot {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub definition_sha256: String,
    #[serde(default)]
    pub behavior_sha256: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub nodes: Vec<WorkflowRunSnapshotNode>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStepExecutionRecord {
    #[serde(default, deserialize_with = "null_as_default")]
    pub workflow_run_id: String,
    pub step_index: usize,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub attempt: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub step_name: String,
    #[serde(default, alias = "stepKind", deserialize_with = "null_as_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub status: String,
    #[serde(default)]
    pub display_state: Option<String>,
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default)]
    pub output_key: Option<String>,
    #[serde(default)]
    pub output: Option<Value>,
    #[serde(default)]
    pub output_json: Option<String>,
    #[serde(default)]
    pub llm_calls: u32,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default, alias = "finishedAt")]
    pub ended_at: Option<i64>,
}

/// Parked human/review/af handoff attached to a workflow run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowHandoffRecord {
    pub handoff_id: String,
    pub workflow_run_id: String,
    pub step_index: usize,
    #[serde(default)]
    pub generation: u32,
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub goal: Option<Value>,
    #[serde(default)]
    pub goal_json: Option<String>,
    #[serde(default)]
    pub deadline_at: Option<i64>,
    #[serde(default)]
    pub escalation_card_id: Option<String>,
    #[serde(default)]
    pub result: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunStepsResponse {
    pub workflow_run: WorkflowRunRecord,
    #[serde(default)]
    pub snapshot: Option<WorkflowRunSnapshot>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub steps: Vec<WorkflowStepExecutionRecord>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub handoffs: Vec<WorkflowHandoffRecord>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialToolEntry {
    pub tool_id: String,
    #[serde(default)]
    pub action_class: Option<String>,
    #[serde(default)]
    pub decision: String,
    #[serde(default)]
    pub trial_mode: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialToolCatalog {
    #[serde(default)]
    pub schema: u32,
    #[serde(default)]
    pub catalog_version: u32,
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub trigger_profile: String,
    #[serde(default)]
    pub policy_epoch: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub tools: Vec<WorkflowTrialToolEntry>,
    #[serde(default)]
    pub tools_sha256: String,
    #[serde(default)]
    pub requires_holdout: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialReceiptEvidence {
    #[serde(default)]
    pub real: u32,
    #[serde(default)]
    pub overlay: u32,
    #[serde(default)]
    pub assumed: u32,
    #[serde(default)]
    pub simulated: u32,
    #[serde(default)]
    pub not_reached: u32,
    #[serde(default)]
    pub taint: u32,
    #[serde(default)]
    pub authority_ceiling: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialReceipt {
    #[serde(default)]
    pub receipt_id: String,
    #[serde(default)]
    pub trial_id: String,
    #[serde(default)]
    pub bot_id: String,
    #[serde(default)]
    pub workflow_id: Option<String>,
    #[serde(default)]
    pub verdict: String,
    #[serde(default)]
    pub behavior_sha256: String,
    #[serde(default)]
    pub locked_spec_sha256: String,
    #[serde(default)]
    pub tools_sha256: String,
    #[serde(default)]
    pub policy_epoch: u64,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub trigger_profile: Option<String>,
    #[serde(default)]
    pub evidence: Option<WorkflowTrialReceiptEvidence>,
    #[serde(default)]
    pub input_coverage: Option<String>,
    #[serde(default)]
    pub model_calls: Option<u32>,
    #[serde(default)]
    pub receipt_sha256: String,
    #[serde(default)]
    pub issued_at: i64,
    #[serde(default)]
    pub adoption_expires_at: i64,
    #[serde(default)]
    pub badge_expires_at: i64,
    #[serde(default)]
    pub consumed: bool,
    #[serde(default)]
    pub adoption_expired: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub is_run_done_truth: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialStep {
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub input_role: String,
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub input_sha256: String,
    #[serde(default)]
    pub output: Option<Value>,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub started_at: i64,
    #[serde(default)]
    pub ended_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialEffect {
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub input_role: String,
    #[serde(default)]
    pub step_index: usize,
    #[serde(default)]
    pub effect_index: usize,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub effect_kind: String,
    #[serde(default)]
    pub disposition: String,
    #[serde(default)]
    pub target_label: String,
    #[serde(default)]
    pub payload_sha256: String,
    #[serde(default)]
    pub payload_bytes: usize,
    #[serde(default)]
    pub dispatchable: bool,
    #[serde(default)]
    pub captured_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialUsage {
    #[serde(default)]
    pub model_calls: u32,
    #[serde(default)]
    pub tokens: Option<u64>,
    #[serde(default)]
    pub elapsed_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialRecord {
    pub trial_id: String,
    pub bot_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub request_id: String,
    #[serde(default)]
    pub source_workflow_id: Option<String>,
    #[serde(default)]
    pub source_expected_version: Option<u32>,
    #[serde(default)]
    pub source_expected_sha256: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub trigger_profile: String,
    #[serde(default)]
    pub policy_epoch: u64,
    #[serde(default)]
    pub tools_sha256: String,
    #[serde(default)]
    pub locked_spec_sha256: Option<String>,
    #[serde(default)]
    pub usage: WorkflowTrialUsage,
    #[serde(default)]
    pub deadline_at: Option<i64>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub steps: Vec<WorkflowTrialStep>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub effects: Vec<WorkflowTrialEffect>,
    #[serde(default)]
    pub verified_trial_receipt: Option<WorkflowTrialReceipt>,
    #[serde(default)]
    pub next_action: String,
    #[serde(default)]
    pub is_run_done_truth: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialUpdatedPayload {
    #[serde(default)]
    pub project_id: Option<String>,
    pub bot_id: String,
    pub trial_id: String,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub attempt: Option<u32>,
    #[serde(default)]
    pub step_index: Option<usize>,
    #[serde(default)]
    pub step_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkflowTrialSource {
    Workflow {
        #[serde(rename = "workflowId")]
        workflow_id: String,
        #[serde(rename = "expectedSha256", skip_serializing_if = "Option::is_none")]
        expected_sha256: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        definition: Option<Value>,
    },
    Definition {
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        trigger: Option<WorkflowTriggerSpec>,
        #[serde(rename = "skillIds", default, skip_serializing_if = "Vec::is_empty")]
        skill_ids: Vec<String>,
        steps: Vec<Value>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorkflowTrialRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger_profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_immediately: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_state: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stubs: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked_spec: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked_spec_sha256: Option<String>,
    pub source: WorkflowTrialSource,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmWorkflowTrialRequest {
    pub expected_revision: u64,
    pub locked_spec_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_state: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stubs: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdoptWorkflowTrialRequest {
    pub expected_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialAdoptResponse {
    pub workflow: Value,
    pub receipt: WorkflowTrialReceipt,
    pub trial_id: String,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTrialDeleteResponse {
    #[serde(default)]
    pub deleted: bool,
    pub trial_id: String,
    pub bot_id: String,
}

#[derive(Deserialize)]
struct WorkflowTrialDetailEnvelope {
    trial: WorkflowTrialRecord,
}

#[derive(Deserialize)]
struct WorkflowsListEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    workflows: Vec<WorkflowDefinitionRecord>,
}

#[derive(Deserialize)]
struct WorkflowSingleEnvelope {
    workflow: Option<WorkflowDefinitionRecord>,
}

#[derive(Deserialize)]
struct WorkflowRunsEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    workflows: Vec<WorkflowRunRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkflowRunSingleEnvelope {
    workflow_run: Option<WorkflowRunRecord>,
}

#[derive(Deserialize)]
struct DeleteWorkflowEnvelope {
    #[serde(default)]
    ok: bool,
}

impl DeskClient {
    /// Lists multi-step workflow definitions owned by `bot_id`.
    pub async fn list_bot_workflows(
        &self,
        bot_id: &str,
    ) -> Result<Vec<WorkflowDefinitionRecord>, DeskError> {
        let url = self.bot_scoped_url(bot_id, Some("workflows"))?;
        let envelope: WorkflowsListEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.workflows)
    }

    pub async fn get_bot_workflow(
        &self,
        bot_id: &str,
        workflow_id: &str,
    ) -> Result<WorkflowDefinitionRecord, DeskError> {
        let encoded_wf = encode_workflow_segment(workflow_id, "workflow_id")?;
        let tail = format!("workflows/{encoded_wf}");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let envelope: WorkflowSingleEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        envelope.workflow.ok_or_else(|| {
            DeskError::Protocol("workflow definition missing from response".to_string())
        })
    }

    /// Creates a multi-step workflow definition under `bot_id`.
    pub async fn create_bot_workflow(
        &self,
        bot_id: &str,
        req: &CreateBotWorkflowRequest,
    ) -> Result<WorkflowDefinitionRecord, DeskError> {
        if req.name.trim().is_empty() || req.steps.is_empty() {
            return Err(DeskError::InvalidConfig(
                "workflow name and steps must not be empty".to_string(),
            ));
        }
        let url = self.bot_scoped_url(bot_id, Some("workflows"))?;
        let envelope: WorkflowSingleEnvelope =
            self.bots_send_json(Method::POST, url, Some(req)).await?;
        envelope.workflow.ok_or_else(|| {
            DeskError::Protocol("workflow definition missing from response".to_string())
        })
    }

    /// Updates an existing multi-step workflow definition under `bot_id`.
    pub async fn patch_bot_workflow(
        &self,
        bot_id: &str,
        workflow_id: &str,
        patch: &PatchBotWorkflowRequest,
    ) -> Result<WorkflowDefinitionRecord, DeskError> {
        let encoded_wf = encode_workflow_segment(workflow_id, "workflow_id")?;
        let tail = format!("workflows/{encoded_wf}");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let envelope: WorkflowSingleEnvelope =
            self.bots_send_json(Method::PATCH, url, Some(patch)).await?;
        envelope.workflow.ok_or_else(|| {
            DeskError::Protocol("workflow definition missing from response".to_string())
        })
    }

    /// Deletes a stored workflow definition under `bot_id`.
    pub async fn delete_bot_workflow(
        &self,
        bot_id: &str,
        workflow_id: &str,
    ) -> Result<bool, DeskError> {
        let encoded_wf = encode_workflow_segment(workflow_id, "workflow_id")?;
        let tail = format!("workflows/{encoded_wf}");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let envelope: DeleteWorkflowEnvelope = self
            .bots_send_json(Method::DELETE, url, Option::<&()>::None)
            .await?;
        Ok(envelope.ok)
    }

    /// Runs a safe dry-run check of `workflow_id` without side effects.
    pub async fn dry_run_bot_workflow(
        &self,
        bot_id: &str,
        workflow_id: &str,
    ) -> Result<WorkflowDryRunResponse, DeskError> {
        let encoded_wf = encode_workflow_segment(workflow_id, "workflow_id")?;
        let tail = format!("workflows/{encoded_wf}/run");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let body = json!({ "dryRun": true });
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Starts executing a stored workflow definition under `bot_id`.
    pub async fn run_bot_workflow(
        &self,
        bot_id: &str,
        workflow_id: &str,
    ) -> Result<WorkflowRunRecord, DeskError> {
        let encoded_wf = encode_workflow_segment(workflow_id, "workflow_id")?;
        let tail = format!("workflows/{encoded_wf}/run");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let body = json!({ "dryRun": false });
        let envelope: WorkflowRunSingleEnvelope =
            self.bots_send_json(Method::POST, url, Some(&body)).await?;
        envelope
            .workflow_run
            .ok_or_else(|| DeskError::Protocol("workflowRun missing from response".to_string()))
    }

    /// Lists workflow execution runs across workspace bots (optionally filtered by `bot_id` in callers).
    pub async fn list_workflow_runs(&self) -> Result<Vec<WorkflowRunRecord>, DeskError> {
        let url = self.config().http_url("api/bots/workflows")?;
        let envelope: WorkflowRunsEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.workflows)
    }

    /// Fetches step-by-step execution trace and pending handoffs for `run_id`.
    pub async fn get_workflow_run_steps(
        &self,
        run_id: &str,
    ) -> Result<WorkflowRunStepsResponse, DeskError> {
        let encoded_run = encode_workflow_segment(run_id, "run_id")?;
        let url = self
            .config()
            .http_url(&format!("api/bots/workflows/{encoded_run}/steps"))?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Cancels an active or waiting workflow run.
    pub async fn cancel_workflow_run(&self, run_id: &str) -> Result<WorkflowRunRecord, DeskError> {
        let encoded_run = encode_workflow_segment(run_id, "run_id")?;
        let url = self
            .config()
            .http_url(&format!("api/bots/workflows/{encoded_run}/cancel"))?;
        let envelope: WorkflowRunSingleEnvelope = self
            .bots_send_json(Method::POST, url, Option::<&()>::None)
            .await?;
        envelope.workflow_run.ok_or_else(|| {
            DeskError::Protocol("workflowRun missing from cancel response".to_string())
        })
    }

    /// Completes a parked workflow handoff (`승인/거절` or external completion payload) and resumes.
    pub async fn complete_workflow_handoff(
        &self,
        run_id: &str,
        handoff_id: &str,
        output: Value,
    ) -> Result<WorkflowRunRecord, DeskError> {
        let encoded_run = encode_workflow_segment(run_id, "run_id")?;
        let encoded_handoff = encode_workflow_segment(handoff_id, "handoff_id")?;
        let url = self.config().http_url(&format!(
            "api/bots/workflows/{encoded_run}/handoffs/{encoded_handoff}/complete"
        ))?;
        let body = json!({ "output": output });
        let envelope: WorkflowRunSingleEnvelope =
            self.bots_send_json(Method::POST, url, Some(&body)).await?;
        envelope.workflow_run.ok_or_else(|| {
            DeskError::Protocol("workflowRun missing from handoff response".to_string())
        })
    }

    pub async fn get_workflow_trial_tools(
        &self,
        bot_id: &str,
        trigger_profile: &str,
    ) -> Result<WorkflowTrialToolCatalog, DeskError> {
        let mut url = self.bot_scoped_url(bot_id, Some("workflow-trials/tools"))?;
        let profile = trigger_profile.trim();
        url.query_pairs_mut().append_pair(
            "triggerProfile",
            if profile.is_empty() {
                "manual"
            } else {
                profile
            },
        );
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    pub async fn create_workflow_trial(
        &self,
        bot_id: &str,
        req: &CreateWorkflowTrialRequest,
    ) -> Result<WorkflowTrialRecord, DeskError> {
        let url = self.bot_scoped_url(bot_id, Some("workflow-trials"))?;
        let envelope: WorkflowTrialDetailEnvelope =
            self.bots_send_json(Method::POST, url, Some(req)).await?;
        Ok(envelope.trial)
    }

    pub async fn get_workflow_trial(
        &self,
        bot_id: &str,
        trial_id: &str,
    ) -> Result<WorkflowTrialRecord, DeskError> {
        let encoded_trial = encode_workflow_segment(trial_id, "trial_id")?;
        let tail = format!("workflow-trials/{encoded_trial}");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let envelope: WorkflowTrialDetailEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.trial)
    }

    pub async fn confirm_workflow_trial(
        &self,
        bot_id: &str,
        trial_id: &str,
        req: &ConfirmWorkflowTrialRequest,
    ) -> Result<WorkflowTrialRecord, DeskError> {
        let encoded_trial = encode_workflow_segment(trial_id, "trial_id")?;
        let tail = format!("workflow-trials/{encoded_trial}/confirm");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let envelope: WorkflowTrialDetailEnvelope =
            self.bots_send_json(Method::POST, url, Some(req)).await?;
        Ok(envelope.trial)
    }

    pub async fn cancel_workflow_trial(
        &self,
        bot_id: &str,
        trial_id: &str,
    ) -> Result<WorkflowTrialRecord, DeskError> {
        let encoded_trial = encode_workflow_segment(trial_id, "trial_id")?;
        let tail = format!("workflow-trials/{encoded_trial}/cancel");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        let envelope: WorkflowTrialDetailEnvelope = self
            .bots_send_json(Method::POST, url, Option::<&()>::None)
            .await?;
        Ok(envelope.trial)
    }

    pub async fn adopt_workflow_trial(
        &self,
        bot_id: &str,
        trial_id: &str,
        req: &AdoptWorkflowTrialRequest,
    ) -> Result<WorkflowTrialAdoptResponse, DeskError> {
        let encoded_trial = encode_workflow_segment(trial_id, "trial_id")?;
        let tail = format!("workflow-trials/{encoded_trial}/adopt");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        self.bots_send_json(Method::POST, url, Some(req)).await
    }

    pub async fn delete_workflow_trial(
        &self,
        bot_id: &str,
        trial_id: &str,
    ) -> Result<WorkflowTrialDeleteResponse, DeskError> {
        let encoded_trial = encode_workflow_segment(trial_id, "trial_id")?;
        let tail = format!("workflow-trials/{encoded_trial}");
        let url = self.bot_scoped_url(bot_id, Some(&tail))?;
        self.bots_send_json(Method::DELETE, url, Option::<&()>::None)
            .await
    }
}

fn encode_workflow_segment(segment: &str, label: &str) -> Result<String, DeskError> {
    let trimmed = segment.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must not be empty or relative"
        )));
    }
    Ok(percent_encode_path_segment(trimmed))
}

pub fn is_workflow_run_active(status: &str) -> bool {
    !matches!(
        status,
        "SUCCEEDED" | "FAILED" | "CANCELLED" | "completed" | "failed" | "cancelled"
    )
}

pub fn is_handoff_pending(state: &str) -> bool {
    matches!(state, "dispatched" | "queued" | "pending")
}

pub fn format_step_trace_line(step: &WorkflowStepExecutionRecord) -> String {
    let label = Some(step.step_name.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(step.kind.as_str());
    let dur = match (step.started_at, step.ended_at) {
        (Some(s), Some(e)) if e >= s => {
            let ms = e.saturating_sub(s);
            if ms >= 1_000 {
                format!(" ({:.1}s)", ms as f64 / 1_000.0)
            } else {
                format!(" ({ms}ms)")
            }
        }
        _ => String::new(),
    };
    format!(
        "{}. {} [{}] -> {}{}",
        step.step_index + 1,
        label,
        step.kind,
        step.status,
        dur
    )
}

pub fn format_handoff_goal_summary(handoff: &WorkflowHandoffRecord) -> Option<String> {
    let fallback = handoff
        .goal_json
        .as_deref()
        .and_then(|r| serde_json::from_str::<Value>(r).ok());
    let goal = handoff.goal.as_ref().or(fallback.as_ref())?;
    ["question", "goalPrompt", "taskSummary", "stepName"]
        .into_iter()
        .find_map(|k| goal.get(k).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflow_create_request_serializes_steps_and_trigger() {
        let req = CreateBotWorkflowRequest {
            workflow_id: None,
            name: "배포 승인 흐름".to_string(),
            description: Some("확인 후 승인 요청".to_string()),
            enabled: Some(true),
            trigger: WorkflowTriggerSpec::Schedule {
                cron: "0 9 * * 1-5".to_string(),
                timezone: Some("Asia/Seoul".to_string()),
            },
            skill_ids: vec!["skill-audit".to_string()],
            steps: vec![
                WorkflowStepKind::Check.default_step_json(0),
                WorkflowStepKind::AskOwner.default_step_json(1),
                WorkflowStepKind::DelegateAf.default_step_json(2),
            ],
        };
        let value = serde_json::to_value(&req).expect("serialize workflow request");
        assert_eq!(value["name"], "배포 승인 흐름");
        assert_eq!(value["trigger"]["type"], "schedule");
        assert_eq!(value["trigger"]["cron"], "0 9 * * 1-5");
        assert_eq!(value["steps"][0]["kind"], "check");
        assert_eq!(value["steps"][1]["kind"], "ask_owner");
        assert_eq!(value["steps"][2]["kind"], "delegate_af");
        assert_eq!(value["steps"][2]["approvalLabel"], "run.done 완료 검증");

        let code_step = WorkflowStepKind::Code.default_step_json(0);
        assert_eq!(code_step["command"], "links.check");
        assert_eq!(code_step["sourceStateKey"], "input");
        assert_eq!(code_step["outputKey"], "code_1");
        assert!(code_step.get("args").is_none());
        assert!(code_step.get("scratchSubdir").is_none());

        let replay: WorkflowRunStepsResponse = serde_json::from_value(json!({
            "workflowRun": {
                "workflowRunId": "run-1",
                "workflowId": "wf-1",
                "runNumber": 7,
                "definitionVersion": 3,
                "status": "WAITING_HANDOFF"
            },
            "snapshot": {
                "version": 3,
                "definitionSha256": "a".repeat(64),
                "behaviorSha256": "b".repeat(64),
                "nodes": [
                    {
                        "nodeId": "n0",
                        "stepIndex": 0,
                        "stepName": "code_1",
                        "kind": "code",
                        "branchCount": 0,
                        "displayState": "succeeded"
                    },
                    {
                        "nodeId": "n1",
                        "stepIndex": 1,
                        "stepName": "owner_2",
                        "kind": "ask_owner",
                        "branchCount": 0,
                        "displayState": "awaiting_approval"
                    }
                ]
            },
            "steps": [],
            "handoffs": []
        }))
        .expect("replay steps");
        assert_eq!(replay.workflow_run.run_number, Some(7));
        assert_eq!(replay.workflow_run.definition_version, 3);
        let snap = replay.snapshot.expect("snapshot");
        assert_eq!(snap.nodes.len(), 2);
        assert_eq!(snap.nodes[1].display_state, "awaiting_approval");
    }

    #[test]
    fn step_kind_approval_boundaries_match_contracts() {
        assert!(!WorkflowStepKind::Check.requires_approval());
        assert!(!WorkflowStepKind::Ai.requires_approval());
        assert!(WorkflowStepKind::Review.requires_approval());
        assert!(WorkflowStepKind::AskOwner.requires_approval());
        assert!(WorkflowStepKind::DelegateAf.requires_approval());
    }
}
