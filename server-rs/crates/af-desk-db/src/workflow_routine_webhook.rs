use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bot_workflows::{
    MAX_HANDED_INPUT_BYTES, RunState, cap_value, check_estop, effective_policy_epoch,
    execute_steps, jstr, latest_handoff_generation_on_conn, load_pinned_workflow_steps_on_conn,
    validate_handoff_matches_step,
};
use crate::channel_pairings::ct_eq_hex_64;
use crate::channel_tickets::{
    RecordSignedWebhookDeliveryInput, record_signed_webhook_delivery_for_scope_on_tx,
};
use crate::migrate::{DbError, DeskDb};
use crate::read_bots::{get_bot_on_conn, row_to_workflow_run_json};
use crate::write::{append_event_on_conn, new_uuid, sha256_lower_hex, with_write_tx};

pub const MAX_WEBHOOK_PAYLOAD_BYTES: usize = 262_144;
const MIN_CLAIM_LEASE_TTL_MS: i64 = 1_000;
const MAX_CLAIM_LEASE_TTL_MS: i64 = 3_600_000;
const MAX_DEDUP_KEY_BYTES: usize = 256;
const MAX_WAKE_CLAIM_LIMIT: usize = 100;
const MAX_TRIGGER_CHAIN_DEPTH: usize = 8;
const MAX_SUMMARY_BYTES: usize = 2_048;
const MAX_FINDINGS_BYTES: usize = 4_096;

const MODEL_HANDOFF_CLAIM_COLS: &str = "claim_id,workflow_run_id,step_index,generation,handoff_id,kind,definition_sha256,state_sha256_at_claim,policy_epoch,owner_approval_id,lease_owner,lease_expires_at,status,verdict,result_json,error_code,claimed_at,completed_at,updated_at";
const TRIGGER_FIRING_COLS: &str = "workflow_id,workflow_version,trigger_kind,dedup_key,bot_id,origin_workflow_run_id,claimed_workflow_run_id,status,created_at,updated_at";
const ROUTINE_WAKE_CURSOR_COLS: &str = "bot_id,routine_id,schedule_version,evaluated_through_ms,last_claimed_slot_ms,pending_slot_ms,claimed_run_id,status,updated_at";
const WEBHOOK_WAKE_JOB_COLS: &str = "delivery_key,connector_id,bot_id,payload_json,taint_level,authority_ceiling,status,lease_owner,error_code,created_at,claimed_at,completed_at";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelHandoffKind {
    Ai,
    Review,
}

