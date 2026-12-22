use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::migrate::DbError;
use af_desk_db::rusqlite::{OptionalExtension, params};
use af_desk_db::write::{new_uuid, now_millis, sha256_lower_hex};
use af_desk_db::{
    BotWorkflowModelHandoffStore, ClaimWorkflowModelHandoffInput, DeskDb,
    FailWorkflowModelHandoffInput, FinishWorkflowModelHandoffInput,
    FinishWorkflowModelHandoffOutcome, ModelHandoffKind, WorkflowModelHandoffClaimRecord,
};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, BotTurnOutcome, apply_workflow_turn_options,
    execute_bot_turn_with_gate, prepare_bot_chat_turn, register_active_bot_turn,
    resolve_bot_provider_target,
};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::routes_batch1::run_db;
use crate::routes_batch3::Batch3State;
use crate::workflow_runtime::skills::{
    build_workflow_skill_audit_records, format_workflow_step_prompt,
    resolve_and_verify_workflow_skills,
};
use crate::workflow_runtime::types::{
    DEFAULT_MODEL_HANDOFF_LEASE_TTL_MS, WorkflowRuntimeGate, WorkflowStepExecutionRequest,
    WorkflowStepFuture, WorkflowStepRunError, WorkflowStepRunner, validate_and_parse_step_output,
};

const WORKFLOW_RUNTIME_POLL_SECS: u64 = 5;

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
                            "provider_timeout" | "turn_cancelled" | "process_exited_abnormally"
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
        let tx = conn.unchecked_transaction()?;
        let run_row: Option<(String, String, i64)> = tx
            .query_row(
                "SELECT status, bot_id, policy_epoch FROM workflow_runs \
                 WHERE workflow_run_id = ?1 LIMIT 1",
                [workflow_run_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((run_status, run_bot_id, policy_epoch)) = run_row else {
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
                policy_epoch,
                now_ms,
                expires_at,
                actor,
            ],
        )?;
        tx.commit()?;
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
}

