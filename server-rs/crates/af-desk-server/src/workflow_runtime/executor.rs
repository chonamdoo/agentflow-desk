use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::migrate::DbError;
use af_desk_db::rusqlite::{OptionalExtension, params};
use af_desk_db::write::{new_uuid, now_millis, sha256_lower_hex};
use af_desk_db::write_bots::is_estop_on_conn;
use af_desk_db::{
    BotWorkflowModelHandoffStore, ClaimWorkflowModelHandoffInput, DeskDb,
    FailWorkflowModelHandoffInput, FinishWorkflowModelHandoffInput,
    FinishWorkflowModelHandoffOutcome, ModelHandoffKind, WorkflowModelHandoffClaimRecord,
};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, oneshot, watch};

use crate::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, BotTurnOutcome, apply_workflow_turn_options,
    execute_bot_turn_with_gate, prepare_bot_chat_turn, register_active_bot_turn,
    resolve_bot_provider_target,
};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::routes_batch3::Batch3State;
use crate::runtime_state::WorkflowRunCancelMap;
use crate::workflow_runtime::skills::{
    build_workflow_skill_audit_records, format_workflow_step_prompt,
    resolve_and_verify_workflow_skills,
};
use crate::workflow_runtime::types::{
    DEFAULT_MODEL_HANDOFF_LEASE_TTL_MS, WorkflowRuntimeGate, WorkflowStepExecutionRequest,
    WorkflowStepFuture, WorkflowStepRunError, WorkflowStepRunner, validate_and_parse_step_output,
};

const WORKFLOW_RUNTIME_POLL_SECS: u64 = 5;
const MAX_CONCURRENT_WORKFLOW_STEPS: usize = 4;
const EXPIRED_UNCLAIMED_HANDOFF_EXISTS_SQL: &str = "SELECT EXISTS( \
     SELECT 1 \
     FROM workflow_handoffs h \
     JOIN workflow_runs r ON r.workflow_run_id = h.workflow_run_id \
     WHERE h.kind IN ('ai', 'review') \
       AND h.state IN ('queued', 'dispatched') \
       AND h.deadline_at <= ?1 \
       AND r.status = 'WAITING_HANDOFF' \
       AND h.step_index = r.current_step_index \
       AND NOT EXISTS ( \
         SELECT 1 FROM workflow_model_handoff_claims c \
         WHERE c.workflow_run_id = h.workflow_run_id \
           AND c.step_index = h.step_index \
           AND c.generation = h.generation \
       ) \
 )";

#[derive(Debug, Clone)]
pub struct PendingModelHandoff {
    pub workflow_run_id: String,
    pub workflow_id: String,
    pub bot_id: String,
    pub handoff_id: String,
    pub step_index: i64,
    pub generation: i64,
    pub kind: ModelHandoffKind,
}

#[derive(Debug, Clone)]
pub struct ExecuteHandoffRequest {
    pub workflow_run_id: String,
    pub handoff_id: String,
    pub generation: i64,
    pub owner_approval_id: Option<String>,
    pub review_payload_sha256: Option<String>,
    pub lease_ttl_ms: i64,
    pub now_ms: i64,
}

#[derive(Debug)]
pub enum WorkflowExecutorError {
    Db(DbError),
    StepFailed(WorkflowStepRunError),
}

impl From<DbError> for WorkflowExecutorError {
    fn from(value: DbError) -> Self {
        Self::Db(value)
    }
}

pub struct RealBotWorkflowStepRunner {
    runtime: BotChatRuntime,
}

impl RealBotWorkflowStepRunner {
    pub fn new(runtime: BotChatRuntime) -> Self {
        Self { runtime }
    }
}

impl WorkflowStepRunner for RealBotWorkflowStepRunner {
    fn execute_step<'a>(
        &'a self,
        request: &'a WorkflowStepExecutionRequest,
    ) -> WorkflowStepFuture<'a> {
        Box::pin(async move {
            let goal: Value = serde_json::from_str(&request.goal_json).map_err(|_| {
                WorkflowStepRunError::deterministic("workflow_goal_invalid", "Invalid handoff goal")
            })?;
            if matches!(goal["kind"].as_str(), Some("code" | "bounded_repair")) {
                return super::links::run(&self.runtime, request, &goal).await;
            }
            if goal["kind"] == "parallel" {
                return super::model::run_parallel(
                    &self.runtime,
                    request,
                    goal["operation"].clone(),
                )
                .await;
            }
            if goal["kind"] == "bot_turn" {
                return super::model::run_live(&self.runtime, request, &goal).await;
            }
            let db_target = Arc::clone(&self.runtime.db);
            let bot_id_target = request.bot_id.clone();
            let _ = run_db(&db_target, move |db| {
                resolve_bot_provider_target(db, &bot_id_target)
            })
            .await
            .map_err(|err| {
                WorkflowStepRunError::deterministic(
                    "workflow_provider_unavailable",
                    format!("Failed to resolve bot provider target: {err}"),
                )
            })?;

            let origin = BotChatOrigin::WorkflowStep {
                workflow_run_id: request.workflow_run_id.clone(),
                handoff_id: request.handoff_id.clone(),
                step_index: request.step_index,
                generation: request.generation,
                taint: request.taint,
                authority_ceiling: request.authority_ceiling,
            };
            let body = json!({
                "content": request.prompt,
                "conversationId": format!("wf-run-{}", request.workflow_run_id),
                "clientMessageId": format!(
                    "routine:wf:{}:{}:{}",
                    request.workflow_run_id, request.handoff_id, request.generation
                ),
                "deepDrill": false,
                "workflowRunId": request.workflow_run_id,
                "handoffId": request.handoff_id,
                "taint": request.taint,
                "authorityCeiling": request.authority_ceiling,
            });
            let bot_id_prep = request.bot_id.clone();
            let pinned_skills = request.pinned_skill_pairs.clone();
            let (_, maybe_turn) = run_db(&self.runtime.db, move |db| {
                let (payload, mut turn) = prepare_bot_chat_turn(db, &bot_id_prep, &body, origin)?;
                apply_workflow_turn_options(turn.as_mut(), pinned_skills);
                Ok((payload, turn))
            })
            .await
            .map_err(|err| {
                WorkflowStepRunError::deterministic(
                    "workflow_turn_prepare_failed",
                    format!("Failed to prepare bot workflow turn: {err}"),
                )
            })?;
            let Some(turn) = maybe_turn else {
                return Err(WorkflowStepRunError::deterministic(
                    "workflow_turn_missing",
                    "Bot workflow turn was not created",
                ));
            };
            let (_turn_guard, mut cancel_rx) =
                register_active_bot_turn(&self.runtime.state, turn.conversation_id.clone());
            let raw_text =
                execute_bot_turn_with_gate(&self.runtime, &turn, Some(&mut cancel_rx), None)
                    .await
                    .map_err(|err| {
                        let uncertain = matches!(
                            err.code,
                            "turn_timeout"
                                | "cli_timeout"
                                | "cli_wait_failed"
                                | "cli_exit_nonzero"
                                | "turn_cancelled"
                        );
                        if uncertain {
                            WorkflowStepRunError::uncertain(err.code, err.message)
                        } else {
                            WorkflowStepRunError::deterministic(err.code, err.message)
                        }
                    })?;
            match raw_text {
                BotTurnOutcome::Completed(text) => {
                    validate_and_parse_step_output(&text, request.kind, request.generation)
                }
                BotTurnOutcome::Deferred { reason } => Err(WorkflowStepRunError::uncertain(
                    "power_gate_deferred",
                    format!("Workflow step deferred by power gate: {reason}"),
                )),
            }
        })
    }
}