impl ModelHandoffKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ai => "ai",
            Self::Review => "review",
        }
    }

    fn parse(raw: &str) -> Result<Self, DbError> {
        match raw {
            "ai" => Ok(Self::Ai),
            "review" => Ok(Self::Review),
            other => Err(DbError::Forbidden {
                code: "workflow_model_handoff_kind_forbidden",
                message: format!("Model handoff executor forbids step kind '{other}'"),
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelHandoffReviewVerdict {
    Pass,
    ChangesRequested,
    Blocked,
}

impl ModelHandoffReviewVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::ChangesRequested => "changes_requested",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowModelHandoffClaimRecord {
    pub claim_id: String,
    pub workflow_run_id: String,
    pub step_index: i64,
    pub generation: i64,
    pub handoff_id: String,
    pub kind: ModelHandoffKind,
    pub definition_sha256: String,
    pub state_sha256_at_claim: String,
    pub policy_epoch: i64,
    pub owner_approval_id: Option<String>,
    pub lease_owner: String,
    pub lease_expires_at: i64,
    pub status: String,
    pub verdict: Option<String>,
    pub result_json: Option<String>,
    pub error_code: Option<String>,
    pub claimed_at: i64,
    pub completed_at: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct ClaimWorkflowModelHandoffInput {
    pub workflow_run_id: String,
    pub handoff_id: String,
    pub generation: i64,
    pub lease_owner: String,
    pub lease_ttl_ms: i64,
    pub owner_approval_id: Option<String>,
    pub review_payload_sha256: Option<String>,
    pub now_ms: i64,
}

#[derive(Debug, Clone)]
pub struct ClaimedWorkflowModelHandoff {
    pub claim: WorkflowModelHandoffClaimRecord,
    pub bot_id: String,
    pub workflow_id: String,
    pub step_name: String,
    pub output_key: Option<String>,
    pub goal_json: String,
    pub state_json: String,
    pub taint: i64,
    pub authority_ceiling: i64,
}

#[derive(Debug, Clone)]
pub struct FinishWorkflowModelHandoffInput {
    pub claim_id: String,
    pub workflow_run_id: String,
    pub handoff_id: String,
    pub generation: i64,
    pub kind: ModelHandoffKind,
    pub lease_owner: String,
    pub verdict: Option<ModelHandoffReviewVerdict>,
    pub summary: String,
    pub findings: Vec<Value>,
    pub output: Value,
    pub allow_delegate_af_handoff: bool,
    pub now_ms: i64,
}

#[derive(Debug, Clone)]
pub enum FinishWorkflowModelHandoffOutcome {
    Advanced {
        claim: WorkflowModelHandoffClaimRecord,
        workflow_run: Value,
    },
    Succeeded {
        claim: WorkflowModelHandoffClaimRecord,
        workflow_run: Value,
    },
    NeedsYou {
        claim: WorkflowModelHandoffClaimRecord,
        workflow_run: Value,
    },
}

#[derive(Debug, Clone)]
pub struct FailWorkflowModelHandoffInput {
    pub claim_id: String,
    pub lease_owner: String,
    pub error_code: String,
    pub uncertain_dispatch: bool,
    pub is_recovery: bool,
    pub now_ms: i64,
}

pub trait BotWorkflowModelHandoffStore {
    fn claim_workflow_model_handoff(
        &self,
        input: &ClaimWorkflowModelHandoffInput,
    ) -> Result<ClaimedWorkflowModelHandoff, DbError>;

    fn finish_workflow_model_handoff(
        &self,
        input: &FinishWorkflowModelHandoffInput,
    ) -> Result<FinishWorkflowModelHandoffOutcome, DbError>;

    fn fail_workflow_model_handoff(
        &self,
        input: &FailWorkflowModelHandoffInput,
    ) -> Result<WorkflowModelHandoffClaimRecord, DbError>;

    fn list_recoverable_workflow_model_handoffs(
        &self,
        stale_before_ms: Option<i64>,
        limit: usize,
    ) -> Result<Vec<WorkflowModelHandoffClaimRecord>, DbError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowTriggerKind {
    Manual,
    Schedule,
    Event,
    Watch,
}

impl WorkflowTriggerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Schedule => "schedule",
            Self::Event => "event",
            Self::Watch => "watch",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTriggerFiringRecord {
    pub workflow_id: String,
    pub workflow_version: i64,
    pub trigger_kind: String,
    pub dedup_key: String,
    pub bot_id: String,
    pub origin_workflow_run_id: Option<String>,
    pub claimed_workflow_run_id: Option<String>,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct ClaimWorkflowTriggerInput {
    pub workflow_id: String,
    pub workflow_version: i64,
    pub trigger_kind: WorkflowTriggerKind,
    pub dedup_key: String,
    pub bot_id: String,
    pub origin_workflow_run_id: Option<String>,
    pub claimed_workflow_run_id: Option<String>,
    pub now_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowTriggerClaimOutcome {
    Claimed(WorkflowTriggerFiringRecord),
    Duplicate(WorkflowTriggerFiringRecord),
    SelfTriggerRejected { origin_workflow_run_id: String },
}

pub trait BotWorkflowTriggerDedupStore {
    fn try_claim_workflow_trigger_firing(
        &self,
        input: &ClaimWorkflowTriggerInput,
    ) -> Result<WorkflowTriggerClaimOutcome, DbError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineWakeCursorRecord {
    pub bot_id: String,
    pub routine_id: String,
    pub schedule_version: i64,
    pub evaluated_through_ms: i64,
    pub last_claimed_slot_ms: Option<i64>,
    pub pending_slot_ms: Option<i64>,
    pub claimed_run_id: Option<String>,
    pub status: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct ClaimRoutineWakeSlotInput {
    pub bot_id: String,
    pub routine_id: String,
    pub schedule_version: i64,
    pub enabled: bool,
    pub now_ms: i64,
    pub candidate_slot_ms: Option<i64>,
    pub quiet_hours: bool,
    pub dark_wake: bool,
    pub proposed_run_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutineWakeClaimOutcome {
    Claimed {
        slot_ms: i64,
        run_id: String,
        cursor: RoutineWakeCursorRecord,
    },
    NoDueSlot {
        cursor: RoutineWakeCursorRecord,
    },
    DeferredQuietHours {
        pending_slot_ms: i64,
        cursor: RoutineWakeCursorRecord,
    },
    DeferredDarkWake {
        cursor: RoutineWakeCursorRecord,
    },
    ScheduleReset {
        cursor: RoutineWakeCursorRecord,
    },
    DisabledReset {
        cursor: RoutineWakeCursorRecord,
    },
}

pub trait RoutineWakeCursorStore {
    fn load_or_init_routine_wake_cursor(
        &self,
        bot_id: &str,
        routine_id: &str,
        schedule_version: i64,
        enabled: bool,
        now_ms: i64,
    ) -> Result<RoutineWakeCursorRecord, DbError>;

    fn claim_routine_wake_slot(
        &self,
        input: &ClaimRoutineWakeSlotInput,
    ) -> Result<RoutineWakeClaimOutcome, DbError>;

    fn advance_routine_cursor_evaluated_through(
        &self,
        bot_id: &str,
        routine_id: &str,
        schedule_version: i64,
        evaluated_through_ms: i64,
    ) -> Result<(), DbError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookBotWakeJobRecord {
    pub delivery_key: String,
    pub connector_id: String,
    pub bot_id: String,
    pub payload_json: String,
    pub taint_level: i64,
    pub authority_ceiling: i64,
    pub status: String,
    pub lease_owner: Option<String>,
    pub error_code: Option<String>,
    pub created_at: i64,
    pub claimed_at: Option<i64>,
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct WebhookDeliveryWakeInput<'a> {
    pub delivery: RecordSignedWebhookDeliveryInput<'a>,
    pub bot_id: &'a str,
    pub payload_json: &'a str,
    pub taint_level: i64,
    pub authority_ceiling: i64,
    pub now_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookBotWakeEnqueueOutcome {
    Enqueued(WebhookBotWakeJobRecord),
    Duplicate { delivery_key: String },
}

#[derive(Debug, Clone)]
pub struct ClaimPendingWebhookBotWakesInput {
    pub lease_owner: String,
    pub limit: usize,
    pub now_ms: i64,
}

#[derive(Debug, Clone)]
pub struct CompleteWebhookBotWakeInput {
    pub delivery_key: String,
    pub lease_owner: String,
    pub now_ms: i64,
}

#[derive(Debug, Clone)]
pub struct FailWebhookBotWakeInput {
    pub delivery_key: String,
    pub lease_owner: String,
    pub error_code: String,
    pub is_recovery: bool,
    pub stale_before_ms: Option<i64>,
    pub now_ms: i64,
}

pub trait WebhookBotWakeStore {
    fn record_signed_webhook_delivery_and_enqueue_wake(
        &self,
        input: WebhookDeliveryWakeInput<'_>,
    ) -> Result<WebhookBotWakeEnqueueOutcome, DbError>;

    fn claim_pending_webhook_bot_wakes(
        &self,
        input: &ClaimPendingWebhookBotWakesInput,
    ) -> Result<Vec<WebhookBotWakeJobRecord>, DbError>;

    fn complete_webhook_bot_wake(
        &self,
        input: &CompleteWebhookBotWakeInput,
    ) -> Result<WebhookBotWakeJobRecord, DbError>;

    fn fail_webhook_bot_wake(
        &self,
        input: &FailWebhookBotWakeInput,
    ) -> Result<WebhookBotWakeJobRecord, DbError>;

    fn list_recoverable_webhook_bot_wakes(
        &self,
        stale_before_ms: i64,
        limit: usize,
    ) -> Result<Vec<WebhookBotWakeJobRecord>, DbError>;
}

fn invalid_arg(code: &'static str, message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: message.into(),
    }
}

fn require_non_empty<'a>(
    raw: &'a str,
    code: &'static str,
    label: &str,
) -> Result<&'a str, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(invalid_arg(code, format!("{label} must be non-empty")));
    }
    Ok(trimmed)
}

fn require_active_bot_and_epoch(tx: &Connection, bot_id: &str) -> Result<i64, DbError> {
    let bot = get_bot_on_conn(tx, bot_id)?;
    let bot_state = jstr(&bot, "state");
    if bot_state == "estopped" {
        return Err(DbError::Forbidden {
            code: "estop_active",
            message: "Bot is estopped".into(),
        });
    }
    if bot_state == "archived" {
        return Err(DbError::Conflict {
            code: "bot_archived",
            message: format!("Bot {bot_id} is archived"),
        });
    }
    if bot_state.eq_ignore_ascii_case("paused") {
        return Err(DbError::Conflict {
            code: "scope_paused",
            message: format!("Bot {bot_id} is paused"),
        });
    }
    Ok(bot["policyEpoch"].as_i64().unwrap_or(1).max(1))
}

fn row_to_model_handoff_claim(r: &Row<'_>) -> rusqlite::Result<WorkflowModelHandoffClaimRecord> {
    let kind_raw: String = r.get(5)?;
    let kind = match kind_raw.as_str() {
        "ai" => ModelHandoffKind::Ai,
        "review" => ModelHandoffKind::Review,
        _ => {
            return Err(rusqlite::Error::InvalidColumnType(
                5,
                "kind".to_string(),
                rusqlite::types::Type::Text,
            ));
        }
    };
    Ok(WorkflowModelHandoffClaimRecord {
        claim_id: r.get(0)?,
        workflow_run_id: r.get(1)?,
        step_index: r.get(2)?,
        generation: r.get(3)?,
        handoff_id: r.get(4)?,
        kind,
        definition_sha256: r.get(6)?,
        state_sha256_at_claim: r.get(7)?,
        policy_epoch: r.get(8)?,
        owner_approval_id: r.get(9)?,
        lease_owner: r.get(10)?,
        lease_expires_at: r.get(11)?,
        status: r.get(12)?,
        verdict: r.get(13)?,
        result_json: r.get(14)?,
        error_code: r.get(15)?,
        claimed_at: r.get(16)?,
        completed_at: r.get(17)?,
        updated_at: r.get(18)?,
    })
}

fn load_model_handoff_claim_on_conn(
    conn: &Connection,
    claim_id: &str,
) -> Result<WorkflowModelHandoffClaimRecord, DbError> {
    conn.query_row(
        &format!(
            "SELECT {MODEL_HANDOFF_CLAIM_COLS} FROM workflow_model_handoff_claims WHERE claim_id=?1 LIMIT 1"
        ),
        [claim_id],
        row_to_model_handoff_claim,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "workflow_model_handoff_claim_not_found",
        message: format!("Model handoff claim {claim_id} not found"),
    })
}

type ReviewOwnerApprovalRow = (String, String, String, String, String, String, i64, i64);

fn consume_review_owner_approval_on_tx(
    tx: &Connection,
    bot_id: &str,
    workflow_run_id: &str,
    handoff_id: &str,
    input: &ClaimWorkflowModelHandoffInput,
    bot_epoch: i64,
) -> Result<String, DbError> {
    let now_ms = input.now_ms;
    let raw = input
        .owner_approval_id
        .as_deref()
        .ok_or_else(|| DbError::Forbidden {
            code: "review_owner_approval_required",
            message: "Review handoff requires an approved owner approval_id".into(),
        })?;
    let aid = require_non_empty(raw, "review_owner_approval_required", "owner_approval_id")?;
    let row: Option<ReviewOwnerApprovalRow> = tx
        .query_row(
            "SELECT bot_id, run_id, action_id, action_class, payload_sha256, status, policy_epoch, expires_at \
             FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
            [aid],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .optional()?;
    let Some((a_bot, a_run, a_action, a_class, a_sha, a_status, a_epoch, a_expires)) = row else {
        return Err(DbError::Forbidden {
            code: "review_owner_approval_invalid",
            message: format!("Owner approval {aid} not found"),
        });
    };
    if a_bot != bot_id || a_run != workflow_run_id || a_action != handoff_id {
        return Err(DbError::Forbidden {
            code: "review_owner_approval_mismatch",
            message: format!("Owner approval {aid} does not match review handoff {handoff_id}"),
        });
    }
    if !matches!(a_class.as_str(), "deliverable_signoff" | "resume_run") {
        return Err(DbError::Forbidden {
            code: "review_owner_approval_action_mismatch",
            message: format!("Owner approval {aid} action_class '{a_class}' is invalid for review"),
        });
    }
    if let Some(exp_sha) = input.review_payload_sha256.as_deref() {
        if !ct_eq_hex_64(&a_sha, exp_sha) {
            return Err(DbError::Forbidden {
                code: "review_owner_approval_payload_mismatch",
                message: format!("Owner approval {aid} payload_sha256 mismatch"),
            });
        }
    } else if a_sha.len() != 64
        || !a_sha
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(DbError::Forbidden {
            code: "review_owner_approval_payload_mismatch",
            message: format!("Owner approval {aid} has invalid payload_sha256"),
        });
    }
    if a_status != "approved" {
        return Err(DbError::Conflict {
            code: "review_owner_approval_not_approved",
            message: format!("Owner approval {aid} is {a_status}"),
        });
    }
    if a_epoch != bot_epoch {
        return Err(DbError::Conflict {
            code: "stale_policy_epoch",
            message: format!("Owner approval {aid} epoch {a_epoch} does not match {bot_epoch}"),
        });
    }
    if a_expires <= now_ms {
        return Err(DbError::Conflict {
            code: "review_owner_approval_expired",
            message: format!("Owner approval {aid} expired"),
        });
    }
    let changed = tx.execute(
        "UPDATE bot_approvals SET status='consumed', consumed_at=?2 \
         WHERE approval_id=?1 AND status='approved' AND expires_at>?2",
        params![aid, now_ms],
    )?;
    if changed != 1 {
        return Err(DbError::Conflict {
            code: "review_owner_approval_not_approved",
            message: format!("Owner approval {aid} could not be consumed"),
        });
    }
    Ok(aid.to_string())
}

fn load_workflow_run_json_on_conn(conn: &Connection, run_id: &str) -> Result<Value, DbError> {
    conn.query_row(
        "SELECT workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,\
         status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,\
         taint,authority_ceiling,policy_epoch,created_at,updated_at \
         FROM workflow_runs WHERE workflow_run_id=?1 LIMIT 1",
        [run_id],
        row_to_workflow_run_json,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "workflow_run_not_found",
        message: format!("Run {run_id} not found"),
    })
}

fn row_to_trigger_firing(r: &Row<'_>) -> rusqlite::Result<WorkflowTriggerFiringRecord> {
    Ok(WorkflowTriggerFiringRecord {
        workflow_id: r.get(0)?,
        workflow_version: r.get(1)?,
        trigger_kind: r.get(2)?,
        dedup_key: r.get(3)?,
        bot_id: r.get(4)?,
        origin_workflow_run_id: r.get(5)?,
        claimed_workflow_run_id: r.get(6)?,
        status: r.get(7)?,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
    })
}

fn load_trigger_firing_on_conn(
    conn: &Connection,
    workflow_id: &str,
    workflow_version: i64,
    trigger_kind: &str,
    dedup_key: &str,
) -> Result<WorkflowTriggerFiringRecord, DbError> {
    conn.query_row(
        &format!(
            "SELECT {TRIGGER_FIRING_COLS} FROM workflow_trigger_firings \
             WHERE workflow_id=?1 AND workflow_version=?2 AND trigger_kind=?3 AND dedup_key=?4 LIMIT 1"
        ),
        params![workflow_id, workflow_version, trigger_kind, dedup_key],
        row_to_trigger_firing,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "workflow_trigger_firing_not_found",
        message: format!("Trigger firing not found for {workflow_id} v{workflow_version}"),
    })
}

fn row_to_routine_wake_cursor(r: &Row<'_>) -> rusqlite::Result<RoutineWakeCursorRecord> {
    Ok(RoutineWakeCursorRecord {
        bot_id: r.get(0)?,
        routine_id: r.get(1)?,
        schedule_version: r.get(2)?,
        evaluated_through_ms: r.get(3)?,
        last_claimed_slot_ms: r.get(4)?,
        pending_slot_ms: r.get(5)?,
        claimed_run_id: r.get(6)?,
        status: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

fn load_routine_wake_cursor_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_id: &str,
) -> Result<Option<RoutineWakeCursorRecord>, DbError> {
    conn.query_row(
        &format!(
            "SELECT {ROUTINE_WAKE_CURSOR_COLS} FROM routine_wake_cursors \
             WHERE bot_id=?1 AND routine_id=?2 LIMIT 1"
        ),
        params![bot_id, routine_id],
        row_to_routine_wake_cursor,
    )
    .optional()
    .map_err(DbError::from)
}

fn row_to_webhook_wake_job(r: &Row<'_>) -> rusqlite::Result<WebhookBotWakeJobRecord> {
    Ok(WebhookBotWakeJobRecord {
        delivery_key: r.get(0)?,
        connector_id: r.get(1)?,
        bot_id: r.get(2)?,
        payload_json: r.get(3)?,
        taint_level: r.get(4)?,
        authority_ceiling: r.get(5)?,
        status: r.get(6)?,
        lease_owner: r.get(7)?,
        error_code: r.get(8)?,
        created_at: r.get(9)?,
        claimed_at: r.get(10)?,
        completed_at: r.get(11)?,
    })
}

fn load_webhook_wake_job_on_conn(
    conn: &Connection,
    delivery_key: &str,
) -> Result<WebhookBotWakeJobRecord, DbError> {
    conn.query_row(
        &format!(
            "SELECT {WEBHOOK_WAKE_JOB_COLS} FROM webhook_bot_wake_jobs WHERE delivery_key=?1 LIMIT 1"
        ),
        [delivery_key],
        row_to_webhook_wake_job,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "webhook_bot_wake_not_found",
        message: format!("Webhook bot wake job {delivery_key} not found"),
    })
}

impl BotWorkflowModelHandoffStore for DeskDb {
    fn claim_workflow_model_handoff(
        &self,
        input: &ClaimWorkflowModelHandoffInput,
    ) -> Result<ClaimedWorkflowModelHandoff, DbError> {
        let wf_run_id = require_non_empty(
            &input.workflow_run_id,
            "invalid_workflow_handoff",
            "workflow_run_id",
        )?;
        let handoff_id =
            require_non_empty(&input.handoff_id, "invalid_workflow_handoff", "handoff_id")?;
        let lease_owner = require_non_empty(
            &input.lease_owner,
            "invalid_workflow_handoff",
            "lease_owner",
        )?;
        if input.generation < 1 {
            return Err(invalid_arg(
                "invalid_workflow_handoff",
                "generation must be >= 1",
            ));
        }
        if !(MIN_CLAIM_LEASE_TTL_MS..=MAX_CLAIM_LEASE_TTL_MS).contains(&input.lease_ttl_ms) {
            return Err(invalid_arg(
                "invalid_workflow_handoff",
                "lease_ttl_ms out of allowed bounds",
            ));
        }
        if input.now_ms < 0 {
            return Err(invalid_arg(
                "invalid_workflow_handoff",
                "now_ms must be >= 0",
            ));
        }
        let raw_lease_expires_at = input
            .now_ms
            .checked_add(input.lease_ttl_ms)
            .ok_or_else(|| invalid_arg("invalid_workflow_handoff", "lease_expires_at overflow"))?;

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                check_estop(tx)?;
                let row: Option<(String, i64, i64, String, String, i64)> = tx
                    .query_row(
                        "SELECT state,step_index,generation,kind,goal_json,deadline_at \
                         FROM workflow_handoffs WHERE handoff_id=?1 AND workflow_run_id=?2 LIMIT 1",
                        params![handoff_id, wf_run_id],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((h_state, s_idx, gen_n, kind_raw, goal_json, deadline_at)) = row else {
                    return Err(DbError::NotFound {
                        code: "handoff_not_found",
                        message: format!("Handoff {handoff_id} not found"),
                    });
                };
                let kind = ModelHandoffKind::parse(&kind_raw)?;
                let (run, rs) = RunState::load(tx, wf_run_id)?;
                let run_status = jstr(&run, "status");
                if matches!(run_status, "SUCCEEDED" | "FAILED" | "CANCELLED") {
                    return Err(DbError::Conflict {
                        code: "workflow_run_terminal",
                        message: format!("Run {wf_run_id} terminal"),
                    });
                }
                if run_status != "WAITING_HANDOFF" {
                    return Err(DbError::Conflict {
                        code: "workflow_run_not_waiting_handoff",
                        message: format!("Run {wf_run_id} is {run_status}"),
                    });
                }
                match h_state.as_str() {
                    "queued" | "dispatched" => {}
                    "superseded" => {
                        return Err(DbError::Conflict {
                            code: "handoff_stale_generation",
                            message: format!("Handoff {handoff_id} is superseded"),
                        });
                    }
                    "expired" => {
                        return Err(DbError::Conflict {
                            code: "handoff_expired",
                            message: format!("Handoff {handoff_id} is expired"),
                        });
                    }
                    _ => {
                        return Err(DbError::Conflict {
                            code: "handoff_already_completed",
                            message: format!("Handoff {handoff_id} is {h_state}"),
                        });
                    }
                }
                if deadline_at <= input.now_ms {
                    return Err(DbError::Conflict {
                        code: "handoff_expired",
                        message: format!("Handoff {handoff_id} expired"),
                    });
                }
                let lease_expires_at = raw_lease_expires_at.min(deadline_at);
                if usize::try_from(s_idx).ok() != Some(rs.cur) {
                    return Err(DbError::Conflict {
                        code: "handoff_stale_step",
                        message: format!("Handoff {handoff_id} step mismatch"),
                    });
                }
                let latest_gen = latest_handoff_generation_on_conn(tx, wf_run_id, s_idx)?;
                if gen_n < latest_gen || input.generation != gen_n {
                    return Err(DbError::Conflict {
                        code: "handoff_stale_generation",
                        message: format!("Handoff {handoff_id} generation mismatch"),
                    });
                }
                let bot_epoch = require_active_bot_and_epoch(tx, &rs.bot_id)?;
                let current_epoch = effective_policy_epoch(tx, bot_epoch)?;
                if current_epoch != rs.policy_epoch {
                    return Err(DbError::Conflict {
                        code: "stale_policy_epoch",
                        message: format!("Run {wf_run_id} policy epoch mismatch"),
                    });
                }
                let steps = load_pinned_workflow_steps_on_conn(tx, &run, &rs)?;
                validate_handoff_matches_step(&steps, rs.cur, kind.as_str(), &goal_json)?;
                let owner_approval_id = if kind == ModelHandoffKind::Review {
                    Some(consume_review_owner_approval_on_tx(
                        tx,
                        &rs.bot_id,
                        wf_run_id,
                        handoff_id,
                        input,
                        bot_epoch,
                    )?)
                } else {
                    input
                        .owner_approval_id
                        .as_deref()
                        .map(|s| require_non_empty(s, "invalid_workflow_handoff", "owner_approval_id"))
                        .transpose()?
                        .map(ToString::to_string)
                };
                let claim_id = format!("mhclm_{}", new_uuid());
                let def_sha = jstr(&run, "definitionSha256").to_string();
                let state_sha = jstr(&run, "stateSha256").to_string();
                let state_json = jstr(&run, "stateJson").to_string();
                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO workflow_model_handoff_claims \
                     (claim_id,workflow_run_id,step_index,generation,handoff_id,kind,\
                      definition_sha256,state_sha256_at_claim,policy_epoch,owner_approval_id,\
                      lease_owner,lease_expires_at,status,verdict,result_json,error_code,\
                      claimed_at,completed_at,updated_at) \
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,'claimed',NULL,NULL,NULL,?13,NULL,?13)",
                    params![
                        claim_id,
                        wf_run_id,
                        s_idx,
                        gen_n,
                        handoff_id,
                        kind.as_str(),
                        def_sha,
                        state_sha,
                        rs.policy_epoch,
                        owner_approval_id,
                        lease_owner,
                        lease_expires_at,
                        input.now_ms,
                    ],
                )?;
                if inserted != 1 {
                    return Err(DbError::Conflict {
                        code: "workflow_model_handoff_already_claimed",
                        message: format!(
                            "Model handoff {wf_run_id}:{s_idx}:{gen_n} is already claimed"
                        ),
                    });
                }
                let claim = load_model_handoff_claim_on_conn(tx, &claim_id)?;
                let step = &steps[rs.cur];
                let step_name = jstr(step, "stepName").to_string();
                let output_key = step
                    .get("outputKey")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                append_event_on_conn(
                    tx,
                    None,
                    "workflow.model_handoff.claimed",
                    &json!({
                        "claimId": claim.claim_id,
                        "workflowRunId": claim.workflow_run_id,
                        "handoffId": claim.handoff_id,
                        "stepIndex": claim.step_index,
                        "generation": claim.generation,
                        "kind": claim.kind.as_str(),
                    }),
                )?;
                Ok(ClaimedWorkflowModelHandoff {
                    claim,
                    bot_id: rs.bot_id,
                    workflow_id: rs.wf_id,
                    step_name,
                    output_key,
                    goal_json,
                    state_json,
                    taint: rs.taint,
                    authority_ceiling: rs.ceil,
                })
            })
        })
    }

    fn finish_workflow_model_handoff(
        &self,
        input: &FinishWorkflowModelHandoffInput,
    ) -> Result<FinishWorkflowModelHandoffOutcome, DbError> {
        let claim_id = require_non_empty(&input.claim_id, "invalid_workflow_handoff", "claim_id")?;
        let wf_run_id = require_non_empty(
            &input.workflow_run_id,
            "invalid_workflow_handoff",
            "workflow_run_id",
        )?;
        let handoff_id =
            require_non_empty(&input.handoff_id, "invalid_workflow_handoff", "handoff_id")?;
        let lease_owner = require_non_empty(
            &input.lease_owner,
            "invalid_workflow_handoff",
            "lease_owner",
        )?;
        let summary = require_non_empty(&input.summary, "invalid_workflow_handoff", "summary")?;
        if input.generation < 1 || input.now_ms < 0 {
            return Err(invalid_arg(
                "invalid_workflow_handoff",
                "generation must be >= 1 and now_ms must be >= 0",
            ));
        }
        match (input.kind, input.verdict) {
            (ModelHandoffKind::Ai, None) => {}
            (ModelHandoffKind::Review, Some(_)) => {}
            _ => {
                return Err(invalid_arg(
                    "invalid_workflow_handoff",
                    "ai requires no verdict; review requires an explicit verdict",
                ));
            }
        }
        if summary.len() > MAX_SUMMARY_BYTES {
            return Err(invalid_arg(
                "invalid_workflow_handoff",
                "summary exceeds maximum allowed bytes",
            ));
        }
        let files = self.file_step_scope();
        let (capped_findings, _, _) =
            cap_value(Value::Array(input.findings.clone()), MAX_FINDINGS_BYTES);
        let (mut capped_output, _, _) = cap_value(input.output.clone(), MAX_HANDED_INPUT_BYTES);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                check_estop(tx)?;
                let claim = load_model_handoff_claim_on_conn(tx, claim_id)?;
                if claim.status != "claimed" {
                    return Err(DbError::Conflict {
                        code: "workflow_model_handoff_not_claimed",
                        message: format!("Claim {claim_id} is {}", claim.status),
                    });
                }
                if claim.lease_owner != lease_owner {
                    return Err(DbError::Forbidden {
                        code: "workflow_model_handoff_lease_mismatch",
                        message: format!("Claim {claim_id} belongs to another lease owner"),
                    });
                }
                if claim.workflow_run_id != wf_run_id
                    || claim.handoff_id != handoff_id
                    || claim.generation != input.generation
                    || claim.kind != input.kind
                {
                    return Err(DbError::Conflict {
                        code: "workflow_model_handoff_binding_mismatch",
                        message: format!("Claim {claim_id} binding does not match input"),
                    });
                }
                if claim.lease_expires_at <= input.now_ms {
                    return Err(DbError::Conflict {
                        code: "workflow_model_handoff_lease_expired",
                        message: format!("Claim {claim_id} lease expired"),
                    });
                }
                let (run, mut rs) = RunState::load(tx, &claim.workflow_run_id)?;
                if jstr(&run, "status") != "WAITING_HANDOFF" {
                    return Err(DbError::Conflict {
                        code: "workflow_run_not_waiting_handoff",
                        message: format!("Run {} is not WAITING_HANDOFF", claim.workflow_run_id),
                    });
                }
                if rs.cur as i64 != claim.step_index
                    || rs.policy_epoch != claim.policy_epoch
                    || jstr(&run, "stateSha256") != claim.state_sha256_at_claim
                    || jstr(&run, "definitionSha256") != claim.definition_sha256
                {
                    return Err(DbError::Conflict {
                        code: "handoff_stale_step",
                        message: format!("Run {} drifted since claim", claim.workflow_run_id),
                    });
                }
                let bot_epoch = require_active_bot_and_epoch(tx, &rs.bot_id)?;
                let current_epoch = effective_policy_epoch(tx, bot_epoch)?;
                if current_epoch != rs.policy_epoch {
                    return Err(DbError::Conflict {
                        code: "stale_policy_epoch",
                        message: format!("Run {} policy epoch mismatch", claim.workflow_run_id),
                    });
                }
                let h_row: Option<(String, String, i64)> = tx
                    .query_row(
                        "SELECT state, goal_json, deadline_at FROM workflow_handoffs \
                         WHERE handoff_id=?1 AND workflow_run_id=?2 AND step_index=?3 AND generation=?4 LIMIT 1",
                        params![
                            claim.handoff_id,
                            claim.workflow_run_id,
                            claim.step_index,
                            claim.generation
                        ],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((h_state, goal_json, deadline_at)) = h_row else {
                    return Err(DbError::NotFound {
                        code: "handoff_not_found",
                        message: format!("Handoff {} not found", claim.handoff_id),
                    });
                };
                if !matches!(h_state.as_str(), "queued" | "dispatched") {
                    return Err(DbError::Conflict {
                        code: "handoff_already_completed",
                        message: format!("Handoff {} is {h_state}", claim.handoff_id),
                    });
                }
                if deadline_at <= input.now_ms {
                    return Err(DbError::Conflict {
                        code: "handoff_expired",
                        message: format!("Handoff {} expired", claim.handoff_id),
                    });
                }
                let latest_gen = latest_handoff_generation_on_conn(
                    tx,
                    &claim.workflow_run_id,
                    claim.step_index,
                )?;
                if claim.generation != latest_gen {
                    return Err(DbError::Conflict {
                        code: "handoff_stale_generation",
                        message: format!("Handoff {} is stale", claim.handoff_id),
                    });
                }
                let steps = load_pinned_workflow_steps_on_conn(tx, &run, &rs)?;
                validate_handoff_matches_step(&steps, rs.cur, claim.kind.as_str(), &goal_json)?;

                let completed_at = input.now_ms.max(claim.claimed_at);
                let verdict_str = input.verdict.map(ModelHandoffReviewVerdict::as_str);
                let mut envelope = json!({
                    "schema": 1,
                    "kind": claim.kind.as_str(),
                    "generation": claim.generation,
                    "workflowRunId": claim.workflow_run_id,
                    "handoffId": claim.handoff_id,
                    "verdict": verdict_str,
                    "summary": summary,
                    "findings": capped_findings,
                    "output": capped_output,
                });
                let mut envelope_json = serde_json::to_string(&envelope)?;
                if envelope_json.len() > MAX_HANDED_INPUT_BYTES {
                    let overhead = envelope_json
                        .len()
                        .saturating_sub(serde_json::to_string(&envelope["output"])?.len());
                    let budget = MAX_HANDED_INPUT_BYTES.saturating_sub(overhead).max(64);
                    let (shrunk, _, _) = cap_value(capped_output, budget);
                    capped_output = shrunk;
                    envelope["output"] = capped_output;
                    envelope_json = serde_json::to_string(&envelope)?;
                }
                let consumed = tx.execute(
                    "UPDATE workflow_handoffs \
                     SET state='consumed', result_json=?3, updated_at=?4 \
                     WHERE handoff_id=?1 AND workflow_run_id=?2 AND step_index=?5 \
                       AND generation=?6 AND deadline_at>?4 AND state IN ('queued','dispatched')",
                    params![
                        claim.handoff_id,
                        claim.workflow_run_id,
                        envelope_json,
                        completed_at,
                        claim.step_index,
                        claim.generation
                    ],
                )?;
                if consumed != 1 {
                    return Err(DbError::Conflict {
                        code: "handoff_already_completed",
                        message: format!("Handoff {} already consumed", claim.handoff_id),
                    });
                }

                let step = &steps[rs.cur];
                let step_name = jstr(step, "stepName");
                let output_key = step
                    .get("outputKey")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                rs.state
                    .insert("lastHandoffOutput".to_string(), envelope.clone());
                if let Some(ok) = output_key {
                    rs.state.insert(ok.to_string(), envelope.clone());
                }
                let step_out = json!({
                    "stepName": step_name,
                    "outputKey": output_key,
                    "result": envelope,
                });

                if matches!(
                    input.verdict,
                    Some(ModelHandoffReviewVerdict::ChangesRequested | ModelHandoffReviewVerdict::Blocked)
                ) {
                    let updated = tx.execute(
                        "UPDATE workflow_model_handoff_claims \
                         SET status='needs_you', verdict=?2, result_json=?3, completed_at=?4, updated_at=?4 \
                         WHERE claim_id=?1 AND status='claimed' AND lease_owner=?5",
                        params![claim_id, verdict_str, envelope_json, completed_at, lease_owner],
                    )?;
                    if updated != 1 {
                        return Err(DbError::Conflict {
                            code: "workflow_model_handoff_not_claimed",
                            message: format!("Claim {claim_id} could not transition to needs_you"),
                        });
                    }
                    rs.rec(
                        tx,
                        rs.cur,
                        claim.kind.as_str(),
                        "rejected",
                        &step_out,
                        (1, claim.claimed_at, completed_at),
                    )?;
                    rs.save(tx, "NEEDS_YOU", rs.comp, rs.cur, completed_at)?;
                    append_event_on_conn(
                        tx,
                        None,
                        "workflow.model_handoff.needs_you",
                        &json!({
                            "claimId": claim.claim_id,
                            "workflowRunId": claim.workflow_run_id,
                            "stepIndex": claim.step_index,
                            "generation": claim.generation,
                            "kind": claim.kind.as_str(),
                            "verdict": verdict_str,
                        }),
                    )?;
                    let updated_claim = load_model_handoff_claim_on_conn(tx, claim_id)?;
                    let wf_run = load_workflow_run_json_on_conn(tx, &claim.workflow_run_id)?;
                    return Ok(FinishWorkflowModelHandoffOutcome::NeedsYou {
                        claim: updated_claim,
                        workflow_run: wf_run,
                    });
                }

                let updated = tx.execute(
                    "UPDATE workflow_model_handoff_claims \
                     SET status='succeeded', verdict=?2, result_json=?3, completed_at=?4, updated_at=?4 \
                     WHERE claim_id=?1 AND status='claimed' AND lease_owner=?5",
                    params![claim_id, verdict_str, envelope_json, completed_at, lease_owner],
                )?;
                if updated != 1 {
                    return Err(DbError::Conflict {
                        code: "workflow_model_handoff_not_claimed",
                        message: format!("Claim {claim_id} could not transition to succeeded"),
                    });
                }
                rs.rec(
                    tx,
                    rs.cur,
                    claim.kind.as_str(),
                    "succeeded",
                    &step_out,
                    (1, claim.claimed_at, completed_at),
                )?;
                let next_cur = rs.cur + 1;
                let next_comp = (rs.comp + 1).min(steps.len());
                let done = next_cur >= steps.len() && next_comp == steps.len();
                rs.save(
                    tx,
                    if done { "SUCCEEDED" } else { "RUNNING" },
                    next_comp,
                    next_cur,
                    completed_at,
                )?;
                if !done {
                    execute_steps(
                        tx,
                        files.as_ref(),
                        &claim.workflow_run_id,
                        &steps,
                        completed_at,
                        input.allow_delegate_af_handoff,
                    )?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    "workflow.model_handoff.succeeded",
                    &json!({
                        "claimId": claim.claim_id,
                        "workflowRunId": claim.workflow_run_id,
                        "stepIndex": claim.step_index,
                        "generation": claim.generation,
                        "kind": claim.kind.as_str(),
                        "verdict": verdict_str,
                    }),
                )?;
                let updated_claim = load_model_handoff_claim_on_conn(tx, claim_id)?;
                let wf_run = load_workflow_run_json_on_conn(tx, &claim.workflow_run_id)?;
                if done || jstr(&wf_run, "status") == "SUCCEEDED" {
                    Ok(FinishWorkflowModelHandoffOutcome::Succeeded {
                        claim: updated_claim,
                        workflow_run: wf_run,
                    })
                } else {
                    Ok(FinishWorkflowModelHandoffOutcome::Advanced {
                        claim: updated_claim,
                        workflow_run: wf_run,
                    })
                }
            })
        })
    }

    fn fail_workflow_model_handoff(
        &self,
        input: &FailWorkflowModelHandoffInput,
    ) -> Result<WorkflowModelHandoffClaimRecord, DbError> {
        let claim_id = require_non_empty(&input.claim_id, "invalid_workflow_handoff", "claim_id")?;
        let lease_owner = require_non_empty(
            &input.lease_owner,
            "invalid_workflow_handoff",
            "lease_owner",
        )?;
        let error_code =
            require_non_empty(&input.error_code, "invalid_workflow_handoff", "error_code")?;
        if input.now_ms < 0 {
            return Err(invalid_arg(
                "invalid_workflow_handoff",
                "now_ms must be >= 0",
            ));
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let claim = load_model_handoff_claim_on_conn(tx, claim_id)?;
                if claim.status != "claimed" {
                    return Err(DbError::Conflict {
                        code: "workflow_model_handoff_not_claimed",
                        message: format!("Claim {claim_id} is {}", claim.status),
                    });
                }
                let can_recover_expired = input.uncertain_dispatch
                    && input.is_recovery
                    && claim.lease_expires_at <= input.now_ms;
                if claim.lease_owner != lease_owner && !can_recover_expired {
                    return Err(DbError::Forbidden {
                        code: "workflow_model_handoff_lease_mismatch",
                        message: format!("Claim {claim_id} belongs to another lease owner"),
                    });
                }
                let completed_at = input.now_ms.max(claim.claimed_at);
                let (next_claim_status, next_run_status, event_name) = if input.uncertain_dispatch {
                    ("needs_you", "NEEDS_YOU", "workflow.model_handoff.needs_you")
                } else {
                    ("failed", "FAILED", "workflow.model_handoff.failed")
                };
                let updated = tx.execute(
                    "UPDATE workflow_model_handoff_claims \
                     SET status=?2, error_code=?3, completed_at=?4, updated_at=?4 \
                     WHERE claim_id=?1 AND status='claimed'",
                    params![claim_id, next_claim_status, error_code, completed_at],
                )?;
                if updated != 1 {
                    return Err(DbError::Conflict {
                        code: "workflow_model_handoff_not_claimed",
                        message: format!("Claim {claim_id} already finalized"),
                    });
                }
                tx.execute(
                    "UPDATE workflow_handoffs SET state='superseded', updated_at=?2 \
                     WHERE handoff_id=?1 AND state IN ('queued','dispatched')",
                    params![claim.handoff_id, completed_at],
                )?;
                let run_row: Option<(String, i64, i64)> = tx
                    .query_row(
                        "SELECT status, current_step_index, state_seq FROM workflow_runs \
                         WHERE workflow_run_id=?1 LIMIT 1",
                        [&claim.workflow_run_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                if let Some((run_status, cur_idx, state_seq)) = run_row
                    && run_status == "WAITING_HANDOFF"
                    && cur_idx == claim.step_index
                {
                    tx.execute(
                        "UPDATE workflow_runs \
                         SET status=?2, state_seq=state_seq+1, updated_at=?3 \
                         WHERE workflow_run_id=?1 AND status='WAITING_HANDOFF' \
                           AND current_step_index=?4 AND state_seq=?5",
                        params![
                            claim.workflow_run_id,
                            next_run_status,
                            completed_at,
                            cur_idx,
                            state_seq
                        ],
                    )?;
                    let step_status = if input.uncertain_dispatch {
                        "waiting_handoff"
                    } else {
                        "failed"
                    };
                    let out = json!({
                        "claimId": claim.claim_id,
                        "handoffId": claim.handoff_id,
                        "errorCode": error_code,
                        "uncertainDispatch": input.uncertain_dispatch,
                    });
                    let out_str = serde_json::to_string(&out)?;
                    let out_sha = sha256_lower_hex(out_str.as_bytes());
                    let attempt: i64 = tx.query_row(
                        "SELECT COALESCE(MAX(attempt),0)+1 FROM workflow_step_executions \
                         WHERE workflow_run_id=?1 AND step_index=?2",
                        params![claim.workflow_run_id, claim.step_index],
                        |r| r.get(0),
                    )?;
                    tx.execute(
                        "INSERT INTO workflow_step_executions \
                         (workflow_run_id,step_index,attempt,kind,status,input_sha256,\
                          output_sha256,output_json,llm_calls,started_at,ended_at) \
                         VALUES (?1,?2,?3,?4,?5,?6,?6,?7,0,?8,?9)",
                        params![
                            claim.workflow_run_id,
                            claim.step_index,
                            attempt,
                            claim.kind.as_str(),
                            step_status,
                            out_sha,
                            out_str,
                            claim.claimed_at,
                            completed_at
                        ],
                    )?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    event_name,
                    &json!({
                        "claimId": claim.claim_id,
                        "workflowRunId": claim.workflow_run_id,
                        "stepIndex": claim.step_index,
                        "generation": claim.generation,
                        "errorCode": error_code,
                        "uncertainDispatch": input.uncertain_dispatch,
                    }),
                )?;
                load_model_handoff_claim_on_conn(tx, claim_id)
            })
        })
    }

    fn list_recoverable_workflow_model_handoffs(
        &self,
        stale_before_ms: Option<i64>,
        limit: usize,
    ) -> Result<Vec<WorkflowModelHandoffClaimRecord>, DbError> {
        let cap = limit.clamp(1, MAX_WAKE_CLAIM_LIMIT) as i64;
        self.with_conn(|conn| {
            let rows = if let Some(cutoff) = stale_before_ms {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {MODEL_HANDOFF_CLAIM_COLS} FROM workflow_model_handoff_claims \
                     WHERE status='claimed' AND lease_expires_at<=?1 \
                     ORDER BY lease_expires_at ASC, claimed_at ASC LIMIT ?2"
                ))?;
                stmt.query_map(params![cutoff, cap], row_to_model_handoff_claim)?
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {MODEL_HANDOFF_CLAIM_COLS} FROM workflow_model_handoff_claims \
                     WHERE status='claimed' \
                     ORDER BY lease_expires_at ASC, claimed_at ASC LIMIT ?1"
                ))?;
                stmt.query_map([cap], row_to_model_handoff_claim)?
                    .collect::<Result<Vec<_>, _>>()?
            };
            Ok(rows)
        })
    }
}

