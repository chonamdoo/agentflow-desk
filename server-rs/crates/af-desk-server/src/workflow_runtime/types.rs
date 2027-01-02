use std::future::Future;
use std::pin::Pin;

use af_desk_db::DeskDb;
use af_desk_db::bot_workflows::MAX_HANDED_INPUT_BYTES;
use af_desk_db::migrate::DbError;
use af_desk_db::{ModelHandoffKind, ModelHandoffReviewVerdict};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const DEFAULT_MODEL_HANDOFF_LEASE_TTL_MS: i64 = 3_600_000;
pub const MAX_WORKFLOW_SUMMARY_BYTES: usize = 2_048;
pub const MAX_WORKFLOW_FINDINGS_BYTES: usize = 4_096;
pub const MAX_WORKFLOW_OUTPUT_BYTES: usize = 32_768;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStepResult {
    pub schema: u32,
    pub kind: ModelHandoffKind,
    pub generation: i64,
    pub verdict: Option<ModelHandoffReviewVerdict>,
    pub summary: String,
    pub findings: Vec<Value>,
    pub output: Value,
}

impl WorkflowStepResult {
    pub fn ai(generation: i64, summary: impl Into<String>, output: Value) -> Self {
        Self {
            schema: 1,
            kind: ModelHandoffKind::Ai,
            generation,
            verdict: None,
            summary: summary.into(),
            findings: Vec::new(),
            output,
        }
    }

    pub fn review(
        generation: i64,
        verdict: ModelHandoffReviewVerdict,
        summary: impl Into<String>,
        findings: Vec<Value>,
        output: Value,
    ) -> Self {
        Self {
            schema: 1,
            kind: ModelHandoffKind::Review,
            generation,
            verdict: Some(verdict),
            summary: summary.into(),
            findings,
            output,
        }
    }

    pub fn validate_for_claim(
        self,
        expected_kind: ModelHandoffKind,
        expected_generation: i64,
    ) -> Result<Self, WorkflowStepRunError> {
        self.validate_for_step(expected_kind, expected_generation, None)
    }

    pub(super) fn validate_for_step(
        mut self,
        expected_kind: ModelHandoffKind,
        expected_generation: i64,
        step_kind: Option<&str>,
    ) -> Result<Self, WorkflowStepRunError> {
        if self.schema != 1 {
            return Err(WorkflowStepRunError::deterministic(
                "workflow_invalid_output_schema",
                format!(
                    "Expected workflow step output schema 1, got {}",
                    self.schema
                ),
            ));
        }
        self.kind = expected_kind;
        self.generation = expected_generation;
        let trimmed = self.summary.trim().to_string();
        if trimmed.is_empty() || trimmed.len() > MAX_WORKFLOW_SUMMARY_BYTES {
            return Err(WorkflowStepRunError::deterministic(
                "workflow_invalid_output_summary",
                "Workflow step summary must be non-empty and within byte limits",
            ));
        }
        self.summary = trimmed;
        match (expected_kind, self.verdict) {
            (ModelHandoffKind::Ai, None) => {}
            (ModelHandoffKind::Review, Some(_)) => {}
            (ModelHandoffKind::Ai, Some(_)) => {
                return Err(WorkflowStepRunError::deterministic(
                    "workflow_invalid_output_verdict",
                    "AI workflow step output must not specify a review verdict",
                ));
            }
            (ModelHandoffKind::Review, None) => {
                return Err(WorkflowStepRunError::deterministic(
                    "workflow_invalid_output_verdict",
                    "Review workflow step output must specify pass, changes_requested, or blocked",
                ));
            }
        }
        let findings_bytes = serde_json::to_vec(&self.findings)
            .map_err(|_| {
                WorkflowStepRunError::deterministic(
                    "workflow_invalid_output_findings",
                    "Findings could not be serialized",
                )
            })?
            .len();
        if findings_bytes > MAX_WORKFLOW_FINDINGS_BYTES {
            return Err(WorkflowStepRunError::deterministic(
                "workflow_output_too_large",
                "Workflow review findings exceed maximum allowed bytes",
            ));
        }
        if step_kind == Some("bounded_repair") {
            if self
                .output
                .as_str()
                .is_none_or(|body| body.len() > MAX_HANDED_INPUT_BYTES)
            {
                return Err(WorkflowStepRunError::deterministic(
                    "links_check_error",
                    "Expected a repair body within the byte limit",
                ));
            }
            return Ok(self);
        }
        let output_bytes = serde_json::to_vec(&self.output)
            .map_err(|_| {
                WorkflowStepRunError::deterministic(
                    "workflow_invalid_output_payload",
                    "Output payload could not be serialized",
                )
            })?
            .len();
        if output_bytes > MAX_WORKFLOW_OUTPUT_BYTES {
            return Err(WorkflowStepRunError::deterministic(
                "workflow_output_too_large",
                "Workflow step output exceeds maximum allowed bytes",
            ));
        }
        Ok(self)
    }
}

