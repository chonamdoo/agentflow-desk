use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use crate::BotsDb;
use crate::bot_workflows::{
    bot_info, cf, check_estop, compute_behavior_sha256, effective_policy_epoch, get_def_json, jstr,
    parallel, policy_pin, upsert_def_on_tx, verify_policy_pins, workflow_has_model,
    workflow_policy_pins,
};
use crate::write_bots::canonical_json_string;
use af_desk_db_core::{
    DbError, append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx,
};

pub const TRIAL_ADOPTION_TTL_MS: i64 = 15 * 60 * 1_000;
pub const TRIAL_BADGE_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1_000;
pub const STAGE1_WALL_TIMEOUT_MS: i64 = 25_000;
pub const MODEL_WALL_TIMEOUT_MS: i64 = 600_000;
pub const MODEL_STEP_TIMEOUT_MS: i64 = 90_000;
pub const ASSIST_WALL_TIMEOUT_MS: i64 = 900_000;
pub const ASSIST_CALL_LIMIT: i64 = 24;
pub const MODEL_CALL_LIMIT: i64 = 12;

pub fn trial_wall_cap(steps: &[Value]) -> i64 {
    if workflow_has_model(steps) {
        MODEL_WALL_TIMEOUT_MS
    } else {
        STAGE1_WALL_TIMEOUT_MS
    }
}

fn trial_pins(row: &TrialRow) -> Result<Value, DbError> {
    let tools: Value = serde_json::from_str(&row.tools_json)?;
    Ok(tools["botPolicyPins"].clone())
}

fn check_model_policy(c: &Connection, row: &TrialRow, pins: &Value) -> Result<(), DbError> {
    check_estop(c)?;
    if let Some(id) = &row.project_id
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1 AND kill_switch<>0)",
            [id],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(cf("project_paused", "Workflow project paused".into()));
    }
    verify_policy_pins(c, pins)
}

fn check_trial_pins(c: &Connection, row: &TrialRow) -> Result<(), DbError> {
    let pins = trial_pins(row)?;
    if !pins.is_null() {
        check_model_policy(c, row, &pins)?;
    }
    Ok(())
}

pub fn record_trial_tokens(
    c: &Connection,
    id: &str,
    generation: i64,
    tokens: Option<i64>,
) -> Result<bool, DbError> {
    if let Some(tokens) = tokens {
        c.execute(
            "UPDATE workflow_trials SET tokens_used=coalesce(tokens_used,0)+?2 WHERE trial_id=?1 AND generation=?3 AND status='running'",
            params![id, tokens, generation],
        )?;
    }
    Ok(c.query_row(
        "SELECT json_extract(locked_spec_json,'$.limits.maxTokens') IS NULL
             OR (?2 IS NOT NULL AND tokens_used<=json_extract(locked_spec_json,'$.limits.maxTokens'))
         FROM workflow_trials WHERE trial_id=?1",
        params![id, tokens],
        |r| r.get(0),
    )?)
}

pub fn check_trial_model_call(
    c: &Connection,
    owner: &str,
    id: &str,
    generation: i64,
    reserve: bool,
) -> Result<(), DbError> {
    let row = load_trial_row(c, owner, id)?.ok_or_else(|| trial_nf("Missing trial"))?;
    if row.status != "running" || row.generation != generation {
        return Err(cf("workflow_trial_changed", "Trial stopped".into()));
    }
    if row.deadline_at.is_none_or(|end| end <= now_millis()) {
        return Err(cf("trial_timeout", "Trial deadline elapsed".into()));
    }
    check_model_policy(c, &row, &trial_pins(&row)?)?;
    if reserve {
        let spec: Value = serde_json::from_str(
            row.locked_spec_json
                .as_deref()
                .ok_or_else(|| trial_bad("No locked spec"))?,
        )?;
        let tools: Value = serde_json::from_str(&row.tools_json)?;
        let cap = if tools["requiresHoldout"] == true {
            ASSIST_CALL_LIMIT
        } else {
            MODEL_CALL_LIMIT
        };
        let limit = spec
            .pointer("/limits/maxModelCalls")
            .and_then(Value::as_i64)
            .unwrap_or(cap)
            .min(cap);
        if row.model_calls >= limit
            || spec
                .pointer("/limits/maxTokens")
                .and_then(Value::as_u64)
                .is_some_and(|limit| row.tokens_used.unwrap_or(0) as u64 >= limit)
        {
            return Err(cf(
                "workflow_model_limit",
                "Trial model budget exhausted".into(),
            ));
        }
        c.execute(
            "UPDATE workflow_trials SET model_calls=model_calls+1 WHERE trial_id=?1",
            [id],
        )?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialStatus {
    Drafting,
    AwaitingConfirmation,
    Running,
    Repairing,
    Confirming,
    Passed,
    Adopted,
    NeedsHumanReview,
    Exhausted,
    Blocked,
    Cancelled,
    Interrupted,
    Expired,
    Failed,
}

impl TrialStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Drafting => "drafting",
            Self::AwaitingConfirmation => "awaiting_confirmation",
            Self::Running => "running",
            Self::Repairing => "repairing",
            Self::Confirming => "confirming",
            Self::Passed => "passed",
            Self::Adopted => "adopted",
            Self::NeedsHumanReview => "needs_human_review",
            Self::Exhausted => "exhausted",
            Self::Blocked => "blocked",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
            Self::Expired => "expired",
            Self::Failed => "failed",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "drafting" => Some(Self::Drafting),
            "awaiting_confirmation" => Some(Self::AwaitingConfirmation),
            "running" => Some(Self::Running),
            "repairing" => Some(Self::Repairing),
            "confirming" => Some(Self::Confirming),
            "passed" => Some(Self::Passed),
            "adopted" => Some(Self::Adopted),
            "needs_human_review" => Some(Self::NeedsHumanReview),
            "exhausted" => Some(Self::Exhausted),
            "blocked" => Some(Self::Blocked),
            "cancelled" => Some(Self::Cancelled),
            "interrupted" => Some(Self::Interrupted),
            "expired" => Some(Self::Expired),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Drafting | Self::Running | Self::Repairing | Self::Confirming
        )
    }

    pub const fn is_terminal_for_cancel(self) -> bool {
        matches!(
            self,
            Self::Cancelled
                | Self::Adopted
                | Self::Interrupted
                | Self::Exhausted
                | Self::Expired
                | Self::Blocked
                | Self::Failed
        )
    }
}

const OPEN_TRIAL_STATUSES: &[&str] = &[
    TrialStatus::Drafting.as_str(),
    TrialStatus::AwaitingConfirmation.as_str(),
    TrialStatus::Running.as_str(),
    TrialStatus::Repairing.as_str(),
    TrialStatus::Confirming.as_str(),
];

pub fn compute_canonical_sha256(val: &Value) -> String {
    sha256_lower_hex(canonical_json_string(val).as_bytes())
}

pub fn compute_receipt_badge_status(
    now_ms: i64,
    badge_expires_at: i64,
    receipt_behavior_sha: &str,
    live_behavior_sha: &str,
    receipt_policy_epoch: i64,
    live_policy_epoch: i64,
    receipt_tools_sha: &str,
    live_tools_sha: &str,
) -> &'static str {
    if now_ms > badge_expires_at {
        return "expired";
    }
    if live_behavior_sha != receipt_behavior_sha
        || live_policy_epoch != receipt_policy_epoch
        || live_tools_sha != receipt_tools_sha
    {
        return "stale";
    }
    "valid"
}

fn trial_nf(msg: impl Into<String>) -> DbError {
    DbError::NotFound {
        code: "workflow_trial_not_found",
        message: msg.into(),
    }
}

fn trial_bad(msg: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: "invalid_workflow_trial",
        message: msg.into(),
    }
}