impl BotWorkflowTriggerDedupStore for DeskDb {
    fn try_claim_workflow_trigger_firing(
        &self,
        input: &ClaimWorkflowTriggerInput,
    ) -> Result<WorkflowTriggerClaimOutcome, DbError> {
        let workflow_id = require_non_empty(
            &input.workflow_id,
            "invalid_workflow_trigger",
            "workflow_id",
        )?;
        let dedup_key =
            require_non_empty(&input.dedup_key, "invalid_workflow_trigger", "dedup_key")?;
        if dedup_key.len() > MAX_DEDUP_KEY_BYTES {
            return Err(invalid_arg(
                "invalid_workflow_trigger",
                "dedup_key exceeds maximum length",
            ));
        }
        let bot_id = require_non_empty(&input.bot_id, "invalid_workflow_trigger", "bot_id")?;
        if input.workflow_version < 1 || input.now_ms < 0 {
            return Err(invalid_arg(
                "invalid_workflow_trigger",
                "workflow_version must be >= 1 and now_ms must be >= 0",
            ));
        }
        let origin_run = input
            .origin_workflow_run_id
            .as_deref()
            .map(|s| require_non_empty(s, "invalid_workflow_trigger", "origin_workflow_run_id"))
            .transpose()?;
        let claimed_run = input
            .claimed_workflow_run_id
            .as_deref()
            .map(|s| require_non_empty(s, "invalid_workflow_trigger", "claimed_workflow_run_id"))
            .transpose()?;
        let kind = input.trigger_kind.as_str();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                check_estop(tx)?;
                let _ = require_active_bot_and_epoch(tx, bot_id)?;
                let mut self_loop = false;
                if let Some(origin_id) = origin_run {
                    if claimed_run == Some(origin_id) {
                        self_loop = true;
                    } else {
                        let mut visited = BTreeSet::new();
                        let mut current = Some(origin_id.to_string());
                        let mut depth = 0usize;
                        while let Some(cur_run_id) = current {
                            if !visited.insert(cur_run_id.clone()) {
                                self_loop = true;
                                break;
                            }
                            let origin_wf_id: Option<String> = tx
                                .query_row(
                                    "SELECT workflow_id FROM workflow_runs WHERE workflow_run_id=?1 LIMIT 1",
                                    [&cur_run_id],
                                    |r| r.get(0),
                                )
                                .optional()?;
                            if origin_wf_id.as_deref() == Some(workflow_id) {
                                self_loop = true;
                                break;
                            }
                            let parent: Option<(Option<String>, String)> = tx
                                .query_row(
                                    "SELECT origin_workflow_run_id, workflow_id \
                                     FROM workflow_trigger_firings \
                                     WHERE claimed_workflow_run_id=?1 LIMIT 1",
                                    [&cur_run_id],
                                    |r| Ok((r.get(0)?, r.get(1)?)),
                                )
                                .optional()?;
                            let Some((next_origin, parent_wf_id)) = parent else {
                                break;
                            };
                            if parent_wf_id == workflow_id {
                                self_loop = true;
                                break;
                            }
                            depth = depth.saturating_add(1);
                            if depth >= MAX_TRIGGER_CHAIN_DEPTH {
                                self_loop = true;
                                break;
                            }
                            current = next_origin;
                        }
                    }
                }
                if self_loop {
                    let origin_id = origin_run.unwrap_or_default();
                    tx.execute(
                        "INSERT OR IGNORE INTO workflow_trigger_firings \
                         (workflow_id,workflow_version,trigger_kind,dedup_key,bot_id,\
                          origin_workflow_run_id,claimed_workflow_run_id,status,created_at,updated_at) \
                         VALUES (?1,?2,?3,?4,?5,?6,NULL,'rejected_loop',?7,?7)",
                        params![
                            workflow_id,
                            input.workflow_version,
                            kind,
                            dedup_key,
                            bot_id,
                            origin_id,
                            input.now_ms
                        ],
                    )?;
                    append_event_on_conn(
                        tx,
                        None,
                        "workflow.trigger.self_loop_rejected",
                        &json!({
                            "workflowId": workflow_id,
                            "workflowVersion": input.workflow_version,
                            "triggerKind": kind,
                            "dedupKey": dedup_key,
                            "originWorkflowRunId": origin_id,
                        }),
                    )?;
                    return Ok(WorkflowTriggerClaimOutcome::SelfTriggerRejected {
                        origin_workflow_run_id: origin_id.to_string(),
                    });
                }

                let init_status = if claimed_run.is_some() {
                    "dispatched"
                } else {
                    "claimed"
                };
                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO workflow_trigger_firings \
                     (workflow_id,workflow_version,trigger_kind,dedup_key,bot_id,\
                      origin_workflow_run_id,claimed_workflow_run_id,status,created_at,updated_at) \
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?9)",
                    params![
                        workflow_id,
                        input.workflow_version,
                        kind,
                        dedup_key,
                        bot_id,
                        origin_run,
                        claimed_run,
                        init_status,
                        input.now_ms
                    ],
                )?;
                let record = load_trigger_firing_on_conn(
                    tx,
                    workflow_id,
                    input.workflow_version,
                    kind,
                    dedup_key,
                )?;
                if inserted == 1 {
                    Ok(WorkflowTriggerClaimOutcome::Claimed(record))
                } else if record.status == "rejected_loop" {
                    Ok(WorkflowTriggerClaimOutcome::SelfTriggerRejected {
                        origin_workflow_run_id: record
                            .origin_workflow_run_id
                            .unwrap_or_default(),
                    })
                } else {
                    Ok(WorkflowTriggerClaimOutcome::Duplicate(record))
                }
            })
        })
    }
}