pub fn validate_and_parse_step_output(
    raw_text: &str,
    expected_kind: ModelHandoffKind,
    expected_generation: i64,
) -> Result<WorkflowStepResult, WorkflowStepRunError> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return Err(WorkflowStepRunError::deterministic(
            "workflow_empty_model_output",
            "Model produced empty output for workflow step",
        ));
    }
    let json_slice = extract_json_object_slice(trimmed).unwrap_or(trimmed);
    let parsed: Value = serde_json::from_str(json_slice).map_err(|_| {
        WorkflowStepRunError::deterministic(
            "workflow_invalid_output_json",
            "Model output must be a valid JSON object matching schema 1",
        )
    })?;
    let Some(obj) = parsed.as_object() else {
        return Err(WorkflowStepRunError::deterministic(
            "workflow_invalid_output_json",
            "Model output must be a JSON object",
        ));
    };
    let schema = obj
        .get("schema")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    if schema != 1 {
        return Err(WorkflowStepRunError::deterministic(
            "workflow_invalid_output_schema",
            format!("Model output must declare schema=1, got {schema}"),
        ));
    }
    let summary = obj
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let verdict = match obj.get("verdict") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => match raw.trim() {
            "pass" => Some(ModelHandoffReviewVerdict::Pass),
            "changes_requested" => Some(ModelHandoffReviewVerdict::ChangesRequested),
            "blocked" => Some(ModelHandoffReviewVerdict::Blocked),
            other => {
                return Err(WorkflowStepRunError::deterministic(
                    "workflow_invalid_output_verdict",
                    format!("Unknown review verdict '{other}'"),
                ));
            }
        },
        Some(_) => {
            return Err(WorkflowStepRunError::deterministic(
                "workflow_invalid_output_verdict",
                "Review verdict must be a string",
            ));
        }
    };
    let findings = match obj.get("findings") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => arr.clone(),
        Some(_) => {
            return Err(WorkflowStepRunError::deterministic(
                "workflow_invalid_output_findings",
                "Findings must be a JSON array",
            ));
        }
    };
    let output = obj.get("output").cloned().unwrap_or_else(|| json!({}));
    WorkflowStepResult {
        schema: 1,
        kind: expected_kind,
        generation: expected_generation,
        verdict,
        summary,
        findings,
        output,
    }
    .validate_for_claim(expected_kind, expected_generation)
}

fn extract_json_object_slice(raw: &str) -> Option<&str> {
    if raw.starts_with('{') && raw.ends_with('}') {
        return Some(raw);
    }
    let fenced = raw
        .strip_prefix("```json")
        .or_else(|| raw.strip_prefix("```"))?;
    let body = fenced.strip_suffix("```")?.trim();
    if body.starts_with('{') && body.ends_with('}') {
        Some(body)
    } else {
        None
    }
}

#[derive(Debug, Clone)]
pub struct WorkflowStepExecutionRequest {
    pub bot_id: String,
    pub workflow_id: String,
    pub workflow_run_id: String,
    pub handoff_id: String,
    pub step_index: i64,
    pub generation: i64,
    pub kind: ModelHandoffKind,
    pub step_name: String,
    pub goal_json: String,
    pub state_json: String,
    pub taint: i64,
    pub authority_ceiling: i64,
    pub prompt: String,
    pub pinned_skill_pairs: Vec<(String, String)>,
    pub pinned_skill_audit: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowStepRunError {
    pub code: String,
    pub message: String,
    pub uncertain_dispatch: bool,
}

impl WorkflowStepRunError {
    pub fn deterministic(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            uncertain_dispatch: false,
        }
    }