pub struct WorkflowExecutor {
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    bots_root: PathBuf,
    runner: Arc<dyn WorkflowStepRunner>,
    lease_owner: String,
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
        }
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

        let db_meta = Arc::clone(&self.db);
        let rid_meta = req.workflow_run_id.clone();
        let bots_root = self.bots_root.clone();
        let pinned_skills = run_db(&db_meta, move |db| {
            let (bot_id, workflow_id): (String, String) = db.with_conn(|conn| {
                conn.query_row(
                    "SELECT bot_id, workflow_id FROM workflow_runs WHERE workflow_run_id = ?1 LIMIT 1",
                    [&rid_meta],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(DbError::from)
            })?;
            let skill_ids = load_workflow_skill_ids(db, &bot_id, &workflow_id)?;
            resolve_and_verify_workflow_skills(db, &bots_root, &bot_id, &skill_ids)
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

        let skill_audit = build_workflow_skill_audit_records(&pinned_skills);
        let skill_pairs: Vec<(String, String)> = pinned_skills
            .iter()
            .map(|s| (s.skill_id.clone(), s.instructions_md.clone()))
            .collect();
        let prompt = format_workflow_step_prompt(
            claimed.claim.kind.as_str(),
            &claimed.step_name,
            claimed.claim.generation,
            &claimed.goal_json,
            &claimed.state_json,
            claimed.taint,
            claimed.authority_ceiling,
            &pinned_skills,
        );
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

        let runner_res = self
            .runner
            .execute_step(&step_req)
            .await
            .and_then(|res| res.validate_for_claim(expected_kind, claimed.claim.generation));

        let finish_now = now_millis().max(req.now_ms);
        match runner_res {
            Ok(valid) => {
                let output_with_skills =
                    WorkflowRuntimeGate::inject_skill_audit_into_output(valid.output, &skill_audit);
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
                let outcome = run_db(&db_finish, move |db| {
                    db.finish_workflow_model_handoff(&finish_input)
                })
                .await?;
                sync_db_events_and_notify(&self.db, &self.realtime).await;
                Ok(outcome)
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
        let db_list = Arc::clone(&self.db);
        let pending = run_db(&db_list, move |db| {
            list_pending_model_handoffs(db, limit, now_ms)
        })
        .await
        .unwrap_or_default();
        let mut processed = 0usize;
        for item in pending {
            let (owner_approval_id, review_payload_sha256) =
                if item.kind == ModelHandoffKind::Review {
                    let db_ap = Arc::clone(&self.db);
                    let bid = item.bot_id.clone();
                    let rid = item.workflow_run_id.clone();
                    let hid = item.handoff_id.clone();
                    let found = run_db(&db_ap, move |db| {
                        find_approved_review_approval_id(db, &bid, &rid, &hid, now_ms)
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
            let req = ExecuteHandoffRequest {
                workflow_run_id: item.workflow_run_id,
                handoff_id: item.handoff_id,
                generation: item.generation,
                owner_approval_id,
                review_payload_sha256,
                lease_ttl_ms: DEFAULT_MODEL_HANDOFF_LEASE_TTL_MS,
                now_ms,
            };
            if self.execute_handoff(req).await.is_ok() {
                processed += 1;
            }
        }
        processed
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
            state: Arc::clone(&state),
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
    let executor = Arc::new(WorkflowExecutor::new(
        Arc::clone(&db),
        Arc::clone(&realtime),
        bots_root,
        runner,
        format!("wf-exec-{}", new_uuid()),
    ));
    let notify = Arc::clone(&state.workflow_notify);
    let mut event_rx = realtime.subscribe();

    tokio::spawn(async move {
        let mut cursors = crate::workflow_runtime::triggers::WorkflowTriggerCursors::new();
        if let Ok(max_seq) = run_db(&db, |d| {
            d.with_conn(|conn| {
                conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| {
                    r.get::<_, i64>(0)
                })
                .map_err(DbError::from)
            })
        })
        .await
        {
            cursors.last_event_seq = max_seq;
        }
        let boot_now = now_millis();
        let _ = executor
            .recover_stale_handoffs(Some(boot_now), 100, boot_now)
            .await;
        let _ = executor.drain_pending_handoffs(50, boot_now).await;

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
                    let _ = executor.drain_pending_handoffs(50, now).await;
                }
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    let now = now_millis();
                    let _ = crate::workflow_runtime::triggers::evaluate_workflow_triggers_tick(
                        &db,
                        &realtime,
                        &mut cursors,
                        now,
                    )
                    .await;
                    let _ = executor.drain_pending_handoffs(50, now).await;
                }
                ev_res = event_rx.recv(), if events_open => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    match ev_res {
                        Ok(ev) => {
                            let origin_run = ev.payload.get("workflowRunId").and_then(Value::as_str);
                            let scope = ev.payload.get("projectId").and_then(Value::as_str);
                            let ev_now = now_millis();
                            let _ = crate::workflow_runtime::triggers::dispatch_workflow_event_trigger(
                                &db,
                                &realtime,
                                crate::workflow_runtime::triggers::WorkflowTriggerEvent {
                                    event_id: format!("rt:{}", ev.seq),
                                    event_type: ev.event_type.clone(),
                                    scope_project_id: scope.map(ToString::to_string),
                                    origin_workflow_run_id: origin_run.map(ToString::to_string),
                                    payload: ev.payload.clone(),
                                    occurred_at_ms: ev_now,
                                },
                            )
                            .await;
                            let _ = executor.drain_pending_handoffs(50, ev_now).await;
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            let now = now_millis();
                            let _ = crate::workflow_runtime::triggers::replay_workflow_events_from_cursor(
                                &db,
                                &realtime,
                                &mut cursors,
                                now,
                            )
                            .await;
                            let _ = executor.drain_pending_handoffs(50, now).await;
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