impl RoutineWakeCursorStore for DeskDb {
    fn load_or_init_routine_wake_cursor(
        &self,
        bot_id: &str,
        routine_id: &str,
        schedule_version: i64,
        enabled: bool,
        now_ms: i64,
    ) -> Result<RoutineWakeCursorRecord, DbError> {
        let bot_id = require_non_empty(bot_id, "invalid_routine_cursor", "bot_id")?;
        let routine_id = require_non_empty(routine_id, "invalid_routine_cursor", "routine_id")?;
        if schedule_version < 1 || now_ms < 0 {
            return Err(invalid_arg(
                "invalid_routine_cursor",
                "schedule_version must be >= 1 and now_ms must be >= 0",
            ));
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let init_status = if enabled { "idle" } else { "disabled" };
                tx.execute(
                    "INSERT OR IGNORE INTO routine_wake_cursors \
                     (bot_id,routine_id,schedule_version,evaluated_through_ms,\
                      last_claimed_slot_ms,pending_slot_ms,claimed_run_id,status,updated_at) \
                     VALUES (?1,?2,?3,?4,NULL,NULL,NULL,?5,?4)",
                    params![bot_id, routine_id, schedule_version, now_ms, init_status],
                )?;
                let existing = load_routine_wake_cursor_on_conn(tx, bot_id, routine_id)?
                    .ok_or_else(|| DbError::NotFound {
                        code: "routine_wake_cursor_not_found",
                        message: format!("Routine cursor {bot_id}:{routine_id} not found"),
                    })?;
                if existing.schedule_version != schedule_version {
                    let reset_eval = now_ms.max(existing.evaluated_through_ms);
                    tx.execute(
                        "UPDATE routine_wake_cursors \
                         SET schedule_version=?3, evaluated_through_ms=?4, \
                             last_claimed_slot_ms=NULL, pending_slot_ms=NULL, \
                             claimed_run_id=NULL, status=?5, updated_at=?4 \
                         WHERE bot_id=?1 AND routine_id=?2",
                        params![
                            bot_id,
                            routine_id,
                            schedule_version,
                            reset_eval,
                            init_status
                        ],
                    )?;
                } else if !enabled && existing.status != "disabled" {
                    let reset_eval = now_ms.max(existing.evaluated_through_ms);
                    tx.execute(
                        "UPDATE routine_wake_cursors \
                         SET evaluated_through_ms=?3, last_claimed_slot_ms=NULL, \
                             pending_slot_ms=NULL, claimed_run_id=NULL, \
                             status='disabled', updated_at=?3 \
                         WHERE bot_id=?1 AND routine_id=?2",
                        params![bot_id, routine_id, reset_eval],
                    )?;
                } else if enabled && existing.status == "disabled" {
                    let reset_eval = now_ms.max(existing.evaluated_through_ms);
                    tx.execute(
                        "UPDATE routine_wake_cursors \
                         SET evaluated_through_ms=?3, last_claimed_slot_ms=NULL, \
                             pending_slot_ms=NULL, claimed_run_id=NULL, \
                             status='idle', updated_at=?3 \
                         WHERE bot_id=?1 AND routine_id=?2",
                        params![bot_id, routine_id, reset_eval],
                    )?;
                }
                load_routine_wake_cursor_on_conn(tx, bot_id, routine_id)?.ok_or_else(|| {
                    DbError::NotFound {
                        code: "routine_wake_cursor_not_found",
                        message: format!("Routine cursor {bot_id}:{routine_id} not found"),
                    }
                })
            })
        })
    }

    fn claim_routine_wake_slot(
        &self,
        input: &ClaimRoutineWakeSlotInput,
    ) -> Result<RoutineWakeClaimOutcome, DbError> {
        let bot_id = require_non_empty(&input.bot_id, "invalid_routine_cursor", "bot_id")?;
        let routine_id =
            require_non_empty(&input.routine_id, "invalid_routine_cursor", "routine_id")?;
        if input.schedule_version < 1 || input.now_ms < 0 {
            return Err(invalid_arg(
                "invalid_routine_cursor",
                "schedule_version must be >= 1 and now_ms must be >= 0",
            ));
        }
        if let Some(slot) = input.candidate_slot_ms
            && (slot < 0 || slot > input.now_ms)
        {
            return Err(invalid_arg(
                "invalid_routine_cursor",
                "candidate_slot_ms must be within [0, now_ms]",
            ));
        }
        let proposed_run_id = input
            .proposed_run_id
            .as_deref()
            .map(|s| require_non_empty(s, "invalid_routine_cursor", "proposed_run_id"))
            .transpose()?;

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = load_routine_wake_cursor_on_conn(tx, bot_id, routine_id)?;
                if !input.enabled {
                    let next_eval = existing
                        .as_ref()
                        .map(|c| input.now_ms.max(c.evaluated_through_ms))
                        .unwrap_or(input.now_ms);
                    tx.execute(
                        "INSERT INTO routine_wake_cursors \
                         (bot_id,routine_id,schedule_version,evaluated_through_ms,\
                          last_claimed_slot_ms,pending_slot_ms,claimed_run_id,status,updated_at) \
                         VALUES (?1,?2,?3,?4,NULL,NULL,NULL,'disabled',?4) \
                         ON CONFLICT(bot_id,routine_id) DO UPDATE SET \
                           schedule_version=excluded.schedule_version, \
                           evaluated_through_ms=excluded.evaluated_through_ms, \
                           last_claimed_slot_ms=NULL, \
                           pending_slot_ms=NULL, \
                           claimed_run_id=NULL, \
                           status='disabled', \
                           updated_at=excluded.updated_at",
                        params![bot_id, routine_id, input.schedule_version, next_eval],
                    )?;
                    let cursor = load_routine_wake_cursor_on_conn(tx, bot_id, routine_id)?
                        .ok_or_else(|| DbError::NotFound {
                            code: "routine_wake_cursor_not_found",
                            message: format!("Routine cursor {bot_id}:{routine_id} not found"),
                        })?;
                    return Ok(RoutineWakeClaimOutcome::DisabledReset { cursor });
                }

                let Some(cursor) = existing else {
                    tx.execute(
                        "INSERT INTO routine_wake_cursors \
                         (bot_id,routine_id,schedule_version,evaluated_through_ms,\
                          last_claimed_slot_ms,pending_slot_ms,claimed_run_id,status,updated_at) \
                         VALUES (?1,?2,?3,?4,NULL,NULL,NULL,'idle',?4)",
                        params![bot_id, routine_id, input.schedule_version, input.now_ms],
                    )?;
                    let created = load_routine_wake_cursor_on_conn(tx, bot_id, routine_id)?
                        .ok_or_else(|| DbError::NotFound {
                            code: "routine_wake_cursor_not_found",
                            message: format!("Routine cursor {bot_id}:{routine_id} not found"),
                        })?;
                    return Ok(RoutineWakeClaimOutcome::NoDueSlot { cursor: created });
                };

                if cursor.schedule_version != input.schedule_version || cursor.status == "disabled"
                {
                    let next_eval = input.now_ms.max(cursor.evaluated_through_ms);
                    tx.execute(
                        "UPDATE routine_wake_cursors \
                         SET schedule_version=?3, evaluated_through_ms=?4, \
                             last_claimed_slot_ms=NULL, pending_slot_ms=NULL, \
                             claimed_run_id=NULL, status='idle', updated_at=?4 \
                         WHERE bot_id=?1 AND routine_id=?2",
                        params![bot_id, routine_id, input.schedule_version, next_eval],
                    )?;
                    let reset = load_routine_wake_cursor_on_conn(tx, bot_id, routine_id)?
                        .ok_or_else(|| DbError::NotFound {
                            code: "routine_wake_cursor_not_found",
                            message: format!("Routine cursor {bot_id}:{routine_id} not found"),
                        })?;
                    return Ok(RoutineWakeClaimOutcome::ScheduleReset { cursor: reset });
                }

                if input.dark_wake {
                    return Ok(RoutineWakeClaimOutcome::DeferredDarkWake { cursor });
                }

                check_estop(tx)?;
                let _ = require_active_bot_and_epoch(tx, bot_id)?;

                let prev_eval = cursor.evaluated_through_ms;
                let fresh_candidate = input
                    .candidate_slot_ms
                    .filter(|&slot| slot > prev_eval && slot <= input.now_ms);
                let pending_slot = cursor.pending_slot_ms.filter(|&slot| slot <= input.now_ms);
                let effective_slot = match (fresh_candidate, pending_slot) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                };
                let unexecuted_slot = effective_slot
                    .filter(|&slot| cursor.last_claimed_slot_ms.is_none_or(|prev| slot > prev));
                let next_eval = prev_eval.max(input.now_ms);

                if input.quiet_hours {
                    if let Some(slot) = unexecuted_slot {
                        tx.execute(
                            "UPDATE routine_wake_cursors \
                             SET evaluated_through_ms=?3, pending_slot_ms=?4, \
                                 status='deferred_quiet', updated_at=?3 \
                             WHERE bot_id=?1 AND routine_id=?2",
                            params![bot_id, routine_id, next_eval, slot],
                        )?;
                        let deferred = load_routine_wake_cursor_on_conn(tx, bot_id, routine_id)?
                            .ok_or_else(|| DbError::NotFound {
                                code: "routine_wake_cursor_not_found",
                                message: format!("Routine cursor {bot_id}:{routine_id} not found"),
                            })?;
                        return Ok(RoutineWakeClaimOutcome::DeferredQuietHours {
                            pending_slot_ms: slot,
                            cursor: deferred,
                        });
                    }
                    tx.execute(
                        "UPDATE routine_wake_cursors \
                         SET evaluated_through_ms=?3, updated_at=?3 \
                         WHERE bot_id=?1 AND routine_id=?2",
                        params![bot_id, routine_id, next_eval],
                    )?;
                    let untouched = load_routine_wake_cursor_on_conn(tx, bot_id, routine_id)?
                        .ok_or_else(|| DbError::NotFound {
                            code: "routine_wake_cursor_not_found",
                            message: format!("Routine cursor {bot_id}:{routine_id} not found"),
                        })?;
                    return Ok(RoutineWakeClaimOutcome::NoDueSlot { cursor: untouched });
                }

                let Some(slot_ms) = unexecuted_slot else {
                    tx.execute(
                        "UPDATE routine_wake_cursors \
                         SET evaluated_through_ms=?3, pending_slot_ms=NULL, \
                             status=CASE WHEN status='deferred_quiet' THEN 'idle' ELSE status END, \
                             updated_at=?3 \
                         WHERE bot_id=?1 AND routine_id=?2",
                        params![bot_id, routine_id, next_eval],
                    )?;
                    let idle = load_routine_wake_cursor_on_conn(tx, bot_id, routine_id)?
                        .ok_or_else(|| DbError::NotFound {
                            code: "routine_wake_cursor_not_found",
                            message: format!("Routine cursor {bot_id}:{routine_id} not found"),
                        })?;
                    return Ok(RoutineWakeClaimOutcome::NoDueSlot { cursor: idle });
                };

                let run_id = proposed_run_id
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("rrun_{}", new_uuid()));
                tx.execute(
                    "UPDATE routine_wake_cursors \
                     SET evaluated_through_ms=?3, last_claimed_slot_ms=?4, \
                         pending_slot_ms=NULL, claimed_run_id=?5, \
                         status='claimed', updated_at=?3 \
                     WHERE bot_id=?1 AND routine_id=?2",
                    params![bot_id, routine_id, next_eval, slot_ms, run_id],
                )?;
                let claimed = load_routine_wake_cursor_on_conn(tx, bot_id, routine_id)?
                    .ok_or_else(|| DbError::NotFound {
                        code: "routine_wake_cursor_not_found",
                        message: format!("Routine cursor {bot_id}:{routine_id} not found"),
                    })?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.routine.wake_claimed",
                    &json!({
                        "botId": bot_id,
                        "routineId": routine_id,
                        "scheduleVersion": input.schedule_version,
                        "slotMs": slot_ms,
                        "runId": run_id,
                    }),
                )?;
                Ok(RoutineWakeClaimOutcome::Claimed {
                    slot_ms,
                    run_id,
                    cursor: claimed,
                })
            })
        })
    }

    fn advance_routine_cursor_evaluated_through(
        &self,
        bot_id: &str,
        routine_id: &str,
        schedule_version: i64,
        evaluated_through_ms: i64,
    ) -> Result<(), DbError> {
        let bot_id = require_non_empty(bot_id, "invalid_routine_cursor", "bot_id")?;
        let routine_id = require_non_empty(routine_id, "invalid_routine_cursor", "routine_id")?;
        if schedule_version < 1 || evaluated_through_ms < 0 {
            return Err(invalid_arg(
                "invalid_routine_cursor",
                "schedule_version must be >= 1 and evaluated_through_ms must be >= 0",
            ));
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE routine_wake_cursors \
                     SET evaluated_through_ms = MAX(evaluated_through_ms, ?4), \
                         updated_at = MAX(updated_at, ?4) \
                     WHERE bot_id = ?1 AND routine_id = ?2 AND schedule_version = ?3 \
                       AND status = 'idle'",
                    params![bot_id, routine_id, schedule_version, evaluated_through_ms],
                )?;
                Ok(())
            })
        })
    }
}