pub fn list_pending_model_handoffs(
    db: &DeskDb,
    limit: usize,
    now_ms: i64,
) -> Result<Vec<PendingModelHandoff>, DbError> {
    let cap = limit.clamp(1, 100) as i64;
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT h.workflow_run_id, r.workflow_id, r.bot_id, h.handoff_id, \
                    h.step_index, h.generation, h.kind \
             FROM workflow_handoffs h \
             JOIN workflow_runs r ON r.workflow_run_id = h.workflow_run_id \
             WHERE h.kind IN ('ai', 'review') \
               AND h.state IN ('queued', 'dispatched') \
               AND h.deadline_at > ?1 \
               AND r.status = 'WAITING_HANDOFF' \
               AND h.step_index = r.current_step_index \
               AND NOT EXISTS ( \
                 SELECT 1 FROM workflow_model_handoff_claims c \
                 WHERE c.workflow_run_id = h.workflow_run_id \
                   AND c.step_index = h.step_index \
                   AND c.generation = h.generation \
               ) \
             ORDER BY h.created_at ASC, h.handoff_id ASC LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![now_ms, cap], |r| {
                let kind_raw: String = r.get(6)?;
                let kind = match kind_raw.as_str() {
                    "ai" => ModelHandoffKind::Ai,
                    _ => ModelHandoffKind::Review,
                };
                Ok(PendingModelHandoff {
                    workflow_run_id: r.get(0)?,
                    workflow_id: r.get(1)?,
                    bot_id: r.get(2)?,
                    handoff_id: r.get(3)?,
                    step_index: r.get(4)?,
                    generation: r.get(5)?,
                    kind,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

fn find_approved_review_approval_id(
    db: &DeskDb,
    bot_id: &str,
    workflow_run_id: &str,
    handoff_id: &str,
    now_ms: i64,
) -> Result<Option<(String, String)>, DbError> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT approval_id, payload_sha256 FROM bot_approvals \
             WHERE bot_id = ?1 AND run_id = ?2 AND action_id = ?3 \
               AND action_class IN ('deliverable_signoff', 'resume_run') \
               AND status = 'approved' AND expires_at > ?4 \
             ORDER BY approved_at DESC, created_at DESC LIMIT 1",
            params![bot_id, workflow_run_id, handoff_id, now_ms],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(DbError::from)
    })
}

fn load_workflow_skill_ids(
    db: &DeskDb,
    bot_id: &str,
    workflow_id: &str,
) -> Result<Vec<String>, DbError> {
    db.with_conn(|conn| {
        let raw: Option<String> = conn
            .query_row(
                "SELECT skill_ids_json FROM workflow_definitions \
                 WHERE workflow_id = ?1 AND bot_id = ?2 LIMIT 1",
                params![workflow_id, bot_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(raw) = raw else {
            return Err(DbError::Conflict {
                code: "handoff_stale_step",
                message: format!("Workflow definition '{workflow_id}' no longer exists"),
            });
        };
        let parsed: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!([]));
        Ok(parsed
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default())
    })
}

fn with_immediate_tx<T>(
    conn: &af_desk_db::rusqlite::Connection,
    f: impl FnOnce(&af_desk_db::rusqlite::Connection) -> Result<T, DbError>,
) -> Result<T, DbError> {
    af_desk_db::write::with_write_tx(conn, f)
}

pub fn approve_review_handoff_for_execution(
    db: &DeskDb,
    bot_id: &str,
    workflow_run_id: &str,
    handoff_id: &str,
    generation: i64,
    actor: &str,
    now_ms: i64,
) -> Result<Value, DbError> {
    let payload_sha256 =
        sha256_lower_hex(format!("{workflow_run_id}:{handoff_id}:{generation}").as_bytes());
    let approval_id = format!("appr_rev_{}", new_uuid());
    let expires_at = now_ms.saturating_add(600_000);
    db.with_conn(|conn| {
        with_immediate_tx(conn, |tx| {
            if is_estop_on_conn(tx)? {
                return Err(DbError::Forbidden {
                    code: "estop_active",
                    message: "Emergency stop is active".to_string(),
                });
            }
            let estop_epoch: i64 = tx
                .query_row(
                    "SELECT COALESCE(CAST(value AS INTEGER),0) FROM desk_flags \
                     WHERE key='estop_epoch' LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?
                .unwrap_or(0)
                .max(0);
            let bot_row: Option<(String, i64)> = tx
                .query_row(
                    "SELECT state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
                    [bot_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((bot_state, raw_bot_epoch)) = bot_row else {
                return Err(DbError::NotFound {
                    code: "bot_not_found",
                    message: format!("Bot {bot_id} not found"),
                });
            };
            match bot_state.as_str() {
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
            let bot_epoch = raw_bot_epoch.max(1);
            let current_combined_epoch = bot_epoch.saturating_add(estop_epoch);
            let run_row: Option<(String, String, i64)> = tx
                .query_row(
                    "SELECT status, bot_id, policy_epoch FROM workflow_runs \
                     WHERE workflow_run_id = ?1 LIMIT 1",
                    [workflow_run_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((run_status, run_bot_id, run_policy_epoch)) = run_row else {
                return Err(DbError::NotFound {
                    code: "workflow_run_not_found",
                    message: format!("Workflow run {workflow_run_id} not found"),
                });
            };
            if run_bot_id != bot_id {
                return Err(DbError::Forbidden {
                    code: "workflow_bot_mismatch",
                    message: "Workflow run bot mismatch".to_string(),
                });
            }
            if run_policy_epoch != current_combined_epoch {
                return Err(DbError::Conflict {
                    code: "stale_policy_epoch",
                    message: format!(
                        "Workflow run {workflow_run_id} policy epoch mismatch"
                    ),
                });
            }
            if run_status != "WAITING_HANDOFF" {
                return Err(DbError::Conflict {
                    code: "workflow_run_not_waiting_handoff",
                    message: format!("Workflow run {workflow_run_id} is {run_status}"),
                });
            }
            let h_row: Option<(String, String, i64, i64)> = tx
                .query_row(
                    "SELECT kind, state, generation, deadline_at FROM workflow_handoffs \
                     WHERE workflow_run_id = ?1 AND handoff_id = ?2 LIMIT 1",
                    params![workflow_run_id, handoff_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            let Some((kind_raw, h_state, h_gen, deadline_at)) = h_row else {
                return Err(DbError::NotFound {
                    code: "handoff_not_found",
                    message: format!("Handoff {handoff_id} not found"),
                });
            };
            if kind_raw != "review" {
                return Err(DbError::Forbidden {
                    code: "workflow_model_completion_forbidden",
                    message: "Only review handoffs accept owner execution approval".to_string(),
                });
            }
            if !matches!(h_state.as_str(), "queued" | "dispatched") {
                return Err(DbError::Conflict {
                    code: "handoff_already_completed",
                    message: format!("Handoff {handoff_id} is {h_state}"),
                });
            }
            if h_gen != generation {
                return Err(DbError::Conflict {
                    code: "handoff_stale_generation",
                    message: format!("Handoff {handoff_id} generation mismatch"),
                });
            }
            if deadline_at <= now_ms {
                return Err(DbError::Conflict {
                    code: "handoff_expired",
                    message: format!("Handoff {handoff_id} expired"),
                });
            }
            tx.execute(
                "INSERT INTO bot_approvals \
                 (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, \
                  payload_sha256, policy_epoch, status, created_at, expires_at, approved_at, approved_by) \
                 VALUES (?1, ?2, ?3, ?4, 'deliverable_signoff', 0, 0, ?5, ?6, 'approved', ?7, ?8, ?7, ?9)",
                params![
                    approval_id,
                    bot_id,
                    workflow_run_id,
                    handoff_id,
                    payload_sha256,
                    bot_epoch,
                    now_ms,
                    expires_at,
                    actor,
                ],
            )?;
            Ok(json!({
                "ok": true,
                "approved": true,
                "approvalId": approval_id,
                "payloadSha256": payload_sha256,
                "workflowRunId": workflow_run_id,
                "handoffId": handoff_id,
                "generation": generation,
                "status": "queued_for_review_execution",
            }))
        })
    })
}

static NEXT_WORKFLOW_RUN_CANCEL_ID: AtomicU64 = AtomicU64::new(1);

struct WorkflowRunCancelGuard {
    cancels: Arc<Mutex<WorkflowRunCancelMap>>,
    workflow_run_id: String,
    token_id: u64,
}

impl Drop for WorkflowRunCancelGuard {
    fn drop(&mut self) {
        let mut map = self.cancels.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entries) = map.get_mut(&self.workflow_run_id) {
            entries.retain(|(id, _)| *id != self.token_id);
            if entries.is_empty() {
                map.remove(&self.workflow_run_id);
            }
        }
    }
}

fn register_workflow_run_cancel(
    cancels: &Arc<Mutex<WorkflowRunCancelMap>>,
    workflow_run_id: String,
) -> (WorkflowRunCancelGuard, oneshot::Receiver<()>) {
    let token_id = NEXT_WORKFLOW_RUN_CANCEL_ID.fetch_add(1, Ordering::Relaxed);
    let (cancel_tx, cancel_rx) = oneshot::channel();
    {
        let mut map = cancels.lock().unwrap_or_else(|p| p.into_inner());
        map.entry(workflow_run_id.clone())
            .or_default()
            .push((token_id, cancel_tx));
    }
    (
        WorkflowRunCancelGuard {
            cancels: Arc::clone(cancels),
            workflow_run_id,
            token_id,
        },
        cancel_rx,
    )
}

pub fn cancel_active_workflow_runs(
    cancels: &Mutex<WorkflowRunCancelMap>,
    workflow_run_id: &str,
) -> usize {
    let senders = {
        let mut map = cancels.lock().unwrap_or_else(|p| p.into_inner());
        map.remove(workflow_run_id).unwrap_or_default()
    };
    let count = senders.len();
    for (_, tx) in senders {
        let _ = tx.send(());
    }
    count
}

fn workflow_run_status_cancel_error(
    status_check: Result<Option<String>, DbError>,
) -> Option<WorkflowStepRunError> {
    match status_check {
        Ok(Some(status)) if status == "CANCELLED" => Some(WorkflowStepRunError::deterministic(
            "workflow_run_cancelled",
            "Workflow run was cancelled",
        )),
        Ok(Some(_)) => None,
        Ok(None) => Some(WorkflowStepRunError::deterministic(
            "workflow_run_cancelled",
            "Workflow run was not found",
        )),
        Err(_) => Some(WorkflowStepRunError::uncertain(
            "workflow_cancel_check_failed",
            "Failed to verify workflow run status before execution",
        )),
    }
}

pub struct WorkflowExecutor {
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    bots_root: PathBuf,
    runner: Arc<dyn WorkflowStepRunner>,
    lease_owner: String,
    active_run_cancels: Arc<Mutex<WorkflowRunCancelMap>>,
}

impl WorkflowExecutor {
    pub fn new(
        db: Arc<DeskDb>,
        realtime: Arc<Batch4State>,
        bots_root: PathBuf,
        runner: Arc<dyn WorkflowStepRunner>,
        lease_owner: impl Into<String>,
    ) -> Self {
        Self {
            db,
            realtime,
            bots_root,
            runner,
            lease_owner: lease_owner.into(),
            active_run_cancels: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn with_cancel_registry(mut self, cancels: Arc<Mutex<WorkflowRunCancelMap>>) -> Self {
        self.active_run_cancels = cancels;
        self
    }

    pub async fn execute_handoff(
        &self,
        req: ExecuteHandoffRequest,
    ) -> Result<FinishWorkflowModelHandoffOutcome, WorkflowExecutorError> {
        let db_gate = Arc::clone(&self.db);
        let rid_gate = req.workflow_run_id.clone();
        let hid_gate = req.handoff_id.clone();
        let now_gate = req.now_ms;
        let expected_kind = run_db(&db_gate, move |db| {
            WorkflowRuntimeGate::check_pre_claim(db, &rid_gate, &hid_gate, now_gate)
        })
        .await?;

        let claim_input = ClaimWorkflowModelHandoffInput {
            workflow_run_id: req.workflow_run_id.clone(),
            handoff_id: req.handoff_id.clone(),
            generation: req.generation,
            lease_owner: self.lease_owner.clone(),
            lease_ttl_ms: req.lease_ttl_ms.max(1_000),
            owner_approval_id: req.owner_approval_id.clone(),
            review_payload_sha256: req.review_payload_sha256.clone(),
            now_ms: req.now_ms,
        };
        let db_claim = Arc::clone(&self.db);
        let claimed = run_db(&db_claim, move |db| {
            db.claim_workflow_model_handoff(&claim_input)
        })
        .await?;

        let goal = serde_json::from_str::<Value>(&claimed.goal_json).unwrap_or_default();
        let step_kind = goal["kind"].as_str();
        let server_step = matches!(
            step_kind,
            Some("bot_turn" | "code" | "bounded_repair" | "parallel")
        );
        let db_meta = Arc::clone(&self.db);
        let bot_id_skills = claimed.bot_id.clone();
        let workflow_id_skills = claimed.workflow_id.clone();
        let bots_root = self.bots_root.clone();
        let pinned_skills = match run_db(&db_meta, move |db| {
            let skill_ids = load_workflow_skill_ids(db, &bot_id_skills, &workflow_id_skills)?;
            resolve_and_verify_workflow_skills(db, &bots_root, &bot_id_skills, &skill_ids)
        })
        .await
        {
            Ok(skills) => skills,
            Err(err) => {
                let err_code = match &err {
                    DbError::Conflict { code, .. }
                    | DbError::Forbidden { code, .. }
                    | DbError::InvalidInput { code, .. }
                    | DbError::NotFound { code, .. } => (*code).to_string(),
                    _ => "workflow_skill_verification_failed".to_string(),
                };
                let fail_input = FailWorkflowModelHandoffInput {
                    claim_id: claimed.claim.claim_id.clone(),
                    lease_owner: self.lease_owner.clone(),
                    error_code: err_code,
                    uncertain_dispatch: false,
                    is_recovery: false,
                    now_ms: now_millis().max(req.now_ms),
                };
                let db_fail = Arc::clone(&self.db);
                let _ = run_db(&db_fail, move |db| {
                    db.fail_workflow_model_handoff(&fail_input)
                })
                .await;
                sync_db_events_and_notify(&self.db, &self.realtime).await;
                return Err(WorkflowExecutorError::Db(err));
            }
        };

        let skill_audit = build_workflow_skill_audit_records(&pinned_skills);
        let skill_pairs: Vec<(String, String)> = pinned_skills
            .iter()
            .map(|s| (s.skill_id.clone(), s.instructions_md.clone()))
            .collect();
        let prompt = format_workflow_step_prompt(&claimed, &pinned_skills);
        let step_req = WorkflowStepExecutionRequest {
            bot_id: claimed.bot_id.clone(),
            workflow_id: claimed.workflow_id.clone(),
            workflow_run_id: claimed.claim.workflow_run_id.clone(),
            handoff_id: claimed.claim.handoff_id.clone(),
            step_index: claimed.claim.step_index,
            generation: claimed.claim.generation,
            kind: claimed.claim.kind,
            step_name: claimed.step_name.clone(),
            goal_json: claimed.goal_json.clone(),
            state_json: claimed.state_json.clone(),
            taint: claimed.taint,
            authority_ceiling: claimed.authority_ceiling,
            prompt,
            pinned_skill_pairs: skill_pairs,
            pinned_skill_audit: skill_audit.clone(),
        };

        let (_cancel_guard, mut cancel_rx) = register_workflow_run_cancel(
            &self.active_run_cancels,
            claimed.claim.workflow_run_id.clone(),
        );
        let db_cancelled = Arc::clone(&self.db);
        let rid_cancelled = claimed.claim.workflow_run_id.clone();
        let status_check = run_db(&db_cancelled, move |db| {
            db.with_conn(|conn| {
                conn.query_row(
                    "SELECT status FROM workflow_runs WHERE workflow_run_id = ?1 LIMIT 1",
                    [&rid_cancelled],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(DbError::from)
            })
        })
        .await;

        let remaining_ms = claimed
            .claim
            .lease_expires_at
            .saturating_sub(now_millis().max(req.now_ms));
        let runner_res = if let Some(cancel_err) = workflow_run_status_cancel_error(status_check) {
            Err(cancel_err)
        } else if remaining_ms <= 0 {
            Err(WorkflowStepRunError::deterministic(
                "workflow_lease_expired_before_exec",
                "Claimed workflow handoff lease expired before model execution started",
            ))
        } else {
            tokio::select! {
                biased;
                _ = &mut cancel_rx => Err(WorkflowStepRunError::deterministic(
                    "workflow_run_cancelled",
                    "Workflow run was cancelled",
                )),
                timed = tokio::time::timeout(
                    Duration::from_millis(remaining_ms as u64),
                    self.runner.execute_step(&step_req),
                ) => match timed {
                    Ok(res) => res.and_then(|out| {
                        out.validate_for_step(expected_kind, claimed.claim.generation, step_kind)
                    }),
                    Err(_) => Err(WorkflowStepRunError::uncertain(
                        "turn_timeout",
                        "Workflow step execution exceeded remaining claim lease",
                    )),
                },
            }
        };

        let finish_now = now_millis().max(req.now_ms);
        match runner_res {
            Ok(valid) => {
                let output_with_skills = if server_step {
                    valid.output
                } else {
                    WorkflowRuntimeGate::inject_skill_audit_into_output(valid.output, &skill_audit)
                };
                let finish_input = FinishWorkflowModelHandoffInput {
                    claim_id: claimed.claim.claim_id.clone(),
                    workflow_run_id: claimed.claim.workflow_run_id.clone(),
                    handoff_id: claimed.claim.handoff_id.clone(),
                    generation: claimed.claim.generation,
                    kind: claimed.claim.kind,
                    lease_owner: self.lease_owner.clone(),
                    verdict: valid.verdict,
                    summary: valid.summary,
                    findings: valid.findings,
                    output: output_with_skills,
                    allow_delegate_af_handoff: true,
                    now_ms: finish_now,
                };
                let db_finish = Arc::clone(&self.db);
                match run_db(&db_finish, move |db| {
                    db.finish_workflow_model_handoff(&finish_input)
                })
                .await
                {
                    Ok(outcome) => {
                        sync_db_events_and_notify(&self.db, &self.realtime).await;
                        Ok(outcome)
                    }
                    Err(err) => {
                        let (code, uncertain_dispatch) = match &err {
                            DbError::InvalidInput {
                                code: "links_check_error",
                                ..
                            } => ("links_check_error", false),
                            _ => ("workflow_finish_failed", true),
                        };
                        let fail_input = FailWorkflowModelHandoffInput {
                            claim_id: claimed.claim.claim_id.clone(),
                            lease_owner: self.lease_owner.clone(),
                            error_code: code.into(),
                            uncertain_dispatch,
                            is_recovery: false,
                            now_ms: now_millis().max(finish_now),
                        };
                        let db_fail = Arc::clone(&self.db);
                        let _ = run_db(&db_fail, move |db| {
                            db.fail_workflow_model_handoff(&fail_input)
                        })
                        .await;
                        sync_db_events_and_notify(&self.db, &self.realtime).await;
                        Err(WorkflowExecutorError::Db(err))
                    }
                }
            }
            Err(step_err) => {
                let fail_input = FailWorkflowModelHandoffInput {
                    claim_id: claimed.claim.claim_id.clone(),
                    lease_owner: self.lease_owner.clone(),
                    error_code: step_err.code.clone(),
                    uncertain_dispatch: step_err.uncertain_dispatch,
                    is_recovery: false,
                    now_ms: finish_now,
                };
                let db_fail = Arc::clone(&self.db);
                let _ = run_db(&db_fail, move |db| {
                    db.fail_workflow_model_handoff(&fail_input)
                })
                .await;
                sync_db_events_and_notify(&self.db, &self.realtime).await;
                Err(WorkflowExecutorError::StepFailed(step_err))
            }
        }
    }

    pub async fn drain_pending_handoffs(&self, limit: usize, now_ms: i64) -> usize {
        let ready = self.list_ready_handoff_requests(limit, now_ms).await;
        let mut processed = 0usize;
        for req in ready {
            if self.execute_handoff(req).await.is_ok() {
                processed += 1;
            }
        }
        processed
    }

    async fn list_ready_handoff_requests(
        &self,
        limit: usize,
        now_ms: i64,
    ) -> Vec<ExecuteHandoffRequest> {
        let db_list = Arc::clone(&self.db);
        let pending = run_db(&db_list, move |db| {
            list_pending_model_handoffs(db, limit, now_ms)
        })
        .await
        .unwrap_or_default();
        let mut ready = Vec::new();
        for item in pending {
            let item_now = now_millis().max(now_ms);
            let (owner_approval_id, review_payload_sha256) =
                if item.kind == ModelHandoffKind::Review {
                    let db_ap = Arc::clone(&self.db);
                    let bid = item.bot_id.clone();
                    let rid = item.workflow_run_id.clone();
                    let hid = item.handoff_id.clone();
                    let found = run_db(&db_ap, move |db| {
                        find_approved_review_approval_id(db, &bid, &rid, &hid, item_now)
                    })
                    .await
                    .ok()
                    .flatten();
                    let Some((aid, sha)) = found else {
                        continue;
                    };
                    (Some(aid), Some(sha))
                } else {
                    (None, None)
                };
            ready.push(ExecuteHandoffRequest {
                workflow_run_id: item.workflow_run_id,
                handoff_id: item.handoff_id,
                generation: item.generation,
                owner_approval_id,
                review_payload_sha256,
                lease_ttl_ms: DEFAULT_MODEL_HANDOFF_LEASE_TTL_MS,
                now_ms: item_now,
            });
        }
        ready
    }

    pub async fn recover_expired_unclaimed_handoffs(
        &self,
        now_ms: i64,
        limit: usize,
    ) -> Result<usize, DbError> {
        let cap = limit.clamp(1, 100) as i64;
        let db_exp = Arc::clone(&self.db);
        let transitioned = run_db(&db_exp, move |db| {
            let has_expired = db.try_with_conn_maintenance(|conn| {
                conn.query_row(
                    EXPIRED_UNCLAIMED_HANDOFF_EXISTS_SQL,
                    params![now_ms],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(DbError::from)
            })?;
            if has_expired == Some(false) {
                return Ok(0);
            }
            db.with_conn(|conn| {
                if has_expired.is_none() {
                    let exists: bool = conn.query_row(
                        EXPIRED_UNCLAIMED_HANDOFF_EXISTS_SQL,
                        params![now_ms],
                        |r| r.get(0),
                    )?;
                    if !exists {
                        return Ok(0);
                    }
                }
                with_immediate_tx(conn, |tx| {
                    let mut stmt = tx.prepare(
                        "SELECT h.handoff_id, h.workflow_run_id, h.step_index \
                         FROM workflow_handoffs h \
                         JOIN workflow_runs r ON r.workflow_run_id = h.workflow_run_id \
                         WHERE h.kind IN ('ai', 'review') \
                           AND h.state IN ('queued', 'dispatched') \
                           AND h.deadline_at <= ?1 \
                           AND r.status = 'WAITING_HANDOFF' \
                           AND h.step_index = r.current_step_index \
                           AND NOT EXISTS ( \
                             SELECT 1 FROM workflow_model_handoff_claims c \
                             WHERE c.workflow_run_id = h.workflow_run_id \
                               AND c.step_index = h.step_index \
                               AND c.generation = h.generation \
                           ) \
                         ORDER BY h.deadline_at ASC LIMIT ?2",
                    )?;
                    let rows: Vec<(String, String, i64)> = stmt
                        .query_map(params![now_ms, cap], |r| {
                            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut count = 0usize;
                    for (hid, rid, step_idx) in rows {
                        let changed = tx.execute(
                            "UPDATE workflow_handoffs SET state = 'expired', updated_at = ?2 \
                             WHERE handoff_id = ?1 AND state IN ('queued', 'dispatched')",
                            params![hid, now_ms],
                        )?;
                        if changed == 1 {
                            tx.execute(
                                "UPDATE workflow_runs \
                                 SET status = 'NEEDS_YOU', state_seq = state_seq + 1, updated_at = ?2 \
                                 WHERE workflow_run_id = ?1 AND status = 'WAITING_HANDOFF' AND current_step_index = ?3",
                                params![rid, now_ms, step_idx],
                            )?;
                            count += 1;
                        }
                    }
                    Ok(count)
                })
            })
        })
        .await?;
        if transitioned > 0 {
            sync_db_events_and_notify(&self.db, &self.realtime).await;
        }
        Ok(transitioned)
    }

    pub async fn recover_stale_handoffs(
        &self,
        stale_before_ms: Option<i64>,
        limit: usize,
        now_ms: i64,
    ) -> Result<Vec<WorkflowModelHandoffClaimRecord>, DbError> {
        let db_rec = Arc::clone(&self.db);
        let stale = run_db(&db_rec, move |db| {
            db.list_recoverable_workflow_model_handoffs(stale_before_ms, limit)
        })
        .await?;
        let mut recovered = Vec::new();
        for claim in stale {
            let input = FailWorkflowModelHandoffInput {
                claim_id: claim.claim_id.clone(),
                lease_owner: self.lease_owner.clone(),
                error_code: "workflow_handoff_recovered_uncertain".to_string(),
                uncertain_dispatch: true,
                is_recovery: true,
                now_ms: now_ms.max(claim.lease_expires_at),
            };
            let db_fail = Arc::clone(&self.db);
            if let Ok(rec) =
                run_db(&db_fail, move |db| db.fail_workflow_model_handoff(&input)).await
            {
                recovered.push(rec);
            }
        }
        if !recovered.is_empty() {
            sync_db_events_and_notify(&self.db, &self.realtime).await;
        }
        Ok(recovered)
    }
}

fn capture_workflow_cursor_and_subscribe(
    db: &DeskDb,
    realtime: &Batch4State,
) -> (
    crate::workflow_runtime::triggers::WorkflowTriggerCursors,
    tokio::sync::broadcast::Receiver<crate::event_hub::RealtimeEvent>,
) {
    let subscribed_at_ts = chrono::Utc::now().to_rfc3339();
    let initial_seq = db.head_seq().ok();
    let event_rx = realtime.subscribe();
    (
        crate::workflow_runtime::triggers::WorkflowTriggerCursors::from_boot_capture(
            initial_seq,
            subscribed_at_ts,
        ),
        event_rx,
    )
}

async fn handle_workflow_live_event(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    cursors: &mut crate::workflow_runtime::triggers::WorkflowTriggerCursors,
    ev: crate::event_hub::RealtimeEvent,
    ev_now: i64,
) -> bool {
    if matches!(
        cursors.event_cursor,
        crate::workflow_runtime::triggers::WorkflowEventCursor::Uninitialized { .. }
    ) {
        if ev.seq > 0 {
            cursors.record_uninitialized_live_seq(ev.seq);
            let _ = crate::workflow_runtime::triggers::replay_workflow_events_from_cursor(
                db, realtime, cursors, ev_now,
            )
            .await;
            return true;
        }
    } else if let Some(last_seq) = cursors.last_event_seq()
        && ev.seq > 0
        && ev.seq <= last_seq
    {
        return false;
    }
    if ev.event_type == "bot.chat.message"
        && ev
            .payload
            .get("conversationId")
            .and_then(Value::as_str)
            .is_some_and(|cid| cid.starts_with("wf-run-") || cid.starts_with("webhook-"))
    {
        cursors.advance_event_seq_if_synced(ev.seq);
        return false;
    }
    let origin_run = ev.payload.get("workflowRunId").and_then(Value::as_str);
    let scope = ev.payload.get("projectId").and_then(Value::as_str);
    match crate::workflow_runtime::triggers::dispatch_workflow_event_trigger(
        db,
        realtime,
        crate::workflow_runtime::triggers::WorkflowTriggerEvent {
            event_id: format!("db:{}", ev.seq),
            event_type: ev.event_type,
            scope_project_id: scope.map(ToString::to_string),
            origin_workflow_run_id: origin_run.map(ToString::to_string),
            payload: ev.payload,
            occurred_at_ms: ev_now,
        },
    )
    .await
    {
        Ok(_) => {
            cursors.advance_event_seq_if_synced(ev.seq);
        }
        Err(_) => {
            cursors.mark_needs_replay();
        }
    }
    true
}

pub fn spawn_workflow_runtime(
    db: Arc<DeskDb>,
    state: Arc<Batch3State>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let bots_root = data_dir.join("bots");
    let make_real_runner = || {
        Arc::new(RealBotWorkflowStepRunner::new(BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state.bot),
            realtime: Arc::clone(&realtime),
            data_dir: data_dir.clone(),
        })) as Arc<dyn WorkflowStepRunner>
    };
    #[cfg(any(test, feature = "test-support"))]
    struct DynamicWorkflowRunner {
        state: Arc<Batch3State>,
        fallback: Arc<dyn WorkflowStepRunner>,
    }
    #[cfg(any(test, feature = "test-support"))]
    impl WorkflowStepRunner for DynamicWorkflowRunner {
        fn execute_step<'a>(
            &'a self,
            request: &'a WorkflowStepExecutionRequest,
        ) -> WorkflowStepFuture<'a> {
            Box::pin(async move {
                let runner = self
                    .state
                    .test_workflow_step_runner
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone()
                    .unwrap_or_else(|| Arc::clone(&self.fallback));
                runner.execute_step(request).await
            })
        }
    }
    let runner: Arc<dyn WorkflowStepRunner> = {
        #[cfg(any(test, feature = "test-support"))]
        {
            Arc::new(DynamicWorkflowRunner {
                state: Arc::clone(&state),
                fallback: make_real_runner(),
            })
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            make_real_runner()
        }
    };
    let executor = Arc::new(
        WorkflowExecutor::new(
            Arc::clone(&db),
            Arc::clone(&realtime),
            bots_root,
            runner,
            format!("wf-exec-{}", new_uuid()),
        )
        .with_cancel_registry(Arc::clone(&state.bot.workflow_run_cancels)),
    );
    let notify = Arc::clone(&state.bot.workflow_notify);
    let (mut cursors, mut event_rx) = capture_workflow_cursor_and_subscribe(&db, &realtime);
    let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_WORKFLOW_STEPS));
    let in_flight: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));

    struct WorkflowInFlightGuard {
        set: Arc<Mutex<HashSet<String>>>,
        key: String,
    }
    impl Drop for WorkflowInFlightGuard {
        fn drop(&mut self) {
            self.set
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&self.key);
        }
    }

    let spawn_ready = |exec: &Arc<WorkflowExecutor>,
                       sem: &Arc<Semaphore>,
                       in_flight: &Arc<Mutex<HashSet<String>>>,
                       requests: Vec<ExecuteHandoffRequest>| {
        for mut req in requests {
            let key = format!("{}:{}", req.workflow_run_id, req.handoff_id);
            {
                let mut set = in_flight.lock().unwrap_or_else(|p| p.into_inner());
                if !set.insert(key.clone()) {
                    continue;
                }
            }
            let exec_c = Arc::clone(exec);
            let sem_c = Arc::clone(sem);
            let inflight_c = Arc::clone(in_flight);
            tokio::spawn(async move {
                let _guard = WorkflowInFlightGuard {
                    set: inflight_c,
                    key,
                };
                let _permit = sem_c.acquire().await;
                req.now_ms = now_millis();
                let _ = exec_c.execute_handoff(req).await;
            });
        }
    };

    tokio::spawn(async move {
        let boot_now = now_millis();
        let _ = executor.recover_stale_handoffs(None, 100, boot_now).await;
        let _ = executor
            .recover_expired_unclaimed_handoffs(boot_now, 100)
            .await;
        let ready = executor.list_ready_handoff_requests(50, boot_now).await;
        spawn_ready(&executor, &sem, &in_flight, ready);

        let mut ticker = tokio::time::interval(Duration::from_secs(WORKFLOW_RUNTIME_POLL_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        let mut events_open = true;

        loop {
            tokio::select! {
                _ = notify.notified() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    let now = now_millis();
                    let ready = executor.list_ready_handoff_requests(50, now).await;
                    spawn_ready(&executor, &sem, &in_flight, ready);
                }
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    let now = now_millis();
                    let _ = executor.recover_stale_handoffs(Some(now), 100, now).await;
                    let _ = executor.recover_expired_unclaimed_handoffs(now, 100).await;
                    let _ = crate::workflow_runtime::triggers::evaluate_workflow_triggers_tick(
                        &db,
                        &realtime,
                        &mut cursors,
                        now,
                    )
                    .await;
                    let ready = executor.list_ready_handoff_requests(50, now).await;
                    spawn_ready(&executor, &sem, &in_flight, ready);
                }
                ev_res = event_rx.recv(), if events_open => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    match ev_res {
                        Ok(ev) => {
                            let ev_now = now_millis();
                            if handle_workflow_live_event(
                                &db,
                                &realtime,
                                &mut cursors,
                                ev,
                                ev_now,
                            )
                            .await
                            {
                                let ready = executor.list_ready_handoff_requests(50, ev_now).await;
                                spawn_ready(&executor, &sem, &in_flight, ready);
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            let now = now_millis();
                            cursors.mark_needs_replay();
                            let _ = crate::workflow_runtime::triggers::replay_workflow_events_from_cursor(
                                &db,
                                &realtime,
                                &mut cursors,
                                now,
                            )
                            .await;
                            let ready = executor.list_ready_handoff_requests(50, now).await;
                            spawn_ready(&executor, &sem, &in_flight, ready);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                            events_open = false;
                        }
                    }
                }
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workflow_run_status_check_fails_closed_on_missing_row_and_db_error() {
        assert!(workflow_run_status_cancel_error(Ok(Some("RUNNING".to_string()))).is_none());
        let cancelled = workflow_run_status_cancel_error(Ok(Some("CANCELLED".to_string())))
            .expect("cancelled status must block execution");
        assert_eq!(cancelled.code, "workflow_run_cancelled");
        assert!(!cancelled.uncertain_dispatch);

        let missing = workflow_run_status_cancel_error(Ok(None))
            .expect("missing workflow_run row must block execution");
        assert_eq!(missing.code, "workflow_run_cancelled");
        assert!(!missing.uncertain_dispatch);

        let db_err = workflow_run_status_cancel_error(Err(DbError::InvalidInput {
            code: "db_failed",
            message: "forced".to_string(),
        }))
        .expect("db error must block execution fail-closed");
        assert_eq!(db_err.code, "workflow_cancel_check_failed");
        assert!(db_err.uncertain_dispatch);
    }

    struct NoopWorkflowRunner;

    impl WorkflowStepRunner for NoopWorkflowRunner {
        fn execute_step<'a>(
            &'a self,
            request: &'a WorkflowStepExecutionRequest,
        ) -> WorkflowStepFuture<'a> {
            let generation = request.generation;
            Box::pin(async move {
                Ok(crate::workflow_runtime::WorkflowStepResult::ai(
                    generation,
                    "noop",
                    json!({}),
                ))
            })
        }
    }

    #[tokio::test]
    async fn recover_expired_unclaimed_handoffs_skips_write_tx_when_empty_and_recovers_expired() {
        use af_desk_db::rusqlite::hooks::{
            AuthAction, AuthContext, Authorization, TransactionOperation,
        };

        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = Arc::new(Batch4State::default());
        let exec = WorkflowExecutor::new(
            Arc::clone(&db),
            Arc::clone(&rt),
            PathBuf::from("/tmp/af-wf-exp"),
            Arc::new(NoopWorkflowRunner),
            "exec-exp-test",
        );

        let begins = Arc::new(AtomicU64::new(0));
        let b = Arc::clone(&begins);
        db.with_conn(|conn| {
            conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                if matches!(
                    ctx.action,
                    AuthAction::Transaction {
                        operation: TransactionOperation::Begin
                    }
                ) {
                    b.fetch_add(1, Ordering::Relaxed);
                }
                Authorization::Allow
            }))?;
            Ok(())
        })
        .expect("authorizer");

        std::thread::sleep(Duration::from_millis(25));
        let idle_before = db.idle_millis();
        let now = now_millis();
        assert_eq!(
            exec.recover_expired_unclaimed_handoffs(now, 10)
                .await
                .expect("empty recover"),
            0
        );
        assert!(db.idle_millis() >= idle_before);
        assert_eq!(begins.load(Ordering::Relaxed), 0);

        let steps_json = json!([
            { "kind": "ai", "stepName": "exp", "goalPrompt": "test", "outputKey": "out" }
        ]);
        let started = db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, policy_epoch, created_at, updated_at) \
                     VALUES ('bot-exp', 'bot-exp', 'Exp Bot', 'specialist', 'assistant', ?1, 'active', 1, ?2, ?2)",
                    params![sha256_lower_hex(b"bot-exp"), now],
                )?;
                Ok(())
            })
            .and_then(|()| {
                let wf = db.create_bot_workflow_definition(
                    "bot-exp",
                    &json!({
                        "name": "Exp",
                        "enabled": true,
                        "trigger": { "type": "manual" },
                        "steps": steps_json,
                    }),
                )?;
                let wf_id = wf["workflowId"].as_str().expect("wf_id").to_string();
                db.start_bot_workflow_run_with_delegate_af(
                    "bot-exp",
                    &wf_id,
                    &json!({ "dryRun": false }),
                )
            })
            .expect("seed workflow run");
        let run_id = started["workflowRun"]["workflowRunId"]
            .as_str()
            .expect("run_id")
            .to_string();
        let hid = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid")
            .to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE workflow_handoffs SET deadline_at = ?2 WHERE handoff_id = ?1",
                params![hid, now - 1_000],
            )?;
            Ok(())
        })
        .expect("set past deadline");

        begins.store(0, Ordering::Relaxed);
        assert_eq!(
            exec.recover_expired_unclaimed_handoffs(now, 10)
                .await
                .expect("recover expired"),
            1
        );
        assert!(begins.load(Ordering::Relaxed) >= 1);
        let trace = db.list_workflow_steps(&run_id).expect("trace");
        assert_eq!(trace["workflowRun"]["status"], "NEEDS_YOU");
        assert_eq!(trace["handoffs"][0]["state"], "expired");
    }

    #[tokio::test]
    async fn handle_workflow_live_event_keeps_cursor_when_replay_needed_or_dispatch_fails() {
        use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};

        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let rt = Arc::new(Batch4State::default());
        let mut cursors =
            crate::workflow_runtime::triggers::WorkflowTriggerCursors::from_boot_capture(
                Some(10),
                String::new(),
            );
        cursors.event_cursor = crate::workflow_runtime::triggers::WorkflowEventCursor::Synced(10);

        let block_reads = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let block_c = Arc::clone(&block_reads);
        db.with_conn(|conn| {
            let _ = conn.authorizer(Some(move |ctx: AuthContext<'_>| {
                if block_c.load(Ordering::SeqCst)
                    && matches!(
                        ctx.action,
                        AuthAction::Read {
                            table_name: "workflow_definitions",
                            column_name: "workflow_id"
                        }
                    )
                {
                    return Authorization::Deny;
                }
                Authorization::Allow
            }));
            Ok(())
        })
        .expect("set authorizer");

        let mk = |seq: i64, event_type: &str, payload: Value| crate::event_hub::RealtimeEvent {
            seq,
            event_type: event_type.to_string(),
            bot_id: None,
            session_id: None,
            payload,
        };

        handle_workflow_live_event(&db, &rt, &mut cursors, mk(11, "noop.ev", json!({})), 100).await;
        assert!(cursors.needs_event_replay());
        assert_eq!(cursors.last_event_seq(), Some(10));

        block_reads.store(false, Ordering::SeqCst);
        handle_workflow_live_event(&db, &rt, &mut cursors, mk(12, "noop.ev", json!({})), 100).await;
        assert!(cursors.needs_event_replay());
        assert_eq!(cursors.last_event_seq(), Some(10));

        handle_workflow_live_event(
            &db,
            &rt,
            &mut cursors,
            mk(
                13,
                "bot.chat.message",
                json!({ "conversationId": "wf-run-123" }),
            ),
            100,
        )
        .await;
        assert!(cursors.needs_event_replay());
        assert_eq!(cursors.last_event_seq(), Some(10));

        cursors.event_cursor = crate::workflow_runtime::triggers::WorkflowEventCursor::Synced(10);
        assert!(
            !handle_workflow_live_event(&db, &rt, &mut cursors, mk(10, "noop.ev", json!({})), 100)
                .await
        );
        assert_eq!(cursors.last_event_seq(), Some(10));

        assert!(
            handle_workflow_live_event(&db, &rt, &mut cursors, mk(14, "noop.ev", json!({})), 100)
                .await
        );
        assert_eq!(cursors.last_event_seq(), Some(14));
    }

    #[tokio::test]
    async fn uninitialized_cursor_keeps_stored_event_not_yet_received_and_skips_preboot() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let boot = chrono::Utc::now();
        let preboot_ts = (boot - chrono::Duration::seconds(60)).to_rfc3339();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'preboot', '{}', ?1)",
                [preboot_ts],
            )?;
            Ok(())
        })
        .expect("insert preboot event");
        db.append_event(None, "afterboot", &json!({}))
            .expect("append afterboot event");
        let mut cursors =
            crate::workflow_runtime::triggers::WorkflowTriggerCursors::from_boot_capture(
                None,
                boot.to_rfc3339(),
            );
        assert_eq!(cursors.last_event_seq(), None);
        let init_seq = crate::workflow_runtime::triggers::ensure_workflow_event_cursor_initialized(
            &db,
            &mut cursors,
        )
        .await
        .expect("init seq");
        assert_eq!(init_seq, 1);
        assert!(cursors.needs_event_replay());
        assert_eq!(cursors.last_event_seq(), Some(1));
    }

    fn seed_event_workflow_db(bot_id: &str, event_name: &str) -> (Arc<DeskDb>, String, i64) {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let now = now_millis();
        let watermark = now - 10_000;
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, policy_epoch, created_at, updated_at) \
                 VALUES (?1, ?1, 'Event Bot', 'specialist', 'assistant', ?2, 'active', 1, ?3, ?3)",
                params![bot_id, sha256_lower_hex(bot_id.as_bytes()), watermark],
            )?;
            Ok(())
        })
        .expect("seed bot");
        let wf = db
            .create_bot_workflow_definition(
                bot_id,
                &json!({
                    "name": "Event WF",
                    "enabled": true,
                    "trigger": { "type": "event", "event": event_name },
                    "steps": [
                        { "kind": "ai", "stepName": "s1", "goalPrompt": "test", "outputKey": "out" }
                    ],
                }),
            )
            .expect("create workflow");
        let wf_id = wf["workflowId"].as_str().expect("wf_id").to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE workflow_definitions SET created_at = ?2, updated_at = ?2 WHERE workflow_id = ?1",
                params![wf_id, watermark],
            )?;
            Ok(())
        })
        .expect("rewind watermark");
        (db, wf_id, now)
    }

    #[tokio::test]
    async fn boot_capture_replays_skipped_event_once_on_first_tick() {
        let (db, wf_id, now) = seed_event_workflow_db("bot-boot-replay", "issue.opened");
        let rt = Arc::new(Batch4State::default());
        let (mut cursors, _rx) = capture_workflow_cursor_and_subscribe(&db, &rt);

        let seq1 = db
            .append_event(None, "issue.opened", &json!({ "n": 1 }))
            .expect("append seq1");
        let seq2 = db
            .append_event(None, "issue.opened", &json!({ "n": 2 }))
            .expect("append seq2");

        let delivered = handle_workflow_live_event(
            &db,
            &rt,
            &mut cursors,
            crate::event_hub::RealtimeEvent {
                seq: seq2,
                event_type: "issue.opened".to_string(),
                bot_id: None,
                session_id: None,
                payload: json!({ "n": 2 }),
            },
            now,
        )
        .await;
        assert!(delivered);

        crate::workflow_runtime::triggers::evaluate_workflow_triggers_tick(
            &db,
            &rt,
            &mut cursors,
            now,
        )
        .await
        .expect("tick");

        let mut fired_event_ids: Vec<String> = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT state_json FROM workflow_runs WHERE workflow_id = ?1 ORDER BY rowid ASC",
                )?;
                let rows = stmt
                    .query_map([wf_id.as_str()], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows
                    .into_iter()
                    .filter_map(|raw| {
                        serde_json::from_str::<Value>(&raw).ok().and_then(|v| {
                            v["trigger"]["eventId"].as_str().map(ToString::to_string)
                        })
                    })
                    .collect())
            })
            .expect("fired event ids");
        fired_event_ids.sort();
        let mut expected = vec![format!("db:{seq1}"), format!("db:{seq2}")];
        expected.sort();
        assert_eq!(fired_event_ids, expected);
    }

    #[tokio::test]
    async fn needs_replay_skips_live_events_at_or_below_cursor() {
        let (db, _wf_id, now) = seed_event_workflow_db("bot-replay-skip", "issue.opened");
        let rt = Arc::new(Batch4State::default());
        let seq_before = db
            .append_event(None, "issue.opened", &json!({ "n": 1 }))
            .expect("append before");
        let seq_at = db
            .append_event(None, "issue.opened", &json!({ "n": 2 }))
            .expect("append at");

        let (mut cursors, _rx) = capture_workflow_cursor_and_subscribe(&db, &rt);
        assert_eq!(
            cursors.event_cursor,
            crate::workflow_runtime::triggers::WorkflowEventCursor::NeedsReplay(seq_at)
        );

        for seq in [seq_before, seq_at] {
            let handled = handle_workflow_live_event(
                &db,
                &rt,
                &mut cursors,
                crate::event_hub::RealtimeEvent {
                    seq,
                    event_type: "issue.opened".to_string(),
                    bot_id: None,
                    session_id: None,
                    payload: json!({ "n": seq }),
                },
                now,
            )
            .await;
            assert!(
                !handled,
                "seq {seq} must be skipped in NeedsReplay({seq_at})"
            );
        }
        assert!(
            db.list_workflow_runs(Some("bot-replay-skip"))
                .expect("runs")
                .is_empty()
        );
    }
}