fn emit_trial_event(
    tx: &Connection,
    bot_id: &str,
    trial_id: &str,
    revision: i64,
    status: &str,
    attempt: Option<i64>,
    step_index: Option<i64>,
    step_state: Option<&str>,
) -> Result<(), DbError> {
    let project_id: Option<String> = tx.query_row(
        "SELECT project_id FROM workflow_trials WHERE trial_id = ?1 AND bot_id = ?2",
        params![trial_id, bot_id],
        |row| row.get(0),
    )?;
    let mut payload = json!({
        "projectId": project_id,
        "botId": bot_id,
        "trialId": trial_id,
        "revision": revision,
        "status": status,
    });
    if let Some(a) = attempt {
        payload["attempt"] = json!(a);
    }
    if let Some(si) = step_index {
        payload["stepIndex"] = json!(si);
    }
    if let Some(ss) = step_state {
        payload["stepState"] = json!(ss);
    }
    append_event_on_conn(tx, None, "workflow.trial.updated", &payload)?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct TrialMeta {
    pub bot_id: String,
    pub project_id: Option<String>,
    pub trigger_profile: String,
    pub policy_epoch: i64,
    pub tools_sha256: String,
    pub status: String,
    pub revision: i64,
    pub locked_spec: Option<Value>,
    pub initial_state: Map<String, Value>,
    pub stubs: Map<String, Value>,
}

#[derive(Debug, Clone)]
pub struct TrialConfirmReady {
    pub generation: i64,
    pub draft_definition: Value,
    pub locked_spec: Value,
    pub initial_state: Map<String, Value>,
    pub stubs: Map<String, Value>,
    pub tools_sha256: String,
    pub trigger_profile: String,
    pub bot_id: String,
    pub project_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateTrialInput {
    pub bot_id: String,
    pub project_id: Option<String>,
    pub request_id: String,
    pub request_sha256: String,
    pub source_workflow_id: Option<String>,
    pub source_expected_version: Option<i64>,
    pub source_expected_sha256: Option<String>,
    pub trigger_profile: String,
    pub tools_json: Value,
    pub tools_sha256: String,
    pub draft_definition_json: Value,
    pub initial_state_json: Value,
    pub stubs_json: Value,
    pub locked_spec_json: Value,
    pub locked_spec_sha256: String,
    pub wall_ms: i64,
    pub start_immediately: bool,
    pub requires_holdout: bool,
}

#[derive(Debug, Clone)]
pub struct TrialStepWrite {
    pub step_index: i64,
    pub step_kind: String,
    pub step_name: String,
    pub evidence_mode: String,
    pub status: String,
    pub input_sha256: String,
    pub output_json: Value,
    pub error_code: Option<String>,
    pub started_at: i64,
    pub ended_at: i64,
}

#[derive(Debug, Clone)]
pub struct TrialEffectWrite {
    pub step_index: i64,
    pub effect_index: i64,
    pub effect_kind: String,
    pub disposition: String,
    pub target_label: String,
    pub payload_sha256: String,
    pub payload_bytes: i64,
    pub captured_at: i64,
}

#[derive(Debug, Clone)]
pub struct TrialAttemptSummary {
    pub attempt: i64,
    pub role: &'static str,
    pub steps: Value,
    pub behavior: String,
    pub status: String,
    pub observation: Option<Value>,
    pub started: i64,
    pub ended: i64,
}

#[derive(Debug, Clone)]
pub struct RecordTrialExecutionInput {
    pub history: Vec<TrialAttemptSummary>,
    pub bot_id: String,
    pub trial_id: String,
    pub expected_generation: i64,
    pub attempt: i64,
    pub input_role: String,
    pub steps_json: Value,
    pub behavior_sha256: String,
    pub attempt_status: String,
    pub final_status: String,
    pub reason_code: Option<String>,
    pub observation_json: Option<Value>,
    pub evidence_json: Value,
    pub acceptance_json: Value,
    pub step_records: Vec<TrialStepWrite>,
    pub virtual_effects: Vec<TrialEffectWrite>,
    pub elapsed_ms: i64,
    pub receipt_verdict: Option<String>,
    pub evidence_counts: Value,
    pub started_at: i64,
    pub ended_at: i64,
}

#[derive(Debug, Clone)]
pub struct AdoptTrialInput {
    pub bot_id: String,
    pub trial_id: String,
    pub expected_revision: i64,
    pub workflow_name: Option<String>,
    pub workflow_description: Option<String>,
    pub target_workflow_id: Option<String>,
    pub awaiting_revision: Option<i64>,
    pub expected_sha256: Option<String>,
    pub live_tools_sha256: String,
}

fn load_trial_row(
    conn: &Connection,
    bot_id: &str,
    trial_id: &str,
) -> Result<Option<TrialRow>, DbError> {
    let row = conn
        .query_row(
            "SELECT trial_id, bot_id, project_id, request_id, source_workflow_id,
                    source_expected_version, source_expected_sha256, status, reason_code,
                    revision, generation, trigger_profile, policy_epoch, tools_json, tools_sha256,
                    draft_definition_json, initial_state_json, stubs_json, locked_spec_json,
                    locked_spec_sha256, model_calls, tokens_used, elapsed_ms, deadline_at,
                    created_at, updated_at
             FROM workflow_trials
             WHERE trial_id = ?1 AND bot_id = ?2
             LIMIT 1",
            params![trial_id, bot_id],
            |r| {
                Ok(TrialRow {
                    trial_id: r.get(0)?,
                    bot_id: r.get(1)?,
                    project_id: r.get(2)?,
                    request_id: r.get(3)?,
                    source_workflow_id: r.get(4)?,
                    source_expected_version: r.get(5)?,
                    source_expected_sha256: r.get(6)?,
                    status: r.get(7)?,
                    reason_code: r.get(8)?,
                    revision: r.get(9)?,
                    generation: r.get(10)?,
                    trigger_profile: r.get(11)?,
                    policy_epoch: r.get(12)?,
                    tools_json: r.get(13)?,
                    tools_sha256: r.get(14)?,
                    draft_definition_json: r.get(15)?,
                    initial_state_json: r.get(16)?,
                    stubs_json: r.get(17)?,
                    locked_spec_json: r.get(18)?,
                    locked_spec_sha256: r.get(19)?,
                    model_calls: r.get(20)?,
                    tokens_used: r.get(21)?,
                    elapsed_ms: r.get(22)?,
                    deadline_at: r.get(23)?,
                    created_at: r.get(24)?,
                    updated_at: r.get(25)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

#[derive(Debug, Clone)]
struct TrialRow {
    trial_id: String,
    bot_id: String,
    project_id: Option<String>,
    request_id: String,
    source_workflow_id: Option<String>,
    source_expected_version: Option<i64>,
    source_expected_sha256: Option<String>,
    status: String,
    reason_code: Option<String>,
    revision: i64,
    generation: i64,
    trigger_profile: String,
    policy_epoch: i64,
    tools_json: String,
    tools_sha256: String,
    draft_definition_json: Option<String>,
    initial_state_json: String,
    stubs_json: String,
    locked_spec_json: Option<String>,
    locked_spec_sha256: Option<String>,
    model_calls: i64,
    tokens_used: Option<i64>,
    elapsed_ms: Option<i64>,
    deadline_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

fn load_receipt_row(conn: &Connection, trial_id: &str) -> Result<Option<ReceiptRow>, DbError> {
    let row = conn
        .query_row(
            "SELECT receipt_id, trial_id, bot_id, workflow_id, verdict, behavior_sha256,
                    locked_spec_sha256, tools_sha256, policy_epoch, generation, receipt_json,
                    receipt_sha256, issued_at, adoption_expires_at, badge_expires_at, consumed_at
             FROM workflow_trial_receipts
             WHERE trial_id = ?1
             LIMIT 1",
            [trial_id],
            |r| {
                Ok(ReceiptRow {
                    receipt_id: r.get(0)?,
                    trial_id: r.get(1)?,
                    bot_id: r.get(2)?,
                    workflow_id: r.get(3)?,
                    verdict: r.get(4)?,
                    behavior_sha256: r.get(5)?,
                    locked_spec_sha256: r.get(6)?,
                    tools_sha256: r.get(7)?,
                    policy_epoch: r.get(8)?,
                    generation: r.get(9)?,
                    receipt_json: r.get(10)?,
                    receipt_sha256: r.get(11)?,
                    issued_at: r.get(12)?,
                    adoption_expires_at: r.get(13)?,
                    badge_expires_at: r.get(14)?,
                    consumed_at: r.get(15)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

#[derive(Debug, Clone)]
struct ReceiptRow {
    receipt_id: String,
    trial_id: String,
    bot_id: String,
    workflow_id: Option<String>,
    verdict: String,
    behavior_sha256: String,
    locked_spec_sha256: String,
    tools_sha256: String,
    policy_epoch: i64,
    generation: i64,
    receipt_json: String,
    receipt_sha256: String,
    issued_at: i64,
    adoption_expires_at: i64,
    badge_expires_at: i64,
    consumed_at: Option<i64>,
}

fn live_workflow_behavior_sha(
    conn: &Connection,
    bot_id: &str,
    workflow_id: &str,
) -> Result<Option<String>, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT definition_json FROM workflow_definitions WHERE workflow_id = ?1 AND bot_id = ?2 LIMIT 1",
            params![workflow_id, bot_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.and_then(|s| {
        serde_json::from_str::<Value>(&s)
            .ok()
            .map(|v| compute_behavior_sha256(&v))
    }))
}

fn build_receipt_view(
    conn: &Connection,
    row: &ReceiptRow,
    live_policy_epoch: i64,
    live_tools_sha256: &str,
    now_ms: i64,
) -> Result<Value, DbError> {
    let live_behavior_sha = match row.workflow_id.as_deref() {
        Some(wf_id) => live_workflow_behavior_sha(conn, &row.bot_id, wf_id)?.unwrap_or_default(),
        None => row.behavior_sha256.clone(),
    };
    let status = compute_receipt_badge_status(
        now_ms,
        row.badge_expires_at,
        &row.behavior_sha256,
        &live_behavior_sha,
        row.policy_epoch,
        live_policy_epoch,
        &row.tools_sha256,
        live_tools_sha256,
    );
    let mut parsed: Value = serde_json::from_str(&row.receipt_json).unwrap_or_else(|_| json!({}));
    let status = if status == "valid"
        && !parsed["botPolicyPins"].is_null()
        && verify_policy_pins(conn, &parsed["botPolicyPins"]).is_err()
    {
        "stale"
    } else {
        status
    };
    if let Some(obj) = parsed.as_object_mut() {
        obj.insert("receiptId".into(), json!(row.receipt_id));
        obj.insert("trialId".into(), json!(row.trial_id));
        obj.insert("botId".into(), json!(row.bot_id));
        obj.insert("workflowId".into(), json!(row.workflow_id));
        obj.insert("verdict".into(), json!(row.verdict));
        obj.insert("behaviorSha256".into(), json!(row.behavior_sha256));
        obj.insert("lockedSpecSha256".into(), json!(row.locked_spec_sha256));
        obj.insert("toolsSha256".into(), json!(row.tools_sha256));
        obj.insert("policyEpoch".into(), json!(row.policy_epoch));
        obj.insert("generation".into(), json!(row.generation));
        obj.insert("receiptSha256".into(), json!(row.receipt_sha256));
        obj.insert("issuedAt".into(), json!(row.issued_at));
        obj.insert("adoptionExpiresAt".into(), json!(row.adoption_expires_at));
        obj.insert("badgeExpiresAt".into(), json!(row.badge_expires_at));
        obj.insert("consumedAt".into(), json!(row.consumed_at));
        obj.insert("consumed".into(), json!(row.consumed_at.is_some()));
        obj.insert(
            "adoptionExpired".into(),
            json!(now_ms > row.adoption_expires_at),
        );
        obj.insert("status".into(), json!(status));
        obj.insert("isRunDoneTruth".into(), json!(false));
    }
    Ok(parsed)
}

fn load_trial_detail_on_conn(
    conn: &Connection,
    bot_id: &str,
    trial_id: &str,
    live_tools_sha256: &str,
    now_ms: i64,
) -> Result<Value, DbError> {
    let (canonical_bot_id, bot_epoch) = bot_info(conn, bot_id)?;
    let live_policy_epoch = effective_policy_epoch(conn, bot_epoch)?;
    let row = load_trial_row(conn, &canonical_bot_id, trial_id)?
        .ok_or_else(|| trial_nf(format!("Workflow trial {trial_id} not found")))?;

    let mut attempts = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT attempt, input_role, steps_json, behavior_sha256, status,
                    observation_json, evidence_json, acceptance_json, started_at, ended_at
             FROM workflow_trial_attempts
             WHERE trial_id = ?1
             ORDER BY attempt ASC, input_role ASC",
        )?;
        let rows = stmt.query_map([&row.trial_id], |r| {
            let steps: Value = serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or(json!([]));
            let obs: Option<Value> = r
                .get::<_, Option<String>>(5)?
                .and_then(|s| serde_json::from_str(&s).ok());
            let evidence: Value =
                serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or(json!([]));
            let acceptance: Value =
                serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or(json!([]));
            Ok(json!({
                "attempt": r.get::<_, i64>(0)?,
                "inputRole": r.get::<_, String>(1)?,
                "steps": steps,
                "behaviorSha256": r.get::<_, String>(3)?,
                "status": r.get::<_, String>(4)?,
                "observation": obs,
                "evidence": evidence,
                "acceptance": acceptance,
                "startedAt": r.get::<_, i64>(8)?,
                "endedAt": r.get::<_, Option<i64>>(9)?,
            }))
        })?;
        for item in rows {
            attempts.push(item?);
        }
    }

    let mut steps = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT attempt, input_role, step_index, step_kind, step_name, evidence_mode,
                    status, input_sha256, output_json, error_code, started_at, ended_at
             FROM workflow_trial_steps
             WHERE trial_id = ?1
             ORDER BY attempt DESC, step_index ASC",
        )?;
        let rows = stmt.query_map([&row.trial_id], |r| {
            let output: Value = serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or(json!({}));
            Ok(json!({
                "attempt": r.get::<_, i64>(0)?,
                "inputRole": r.get::<_, String>(1)?,
                "index": r.get::<_, i64>(2)?,
                "kind": r.get::<_, String>(3)?,
                "name": r.get::<_, String>(4)?,
                "evidence": r.get::<_, String>(5)?,
                "state": r.get::<_, String>(6)?,
                "inputSha256": r.get::<_, String>(7)?,
                "output": output,
                "errorCode": r.get::<_, Option<String>>(9)?,
                "startedAt": r.get::<_, i64>(10)?,
                "endedAt": r.get::<_, i64>(11)?,
            }))
        })?;
        for item in rows {
            steps.push(item?);
        }
    }

    let mut effects = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT attempt, input_role, step_index, effect_index, generation, effect_kind,
                    disposition, target_label, payload_sha256, payload_bytes, dispatchable, captured_at
             FROM workflow_trial_effects
             WHERE trial_id = ?1
             ORDER BY attempt ASC, step_index ASC, effect_index ASC",
        )?;
        let rows = stmt.query_map([&row.trial_id], |r| {
            Ok(json!({
                "attempt": r.get::<_, i64>(0)?,
                "inputRole": r.get::<_, String>(1)?,
                "stepIndex": r.get::<_, i64>(2)?,
                "effectIndex": r.get::<_, i64>(3)?,
                "generation": r.get::<_, i64>(4)?,
                "effectKind": r.get::<_, String>(5)?,
                "disposition": r.get::<_, String>(6)?,
                "targetLabel": r.get::<_, String>(7)?,
                "payloadSha256": r.get::<_, String>(8)?,
                "payloadBytes": r.get::<_, i64>(9)?,
                "dispatchable": r.get::<_, i64>(10)? != 0,
                "capturedAt": r.get::<_, i64>(11)?,
            }))
        })?;
        for item in rows {
            effects.push(item?);
        }
    }

    let receipt = load_receipt_row(conn, &row.trial_id)?
        .filter(|r| {
            if r.consumed_at.is_some() {
                return true;
            }
            row.status != TrialStatus::Cancelled.as_str() && r.generation == row.generation
        })
        .map(|r| build_receipt_view(conn, &r, live_policy_epoch, live_tools_sha256, now_ms))
        .transpose()?;

    let tools_val: Value = serde_json::from_str(&row.tools_json).unwrap_or(json!({}));
    let draft_def: Option<Value> = row
        .draft_definition_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());
    let locked_spec: Option<Value> = row
        .locked_spec_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());
    let latest_attempt = attempts
        .last()
        .and_then(|a| a["attempt"].as_i64())
        .unwrap_or(0);
    let next_action = match TrialStatus::parse(&row.status) {
        Some(TrialStatus::AwaitingConfirmation) => "confirm",
        Some(TrialStatus::Passed) => "adopt",
        Some(s) if s.is_active() => "cancel",
        _ => "retry",
    };

    Ok(json!({
        "trial": {
            "trialId": row.trial_id,
            "botId": row.bot_id,
            "projectId": row.project_id,
            "requestId": row.request_id,
            "sourceWorkflowId": row.source_workflow_id,
            "sourceExpectedVersion": row.source_expected_version,
            "sourceExpectedSha256": row.source_expected_sha256,
            "status": row.status,
            "reasonCode": row.reason_code,
            "revision": row.revision,
            "generation": row.generation,
            "attempt": latest_attempt,
            "triggerProfile": row.trigger_profile,
            "policyEpoch": row.policy_epoch,
            "tools": tools_val,
            "toolsSha256": row.tools_sha256,
            "draftDefinition": draft_def,
            "lockedSpec": locked_spec,
            "lockedSpecSha256": row.locked_spec_sha256,
            "usage": {
                "modelCalls": row.model_calls,
                "tokens": row.tokens_used,
                "elapsedMs": row.elapsed_ms,
            },
            "deadlineAt": row.deadline_at,
            "steps": steps,
            "attempts": attempts,
            "effects": effects,
            "verifiedTrialReceipt": receipt,
            "nextAction": next_action,
            "isRunDoneTruth": false,
            "createdAt": row.created_at,
            "updatedAt": row.updated_at,
        }
    }))
}

fn parse_map(raw: &str) -> Map<String, Value> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn expire_stale_active_trials_for_bot(
    tx: &Connection,
    bot_id: &str,
    now_ms: i64,
) -> Result<(), DbError> {
    let mut stmt = tx.prepare(
        "SELECT trial_id, revision FROM workflow_trials
         WHERE bot_id = ?1
           AND status IN ('drafting', 'running', 'repairing', 'confirming')
           AND deadline_at IS NOT NULL
           AND deadline_at <= ?2",
    )?;
    let stale: Vec<(String, i64)> = stmt
        .query_map(params![bot_id, now_ms], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for (tid, rev) in stale {
        let new_rev = rev + 1;
        let changed = tx.execute(
            "UPDATE workflow_trials
             SET status = 'expired', reason_code = 'trial_timeout',
                 generation = generation + 1, revision = ?1, deadline_at = NULL, updated_at = ?2
             WHERE trial_id = ?3 AND bot_id = ?4
               AND status IN ('drafting', 'running', 'repairing', 'confirming')
               AND deadline_at IS NOT NULL AND deadline_at <= ?2",
            params![new_rev, now_ms, tid, bot_id],
        )?;
        if changed == 1 {
            emit_trial_event(
                tx,
                bot_id,
                &tid,
                new_rev,
                TrialStatus::Expired.as_str(),
                None,
                None,
                None,
            )?;
        }
    }
    Ok(())
}

impl BotsDb<'_> {
    pub fn get_workflow_trial_policy_epoch(&self, bot_id: &str) -> Result<(String, i64), DbError> {
        self.with_conn(|c| {
            let (bid, bot_epoch) = bot_info(c, bot_id)?;
            let eff = effective_policy_epoch(c, bot_epoch)?;
            Ok((bid, eff))
        })
    }

    pub fn get_workflow_trial_meta(
        &self,
        bot_id: &str,
        trial_id: &str,
    ) -> Result<TrialMeta, DbError> {
        self.with_conn(|c| {
            let (bid, _) = bot_info(c, bot_id)?;
            let row = load_trial_row(c, &bid, trial_id)?
                .ok_or_else(|| trial_nf(format!("Workflow trial {trial_id} not found")))?;
            Ok(TrialMeta {
                bot_id: row.bot_id,
                project_id: row.project_id,
                trigger_profile: row.trigger_profile,
                policy_epoch: row.policy_epoch,
                tools_sha256: row.tools_sha256,
                status: row.status,
                revision: row.revision,
                locked_spec: row
                    .locked_spec_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok()),
                initial_state: parse_map(&row.initial_state_json),
                stubs: parse_map(&row.stubs_json),
            })
        })
    }

    pub fn create_workflow_trial(
        &self,
        input: &CreateTrialInput,
    ) -> Result<(Value, bool), DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (bid, bot_epoch) = bot_info(tx, &input.bot_id)?;
                let policy_epoch = effective_policy_epoch(tx, bot_epoch)?;
                expire_stale_active_trials_for_bot(tx, &bid, now)?;

                let existing: Option<(String, String)> = tx
                    .query_row(
                        "SELECT trial_id, request_sha256 FROM workflow_trials WHERE bot_id = ?1 AND request_id = ?2 LIMIT 1",
                        params![bid, input.request_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some((existing_id, existing_sha)) = existing {
                    if existing_sha != input.request_sha256 {
                        return Err(cf(
                            "request_id_reused",
                            "requestId was already used with a different payload".into(),
                        ));
                    }
                    let detail =
                        load_trial_detail_on_conn(tx, &bid, &existing_id, &input.tools_sha256, now)?;
                    return Ok((detail, false));
                }

                let active_exists: Option<String> = tx
                    .query_row(
                        "SELECT trial_id FROM workflow_trials WHERE bot_id = ?1 AND status IN ('drafting', 'running', 'repairing', 'confirming') LIMIT 1",
                        [&bid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if active_exists.is_some() {
                    return Err(cf(
                        "workflow_trial_running",
                        "Another workflow trial is already active for this bot".into(),
                    ));
                }

                let trial_id = format!("wft_{}", &new_uuid().replace('-', "")[..16]);
                let status = if input.start_immediately {
                    TrialStatus::Running.as_str()
                } else {
                    TrialStatus::AwaitingConfirmation.as_str()
                };
                let steps = input.draft_definition_json["steps"].as_array().ok_or_else(|| trial_bad("Missing steps"))?;
                if let Some(init)=input.initial_state_json.as_object(){parallel::check_state(steps,init)?;}
                let mut tools = input.tools_json.clone();
                if steps.iter().any(|s|s["kind"]=="parallel") || workflow_has_model(steps) {
                    tools["botPolicyPins"] = workflow_policy_pins(tx, &bid, steps)?;
                }
                if input.requires_holdout {
                    tools["requiresHoldout"] = json!(true);
                    tools["botPolicyPins"][&bid] = policy_pin(tx, &bid)?;
                }
                let cap = if input.requires_holdout { ASSIST_WALL_TIMEOUT_MS } else { trial_wall_cap(steps) };
                let effective_wall_ms = input.wall_ms.clamp(1, cap);
                let deadline_at = input
                    .start_immediately
                    .then_some(now.saturating_add(effective_wall_ms));
                let tools_str = serde_json::to_string(&tools)?;
                let draft_str = serde_json::to_string(&input.draft_definition_json)?;
                let init_str = serde_json::to_string(&input.initial_state_json)?;
                let stubs_str = serde_json::to_string(&input.stubs_json)?;
                let locked_str = serde_json::to_string(&input.locked_spec_json)?;

                tx.execute(
                    "INSERT INTO workflow_trials (
                        trial_id, bot_id, project_id, request_id, request_sha256,
                        source_workflow_id, source_expected_version, source_expected_sha256,
                        status, reason_code, revision, generation, trigger_profile, policy_epoch,
                        tools_json, tools_sha256, draft_definition_json, initial_state_json,
                        stubs_json, locked_spec_json, locked_spec_sha256, model_calls,
                        tokens_used, elapsed_ms, deadline_at, created_at, updated_at
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5,
                        ?6, ?7, ?8,
                        ?9, NULL, 1, 1, ?10, ?11,
                        ?12, ?13, ?14, ?15,
                        ?16, ?17, ?18, 0,
                        NULL, NULL, ?19, ?20, ?20
                    )",
                    params![
                        trial_id,
                        bid,
                        input.project_id,
                        input.request_id,
                        input.request_sha256,
                        input.source_workflow_id,
                        input.source_expected_version,
                        input.source_expected_sha256,
                        status,
                        input.trigger_profile,
                        policy_epoch,
                        tools_str,
                        input.tools_sha256,
                        draft_str,
                        init_str,
                        stubs_str,
                        locked_str,
                        input.locked_spec_sha256,
                        deadline_at,
                        now,
                    ],
                )?;
                emit_trial_event(tx, &bid, &trial_id, 1, status, None, None, None)?;
                let detail =
                    load_trial_detail_on_conn(tx, &bid, &trial_id, &input.tools_sha256, now)?;
                Ok((detail, true))
            })
        })
    }

    pub fn begin_workflow_trial_confirm(
        &self,
        bot_id: &str,
        trial_id: &str,
        expected_revision: i64,
        locked_spec_sha256: &str,
        live_tools_sha256: &str,
        override_initial_state: Option<&Value>,
        override_stubs: Option<&Value>,
    ) -> Result<TrialConfirmReady, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (bid, bot_epoch) = bot_info(tx, bot_id)?;
                let live_policy_epoch = effective_policy_epoch(tx, bot_epoch)?;
                expire_stale_active_trials_for_bot(tx, &bid, now)?;
                let row = load_trial_row(tx, &bid, trial_id)?
                    .ok_or_else(|| trial_nf(format!("Workflow trial {trial_id} not found")))?;
                if row.status != TrialStatus::AwaitingConfirmation.as_str() {
                    return Err(cf(
                        "workflow_trial_changed",
                        format!("Workflow trial {trial_id} is in status '{}'", row.status),
                    ));
                }
                if row.revision != expected_revision {
                    return Err(cf(
                        "workflow_trial_changed",
                        "Workflow trial revision mismatch".into(),
                    ));
                }
                if row.locked_spec_sha256.as_deref() != Some(locked_spec_sha256) {
                    return Err(cf(
                        "workflow_trial_changed",
                        "Workflow trial lockedSpecSha256 mismatch".into(),
                    ));
                }
                if row.policy_epoch != live_policy_epoch || check_trial_pins(tx,&row).is_err() {
                    return Err(cf(
                        "workflow_trial_changed",
                        "Policy epoch changed since trial draft was created".into(),
                    ));
                }
                if row.tools_sha256 != live_tools_sha256 {
                    return Err(cf(
                        "workflow_trial_changed",
                        "Allowed tool catalog changed since trial draft was created".into(),
                    ));
                }
                let active_other: Option<String> = tx
                    .query_row(
                        "SELECT trial_id FROM workflow_trials WHERE bot_id = ?1 AND trial_id != ?2 AND status IN ('drafting', 'running', 'repairing', 'confirming') LIMIT 1",
                        params![bid, trial_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if active_other.is_some() {
                    return Err(cf(
                        "workflow_trial_running",
                        "Another workflow trial is already active for this bot".into(),
                    ));
                }
                let final_init_str = match override_initial_state {
                    Some(v) => serde_json::to_string(v)?,
                    None => row.initial_state_json.clone(),
                };
                let final_stubs_str = match override_stubs {
                    Some(v) => serde_json::to_string(v)?,
                    None => row.stubs_json.clone(),
                };
                let new_gen = row.generation + 1;
                let new_rev = row.revision + 1;
                let locked_spec: Value = row
                    .locked_spec_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .ok_or_else(|| trial_bad("Trial has no locked spec"))?;
                let cap = if trial_pins(&row)?.is_null() { STAGE1_WALL_TIMEOUT_MS } else { MODEL_WALL_TIMEOUT_MS };
                let confirm_wall_ms = locked_spec
                    .pointer("/limits/wallMs")
                    .and_then(Value::as_i64)
                    .unwrap_or(cap).clamp(1,cap);
                let deadline = now.saturating_add(confirm_wall_ms);
                let changed = tx.execute(
                    "UPDATE workflow_trials
                     SET status = 'running', generation = ?1, revision = ?2, deadline_at = ?3,
                         initial_state_json = ?4, stubs_json = ?5, updated_at = ?6
                     WHERE trial_id = ?7 AND bot_id = ?8 AND revision = ?9 AND status = 'awaiting_confirmation'",
                    params![
                        new_gen,
                        new_rev,
                        deadline,
                        final_init_str,
                        final_stubs_str,
                        now,
                        trial_id,
                        bid,
                        expected_revision
                    ],
                )?;
                if changed != 1 {
                    return Err(cf(
                        "workflow_trial_changed",
                        "Workflow trial confirm conflict".into(),
                    ));
                }
                emit_trial_event(
                    tx,
                    &bid,
                    trial_id,
                    new_rev,
                    TrialStatus::Running.as_str(),
                    None,
                    None,
                    None,
                )?;
                let draft_definition: Value = row
                    .draft_definition_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .ok_or_else(|| trial_bad("Trial has no draft definition"))?;
                let initial_state=parse_map(&final_init_str);
                parallel::check_state(draft_definition["steps"].as_array().ok_or_else(||trial_bad("Missing steps"))?,&initial_state)?;
                Ok(TrialConfirmReady {
                    generation: new_gen,
                    draft_definition,
                    locked_spec,
                    initial_state,
                    stubs: parse_map(&final_stubs_str),
                    tools_sha256: row.tools_sha256,
                    trigger_profile: row.trigger_profile,
                    bot_id: bid,
                    project_id: row.project_id,
                })
            })
        })
    }

    pub fn fail_active_workflow_trial(
        &self,
        bot_id: &str,
        trial_id: &str,
        expected_generation: i64,
        status: &str,
        reason_code: &str,
    ) -> Result<(), DbError> {
        let target_status = match TrialStatus::parse(status) {
            Some(TrialStatus::Expired) => TrialStatus::Expired.as_str(),
            _ => TrialStatus::Failed.as_str(),
        };
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (bid, _) = bot_info(tx, bot_id)?;
                let Some(row) = load_trial_row(tx, &bid, trial_id)? else {
                    return Ok(());
                };
                if row.generation != expected_generation
                    || !TrialStatus::parse(&row.status).is_some_and(TrialStatus::is_active)
                {
                    return Ok(());
                }
                let new_rev = row.revision + 1;
                let changed = tx.execute(
                    "UPDATE workflow_trials
                     SET status = ?1, reason_code = ?2, revision = ?3, deadline_at = NULL, updated_at = ?4
                     WHERE trial_id = ?5 AND bot_id = ?6 AND generation = ?7 AND status IN ('drafting', 'running', 'repairing', 'confirming')",
                    params![target_status, reason_code, new_rev, now, trial_id, bid, expected_generation],
                )?;
                if changed == 1 {
                    emit_trial_event(
                        tx,
                        &bid,
                        trial_id,
                        new_rev,
                        target_status,
                        None,
                        None,
                        None,
                    )?;
                }
                Ok(())
            })
        })
    }

    pub fn record_workflow_trial_execution(
        &self,
        input: &RecordTrialExecutionInput,
        live_tools_sha256: &str,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let now = now_millis();
                let (bid, bot_epoch) = bot_info(tx, &input.bot_id)?;
                let live_policy_epoch = effective_policy_epoch(tx, bot_epoch)?;
                let row = load_trial_row(tx, &bid, &input.trial_id)?.ok_or_else(|| {
                    trial_nf(format!("Workflow trial {} not found", input.trial_id))
                })?;

                if row.generation != input.expected_generation
                    || !matches!(row.status.as_str(), "running" | "confirming")
                {
                    return load_trial_detail_on_conn(
                        tx,
                        &bid,
                        &input.trial_id,
                        live_tools_sha256,
                        now,
                    );
                }

                let expired = row.deadline_at.is_none_or(|end| end <= now);
                let drifted = expired
                    || row.policy_epoch != live_policy_epoch
                    || row.tools_sha256 != live_tools_sha256
                    || check_trial_pins(tx, &row).is_err();
                let (final_status, reason_code, emit_receipt) =
                    if input.final_status == TrialStatus::Passed.as_str() && expired {
                        (TrialStatus::Expired.as_str(), Some("trial_timeout"), false)
                    } else if input.final_status == TrialStatus::Passed.as_str() && drifted {
                        (
                            TrialStatus::Failed.as_str(),
                            Some("policy_or_tools_changed"),
                            false,
                        )
                    } else {
                        (
                            input.final_status.as_str(),
                            input.reason_code.as_deref(),
                            input.final_status == TrialStatus::Passed.as_str()
                                && input.receipt_verdict.is_some(),
                        )
                    };

                let tools: Value = serde_json::from_str(&row.tools_json)?;
                let assisted = tools["requiresHoldout"] == true;
                if assisted {
                    let mut draft: Value = serde_json::from_str(row.draft_definition_json.as_deref().ok_or_else(||trial_bad("Missing draft"))?)?;
                    draft["steps"] = input.steps_json.clone();
                    if compute_behavior_sha256(&draft) != input.behavior_sha256 {
                        return Err(trial_bad("Draft behavior mismatch"));
                    }
                    if emit_receipt && (input.input_role != "visible" || input.attempt_status != "passed" || !input.history.iter().any(|a|
                        a.role == "hidden" && a.status == "passed" && a.attempt == input.attempt && a.behavior == input.behavior_sha256 && a.steps == input.steps_json
                    )) {
                        return Err(trial_bad("Missing matching holdout"));
                    }
                    if !drifted {
                        tx.execute("UPDATE workflow_trials SET draft_definition_json=?2 WHERE trial_id=?1",params![row.trial_id,serde_json::to_string(&draft)?])?;
                    }
                    for a in &input.history {
                        tx.execute("INSERT INTO workflow_trial_attempts
                            (trial_id, attempt, input_role, steps_json, behavior_sha256, status, observation_json, evidence_json, acceptance_json, started_at, ended_at)
                            VALUES (?1,?2,?3,?4,?5,?6,?7,'[]','[]',?8,?9)",
                            params![row.trial_id,a.attempt,a.role,serde_json::to_string(&a.steps)?,a.behavior,a.status,a.observation.as_ref().map(serde_json::to_string).transpose()?,a.started,a.ended])?;
                    }
                }
                let steps_str = serde_json::to_string(&input.steps_json)?;
                let obs_str = input
                    .observation_json
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()?;
                let evidence_str = serde_json::to_string(&input.evidence_json)?;
                let acceptance_str = serde_json::to_string(&input.acceptance_json)?;

                tx.execute(
                    "INSERT INTO workflow_trial_attempts (
                        trial_id, attempt, input_role, steps_json, behavior_sha256, status,
                        observation_json, evidence_json, acceptance_json, started_at, ended_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                    params![
                        input.trial_id,
                        input.attempt,
                        input.input_role,
                        steps_str,
                        input.behavior_sha256,
                        if drifted && input.attempt_status == "passed" {
                            "failed"
                        } else {
                            input.attempt_status.as_str()
                        },
                        obs_str,
                        evidence_str,
                        acceptance_str,
                        input.started_at,
                        input.ended_at,
                    ],
                )?;

                let discard = drifted && input.attempt_status == "passed";
                for st in input.step_records.iter().filter(|_| !discard) {
                    let out_str = serde_json::to_string(&st.output_json)?;
                    tx.execute(
                        "INSERT INTO workflow_trial_steps (
                            trial_id, attempt, input_role, step_index, step_kind, step_name,
                            evidence_mode, status, input_sha256, output_json, error_code,
                            started_at, ended_at
                        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                        params![
                            input.trial_id,
                            input.attempt,
                            input.input_role,
                            st.step_index,
                            st.step_kind,
                            st.step_name,
                            st.evidence_mode,
                            st.status,
                            st.input_sha256,
                            out_str,
                            st.error_code,
                            st.started_at,
                            st.ended_at,
                        ],
                    )?;
                }

                for eff in input.virtual_effects.iter().filter(|_| !discard) {
                    tx.execute(
                        "INSERT INTO workflow_trial_effects (
                            trial_id, attempt, input_role, step_index, effect_index, generation,
                            effect_kind, disposition, target_label, payload_sha256, payload_bytes,
                            dispatchable, captured_at
                        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12)",
                        params![
                            input.trial_id,
                            input.attempt,
                            input.input_role,
                            eff.step_index,
                            eff.effect_index,
                            input.expected_generation,
                            eff.effect_kind,
                            eff.disposition,
                            eff.target_label,
                            eff.payload_sha256,
                            eff.payload_bytes,
                            eff.captured_at,
                        ],
                    )?;
                }

                if emit_receipt && let Some(verdict) = input.receipt_verdict.as_deref() {
                    let locked_sha = row
                        .locked_spec_sha256
                        .clone()
                        .ok_or_else(|| trial_bad("Missing locked_spec_sha256"))?;
                    let receipt_id = format!("wfr_{}", &new_uuid().replace('-', "")[..16]);
                    let adoption_expires_at = now.saturating_add(TRIAL_ADOPTION_TTL_MS);
                    let badge_expires_at = now.saturating_add(TRIAL_BADGE_TTL_MS);
                    let receipt_payload = json!({
                        "schema": 1,
                        "receiptId": receipt_id,
                        "trialId": input.trial_id,
                        "botId": bid,
                        "verdict": verdict,
                        "behaviorSha256": input.behavior_sha256,
                        "lockedSpecSha256": locked_sha,
                        "toolsSha256": row.tools_sha256,
                        "engineVersion": 1,
                        "policyEpoch": row.policy_epoch,
                        "generation": input.expected_generation,
                        "triggerProfile": row.trigger_profile,
                        "evidence": input.evidence_counts,
                        "attempts": input.attempt,
                        "inputCoverage": if assisted { "visible_and_hidden" } else { "visible" },
                        "modelCalls": row.model_calls,
                        "botPolicyPins":trial_pins(&row)?,
                        "issuedAt": now,
                        "adoptionExpiresAt": adoption_expires_at,
                        "badgeExpiresAt": badge_expires_at,
                        "isRunDoneTruth": false,
                    });
                    let receipt_str = canonical_json_string(&receipt_payload);
                    let receipt_sha = sha256_lower_hex(receipt_str.as_bytes());
                    tx.execute(
                        "INSERT INTO workflow_trial_receipts (
                            receipt_id, trial_id, bot_id, workflow_id, verdict, behavior_sha256,
                            locked_spec_sha256, tools_sha256, policy_epoch, generation,
                            receipt_json, receipt_sha256, issued_at, adoption_expires_at,
                            badge_expires_at, consumed_at
                        ) VALUES (
                            ?1, ?2, ?3, NULL, ?4, ?5,
                            ?6, ?7, ?8, ?9,
                            ?10, ?11, ?12, ?13,
                            ?14, NULL
                        )",
                        params![
                            receipt_id,
                            input.trial_id,
                            bid,
                            verdict,
                            input.behavior_sha256,
                            locked_sha,
                            row.tools_sha256,
                            row.policy_epoch,
                            input.expected_generation,
                            receipt_str,
                            receipt_sha,
                            now,
                            adoption_expires_at,
                            badge_expires_at,
                        ],
                    )?;
                }

                let new_rev = row.revision + 1;
                let changed = tx.execute(
                    "UPDATE workflow_trials
                     SET status = ?1, reason_code = ?2, revision = ?3, elapsed_ms = ?4,
                         deadline_at = NULL, updated_at = ?5
                     WHERE trial_id = ?6 AND bot_id = ?7 AND generation = ?8 AND status IN ('running', 'confirming')",
                    params![
                        final_status,
                        reason_code,
                        new_rev,
                        input.elapsed_ms,
                        now,
                        input.trial_id,
                        bid,
                        input.expected_generation,
                    ],
                )?;
                if changed == 1 {
                    let last_step = input.step_records.last().filter(|_| !discard);
                    emit_trial_event(
                        tx,
                        &bid,
                        &input.trial_id,
                        new_rev,
                        final_status,
                        Some(input.attempt),
                        last_step.map(|s| s.step_index),
                        last_step.map(|s| s.status.as_str()),
                    )?;
                }

                load_trial_detail_on_conn(tx, &bid, &input.trial_id, live_tools_sha256, now)
            })
        })
    }

    pub fn get_workflow_trial_detail(
        &self,
        bot_id: &str,
        trial_id: &str,
        live_tools_sha256: &str,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|c| load_trial_detail_on_conn(c, bot_id, trial_id, live_tools_sha256, now))
    }

    pub fn cancel_workflow_trial(
        &self,
        bot_id: &str,
        trial_id: &str,
        live_tools_sha256: &str,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (bid, _) = bot_info(tx, bot_id)?;
                let row = load_trial_row(tx, &bid, trial_id)?
                    .ok_or_else(|| trial_nf(format!("Workflow trial {trial_id} not found")))?;
                if TrialStatus::parse(&row.status).is_some_and(TrialStatus::is_terminal_for_cancel)
                {
                    return load_trial_detail_on_conn(tx, &bid, trial_id, live_tools_sha256, now);
                }
                let new_gen = row.generation + 1;
                let new_rev = row.revision + 1;
                tx.execute(
                    "DELETE FROM workflow_trial_receipts WHERE trial_id = ?1 AND consumed_at IS NULL",
                    [trial_id],
                )?;
                tx.execute(
                    "UPDATE workflow_trials
                     SET status = 'cancelled', reason_code = 'cancelled_by_owner',
                         generation = ?1, revision = ?2, deadline_at = NULL, updated_at = ?3
                     WHERE trial_id = ?4 AND bot_id = ?5 AND generation = ?6",
                    params![new_gen, new_rev, now, trial_id, bid, row.generation],
                )?;
                emit_trial_event(
                    tx,
                    &bid,
                    trial_id,
                    new_rev,
                    TrialStatus::Cancelled.as_str(),
                    None,
                    None,
                    None,
                )?;
                load_trial_detail_on_conn(tx, &bid, trial_id, live_tools_sha256, now)
            })
        })
    }

    pub fn adopt_workflow_trial(&self, input: &AdoptTrialInput) -> Result<Value, DbError> {
        let now = now_millis();
        let invalidate = self.deps.invalidate_personal_definition;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (bid, bot_epoch) = bot_info(tx, &input.bot_id)?;
                let live_policy_epoch = effective_policy_epoch(tx, bot_epoch)?;
                let row = load_trial_row(tx, &bid, &input.trial_id)?.ok_or_else(|| {
                    trial_nf(format!("Workflow trial {} not found", input.trial_id))
                })?;
                if row.status != TrialStatus::Passed.as_str() {
                    return Err(cf(
                        "workflow_trial_not_passed",
                        format!(
                            "Workflow trial {} cannot be adopted in status '{}'",
                            input.trial_id, row.status
                        ),
                    ));
                }
                if row.revision != input.expected_revision {
                    return Err(cf(
                        "workflow_trial_changed",
                        "Workflow trial revision mismatch".into(),
                    ));
                }
                let receipt = load_receipt_row(tx, &input.trial_id)?.ok_or_else(|| {
                    cf(
                        "workflow_trial_not_passed",
                        "Workflow trial has no receipt".into(),
                    )
                })?;
                if receipt.bot_id != bid {
                    return Err(cf(
                        "workflow_trial_receipt_stale",
                        "Receipt bot mismatch".into(),
                    ));
                }
                if receipt.consumed_at.is_some() {
                    return Err(cf(
                        "workflow_trial_receipt_consumed",
                        "Workflow trial receipt has already been consumed".into(),
                    ));
                }
                if now > receipt.adoption_expires_at {
                    return Err(cf(
                        "workflow_trial_receipt_expired",
                        "Workflow trial adoption window expired".into(),
                    ));
                }
                if receipt.generation != row.generation {
                    return Err(cf(
                        "workflow_trial_changed",
                        "Workflow trial generation changed".into(),
                    ));
                }
                if row.locked_spec_sha256.as_deref() != Some(receipt.locked_spec_sha256.as_str()) {
                    return Err(cf(
                        "workflow_trial_receipt_stale",
                        "Locked spec hash mismatch".into(),
                    ));
                }
                if receipt.policy_epoch != live_policy_epoch || check_trial_pins(tx,&row).is_err() {
                    return Err(cf(
                        "workflow_trial_receipt_stale",
                        "Policy epoch changed since trial passed".into(),
                    ));
                }
                if receipt.tools_sha256 != input.live_tools_sha256 {
                    return Err(cf(
                        "workflow_trial_receipt_stale",
                        "Allowed tool catalog changed since trial passed".into(),
                    ));
                }

                let attempt_steps_str: String = tx
                    .query_row(
                        "SELECT steps_json FROM workflow_trial_attempts
                         WHERE trial_id = ?1 AND status = 'passed'
                         ORDER BY attempt DESC LIMIT 1",
                        [&row.trial_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .ok_or_else(|| {
                        cf(
                            "workflow_trial_not_passed",
                            "No passed attempt recorded".into(),
                        )
                    })?;
                let steps_val: Value = serde_json::from_str(&attempt_steps_str)?;
                let draft_def: Value = row
                    .draft_definition_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_else(|| json!({}));
                let trigger = draft_def
                    .get("trigger")
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": row.trigger_profile }));
                let skill_ids = draft_def
                    .get("skillIds")
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                let recomputed_def = json!({
                    "steps": steps_val,
                    "skillIds": skill_ids,
                    "trigger": trigger,
                });
                let recomputed_behavior = compute_behavior_sha256(&recomputed_def);
                if recomputed_behavior != receipt.behavior_sha256 {
                    return Err(cf(
                        "workflow_trial_receipt_stale",
                        "Behavior hash mismatch against passed attempt".into(),
                    ));
                }

                if row.source_workflow_id.is_none() && input.target_workflow_id.is_some() {
                    return Err(cf(
                        "workflow_trial_changed",
                        "Definition-based trial cannot overwrite an existing workflow".into(),
                    ));
                }
                if let (Some(src), Some(tgt)) = (
                    row.source_workflow_id.as_deref(),
                    input.target_workflow_id.as_deref(),
                ) && src != tgt
                {
                    return Err(cf(
                        "workflow_trial_changed",
                        "Target workflowId does not match trial sourceWorkflowId".into(),
                    ));
                }
                let target_wf_id = input
                    .target_workflow_id
                    .as_deref()
                    .or(row.source_workflow_id.as_deref());
                let is_create = target_wf_id.is_none();
                let mut existing_name: Option<String> = None;
                let mut checked_ver: Option<i64> = None;
                let mut checked_sha: Option<String> = None;
                if let Some(wf_id) = target_wf_id {
                    let has_ver_check =
                        input.awaiting_revision.is_some() || row.source_expected_version.is_some();
                    let has_sha_check =
                        input.expected_sha256.is_some() || row.source_expected_sha256.is_some();
                    if !has_ver_check && !has_sha_check {
                        return Err(trial_bad(
                            "awaitingRevision or expectedSha256 is required to update an existing workflow",
                        ));
                    }
                    let existing = get_def_json(tx, &bid, wf_id)?;
                    let cur_ver = existing["version"].as_i64().unwrap_or(1);
                    let cur_sha = jstr(&existing, "definitionSha256").to_string();
                    existing_name = existing
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_string);
                    if input.awaiting_revision.is_some_and(|v| v != cur_ver)
                        || row.source_expected_version.is_some_and(|v| v != cur_ver)
                        || input
                            .expected_sha256
                            .as_deref()
                            .is_some_and(|s| s != cur_sha.as_str())
                        || row
                            .source_expected_sha256
                            .as_deref()
                            .is_some_and(|s| s != cur_sha.as_str())
                    {
                        return Err(cf(
                            "workflow_definition_conflict",
                            format!(
                                "Workflow {wf_id} changed (currentVersion={cur_ver}, currentSha256={cur_sha})"
                            ),
                        ));
                    }
                    checked_ver = Some(cur_ver);
                    checked_sha = Some(cur_sha);
                }

                let mut body = Map::new();
                let wf_name = input
                    .workflow_name
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        draft_def
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_string)
                    })
                    .or(existing_name)
                    .unwrap_or_else(|| {
                        format!("Trial Workflow {}", &row.trial_id[..row.trial_id.len().min(10)])
                    });
                body.insert("name".into(), json!(wf_name));
                if let Some(desc) = input
                    .workflow_description
                    .as_deref()
                    .or_else(|| draft_def.get("description").and_then(Value::as_str))
                {
                    body.insert("description".into(), json!(desc));
                }
                body.insert("enabled".into(), Value::Bool(false));
                body.insert("trigger".into(), trigger);
                body.insert("skillIds".into(), skill_ids);
                body.insert("steps".into(), steps_val);
                if let Some(v) = checked_ver {
                    body.insert("expectedVersion".into(), json!(v));
                }
                if let Some(s) = checked_sha {
                    body.insert("expectedSha256".into(), json!(s));
                }

                let saved_wf = upsert_def_on_tx(
                    tx,
                    &bid,
                    target_wf_id,
                    &Value::Object(body),
                    is_create,
                    now,
                    invalidate,
                )?;
                let saved_wf_id = jstr(&saved_wf, "workflowId").to_string();
                let saved_def_sha = jstr(&saved_wf, "definitionSha256").to_string();

                let consumed = tx.execute(
                    "UPDATE workflow_trial_receipts
                     SET consumed_at = ?1, workflow_id = ?2
                     WHERE receipt_id = ?3 AND consumed_at IS NULL",
                    params![now, saved_wf_id, receipt.receipt_id],
                )?;
                if consumed != 1 {
                    return Err(cf(
                        "workflow_trial_receipt_consumed",
                        "Workflow trial receipt was concurrently consumed".into(),
                    ));
                }

                tx.execute(
                    "UPDATE workflow_definition_versions
                     SET receipt_id = ?1
                     WHERE workflow_id = ?2 AND definition_sha256 = ?3",
                    params![receipt.receipt_id, saved_wf_id, saved_def_sha],
                )?;

                let new_rev = row.revision + 1;
                let updated = tx.execute(
                    "UPDATE workflow_trials
                     SET status = 'adopted', revision = ?1, updated_at = ?2
                     WHERE trial_id = ?3 AND bot_id = ?4 AND generation = ?5 AND status = 'passed'",
                    params![new_rev, now, row.trial_id, bid, row.generation],
                )?;
                if updated != 1 {
                    return Err(cf(
                        "workflow_trial_changed",
                        "Workflow trial state changed during adopt".into(),
                    ));
                }

                emit_trial_event(
                    tx,
                    &bid,
                    &row.trial_id,
                    new_rev,
                    TrialStatus::Adopted.as_str(),
                    None,
                    None,
                    None,
                )?;
                let receipt_row = load_receipt_row(tx, &row.trial_id)?.ok_or_else(|| {
                    cf(
                        "workflow_trial_receipt_stale",
                        "Receipt missing after adopt".into(),
                    )
                })?;
                let receipt_view = build_receipt_view(
                    tx,
                    &receipt_row,
                    live_policy_epoch,
                    &input.live_tools_sha256,
                    now,
                )?;
                Ok(json!({
                    "workflow": saved_wf,
                    "receipt": receipt_view,
                    "trialId": row.trial_id,
                    "revision": new_rev,
                    "status": TrialStatus::Adopted.as_str(),
                }))
            })
        })
    }

    pub fn delete_workflow_trial(&self, bot_id: &str, trial_id: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (bid, _) = bot_info(tx, bot_id)?;
                let row = load_trial_row(tx, &bid, trial_id)?
                    .ok_or_else(|| trial_nf(format!("Workflow trial {trial_id} not found")))?;
                if TrialStatus::parse(&row.status).is_some_and(TrialStatus::is_active) {
                    return Err(cf(
                        "workflow_trial_running",
                        "Cannot delete an active workflow trial; cancel it first".into(),
                    ));
                }
                tx.execute(
                    "DELETE FROM workflow_trial_receipts WHERE trial_id = ?1 AND consumed_at IS NULL",
                    [trial_id],
                )?;
                tx.execute(
                    "DELETE FROM workflow_trials WHERE trial_id = ?1 AND bot_id = ?2",
                    params![trial_id, bid],
                )?;
                Ok(json!({ "deleted": true, "trialId": trial_id, "botId": bid }))
            })
        })
    }

    pub fn interrupt_open_workflow_trials_on_boot(&self) -> Result<usize, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='workflow_trials')",
                    [],
                    |r| r.get(0),
                )?;
                if !exists {
                    return Ok(0);
                }
                let open_placeholders = OPEN_TRIAL_STATUSES
                    .iter()
                    .map(|_| "?")
                    .collect::<Vec<_>>()
                    .join(",");
                let select_sql = format!(
                    "SELECT trial_id, bot_id, revision FROM workflow_trials WHERE status IN ({open_placeholders})"
                );
                let mut stmt = tx.prepare(&select_sql)?;
                let rows: Vec<(String, String, i64)> = stmt
                    .query_map(rusqlite::params_from_iter(OPEN_TRIAL_STATUSES.iter()), |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let mut count = 0usize;
                for (trial_id, bot_id, revision) in rows {
                    let new_rev = revision + 1;
                    let changed = tx.execute(
                        "UPDATE workflow_trials
                         SET status = 'interrupted', reason_code = 'server_restarted',
                             generation = generation + 1, revision = ?1, deadline_at = NULL, updated_at = ?2
                         WHERE trial_id = ?3 AND status IN ('drafting', 'awaiting_confirmation', 'running', 'repairing', 'confirming')",
                        params![new_rev, now, trial_id],
                    )?;
                    if changed == 1 {
                        emit_trial_event(
                            tx,
                            &bot_id,
                            &trial_id,
                            new_rev,
                            TrialStatus::Interrupted.as_str(),
                            None,
                            None,
                            None,
                        )?;
                        count += 1;
                    }
                }
                Ok(count)
            })
        })
    }
}