impl WebhookBotWakeStore for DeskDb {
    fn record_signed_webhook_delivery_and_enqueue_wake(
        &self,
        input: WebhookDeliveryWakeInput<'_>,
    ) -> Result<WebhookBotWakeEnqueueOutcome, DbError> {
        let bot_id = require_non_empty(input.bot_id, "invalid_webhook_wake", "bot_id")?;
        if input.taint_level != 1 {
            return Err(invalid_arg(
                "invalid_webhook_taint",
                "Webhook bot wake jobs must carry taint_level = 1",
            ));
        }
        if !(0..=1).contains(&input.authority_ceiling) {
            return Err(invalid_arg(
                "invalid_webhook_authority_ceiling",
                "Webhook bot wake jobs must cap authority_ceiling <= 1",
            ));
        }
        if input.now_ms < 0 {
            return Err(invalid_arg("invalid_webhook_wake", "now_ms must be >= 0"));
        }
        if input.payload_json.len() > MAX_WEBHOOK_PAYLOAD_BYTES {
            return Err(invalid_arg(
                "webhook_payload_too_large",
                "Webhook payload exceeds maximum size",
            ));
        }
        let _: Value = serde_json::from_str(input.payload_json).map_err(|_| {
            invalid_arg("invalid_webhook_payload", "payload_json must be valid JSON")
        })?;

        let provider =
            require_non_empty(input.delivery.provider, "invalid_webhook_wake", "provider")?;
        let connector_id = require_non_empty(
            input.delivery.connector_id,
            "invalid_webhook_wake",
            "connector_id",
        )?;

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                check_estop(tx)?;
                let _ = require_active_bot_and_epoch(tx, bot_id)?;
                let connector_state: Option<String> = tx
                    .query_row(
                        "SELECT state FROM external_connectors WHERE id=?1 LIMIT 1",
                        [connector_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(state) = connector_state else {
                    return Err(DbError::NotFound {
                        code: "connector_not_found",
                        message: format!("Connector {connector_id} not found"),
                    });
                };
                if state == "paused" {
                    return Err(DbError::Conflict {
                        code: "connector_paused",
                        message: format!("Connector {connector_id} is paused"),
                    });
                }
                let bound: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM bot_channel_bindings \
                         WHERE bot_id=?1 AND connector_id=?2 LIMIT 1",
                        params![bot_id, connector_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if bound.is_none() {
                    return Err(DbError::Forbidden {
                        code: "webhook_bot_not_bound",
                        message: format!("Bot {bot_id} is not bound to connector {connector_id}"),
                    });
                }

                let reported_delivery_id = input
                    .delivery
                    .explicit_delivery_id
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(input.delivery.envelope_digest);
                let delivery_key =
                    format!("{provider}:{connector_id}:{bot_id}:{reported_delivery_id}");
                let existing_job: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM webhook_bot_wake_jobs WHERE delivery_key=?1 LIMIT 1",
                        [&delivery_key],
                        |r| r.get(0),
                    )
                    .optional()?;
                if existing_job.is_some() {
                    return Ok(WebhookBotWakeEnqueueOutcome::Duplicate { delivery_key });
                }

                let dedup_scope = format!("{connector_id}:{bot_id}");
                let (inserted, delivery_id) = record_signed_webhook_delivery_for_scope_on_tx(
                    tx,
                    input.delivery,
                    &dedup_scope,
                    input.now_ms,
                )?;
                let delivery_key = format!("{provider}:{connector_id}:{bot_id}:{delivery_id}");
                if !inserted {
                    return Ok(WebhookBotWakeEnqueueOutcome::Duplicate { delivery_key });
                }
                let job_inserted = tx.execute(
                    "INSERT OR IGNORE INTO webhook_bot_wake_jobs \
                     (delivery_key,connector_id,bot_id,payload_json,taint_level,\
                      authority_ceiling,status,lease_owner,error_code,created_at,\
                      claimed_at,completed_at) \
                     VALUES (?1,?2,?3,?4,?5,?6,'pending',NULL,NULL,?7,NULL,NULL)",
                    params![
                        delivery_key,
                        connector_id,
                        bot_id,
                        input.payload_json,
                        input.taint_level,
                        input.authority_ceiling,
                        input.now_ms,
                    ],
                )?;
                if job_inserted != 1 {
                    return Ok(WebhookBotWakeEnqueueOutcome::Duplicate { delivery_key });
                }
                append_event_on_conn(
                    tx,
                    None,
                    "webhook.bot_wake.enqueued",
                    &json!({
                        "deliveryKey": delivery_key,
                        "connectorId": connector_id,
                        "botId": bot_id,
                        "taintLevel": input.taint_level,
                        "authorityCeiling": input.authority_ceiling,
                    }),
                )?;
                let job = load_webhook_wake_job_on_conn(tx, &delivery_key)?;
                Ok(WebhookBotWakeEnqueueOutcome::Enqueued(job))
            })
        })
    }

    fn claim_pending_webhook_bot_wakes(
        &self,
        input: &ClaimPendingWebhookBotWakesInput,
    ) -> Result<Vec<WebhookBotWakeJobRecord>, DbError> {
        let lease_owner =
            require_non_empty(&input.lease_owner, "invalid_webhook_wake", "lease_owner")?;
        if input.now_ms < 0 {
            return Err(invalid_arg("invalid_webhook_wake", "now_ms must be >= 0"));
        }
        let cap = input.limit.clamp(1, MAX_WAKE_CLAIM_LIMIT);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                check_estop(tx)?;
                let candidates: Vec<(String, String, String)> = {
                    let mut stmt = tx.prepare(
                        "SELECT delivery_key, connector_id, bot_id FROM webhook_bot_wake_jobs \
                         WHERE status='pending' \
                         ORDER BY created_at ASC, delivery_key ASC",
                    )?;
                    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                        .collect::<Result<Vec<_>, _>>()?
                };
                let mut claimed = Vec::with_capacity(cap.min(candidates.len()));
                for (key, connector_id, bot_id) in candidates {
                    if claimed.len() >= cap {
                        break;
                    }
                    if require_active_bot_and_epoch(tx, &bot_id).is_err() {
                        continue;
                    }
                    let connector_state: Option<String> = tx
                        .query_row(
                            "SELECT state FROM external_connectors WHERE id=?1 LIMIT 1",
                            [&connector_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let Some(state) = connector_state else {
                        continue;
                    };
                    if state == "paused" {
                        continue;
                    }
                    let bound: Option<i64> = tx
                        .query_row(
                            "SELECT 1 FROM bot_channel_bindings \
                             WHERE bot_id=?1 AND connector_id=?2 LIMIT 1",
                            params![bot_id, connector_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if bound.is_none() {
                        continue;
                    }
                    let changed = tx.execute(
                        "UPDATE webhook_bot_wake_jobs \
                         SET status='claimed', lease_owner=?2, claimed_at=MAX(created_at, ?3) \
                         WHERE delivery_key=?1 AND status='pending'",
                        params![key, lease_owner, input.now_ms],
                    )?;
                    if changed == 1 {
                        claimed.push(load_webhook_wake_job_on_conn(tx, &key)?);
                    }
                }
                Ok(claimed)
            })
        })
    }

    fn complete_webhook_bot_wake(
        &self,
        input: &CompleteWebhookBotWakeInput,
    ) -> Result<WebhookBotWakeJobRecord, DbError> {
        let delivery_key =
            require_non_empty(&input.delivery_key, "invalid_webhook_wake", "delivery_key")?;
        let lease_owner =
            require_non_empty(&input.lease_owner, "invalid_webhook_wake", "lease_owner")?;
        if input.now_ms < 0 {
            return Err(invalid_arg("invalid_webhook_wake", "now_ms must be >= 0"));
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE webhook_bot_wake_jobs \
                     SET status='completed', completed_at=MAX(claimed_at, ?3) \
                     WHERE delivery_key=?1 AND status='claimed' AND lease_owner=?2",
                    params![delivery_key, lease_owner, input.now_ms],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "webhook_bot_wake_claim_conflict",
                        message: format!(
                            "Webhook wake job {delivery_key} is not claimed by {lease_owner}"
                        ),
                    });
                }
                load_webhook_wake_job_on_conn(tx, delivery_key)
            })
        })
    }

    fn fail_webhook_bot_wake(
        &self,
        input: &FailWebhookBotWakeInput,
    ) -> Result<WebhookBotWakeJobRecord, DbError> {
        let delivery_key =
            require_non_empty(&input.delivery_key, "invalid_webhook_wake", "delivery_key")?;
        let lease_owner =
            require_non_empty(&input.lease_owner, "invalid_webhook_wake", "lease_owner")?;
        let error_code =
            require_non_empty(&input.error_code, "invalid_webhook_wake", "error_code")?;
        if input.now_ms < 0 {
            return Err(invalid_arg("invalid_webhook_wake", "now_ms must be >= 0"));
        }
        let stale_cutoff = if input.is_recovery {
            let cutoff = input.stale_before_ms.ok_or_else(|| {
                invalid_arg(
                    "invalid_webhook_wake",
                    "stale_before_ms is required when is_recovery is true",
                )
            })?;
            if cutoff < 0 {
                return Err(invalid_arg(
                    "invalid_webhook_wake",
                    "stale_before_ms must be >= 0",
                ));
            }
            Some(cutoff)
        } else {
            None
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = if let Some(cutoff) = stale_cutoff {
                    tx.execute(
                        "UPDATE webhook_bot_wake_jobs \
                         SET status='failed', error_code=?3, completed_at=MAX(claimed_at, ?4) \
                         WHERE delivery_key=?1 AND status='claimed' \
                           AND (lease_owner=?2 OR claimed_at<=?5)",
                        params![delivery_key, lease_owner, error_code, input.now_ms, cutoff],
                    )?
                } else {
                    tx.execute(
                        "UPDATE webhook_bot_wake_jobs \
                         SET status='failed', error_code=?3, completed_at=MAX(claimed_at, ?4) \
                         WHERE delivery_key=?1 AND status='claimed' AND lease_owner=?2",
                        params![delivery_key, lease_owner, error_code, input.now_ms],
                    )?
                };
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "webhook_bot_wake_claim_conflict",
                        message: format!(
                            "Webhook wake job {delivery_key} is not recoverable by {lease_owner}"
                        ),
                    });
                }
                append_event_on_conn(
                    tx,
                    None,
                    "webhook.bot_wake.failed",
                    &json!({
                        "deliveryKey": delivery_key,
                        "leaseOwner": lease_owner,
                        "errorCode": error_code,
                        "recovered": input.is_recovery,
                    }),
                )?;
                load_webhook_wake_job_on_conn(tx, delivery_key)
            })
        })
    }

    fn list_recoverable_webhook_bot_wakes(
        &self,
        stale_before_ms: i64,
        limit: usize,
    ) -> Result<Vec<WebhookBotWakeJobRecord>, DbError> {
        let cap = limit.clamp(1, MAX_WAKE_CLAIM_LIMIT) as i64;
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {WEBHOOK_WAKE_JOB_COLS} FROM webhook_bot_wake_jobs \
                 WHERE status='pending' OR (status='claimed' AND claimed_at<=?1) \
                 ORDER BY created_at ASC, delivery_key ASC LIMIT ?2"
            ))?;
            let rows = stmt
                .query_map(params![stale_before_ms, cap], row_to_webhook_wake_job)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }
}