    pub fn uncertain(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            uncertain_dispatch: true,
        }
    }
}

pub type WorkflowStepFuture<'a> =
    Pin<Box<dyn Future<Output = Result<WorkflowStepResult, WorkflowStepRunError>> + Send + 'a>>;

pub trait WorkflowStepRunner: Send + Sync {
    fn execute_step<'a>(
        &'a self,
        request: &'a WorkflowStepExecutionRequest,
    ) -> WorkflowStepFuture<'a>;
}

pub struct WorkflowRuntimeGate;

impl WorkflowRuntimeGate {
    pub fn parse_model_kind(raw: &str) -> Result<ModelHandoffKind, DbError> {
        match raw {
            "ai" => Ok(ModelHandoffKind::Ai),
            "review" => Ok(ModelHandoffKind::Review),
            "delegate_af" => Err(DbError::Forbidden {
                code: "workflow_delegate_af_forbidden",
                message: "delegate_af cannot execute via model handoff executor".to_string(),
            }),
            other => Err(DbError::Forbidden {
                code: "workflow_model_handoff_kind_forbidden",
                message: format!("Model handoff executor forbids step kind '{other}'"),
            }),
        }
    }

    pub fn check_pre_claim(
        db: &DeskDb,
        workflow_run_id: &str,
        handoff_id: &str,
        now_ms: i64,
    ) -> Result<ModelHandoffKind, DbError> {
        if db.is_estop_active().unwrap_or(false) {
            return Err(DbError::Forbidden {
                code: "estop_active",
                message: "Emergency stop is active".to_string(),
            });
        }
        let (kind_raw, state_raw, deadline_at, run_status, bot_id) = db.with_conn(|conn| {
            let row = conn.query_row(
                "SELECT h.kind, h.state, h.deadline_at, r.status, r.bot_id \
                 FROM workflow_handoffs h \
                 JOIN workflow_runs r ON r.workflow_run_id = h.workflow_run_id \
                 WHERE h.workflow_run_id = ?1 AND h.handoff_id = ?2 LIMIT 1",
                af_desk_db::rusqlite::params![workflow_run_id, handoff_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                },
            )?;
            Ok(row)
        })?;
        let kind = Self::parse_model_kind(&kind_raw)?;
        if run_status != "WAITING_HANDOFF" {
            return Err(DbError::Conflict {
                code: "workflow_run_not_waiting_handoff",
                message: format!("Run {workflow_run_id} is {run_status}"),
            });
        }
        if !matches!(state_raw.as_str(), "queued" | "dispatched") {
            return Err(DbError::Conflict {
                code: "handoff_already_completed",
                message: format!("Handoff {handoff_id} is {state_raw}"),
            });
        }
        if deadline_at <= now_ms {
            return Err(DbError::Conflict {
                code: "handoff_expired",
                message: format!("Handoff {handoff_id} expired"),
            });
        }
        let bot = db.get_bot(&bot_id)?;
        match bot.get("state").and_then(Value::as_str).unwrap_or("") {
            "estopped" => {
                return Err(DbError::Forbidden {
                    code: "estop_active",
                    message: format!("Bot {bot_id} is estopped"),
                });
            }
            "paused" => {
                return Err(DbError::Conflict {
                    code: "scope_paused",
                    message: format!("Bot {bot_id} is paused"),
                });
            }
            "archived" => {
                return Err(DbError::Conflict {
                    code: "bot_archived",
                    message: format!("Bot {bot_id} is archived"),
                });
            }
            _ => {}
        }
        Ok(kind)
    }

    pub fn inject_skill_audit_into_output(output: Value, audit: &[Value]) -> Value {
        if audit.is_empty() {
            return output;
        }
        match output {
            Value::Object(mut map) => {
                map.insert("pinnedSkills".to_string(), Value::Array(audit.to_vec()));
                Value::Object(map)
            }
            other => {
                let mut map = Map::new();
                map.insert("value".to_string(), other);
                map.insert("pinnedSkills".to_string(), Value::Array(audit.to_vec()));
                Value::Object(map)
            }
        }
    }
}