#[cfg(test)]
mod workflow_routine_webhook_tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::write::now_millis;

    fn temp_db_path(label: &str) -> (PathBuf, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-w2-g5-62-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("agentflow.db");
        (dir, path)
    }

    fn seed_bot(db: &DeskDb, bot_id: &str) {
        let now = now_millis();
        let soul_sha = sha256_lower_hex(bot_id.as_bytes());
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, policy_epoch, created_at, updated_at) \
                 VALUES (?1, ?1, ?1, 'specialist', 'assistant', ?2, 'active', 1, ?3, ?3)",
                params![bot_id, soul_sha, now],
            )?;
            Ok(())
        })
        .expect("seed bot");
    }

    fn seed_connector_and_binding(db: &DeskDb, bot_id: &str, connector_id: &str) {
        let now = now_millis();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO external_connectors \
                 (id, kind, label, transport_mode, state, vault_ref, config_json_nonsecret, cursor_json, allowlist_json, created_at, updated_at) \
                 VALUES (?1, 'slack', 'Slack Test', 'webhook', 'connected', 'vault:connector.slack.test', '{}', '{}', '{}', ?2, ?2)",
                params![connector_id, now],
            )?;
            conn.execute(
                "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                 VALUES (?1, ?2, 'owner_chat', 1, '{}', ?3, ?3)",
                params![bot_id, connector_id, now],
            )?;
            Ok(())
        })
        .expect("seed connector and binding");
    }

    fn seed_review_approval(
        db: &DeskDb,
        bot_id: &str,
        run_id: &str,
        handoff_id: &str,
        approval_id: &str,
        now: i64,
    ) {
        let sha = sha256_lower_hex(format!("{run_id}:{handoff_id}").as_bytes());
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_approvals \
                 (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, \
                  payload_sha256, policy_epoch, status, created_at, expires_at, approved_at, approved_by) \
                 VALUES (?1, ?2, ?3, ?4, 'deliverable_signoff', 0, 0, ?5, 1, 'approved', ?6, ?7, ?6, 'owner')",
                params![
                    approval_id,
                    bot_id,
                    run_id,
                    handoff_id,
                    sha,
                    now,
                    now + 600_000
                ],
            )?;
            Ok(())
        })
        .expect("seed review approval");
    }

    fn start_single_step_workflow(
        db: &DeskDb,
        bot_id: &str,
        wf_id: &str,
        run_id: &str,
        step: Value,
    ) -> (String, i64) {
        let def = json!({
            "workflowId": wf_id,
            "name": "Test Workflow",
            "enabled": true,
            "steps": [step],
        });
        db.create_bot_workflow_definition(bot_id, &def)
            .expect("create workflow def");
        let started = db
            .start_bot_workflow_run_with_delegate_af(
                bot_id,
                wf_id,
                &json!({ "workflowRunId": run_id, "initialState": { "seed": 1 } }),
            )
            .expect("start workflow run");
        let pending = &started["outcome"]["pendingHandoff"];
        (
            pending["handoffId"]
                .as_str()
                .expect("handoffId")
                .to_string(),
            pending["generation"].as_i64().expect("generation"),
        )
    }

    #[test]
    fn ai_handoff_claim_finish_persists_verified_result_and_state_sha() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-ai");
        let (handoff_id, generation) = start_single_step_workflow(
            &db,
            "bot-ai",
            "wf-ai",
            "wfr-ai",
            json!({
                "stepName": "Summarize",
                "kind": "ai",
                "goalPrompt": "Summarize input",
                "outputKey": "summaryOut"
            }),
        );
        let now = now_millis();
        let claimed = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-ai".into(),
                handoff_id: handoff_id.clone(),
                generation,
                lease_owner: "worker-a".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect("claim ai handoff");
        assert_eq!(claimed.claim.kind, ModelHandoffKind::Ai);
        assert_eq!(claimed.output_key.as_deref(), Some("summaryOut"));

        let finished = db
            .finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
                claim_id: claimed.claim.claim_id.clone(),
                workflow_run_id: "wfr-ai".into(),
                handoff_id,
                generation,
                kind: ModelHandoffKind::Ai,
                lease_owner: "worker-a".into(),
                verdict: None,
                summary: "Summary complete".into(),
                findings: vec![],
                output: json!({ "bullets": ["ok"] }),
                allow_delegate_af_handoff: false,
                now_ms: now + 50,
            })
            .expect("finish ai handoff");
        let FinishWorkflowModelHandoffOutcome::Succeeded {
            claim,
            workflow_run,
        } = finished
        else {
            panic!("expected Succeeded");
        };
        assert_eq!(claim.status, "succeeded");
        assert_eq!(workflow_run["status"], "SUCCEEDED");
        assert_eq!(workflow_run["completedSteps"], 1);
        let raw_state = workflow_run["stateJson"].as_str().expect("stateJson");
        let stored_sha = workflow_run["stateSha256"].as_str().expect("stateSha256");
        assert_eq!(sha256_lower_hex(raw_state.as_bytes()), stored_sha);
        let parsed: Value = serde_json::from_str(raw_state).expect("parse stateJson");
        assert_eq!(parsed["summaryOut"]["output"]["bullets"][0], "ok");
        assert_eq!(parsed["summaryOut"]["generation"], generation);
    }

    #[test]
    fn review_handoff_requires_owner_approval_and_routes_verdicts() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-rev");
        let now = now_millis();

        let (h_pass, g_pass) = start_single_step_workflow(
            &db,
            "bot-rev",
            "wf-rev-pass",
            "wfr-rev-pass",
            json!({
                "stepName": "ReviewPass",
                "kind": "review",
                "goalPrompt": "Review work",
                "outputKey": "reviewOut"
            }),
        );
        let err = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-rev-pass".into(),
                handoff_id: h_pass.clone(),
                generation: g_pass,
                lease_owner: "worker-r".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect_err("review without owner approval must fail");
        assert!(matches!(
            err,
            DbError::Forbidden {
                code: "review_owner_approval_required",
                ..
            }
        ));

        seed_review_approval(&db, "bot-rev", "wfr-rev-pass", &h_pass, "appr-pass", now);
        let claimed = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-rev-pass".into(),
                handoff_id: h_pass.clone(),
                generation: g_pass,
                lease_owner: "worker-r".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: Some("appr-pass".into()),
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect("approved review claim succeeds");
        let out = db
            .finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
                claim_id: claimed.claim.claim_id,
                workflow_run_id: "wfr-rev-pass".into(),
                handoff_id: h_pass,
                generation: g_pass,
                kind: ModelHandoffKind::Review,
                lease_owner: "worker-r".into(),
                verdict: Some(ModelHandoffReviewVerdict::Pass),
                summary: "Approved".into(),
                findings: vec![],
                output: json!({ "checked": true }),
                allow_delegate_af_handoff: false,
                now_ms: now + 10,
            })
            .expect("review pass succeeds");
        assert!(matches!(
            out,
            FinishWorkflowModelHandoffOutcome::Succeeded { .. }
        ));

        for (suffix, verdict) in [
            ("changes", ModelHandoffReviewVerdict::ChangesRequested),
            ("blocked", ModelHandoffReviewVerdict::Blocked),
        ] {
            let wf_id = format!("wf-rev-{suffix}");
            let run_id = format!("wfr-rev-{suffix}");
            let appr_id = format!("appr-{suffix}");
            let (hid, generation) = start_single_step_workflow(
                &db,
                "bot-rev",
                &wf_id,
                &run_id,
                json!({
                    "stepName": "ReviewGate",
                    "kind": "review",
                    "goalPrompt": "Check constraints",
                    "outputKey": "reviewOut"
                }),
            );
            seed_review_approval(&db, "bot-rev", &run_id, &hid, &appr_id, now);
            let c = db
                .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                    workflow_run_id: run_id.clone(),
                    handoff_id: hid.clone(),
                    generation,
                    lease_owner: "worker-r".into(),
                    lease_ttl_ms: 60_000,
                    owner_approval_id: Some(appr_id),
                    review_payload_sha256: None,
                    now_ms: now,
                })
                .expect("claim review");
            let res = db
                .finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
                    claim_id: c.claim.claim_id,
                    workflow_run_id: run_id,
                    handoff_id: hid,
                    generation,
                    kind: ModelHandoffKind::Review,
                    lease_owner: "worker-r".into(),
                    verdict: Some(verdict),
                    summary: "Needs owner attention".into(),
                    findings: vec![json!({ "severity": "high" })],
                    output: json!({}),
                    allow_delegate_af_handoff: false,
                    now_ms: now + 10,
                })
                .expect("finish non-pass review");
            let FinishWorkflowModelHandoffOutcome::NeedsYou {
                claim,
                workflow_run,
            } = res
            else {
                panic!("expected NeedsYou for {suffix}");
            };
            assert_eq!(claim.status, "needs_you");
            assert_eq!(claim.verdict.as_deref(), Some(verdict.as_str()));
            assert_eq!(workflow_run["status"], "NEEDS_YOU");
            assert_eq!(workflow_run["completedSteps"], 0);
            assert_eq!(workflow_run["currentStepIndex"], 0);
        }
    }

    #[test]
    fn delegate_af_rejected_at_api_and_db_constraint_and_concurrent_double_claim() {
        let (dir, db_path) = temp_db_path("race");
        let db = DeskDb::open(&db_path, None).expect("open file db");
        seed_bot(&db, "bot-b10");
        let now = now_millis();

        let (del_hid, del_gen) = start_single_step_workflow(
            &db,
            "bot-b10",
            "wf-del",
            "wfr-del",
            json!({
                "stepName": "Delegate",
                "kind": "delegate_af",
                "repoId": "repo-1",
                "taskSummary": "Fix bug",
                "outputKey": "delOut"
            }),
        );
        let err = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-del".into(),
                handoff_id: del_hid.clone(),
                generation: del_gen,
                lease_owner: "worker-x".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect_err("delegate_af must be forbidden");
        assert!(matches!(
            err,
            DbError::Forbidden {
                code: "workflow_model_handoff_kind_forbidden",
                ..
            }
        ));

        let sha = sha256_lower_hex(b"dummy");
        db.with_conn(|conn| {
            let sql_err = conn.execute(
                "INSERT INTO workflow_model_handoff_claims \
                 (claim_id,workflow_run_id,step_index,generation,handoff_id,kind,\
                  definition_sha256,state_sha256_at_claim,policy_epoch,owner_approval_id,\
                  lease_owner,lease_expires_at,status,verdict,result_json,error_code,\
                  claimed_at,completed_at,updated_at) \
                 VALUES ('bad','wfr-del',0,?1,?2,'delegate_af',?3,?3,1,NULL,'w',?4,'claimed',NULL,NULL,NULL,?5,NULL,?5)",
                params![del_gen, del_hid, sha, now + 60_000, now],
            );
            assert!(sql_err.is_err(), "DB CHECK must reject delegate_af");
            Ok(())
        })
        .expect("raw sql check");

        let (ai_hid, ai_gen) = start_single_step_workflow(
            &db,
            "bot-b10",
            "wf-race",
            "wfr-race",
            json!({
                "stepName": "RaceAI",
                "kind": "ai",
                "goalPrompt": "Race test",
                "outputKey": "out"
            }),
        );
        drop(db);

        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for idx in 0..2 {
            let path = db_path.clone();
            let hid = ai_hid.clone();
            let b = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                let conn_db = DeskDb::open(&path, None).expect("open conn");
                b.wait();
                conn_db.claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                    workflow_run_id: "wfr-race".into(),
                    handoff_id: hid,
                    generation: ai_gen,
                    lease_owner: format!("worker-{idx}"),
                    lease_ttl_ms: 60_000,
                    owner_approval_id: None,
                    review_payload_sha256: None,
                    now_ms: now,
                })
            }));
        }
        let results: Vec<_> = handles
            .into_iter()
            .map(|h| h.join().expect("join"))
            .collect();
        let winners = results.iter().filter(|r| r.is_ok()).count();
        let conflicts = results
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    Err(DbError::Conflict {
                        code: "workflow_model_handoff_already_claimed",
                        ..
                    })
                )
            })
            .count();
        assert_eq!(winners, 1);
        assert_eq!(conflicts, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_state_and_replaced_definition_and_fail_recovery_are_enforced() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-sec");
        let now = now_millis();

        let (h_corrupt, g_corrupt) = start_single_step_workflow(
            &db,
            "bot-sec",
            "wf-corrupt",
            "wfr-corrupt",
            json!({ "stepName": "S1", "kind": "ai", "goalPrompt": "g", "outputKey": "o" }),
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE workflow_runs SET state_json='{\"tampered\":true}' WHERE workflow_run_id='wfr-corrupt'",
                [],
            )?;
            Ok(())
        })
        .expect("corrupt state");
        let err = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-corrupt".into(),
                handoff_id: h_corrupt,
                generation: g_corrupt,
                lease_owner: "w".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect_err("corrupt state_sha256 must fail");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "workflow_state_conflict",
                ..
            }
        ));

        let (h_def, g_def) = start_single_step_workflow(
            &db,
            "bot-sec",
            "wf-def",
            "wfr-def",
            json!({ "stepName": "S1", "kind": "ai", "goalPrompt": "g", "outputKey": "o" }),
        );
        db.update_bot_workflow_definition(
            "bot-sec",
            "wf-def",
            &json!({
                "steps": [{ "stepName": "S1Changed", "kind": "ai", "goalPrompt": "g2", "outputKey": "o" }]
            }),
        )
        .expect("update def");
        let err = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-def".into(),
                handoff_id: h_def,
                generation: g_def,
                lease_owner: "w".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect_err("replaced definition must fail");
        assert!(matches!(err, DbError::Conflict { .. }));

        let (h_rec, g_rec) = start_single_step_workflow(
            &db,
            "bot-sec",
            "wf-rec",
            "wfr-rec",
            json!({ "stepName": "S1", "kind": "ai", "goalPrompt": "g", "outputKey": "o" }),
        );
        let claimed = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-rec".into(),
                handoff_id: h_rec,
                generation: g_rec,
                lease_owner: "dead-worker".into(),
                lease_ttl_ms: 5_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect("claim for recovery");
        let list = db
            .list_recoverable_workflow_model_handoffs(Some(now + 10_000), 10)
            .expect("list recoverable");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].claim_id, claimed.claim.claim_id);

        let recovered = db
            .fail_workflow_model_handoff(&FailWorkflowModelHandoffInput {
                claim_id: claimed.claim.claim_id,
                lease_owner: "recovery-daemon".into(),
                error_code: "lease_expired_uncertain_dispatch".into(),
                uncertain_dispatch: true,
                is_recovery: true,
                now_ms: now + 10_000,
            })
            .expect("recover uncertain dispatch to needs_you");
        assert_eq!(recovered.status, "needs_you");
        let empty = db
            .list_recoverable_workflow_model_handoffs(Some(now + 20_000), 10)
            .expect("list empty after recovery");
        assert!(empty.is_empty());
        let run = db
            .with_conn(|conn| load_workflow_run_json_on_conn(conn, "wfr-rec"))
            .expect("load run");
        assert_eq!(run["status"], "NEEDS_YOU");
    }

    #[test]
    fn trigger_dedup_persists_and_blocks_self_trigger_loops() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-trig");
        let now = now_millis();
        start_single_step_workflow(
            &db,
            "bot-trig",
            "wf-trig",
            "wfr-origin",
            json!({ "stepName": "S1", "kind": "ai", "goalPrompt": "g", "outputKey": "o" }),
        );

        let first = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-trig".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Schedule,
                dedup_key: "v1:2026-12-22T01:00:00Z".into(),
                bot_id: "bot-trig".into(),
                origin_workflow_run_id: None,
                claimed_workflow_run_id: Some("wfr-sched-1".into()),
                now_ms: now,
            })
            .expect("first trigger");
        assert!(matches!(first, WorkflowTriggerClaimOutcome::Claimed(_)));

        let dup = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-trig".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Schedule,
                dedup_key: "v1:2026-12-22T01:00:00Z".into(),
                bot_id: "bot-trig".into(),
                origin_workflow_run_id: None,
                claimed_workflow_run_id: Some("wfr-sched-2".into()),
                now_ms: now + 10,
            })
            .expect("dup trigger");
        assert!(matches!(dup, WorkflowTriggerClaimOutcome::Duplicate(_)));

        let v2 = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-trig".into(),
                workflow_version: 2,
                trigger_kind: WorkflowTriggerKind::Schedule,
                dedup_key: "v1:2026-12-22T01:00:00Z".into(),
                bot_id: "bot-trig".into(),
                origin_workflow_run_id: None,
                claimed_workflow_run_id: Some("wfr-sched-v2".into()),
                now_ms: now + 20,
            })
            .expect("v2 trigger");
        assert!(matches!(v2, WorkflowTriggerClaimOutcome::Claimed(_)));

        let looped = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-trig".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: "v1:evt-self".into(),
                bot_id: "bot-trig".into(),
                origin_workflow_run_id: Some("wfr-origin".into()),
                claimed_workflow_run_id: None,
                now_ms: now + 30,
            })
            .expect("self loop");
        assert!(matches!(
            looped,
            WorkflowTriggerClaimOutcome::SelfTriggerRejected { .. }
        ));
    }

    #[test]
    fn routine_wake_100_missed_slots_claims_once_and_restart_claims_zero() {
        let (dir, db_path) = temp_db_path("routine-wake");
        let t0 = 1_700_000_000_000i64;
        let t100 = t0 + 100 * 60_000;
        {
            let db = DeskDb::open(&db_path, None).expect("open db");
            seed_bot(&db, "bot-rt");
            let init = db
                .load_or_init_routine_wake_cursor("bot-rt", "rt-daily", 1, true, t0)
                .expect("init cursor");
            assert_eq!(init.evaluated_through_ms, t0);

            let quiet = db
                .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                    bot_id: "bot-rt".into(),
                    routine_id: "rt-daily".into(),
                    schedule_version: 1,
                    enabled: true,
                    now_ms: t100,
                    candidate_slot_ms: Some(t100),
                    quiet_hours: true,
                    dark_wake: false,
                    proposed_run_id: None,
                })
                .expect("quiet hours defer");
            assert!(matches!(
                quiet,
                RoutineWakeClaimOutcome::DeferredQuietHours { pending_slot_ms, .. } if pending_slot_ms == t100
            ));

            let claimed = db
                .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                    bot_id: "bot-rt".into(),
                    routine_id: "rt-daily".into(),
                    schedule_version: 1,
                    enabled: true,
                    now_ms: t100 + 60_000,
                    candidate_slot_ms: Some(t100),
                    quiet_hours: false,
                    dark_wake: false,
                    proposed_run_id: Some("rrun-1".into()),
                })
                .expect("wake claim after quiet");
            assert!(matches!(
                claimed,
                RoutineWakeClaimOutcome::Claimed { slot_ms, ref run_id, .. }
                if slot_ms == t100 && run_id == "rrun-1"
            ));
            db.close().expect("close db");
        }
        {
            let db = DeskDb::open(&db_path, None).expect("reopen db");
            let after_restart = db
                .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                    bot_id: "bot-rt".into(),
                    routine_id: "rt-daily".into(),
                    schedule_version: 1,
                    enabled: true,
                    now_ms: t100 + 90_000,
                    candidate_slot_ms: Some(t100),
                    quiet_hours: false,
                    dark_wake: false,
                    proposed_run_id: Some("rrun-2".into()),
                })
                .expect("restart claim");
            assert!(matches!(
                after_restart,
                RoutineWakeClaimOutcome::NoDueSlot { .. }
            ));

            let reset = db
                .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                    bot_id: "bot-rt".into(),
                    routine_id: "rt-daily".into(),
                    schedule_version: 2,
                    enabled: true,
                    now_ms: t100 + 120_000,
                    candidate_slot_ms: Some(t100 + 110_000),
                    quiet_hours: false,
                    dark_wake: false,
                    proposed_run_id: Some("rrun-3".into()),
                })
                .expect("schedule change reset");
            assert!(matches!(
                reset,
                RoutineWakeClaimOutcome::ScheduleReset { .. }
            ));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn webhook_dedup_and_wake_enqueue_are_atomic_and_recover_once() {
        let (dir, db_path) = temp_db_path("webhook-wake");
        let now = now_millis();
        let env_digest = sha256_lower_hex(b"env-1");
        let body_digest = sha256_lower_hex(b"body-1");
        let delivery_key = {
            let db = DeskDb::open(&db_path, None).expect("open db");
            seed_bot(&db, "bot-wh");
            seed_connector_and_binding(&db, "bot-wh", "conn-slack-1");

            let bad_taint =
                db.record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                    delivery: RecordSignedWebhookDeliveryInput {
                        provider: "slack",
                        connector_id: "conn-slack-1",
                        envelope_digest: &env_digest,
                        body_digest: &body_digest,
                        explicit_delivery_id: Some("del-1"),
                        body_event_id: Some("evt-1"),
                        ttl_ms: 660_000,
                    },
                    bot_id: "bot-wh",
                    payload_json: "{\"event\":\"ping\"}",
                    taint_level: 0,
                    authority_ceiling: 1,
                    now_ms: now,
                });
            assert!(bad_taint.is_err());

            let enq = db
                .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                    delivery: RecordSignedWebhookDeliveryInput {
                        provider: "slack",
                        connector_id: "conn-slack-1",
                        envelope_digest: &env_digest,
                        body_digest: &body_digest,
                        explicit_delivery_id: Some("del-1"),
                        body_event_id: Some("evt-1"),
                        ttl_ms: 660_000,
                    },
                    bot_id: "bot-wh",
                    payload_json: "{\"event\":\"ping\"}",
                    taint_level: 1,
                    authority_ceiling: 1,
                    now_ms: now,
                })
                .expect("enqueue webhook wake");
            let WebhookBotWakeEnqueueOutcome::Enqueued(job) = enq else {
                panic!("expected Enqueued");
            };
            assert_eq!(job.taint_level, 1);
            assert_eq!(job.authority_ceiling, 1);
            assert_eq!(job.status, "pending");

            let dup = db
                .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                    delivery: RecordSignedWebhookDeliveryInput {
                        provider: "slack",
                        connector_id: "conn-slack-1",
                        envelope_digest: &env_digest,
                        body_digest: &body_digest,
                        explicit_delivery_id: Some("del-1"),
                        body_event_id: Some("evt-1"),
                        ttl_ms: 660_000,
                    },
                    bot_id: "bot-wh",
                    payload_json: "{\"event\":\"ping\"}",
                    taint_level: 1,
                    authority_ceiling: 1,
                    now_ms: now + 5,
                })
                .expect("duplicate webhook");
            assert!(matches!(
                dup,
                WebhookBotWakeEnqueueOutcome::Duplicate { .. }
            ));
            let key = job.delivery_key;
            db.close().expect("close");
            key
        };
        {
            let db = DeskDb::open(&db_path, None).expect("reopen after crash");
            let recoverable = db
                .list_recoverable_webhook_bot_wakes(now + 10, 10)
                .expect("list recoverable");
            assert_eq!(recoverable.len(), 1);
            assert_eq!(recoverable[0].delivery_key, delivery_key);

            let claimed = db
                .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                    lease_owner: "wh-worker-1".into(),
                    limit: 10,
                    now_ms: now + 20,
                })
                .expect("claim pending");
            assert_eq!(claimed.len(), 1);
            assert_eq!(claimed[0].delivery_key, delivery_key);

            let second = db
                .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                    lease_owner: "wh-worker-2".into(),
                    limit: 10,
                    now_ms: now + 25,
                })
                .expect("second claim empty");
            assert!(second.is_empty());

            let done = db
                .complete_webhook_bot_wake(&CompleteWebhookBotWakeInput {
                    delivery_key: delivery_key.clone(),
                    lease_owner: "wh-worker-1".into(),
                    now_ms: now + 30,
                })
                .expect("complete wake");
            assert_eq!(done.status, "completed");

            let none_left = db
                .list_recoverable_webhook_bot_wakes(now + 60, 10)
                .expect("none recoverable");
            assert!(none_left.is_empty());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn webhook_stale_claimed_recovery_and_post_ttl_replay_return_duplicate() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-wh-rec");
        seed_connector_and_binding(&db, "bot-wh-rec", "conn-slack-rec");
        let now = now_millis();
        let env_digest = sha256_lower_hex(b"env-rec");
        let body_digest = sha256_lower_hex(b"body-rec");

        let enq = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-slack-rec",
                    envelope_digest: &env_digest,
                    body_digest: &body_digest,
                    explicit_delivery_id: Some("del-rec-1"),
                    body_event_id: Some("evt-rec-1"),
                    ttl_ms: 60_000,
                },
                bot_id: "bot-wh-rec",
                payload_json: "{\"event\":\"retry\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now,
            })
            .expect("enqueue");
        let WebhookBotWakeEnqueueOutcome::Enqueued(job) = enq else {
            panic!("expected Enqueued");
        };
        let key = job.delivery_key;

        let claimed = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "wh-worker-1".into(),
                limit: 10,
                now_ms: now + 20,
            })
            .expect("claim");
        assert_eq!(claimed.len(), 1);

        let wrong_owner = db
            .fail_webhook_bot_wake(&FailWebhookBotWakeInput {
                delivery_key: key.clone(),
                lease_owner: "wh-worker-2".into(),
                error_code: "lease_expired_uncertain_wake".into(),
                is_recovery: false,
                stale_before_ms: None,
                now_ms: now + 200,
            })
            .expect_err("non-recovery fail by different owner must fail");
        assert!(matches!(
            wrong_owner,
            DbError::Conflict {
                code: "webhook_bot_wake_claim_conflict",
                ..
            }
        ));

        let too_fresh = db
            .fail_webhook_bot_wake(&FailWebhookBotWakeInput {
                delivery_key: key.clone(),
                lease_owner: "wh-worker-2".into(),
                error_code: "lease_expired_uncertain_wake".into(),
                is_recovery: true,
                stale_before_ms: Some(now + 10),
                now_ms: now + 200,
            })
            .expect_err("fresh claim must not be recovered");
        assert!(matches!(
            too_fresh,
            DbError::Conflict {
                code: "webhook_bot_wake_claim_conflict",
                ..
            }
        ));

        let stale_list = db
            .list_recoverable_webhook_bot_wakes(now + 100, 10)
            .expect("list stale");
        assert_eq!(stale_list.len(), 1);
        assert_eq!(stale_list[0].delivery_key, key);

        let recovered = db
            .fail_webhook_bot_wake(&FailWebhookBotWakeInput {
                delivery_key: key.clone(),
                lease_owner: "wh-worker-2".into(),
                error_code: "lease_expired_uncertain_wake".into(),
                is_recovery: true,
                stale_before_ms: Some(now + 100),
                now_ms: now + 200,
            })
            .expect("stale claim recovery succeeds");
        assert_eq!(recovered.status, "failed");
        assert_eq!(
            recovered.error_code.as_deref(),
            Some("lease_expired_uncertain_wake")
        );
        assert!(
            db.list_recoverable_webhook_bot_wakes(now + 500, 10)
                .expect("none recoverable after fail")
                .is_empty()
        );

        let replay_after_ttl = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-slack-rec",
                    envelope_digest: &env_digest,
                    body_digest: &body_digest,
                    explicit_delivery_id: Some("del-rec-1"),
                    body_event_id: Some("evt-rec-1"),
                    ttl_ms: 60_000,
                },
                bot_id: "bot-wh-rec",
                payload_json: "{\"event\":\"retry\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now + 120_000,
            })
            .expect("replay after desk_flags TTL expiry must return Duplicate");
        assert!(matches!(
            replay_after_ttl,
            WebhookBotWakeEnqueueOutcome::Duplicate { .. }
        ));
        let verified_events: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type='webhook.verified'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("count webhook.verified events");
        assert_eq!(verified_events, 1);

        let toggle_init = db
            .load_or_init_routine_wake_cursor("bot-wh-rec", "rt-toggle", 1, true, now)
            .expect("init routine cursor");
        assert_eq!(toggle_init.status, "idle");
        let claimed = db
            .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                bot_id: "bot-wh-rec".into(),
                routine_id: "rt-toggle".into(),
                schedule_version: 1,
                enabled: true,
                now_ms: now + 1_000,
                candidate_slot_ms: Some(now + 500),
                quiet_hours: false,
                dark_wake: false,
                proposed_run_id: Some("rrun-toggle-1".into()),
            })
            .expect("claim routine slot");
        assert!(matches!(claimed, RoutineWakeClaimOutcome::Claimed { .. }));
        let disabled = db
            .load_or_init_routine_wake_cursor("bot-wh-rec", "rt-toggle", 1, false, now + 2_000)
            .expect("disable routine cursor");
        assert_eq!(disabled.status, "disabled");
        assert_eq!(disabled.last_claimed_slot_ms, None);
        assert_eq!(disabled.claimed_run_id, None);
    }

    #[test]
    fn m1_delete_connector_atomic_and_multibot_webhook_wake_and_stop_gates() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-mb-1");
        seed_bot(&db, "bot-mb-2");
        seed_connector_and_binding(&db, "bot-mb-1", "conn-mb");
        let now = now_millis();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                 VALUES ('bot-mb-2', 'conn-mb', 'owner_chat', 1, '{}', ?1, ?1)",
                [now],
            )?;
            Ok(())
        })
        .expect("bind second bot");

        let env_digest = sha256_lower_hex(b"env-mb");
        let body_digest = sha256_lower_hex(b"body-mb");
        let enq1 = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-mb",
                    envelope_digest: &env_digest,
                    body_digest: &body_digest,
                    explicit_delivery_id: Some("del-mb-1"),
                    body_event_id: None,
                    ttl_ms: 660_000,
                },
                bot_id: "bot-mb-1",
                payload_json: "{\"event\":\"fanout\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now,
            })
            .expect("enqueue bot 1");
        let enq2 = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-mb",
                    envelope_digest: &env_digest,
                    body_digest: &body_digest,
                    explicit_delivery_id: Some("del-mb-1"),
                    body_event_id: None,
                    ttl_ms: 660_000,
                },
                bot_id: "bot-mb-2",
                payload_json: "{\"event\":\"fanout\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now + 1,
            })
            .expect("enqueue bot 2");
        let WebhookBotWakeEnqueueOutcome::Enqueued(j1) = enq1 else {
            panic!("expected bot 1 enqueued");
        };
        let WebhookBotWakeEnqueueOutcome::Enqueued(j2) = enq2 else {
            panic!("expected bot 2 enqueued");
        };
        assert_ne!(j1.delivery_key, j2.delivery_key);

        let dup1 = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-mb",
                    envelope_digest: &env_digest,
                    body_digest: &body_digest,
                    explicit_delivery_id: Some("del-mb-1"),
                    body_event_id: None,
                    ttl_ms: 660_000,
                },
                bot_id: "bot-mb-1",
                payload_json: "{\"event\":\"fanout\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now + 2,
            })
            .expect("dup bot 1");
        assert!(matches!(
            dup1,
            WebhookBotWakeEnqueueOutcome::Duplicate { .. }
        ));

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?1) \
                 ON CONFLICT(key) DO UPDATE SET value='1', updated_at=?1",
                [now + 3],
            )?;
            Ok(())
        })
        .expect("enable estop");
        let blocked_estop = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "w-estop".into(),
                limit: 10,
                now_ms: now + 4,
            })
            .expect_err("estop must block webhook claim");
        assert!(matches!(
            blocked_estop,
            DbError::Forbidden {
                code: "estop_active",
                ..
            }
        ));
        db.with_conn(|conn| {
            conn.execute("DELETE FROM desk_flags WHERE key='estop'", [])?;
            conn.execute("UPDATE bots SET state='paused' WHERE bot_id='bot-mb-1'", [])?;
            Ok(())
        })
        .expect("clear estop and pause bot 1");

        let only_b2 = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "w-live".into(),
                limit: 10,
                now_ms: now + 5,
            })
            .expect("claim skipping paused bot");
        assert_eq!(only_b2.len(), 1);
        assert_eq!(only_b2[0].bot_id, "bot-mb-2");

        let done = db
            .complete_webhook_bot_wake(&CompleteWebhookBotWakeInput {
                delivery_key: j2.delivery_key,
                lease_owner: "w-live".into(),
                now_ms: now + 6,
            })
            .expect("complete bot 2");
        assert_eq!(done.status, "completed");

        db.with_conn(|conn| {
            conn.execute("UPDATE bots SET state='active' WHERE bot_id='bot-mb-1'", [])?;
            Ok(())
        })
        .expect("resume bot 1");
        let deleted = db
            .delete_connector_atomic("conn-mb", Some("slack"))
            .expect("delete connector with existing webhook jobs");
        assert!(deleted);

        let after_delete = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "w-live".into(),
                limit: 10,
                now_ms: now + 7,
            })
            .expect("deleted connector jobs stay unclaimable");
        assert!(after_delete.is_empty());
    }

    #[test]
    fn m2_ai_then_delegate_af_and_lease_clamp_and_review_approval_and_envelope_cap() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-m2");
        let now = now_millis();

        let def = json!({
            "workflowId": "wf-ai-del",
            "name": "AI then delegate",
            "enabled": true,
            "steps": [
                {
                    "stepName": "Draft",
                    "kind": "ai",
                    "goalPrompt": "Draft plan",
                    "outputKey": "draftOut",
                    "deadlineMs": 10_000
                },
                {
                    "stepName": "Delegate",
                    "kind": "delegate_af",
                    "repoId": "repo-1",
                    "taskSummary": "Apply fix",
                    "outputKey": "delOut"
                }
            ]
        });
        db.create_bot_workflow_definition("bot-m2", &def)
            .expect("create multi-step def");
        let started = db
            .start_bot_workflow_run_with_delegate_af(
                "bot-m2",
                "wf-ai-del",
                &json!({ "workflowRunId": "wfr-ai-del", "initialState": {} }),
            )
            .expect("start multi-step run");
        let pending = &started["outcome"]["pendingHandoff"];
        let hid = pending["handoffId"].as_str().expect("hid").to_string();
        let generation = pending["generation"].as_i64().expect("gen");

        let claimed = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-ai-del".into(),
                handoff_id: hid.clone(),
                generation,
                lease_owner: "worker-m2".into(),
                lease_ttl_ms: 3_600_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect("claim ai step");
        assert!(claimed.claim.lease_expires_at <= now + 15_000);

        let oversized_summary =
            db.finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
                claim_id: claimed.claim.claim_id.clone(),
                workflow_run_id: "wfr-ai-del".into(),
                handoff_id: hid.clone(),
                generation,
                kind: ModelHandoffKind::Ai,
                lease_owner: "worker-m2".into(),
                verdict: None,
                summary: "s".repeat(MAX_SUMMARY_BYTES + 1),
                findings: vec![],
                output: json!({}),
                allow_delegate_af_handoff: true,
                now_ms: now + 10,
            });
        assert!(matches!(
            oversized_summary,
            Err(DbError::InvalidInput {
                code: "invalid_workflow_handoff",
                ..
            })
        ));

        let disallowed = db.finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
            claim_id: claimed.claim.claim_id.clone(),
            workflow_run_id: "wfr-ai-del".into(),
            handoff_id: hid.clone(),
            generation,
            kind: ModelHandoffKind::Ai,
            lease_owner: "worker-m2".into(),
            verdict: None,
            summary: "Draft ready".into(),
            findings: vec![json!({ "text": "x".repeat(6_000) })],
            output: json!({ "blob": "y".repeat(9_000) }),
            allow_delegate_af_handoff: false,
            now_ms: now + 10,
        });
        assert!(matches!(
            disallowed,
            Err(DbError::CapabilityUnavailable { .. })
        ));

        let advanced = db
            .finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
                claim_id: claimed.claim.claim_id,
                workflow_run_id: "wfr-ai-del".into(),
                handoff_id: hid,
                generation,
                kind: ModelHandoffKind::Ai,
                lease_owner: "worker-m2".into(),
                verdict: None,
                summary: "Draft ready".into(),
                findings: vec![json!({ "text": "x".repeat(6_000) })],
                output: json!({ "blob": "y".repeat(9_000) }),
                allow_delegate_af_handoff: true,
                now_ms: now + 10,
            })
            .expect("advance to delegate_af handoff");
        let FinishWorkflowModelHandoffOutcome::Advanced {
            claim: fin_claim,
            workflow_run,
        } = advanced
        else {
            panic!("expected Advanced");
        };
        assert_eq!(workflow_run["status"], "WAITING_HANDOFF");
        assert_eq!(workflow_run["currentStepIndex"], 1);
        assert_eq!(workflow_run["completedSteps"], 1);
        assert!(fin_claim.result_json.expect("result_json").len() <= MAX_HANDED_INPUT_BYTES);

        let (r_hid, r_gen) = start_single_step_workflow(
            &db,
            "bot-m2",
            "wf-rev-sha",
            "wfr-rev-sha",
            json!({
                "stepName": "ReviewSha",
                "kind": "review",
                "goalPrompt": "Review",
                "outputKey": "revOut"
            }),
        );
        let good_sha = sha256_lower_hex(format!("wfr-rev-sha:{r_hid}").as_bytes());
        let bad_sha = sha256_lower_hex(b"wrong");
        seed_review_approval(&db, "bot-m2", "wfr-rev-sha", &r_hid, "appr-sha", now);
        let sha_err = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-rev-sha".into(),
                handoff_id: r_hid.clone(),
                generation: r_gen,
                lease_owner: "worker-m2".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: Some("appr-sha".into()),
                review_payload_sha256: Some(bad_sha),
                now_ms: now,
            })
            .expect_err("payload sha mismatch must fail");
        assert!(matches!(
            sha_err,
            DbError::Forbidden {
                code: "review_owner_approval_payload_mismatch",
                ..
            }
        ));
        let ok_claim = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-rev-sha".into(),
                handoff_id: r_hid,
                generation: r_gen,
                lease_owner: "worker-m2".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: Some("appr-sha".into()),
                review_payload_sha256: Some(good_sha),
                now_ms: now,
            })
            .expect("matching payload sha succeeds");
        assert_eq!(ok_claim.claim.kind, ModelHandoffKind::Review);
    }

    #[test]
    fn m4_indirect_trigger_loop_depth_and_estop_gate() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-loop");
        let now = now_millis();

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?1) \
                 ON CONFLICT(key) DO UPDATE SET value='1', updated_at=?1",
                [now],
            )?;
            Ok(())
        })
        .expect("enable estop");
        let estop_err = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-a".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: "v1:evt-estop".into(),
                bot_id: "bot-loop".into(),
                origin_workflow_run_id: None,
                claimed_workflow_run_id: Some("wfr-a1".into()),
                now_ms: now,
            })
            .expect_err("estop must block trigger without burning dedup key");
        assert!(matches!(
            estop_err,
            DbError::Forbidden {
                code: "estop_active",
                ..
            }
        ));
        db.with_conn(|conn| {
            conn.execute("DELETE FROM desk_flags WHERE key='estop'", [])?;
            Ok(())
        })
        .expect("clear estop");

        let a_after = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-a".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: "v1:evt-estop".into(),
                bot_id: "bot-loop".into(),
                origin_workflow_run_id: None,
                claimed_workflow_run_id: Some("wfr-a1".into()),
                now_ms: now + 1,
            })
            .expect("trigger succeeds after estop cleared");
        assert!(matches!(a_after, WorkflowTriggerClaimOutcome::Claimed(_)));

        let b_from_a = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-b".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: "v1:evt-b1".into(),
                bot_id: "bot-loop".into(),
                origin_workflow_run_id: Some("wfr-a1".into()),
                claimed_workflow_run_id: Some("wfr-b1".into()),
                now_ms: now + 2,
            })
            .expect("A -> B allowed");
        assert!(matches!(b_from_a, WorkflowTriggerClaimOutcome::Claimed(_)));

        let a_from_b = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-a".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: "v1:evt-a2".into(),
                bot_id: "bot-loop".into(),
                origin_workflow_run_id: Some("wfr-b1".into()),
                claimed_workflow_run_id: Some("wfr-a2".into()),
                now_ms: now + 3,
            })
            .expect("A -> B -> A must be rejected");
        assert!(matches!(
            a_from_b,
            WorkflowTriggerClaimOutcome::SelfTriggerRejected { .. }
        ));

        let mut prev_run = "wfr-chain-0".to_string();
        for idx in 1..=(MAX_TRIGGER_CHAIN_DEPTH + 1) {
            let next_run = format!("wfr-chain-{idx}");
            let res = db
                .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                    workflow_id: format!("wf-c-{idx}"),
                    workflow_version: 1,
                    trigger_kind: WorkflowTriggerKind::Event,
                    dedup_key: format!("v1:chain-{idx}"),
                    bot_id: "bot-loop".into(),
                    origin_workflow_run_id: Some(prev_run.clone()),
                    claimed_workflow_run_id: Some(next_run.clone()),
                    now_ms: now + 10 + idx as i64,
                })
                .expect("chain claim");
            if idx <= MAX_TRIGGER_CHAIN_DEPTH {
                assert!(matches!(res, WorkflowTriggerClaimOutcome::Claimed(_)));
            } else {
                assert!(matches!(
                    res,
                    WorkflowTriggerClaimOutcome::SelfTriggerRejected { .. }
                ));
            }
            prev_run = next_run;
        }
    }

    #[test]
    fn n1_disconnected_connector_enqueues_and_claims_while_paused_stays_pending() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-n1");
        seed_connector_and_binding(&db, "bot-n1", "conn-n1");
        let now = now_millis();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE external_connectors SET state='disconnected' WHERE id='conn-n1'",
                [],
            )?;
            Ok(())
        })
        .expect("set connector disconnected");

        let env_d = sha256_lower_hex(b"env-n1-disc");
        let body_d = sha256_lower_hex(b"body-n1-disc");
        let enq_disc = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-n1",
                    envelope_digest: &env_d,
                    body_digest: &body_d,
                    explicit_delivery_id: Some("del-n1-disc"),
                    body_event_id: None,
                    ttl_ms: 660_000,
                },
                bot_id: "bot-n1",
                payload_json: "{\"event\":\"disc\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now,
            })
            .expect("disconnected connector must enqueue");
        let WebhookBotWakeEnqueueOutcome::Enqueued(disc_job) = enq_disc else {
            panic!("expected Enqueued");
        };

        let claimed_disc = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "w-n1".into(),
                limit: 10,
                now_ms: now + 1,
            })
            .expect("disconnected connector must claim");
        assert_eq!(claimed_disc.len(), 1);
        assert_eq!(claimed_disc[0].delivery_key, disc_job.delivery_key);

        let env_p = sha256_lower_hex(b"env-n1-pause");
        let body_p = sha256_lower_hex(b"body-n1-pause");
        let enq_p = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-n1",
                    envelope_digest: &env_p,
                    body_digest: &body_p,
                    explicit_delivery_id: Some("del-n1-pause"),
                    body_event_id: None,
                    ttl_ms: 660_000,
                },
                bot_id: "bot-n1",
                payload_json: "{\"event\":\"pause\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now + 2,
            })
            .expect("enqueue before pause");
        let WebhookBotWakeEnqueueOutcome::Enqueued(paused_job) = enq_p else {
            panic!("expected Enqueued");
        };
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE external_connectors SET state='paused' WHERE id='conn-n1'",
                [],
            )?;
            Ok(())
        })
        .expect("pause connector");

        let blocked = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "w-n1".into(),
                limit: 10,
                now_ms: now + 3,
            })
            .expect("paused connector must skip claim");
        assert!(blocked.is_empty());
        let still_pending: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM webhook_bot_wake_jobs WHERE delivery_key=?1",
                    [&paused_job.delivery_key],
                    |r| r.get(0),
                )?)
            })
            .expect("check status");
        assert_eq!(still_pending, "pending");
    }
}
