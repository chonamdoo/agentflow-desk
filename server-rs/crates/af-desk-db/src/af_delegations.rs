use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bot_approvals::{DeniedApproval, deny_bot_approval_on_tx};
use crate::migrate::{DbError, DeskDb};
use crate::types::BotMessagePhase;
use crate::write::{append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx};
use crate::write_bots::{ConsumeBotApprovalInput, estop_epoch_on_conn, is_estop_on_conn};

pub const AF_DELEGATION_STATUS_PENDING: &str = "PENDING";
pub const AF_DELEGATION_STATUS_SUBMITTED: &str = "SUBMITTED";
pub const AF_DELEGATION_STATUS_RUNNING: &str = "RUNNING";
pub const AF_DELEGATION_STATUS_NEEDS_YOU: &str = "NEEDS_YOU";
pub const AF_DELEGATION_STATUS_DONE_VERIFIED: &str = "DONE_VERIFIED";
pub const AF_DELEGATION_STATUS_FAILED: &str = "FAILED";
pub const AF_DELEGATION_STATUS_CANCELLED: &str = "CANCELLED";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfDelegationRecord {
    pub delegation_id: String,
    pub request_id: String,
    pub bot_id: String,
    pub run_id: String,
    pub step_id: String,
    pub repo_id: String,
    pub task_sha256: String,
    pub repeat_failed_task_key: String,
    pub taint: i64,
    pub af_run_id: Option<String>,
    pub status: String,
    pub observed_at: Option<i64>,
    pub run_done_event_sha256: Option<String>,
    pub tamper_verdict_sha256: Option<String>,
    pub receipt_json: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct CreateAfDelegationInput {
    pub delegation_id: Option<String>,
    pub request_id: String,
    pub bot_id: String,
    pub run_id: String,
    pub step_id: String,
    pub repo_id: String,
    pub task: String,
    pub taint: bool,
    pub af_run_id: Option<String>,
    pub status: String,
    pub receipt_json: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct AfDelegationApprovalConsume {
    pub approval_id: String,
    pub actor: String,
    pub payload_sha256: String,
    pub policy_epoch: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AfDelegationSubmitState {
    pub estop_epoch: Option<i64>,
    pub start_attempted: bool,
    pub submit_json: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct UpdateAfDelegationStatusInput {
    pub delegation_id: String,
    pub status: String,
    pub af_run_id: Option<String>,
    pub run_done_event_sha256: Option<String>,
    pub tamper_verdict_sha256: Option<String>,
    pub receipt_json: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfRunSeal {
    pub step_id: String,
    pub af_run_id: String,
    pub repo_id: String,
    pub head_commit_sha: String,
    pub run_done_event_sha256: String,
    pub tamper_verdict_sha256: String,
    pub scope_exec_output_sha256: String,
    pub composite_artifact_sha256: String,
    pub artifact_sha256: String,
}

#[derive(Debug, Clone)]
pub struct AfDelegationCompletion {
    pub delegation_id: String,
    pub receipt_json: Value,
    pub seal: AfRunSeal,
}

struct NormalizedStatusUpdate {
    delegation_id: String,
    status: String,
    af_run_id: Option<String>,
    run_done_sha: Option<String>,
    tamper_sha: Option<String>,
    receipt_raw: Option<String>,
}

impl NormalizedStatusUpdate {
    fn new(input: &UpdateAfDelegationStatusInput) -> Result<Self, DbError> {
        let status = input.status.trim();
        if !is_valid_af_delegation_status(status) {
            return Err(DbError::InvalidInput {
                code: "invalid_af_delegation_status",
                message: format!("Unsupported af_delegations status: {status}"),
            });
        }
        let clean = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        };
        Ok(Self {
            delegation_id: input.delegation_id.clone(),
            status: status.to_string(),
            af_run_id: clean(&input.af_run_id),
            run_done_sha: clean(&input.run_done_event_sha256),
            tamper_sha: clean(&input.tamper_verdict_sha256),
            receipt_raw: input
                .receipt_json
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
        })
    }
}

fn apply_status_update_on_tx(
    tx: &rusqlite::Connection,
    update: &NormalizedStatusUpdate,
) -> Result<(AfDelegationRecord, bool), DbError> {
    let status = update.status.as_str();
    let existing = load_af_delegation_by_id(tx, &update.delegation_id)?;
    if is_terminal_af_delegation_status(&existing.status) {
        return Ok((existing, false));
    }
    if status == AF_DELEGATION_STATUS_PENDING && existing.status != AF_DELEGATION_STATUS_PENDING {
        return Err(DbError::Conflict {
            code: "invalid_af_delegation_transition",
            message: format!(
                "Cannot revert af delegation {} from {} to PENDING",
                existing.delegation_id, existing.status
            ),
        });
    }
    if let (Some(bound), Some(incoming)) =
        (existing.af_run_id.as_deref(), update.af_run_id.as_deref())
        && bound != incoming
    {
        return Err(DbError::Conflict {
            code: "af_delegation_run_mismatch",
            message: format!(
                "Af delegation {} is bound to run {bound}, not {incoming}",
                existing.delegation_id
            ),
        });
    }
    let next_af_run_id = update.af_run_id.clone().or(existing.af_run_id);
    let next_run_done_sha = update
        .run_done_sha
        .clone()
        .or(existing.run_done_event_sha256);
    let next_tamper_sha = update.tamper_sha.clone().or(existing.tamper_verdict_sha256);
    let next_receipt_raw = match &update.receipt_raw {
        Some(raw) => Some(raw.clone()),
        None => existing
            .receipt_json
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?,
    };
    let now = now_millis();
    let changed = tx.execute(
        "UPDATE af_delegations
         SET af_run_id = ?1,
             status = ?2,
             observed_at = ?3,
             run_done_event_sha256 = ?4,
             tamper_verdict_sha256 = ?5,
             receipt_json = ?6,
             submit_json = CASE WHEN ?2 = 'PENDING' THEN submit_json ELSE NULL END
         WHERE delegation_id = ?7
           AND status NOT IN ('DONE_VERIFIED', 'FAILED', 'CANCELLED')",
        params![
            next_af_run_id,
            status,
            now,
            next_run_done_sha,
            next_tamper_sha,
            next_receipt_raw,
            update.delegation_id,
        ],
    )?;
    let updated = load_af_delegation_by_id(tx, &update.delegation_id)?;
    let transitioned = changed == 1;
    if transitioned {
        append_event_on_conn(
            tx,
            Some(&updated.repo_id),
            "af.delegation.updated",
            &json!({
                "delegationId": updated.delegation_id,
                "requestId": updated.request_id,
                "botId": updated.bot_id,
                "repoId": updated.repo_id,
                "afRunId": updated.af_run_id,
                "status": updated.status,
            }),
        )?;
    }
    Ok((updated, transitioned))
}

pub fn af_delegate_payload_sha256(repo_id: &str, raw_task: &str) -> String {
    let tuple = json!([repo_id.trim(), raw_task, ""]);
    sha256_lower_hex(tuple.to_string().as_bytes())
}

pub fn is_valid_af_delegation_status(status: &str) -> bool {
    matches!(
        status,
        AF_DELEGATION_STATUS_PENDING
            | AF_DELEGATION_STATUS_SUBMITTED
            | AF_DELEGATION_STATUS_RUNNING
            | AF_DELEGATION_STATUS_NEEDS_YOU
            | AF_DELEGATION_STATUS_DONE_VERIFIED
            | AF_DELEGATION_STATUS_FAILED
            | AF_DELEGATION_STATUS_CANCELLED
    )
}

pub fn is_terminal_af_delegation_status(status: &str) -> bool {
    matches!(
        status,
        AF_DELEGATION_STATUS_DONE_VERIFIED
            | AF_DELEGATION_STATUS_FAILED
            | AF_DELEGATION_STATUS_CANCELLED
    )
}

fn map_af_delegation_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AfDelegationRecord> {
    let receipt_raw: Option<String> = r.get(14)?;
    let receipt_json = receipt_raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    Ok(AfDelegationRecord {
        delegation_id: r.get(0)?,
        request_id: r.get(1)?,
        bot_id: r.get(2)?,
        run_id: r.get(3)?,
        step_id: r.get(4)?,
        repo_id: r.get(5)?,
        task_sha256: r.get(6)?,
        repeat_failed_task_key: r.get(7)?,
        taint: r.get(8)?,
        af_run_id: r.get(9)?,
        status: r.get(10)?,
        observed_at: r.get(11)?,
        run_done_event_sha256: r.get(12)?,
        tamper_verdict_sha256: r.get(13)?,
        receipt_json,
    })
}

fn load_af_delegation_by_id(
    conn: &rusqlite::Connection,
    delegation_id: &str,
) -> Result<AfDelegationRecord, DbError> {
    conn.query_row(
        "SELECT delegation_id, request_id, bot_id, run_id, step_id, repo_id,
                task_sha256, repeat_failed_task_key, taint, af_run_id, status,
                observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json
         FROM af_delegations
         WHERE delegation_id = ?1
         LIMIT 1",
        [delegation_id],
        map_af_delegation_row,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "af_delegation_not_found",
        message: format!("No af delegation {delegation_id}"),
    })
}

fn load_submit_state(
    conn: &rusqlite::Connection,
    delegation_id: &str,
) -> Result<AfDelegationSubmitState, DbError> {
    let (estop_epoch, attempted, submit_raw): (Option<i64>, i64, Option<String>) = conn
        .query_row(
            "SELECT estop_epoch, start_attempted, submit_json FROM af_delegations
             WHERE delegation_id = ?1 LIMIT 1",
            [delegation_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "af_delegation_not_found",
            message: format!("No af delegation {delegation_id}"),
        })?;
    Ok(AfDelegationSubmitState {
        estop_epoch,
        start_attempted: attempted != 0,
        submit_json: submit_raw
            .as_deref()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok()),
    })
}

impl DeskDb {
    pub fn create_af_delegation(
        &self,
        input: &CreateAfDelegationInput,
    ) -> Result<AfDelegationRecord, DbError> {
        self.create_af_delegation_inner(input, None, None)
    }

    pub fn submit_af_delegation(
        &self,
        input: &CreateAfDelegationInput,
        submit_json: &Value,
        approval: Option<&AfDelegationApprovalConsume>,
    ) -> Result<AfDelegationRecord, DbError> {
        if input.request_id.trim()
            != af_protocol::af_delegation_request_id(input.run_id.trim(), input.step_id.trim())
        {
            return Err(DbError::InvalidInput {
                code: "invalid_af_delegation_request_id",
                message: "requestId must be the UUIDv5 of runId and stepId".to_string(),
            });
        }
        self.create_af_delegation_inner(input, Some(submit_json), approval)
    }

    fn create_af_delegation_inner(
        &self,
        input: &CreateAfDelegationInput,
        submit_json: Option<&Value>,
        approval: Option<&AfDelegationApprovalConsume>,
    ) -> Result<AfDelegationRecord, DbError> {
        let request_id = input.request_id.trim();
        let bot_id = input.bot_id.trim();
        let run_id = input.run_id.trim();
        let step_id = input.step_id.trim();
        let repo_id = input.repo_id.trim();
        let status = input.status.trim();
        if request_id.is_empty()
            || bot_id.is_empty()
            || run_id.is_empty()
            || step_id.is_empty()
            || repo_id.is_empty()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_af_delegation",
                message: "requestId, botId, runId, stepId, and repoId are required".to_string(),
            });
        }
        if !is_valid_af_delegation_status(status) {
            return Err(DbError::InvalidInput {
                code: "invalid_af_delegation_status",
                message: format!("Unsupported af_delegations status: {status}"),
            });
        }
        if status == AF_DELEGATION_STATUS_DONE_VERIFIED {
            return Err(DbError::InvalidInput {
                code: "done_verified_requires_seal",
                message: "DONE_VERIFIED is written only by complete_af_delegation_verified"
                    .to_string(),
            });
        }
        let delegation_id = input
            .delegation_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("del_{}", new_uuid()));
        let task_sha256 = sha256_lower_hex(input.task.trim().as_bytes());
        let repeat_failed_task_key =
            sha256_lower_hex(format!("{repo_id}:{task_sha256}").as_bytes());
        let taint = if input.taint { 1_i64 } else { 0_i64 };
        let af_run_id = input
            .af_run_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let receipt_raw = input
            .receipt_json
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let submit_raw = submit_json.map(serde_json::to_string).transpose()?;
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if is_estop_on_conn(tx)? {
                    return Err(DbError::Forbidden {
                        code: "estop_active",
                        message: "Emergency stop is active".to_string(),
                    });
                }
                if submit_json.is_some()
                    && let Some(bot_state) = tx
                        .query_row(
                            "SELECT state FROM bots WHERE bot_id = ?1 LIMIT 1",
                            [bot_id],
                            |r| r.get::<_, String>(0),
                        )
                        .optional()?
                    && bot_state != "active"
                {
                    return Err(DbError::Conflict {
                        code: "bot_not_active",
                        message: format!("Bot {bot_id} is not active (state={bot_state})"),
                    });
                }
                let estop_epoch = estop_epoch_on_conn(tx)?;
                if let Some(consume) = approval {
                    let owner: Option<(String, String)> = tx
                        .query_row(
                            "SELECT bot_id, action_class FROM bot_approvals WHERE approval_id = ?1",
                            [&consume.approval_id],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    let Some((approval_bot, approval_class)) = owner else {
                        return Err(DbError::NotFound {
                            code: "approval_not_found",
                            message: format!("Approval {} not found", consume.approval_id),
                        });
                    };
                    if approval_bot != bot_id || approval_class != "af_delegate" {
                        return Err(DbError::Conflict {
                            code: "approval_not_bound_to_delegation",
                            message: "Approval is not an af_delegate approval of this bot"
                                .to_string(),
                        });
                    }
                    match DeskDb::consume_bot_approval_on_tx(
                        tx,
                        &ConsumeBotApprovalInput {
                            bot_id,
                            approval_id: &consume.approval_id,
                            decision: "approve",
                            run_id: Some(run_id),
                            step_id: Some(step_id),
                            expected_payload_sha256: Some(&consume.payload_sha256),
                            expected_policy_epoch: Some(consume.policy_epoch),
                            channel: None,
                            actor: &consume.actor,
                        },
                        None,
                        true,
                    ) {
                        Ok(Ok(_)) => {}
                        Ok(Err(err)) => return Ok(Err(err)),
                        Err(DbError::Conflict {
                            code:
                                code @ ("approval_already_consumed_or_mismatched"
                                | "approval_epoch_mismatch"),
                            message,
                        }) => {
                            let live: Option<(String, String)> = tx
                                .query_row(
                                    "SELECT run_id, action_id FROM bot_approvals \
                                     WHERE approval_id = ?1 AND status = 'approved' \
                                     AND consumed_at IS NULL AND expires_at > ?2",
                                    params![consume.approval_id, now],
                                    |r| Ok((r.get(0)?, r.get(1)?)),
                                )
                                .optional()?;
                            let Some((approval_run, approval_step)) = live else {
                                return Err(DbError::Conflict { code, message });
                            };
                            deny_bot_approval_on_tx(
                                tx,
                                &DeniedApproval {
                                    approval_id: &consume.approval_id,
                                    bot_id,
                                    run_id: &approval_run,
                                    action_id: &approval_step,
                                    actor: &consume.actor,
                                    reason: Some("delegation_binding_mismatch"),
                                },
                                now,
                            )?;
                            return Ok(Err(DbError::Conflict {
                                code: "approval_binding_mismatch",
                                message: "Approval is bound to another run, step, payload or policy epoch"
                                    .to_string(),
                            }));
                        }
                        Err(err) => return Err(err),
                    }
                }
                tx.execute(
                    "INSERT INTO af_delegations (
                        delegation_id, request_id, bot_id, run_id, step_id, repo_id,
                        task_sha256, repeat_failed_task_key, taint, af_run_id, status,
                        observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json,
                        estop_epoch, submit_json
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, NULL, ?13, ?14, ?15)",
                    params![
                        delegation_id,
                        request_id,
                        bot_id,
                        run_id,
                        step_id,
                        repo_id,
                        task_sha256,
                        repeat_failed_task_key,
                        taint,
                        af_run_id,
                        status,
                        now,
                        receipt_raw,
                        estop_epoch,
                        submit_raw,
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    Some(repo_id),
                    "af.delegation.created",
                    &json!({
                        "delegationId": delegation_id,
                        "requestId": request_id,
                        "botId": bot_id,
                        "repoId": repo_id,
                        "afRunId": af_run_id,
                        "status": status,
                    }),
                )?;
                Ok(Ok(load_af_delegation_by_id(tx, &delegation_id)?))
            })?
        })
    }

    pub fn get_af_delegation_submit_state(
        &self,
        delegation_id: &str,
    ) -> Result<AfDelegationSubmitState, DbError> {
        self.with_conn(|conn| load_submit_state(conn, delegation_id))
    }

    pub fn begin_af_delegation_start_attempt(
        &self,
        delegation_id: &str,
    ) -> Result<AfDelegationSubmitState, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let before = load_submit_state(tx, delegation_id)?;
                let changed = tx.execute(
                    "UPDATE af_delegations SET start_attempted = 1 \
                     WHERE delegation_id = ?1 AND status = 'PENDING'",
                    [delegation_id],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "af_delegation_not_pending",
                        message: format!("Af delegation {delegation_id} is not pending"),
                    });
                }
                Ok(before)
            })
        })
    }

    pub fn update_af_delegation_status(
        &self,
        input: &UpdateAfDelegationStatusInput,
    ) -> Result<(AfDelegationRecord, bool), DbError> {
        if input.status.trim() == AF_DELEGATION_STATUS_DONE_VERIFIED {
            return Err(DbError::InvalidInput {
                code: "done_verified_requires_seal",
                message: "DONE_VERIFIED is written only by complete_af_delegation_verified"
                    .to_string(),
            });
        }
        let normalized = NormalizedStatusUpdate::new(input)?;
        self.with_conn(|conn| with_write_tx(conn, |tx| apply_status_update_on_tx(tx, &normalized)))
    }

    pub fn complete_af_delegation_verified(
        &self,
        input: &AfDelegationCompletion,
    ) -> Result<(AfDelegationRecord, bool), DbError> {
        let seal = &input.seal;
        if seal.step_id.trim().is_empty()
            || seal.af_run_id.trim().is_empty()
            || seal.repo_id.trim().is_empty()
            || seal.head_commit_sha.trim().is_empty()
            || seal.run_done_event_sha256.trim().is_empty()
            || seal.tamper_verdict_sha256.trim().is_empty()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_af_run_seal",
                message:
                    "AfRunSeal requires non-empty stepId, afRunId, repoId, and verification hashes"
                        .to_string(),
            });
        }
        let status_update = UpdateAfDelegationStatusInput {
            delegation_id: input.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_DONE_VERIFIED.to_string(),
            af_run_id: Some(seal.af_run_id.clone()),
            run_done_event_sha256: Some(seal.run_done_event_sha256.clone()),
            tamper_verdict_sha256: Some(seal.tamper_verdict_sha256.clone()),
            receipt_json: Some(input.receipt_json.clone()),
        };
        let normalized = NormalizedStatusUpdate::new(&status_update)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = load_af_delegation_by_id(tx, &input.delegation_id)?;
                if is_terminal_af_delegation_status(&existing.status) {
                    return Ok((existing, false));
                }
                if seal.repo_id.trim() != existing.repo_id
                    || seal.step_id.trim() != existing.step_id
                {
                    return Err(DbError::Conflict {
                        code: "af_delegation_seal_mismatch",
                        message: format!(
                            "AfRunSeal does not match delegation {} repo or step",
                            existing.delegation_id
                        ),
                    });
                }
                if existing
                    .af_run_id
                    .as_deref()
                    .is_some_and(|bound| bound != seal.af_run_id.trim())
                {
                    return Err(DbError::Conflict {
                        code: "af_delegation_run_mismatch",
                        message: format!(
                            "AfRunSeal afRunId does not match delegation {}",
                            existing.delegation_id
                        ),
                    });
                }
                let (record, transitioned) = apply_status_update_on_tx(tx, &normalized)?;
                if transitioned {
                    tx.execute(
                        "INSERT INTO af_run_seals (
                            delegation_id, step_id, af_run_id, repo_id, head_commit_sha,
                            run_done_event_sha256, tamper_verdict_sha256,
                            scope_exec_output_sha256, composite_artifact_sha256,
                            artifact_sha256, sealed_at
                        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                        params![
                            record.delegation_id,
                            seal.step_id,
                            seal.af_run_id,
                            seal.repo_id,
                            seal.head_commit_sha,
                            seal.run_done_event_sha256,
                            seal.tamper_verdict_sha256,
                            seal.scope_exec_output_sha256,
                            seal.composite_artifact_sha256,
                            seal.artifact_sha256,
                            now_millis(),
                        ],
                    )?;
                }
                Ok((record, transitioned))
            })
        })
    }

    pub fn record_af_abort_outcome(
        &self,
        delegation_id: &str,
        outcome: &str,
        reason: Option<&str>,
    ) -> Result<bool, DbError> {
        if !matches!(outcome, "ok" | "failed" | "unknown") {
            return Err(DbError::InvalidInput {
                code: "invalid_af_abort_outcome",
                message: format!("Unsupported afAbort outcome: {outcome}"),
            });
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE af_delegations
                     SET receipt_json = json_set(
                         COALESCE(receipt_json, '{}'),
                         '$.afAbort', ?2,
                         '$.afAbortReason', ?3
                     )
                     WHERE delegation_id = ?1 AND status = 'CANCELLED'
                       AND json_extract(receipt_json, '$.afAbort') = 'pending'",
                    params![delegation_id, outcome, reason],
                )?;
                if changed == 1 {
                    let record = load_af_delegation_by_id(tx, delegation_id)?;
                    append_event_on_conn(
                        tx,
                        Some(&record.repo_id),
                        "af.delegation.updated",
                        &json!({
                            "delegationId": record.delegation_id,
                            "requestId": record.request_id,
                            "botId": record.bot_id,
                            "repoId": record.repo_id,
                            "afRunId": record.af_run_id,
                            "status": record.status,
                            "afAbort": outcome,
                        }),
                    )?;
                }
                Ok(changed == 1)
            })
        })
    }

    pub fn get_af_run_seal(&self, delegation_id: &str) -> Result<Option<AfRunSeal>, DbError> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT step_id, af_run_id, repo_id, head_commit_sha, run_done_event_sha256,
                            tamper_verdict_sha256, scope_exec_output_sha256,
                            composite_artifact_sha256, artifact_sha256
                     FROM af_run_seals WHERE delegation_id = ?1",
                    [delegation_id],
                    |r| {
                        Ok(AfRunSeal {
                            step_id: r.get(0)?,
                            af_run_id: r.get(1)?,
                            repo_id: r.get(2)?,
                            head_commit_sha: r.get(3)?,
                            run_done_event_sha256: r.get(4)?,
                            tamper_verdict_sha256: r.get(5)?,
                            scope_exec_output_sha256: r.get(6)?,
                            composite_artifact_sha256: r.get(7)?,
                            artifact_sha256: r.get(8)?,
                        })
                    },
                )
                .optional()?)
        })
    }

    pub fn get_af_delegation(&self, delegation_id: &str) -> Result<AfDelegationRecord, DbError> {
        self.with_conn(|conn| load_af_delegation_by_id(conn, delegation_id))
    }

    pub fn list_active_af_delegations_for_resume(
        &self,
    ) -> Result<Vec<AfDelegationRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT delegation_id, request_id, bot_id, run_id, step_id, repo_id,
                        task_sha256, repeat_failed_task_key, taint, af_run_id, status,
                        observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json
                 FROM af_delegations
                 WHERE status IN ('PENDING', 'SUBMITTED', 'RUNNING', 'NEEDS_YOU')
                 ORDER BY COALESCE(observed_at, 0) ASC, delegation_id ASC",
            )?;
            let rows = stmt
                .query_map([], map_af_delegation_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn list_af_delegations_pending_abort(&self) -> Result<Vec<AfDelegationRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT delegation_id, request_id, bot_id, run_id, step_id, repo_id,
                        task_sha256, repeat_failed_task_key, taint, af_run_id, status,
                        observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json
                 FROM af_delegations
                 WHERE status = 'CANCELLED'
                   AND json_extract(receipt_json, '$.afAbort') = 'pending'
                 ORDER BY COALESCE(observed_at, 0) ASC, delegation_id ASC",
            )?;
            let rows = stmt
                .query_map([], map_af_delegation_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn list_af_delegations(
        &self,
        repo_id: Option<&str>,
        bot_id: Option<&str>,
    ) -> Result<Vec<AfDelegationRecord>, DbError> {
        let repo_filter = repo_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let bot_filter = bot_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT delegation_id, request_id, bot_id, run_id, step_id, repo_id,
                        task_sha256, repeat_failed_task_key, taint, af_run_id, status,
                        observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json
                 FROM af_delegations
                 WHERE (?1 IS NULL OR repo_id = ?1)
                   AND (?2 IS NULL OR bot_id = ?2)
                 ORDER BY COALESCE(observed_at, 0) DESC, delegation_id DESC",
            )?;
            let rows = stmt
                .query_map(params![repo_filter, bot_filter], map_af_delegation_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn append_bot_chat_notice_message(
        &self,
        bot_id: &str,
        conversation_id: Option<&str>,
        content: &str,
        linked_run_id: Option<&str>,
        linked_project_id: Option<&str>,
    ) -> Result<Value, DbError> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Err(DbError::InvalidInput {
                code: "empty_message",
                message: "Notice message content is required".to_string(),
            });
        }
        let bot = self.get_bot(bot_id)?;
        let canonical_bot_id = bot["botId"].as_str().unwrap_or(bot_id).to_string();
        let explicit_conv_id = conversation_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let conv_id = match explicit_conv_id.as_deref() {
                    Some(cid) => {
                        let conv_purging: bool = tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'bot_conversation' AND owner_id = ?1)",
                            [cid],
                            |r| r.get(0),
                        )?;
                        if conv_purging {
                            return Err(DbError::NotFound {
                                code: "conversation_not_found",
                                message: format!("Conversation {cid} is queued for purge"),
                            });
                        }
                        cid.to_string()
                    }
                    None => crate::write_bots::resolve_default_bot_conversation_id_on_conn(
                        tx,
                        &canonical_bot_id,
                    )?,
                };
                let changed = crate::write_bots::upsert_bot_conversation_with_floor_on_conn(
                    tx,
                    &conv_id,
                    &canonical_bot_id,
                    None,
                    now,
                    true,
                )?;
                if changed == 0 {
                    return Err(DbError::Conflict {
                        code: "bot_conversation_mismatch",
                        message: "Conversation belongs to a different bot".to_string(),
                    });
                }
                let next_seq: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM bot_chat_messages WHERE conversation_id = ?1",
                    [&conv_id],
                    |r| r.get(0),
                )?;
                let message_id = new_uuid();
                tx.execute(
                    "INSERT INTO bot_chat_messages (
                        message_id, conversation_id, bot_id, seq, role, content,
                        linked_run_id, linked_project_id, phase, created_at
                     ) VALUES (?1, ?2, ?3, ?4, 'assistant', ?5, ?6, ?7, ?8, ?9)",
                    params![
                        message_id,
                        conv_id,
                        canonical_bot_id,
                        next_seq,
                        trimmed,
                        linked_run_id,
                        linked_project_id,
                        BotMessagePhase::Done.as_str(),
                        now,
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    linked_project_id,
                    "bot.chat.message",
                    &json!({
                        "botId": canonical_bot_id,
                        "conversationId": conv_id,
                        "messageId": message_id,
                    }),
                )?;
                Ok(json!({
                    "messageId": message_id,
                    "conversationId": conv_id,
                    "botId": canonical_bot_id,
                    "seq": next_seq,
                    "role": "assistant",
                    "content": trimmed,
                    "linkedRunId": linked_run_id,
                    "linkedProjectId": linked_project_id,
                    "phase": BotMessagePhase::Done.as_str(),
                    "createdAt": now,
                }))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_mem_db() -> DeskDb {
        DeskDb::open_in_memory(None).expect("open in-memory db")
    }

    #[test]
    fn af_delegation_create_update_and_list_roundtrip() {
        let db = open_mem_db();
        let created = db
            .create_af_delegation(&CreateAfDelegationInput {
                delegation_id: None,
                request_id: "11111111-1111-4111-8111-111111111111".to_string(),
                bot_id: "bot-coder".to_string(),
                run_id: "room:r1:c1".to_string(),
                step_id: "af_delegate:1".to_string(),
                repo_id: "proj-1".to_string(),
                task: "Implement feature X".to_string(),
                taint: false,
                af_run_id: Some("run-af-1".to_string()),
                status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                receipt_json: Some(json!({ "source": "room" })),
            })
            .expect("create delegation");

        assert_eq!(created.af_run_id.as_deref(), Some("run-af-1"));
        assert_eq!(created.status, AF_DELEGATION_STATUS_RUNNING);
        assert_eq!(created.task_sha256.len(), 64);

        let (updated, transitioned) = db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_NEEDS_YOU.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: Some(json!({ "desired": "done", "branch": "af/run-af-1" })),
            })
            .expect("update delegation");
        assert!(transitioned);
        assert_eq!(updated.status, AF_DELEGATION_STATUS_NEEDS_YOU);
        assert_eq!(updated.af_run_id.as_deref(), Some("run-af-1"));
        assert!(
            db.update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_DONE_VERIFIED.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: None,
            })
            .is_err()
        );
        assert_eq!(
            updated
                .receipt_json
                .as_ref()
                .and_then(|v| v["branch"].as_str()),
            Some("af/run-af-1")
        );

        let (_, failed_transition) = db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_FAILED.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: None,
            })
            .expect("fail transition");
        assert!(failed_transition);
        let (after_terminal, transitioned_again) = db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: None,
            })
            .expect("terminal status stays immutable");
        assert!(!transitioned_again);
        assert_eq!(after_terminal.status, AF_DELEGATION_STATUS_FAILED);

        let listed = db
            .list_af_delegations(Some("proj-1"), Some("bot-coder"))
            .expect("list delegations");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].delegation_id, created.delegation_id);
    }

    #[test]
    fn delegation_approval_consumption_requires_every_binding_value() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        db.create_bot(&json!({
            "botId": "bot-bind",
            "slug": "bot-bind",
            "displayName": "Bind",
            "kind": "specialist",
            "role": "coding"
        }))
        .expect("create bot");
        let payload = af_delegate_payload_sha256("proj-bind", "task");
        let created = db
            .create_bot_approval_bound(crate::write_bots::CreateBotApprovalBoundInput {
                bot_id: "bot-bind",
                run_id: "run-bind",
                action_id: "step-bind",
                action_class: "af_delegate",
                reversible: false,
                tainted: false,
                payload_sha256: &payload,
                ttl_sec: 600,
                channel: None,
            })
            .expect("create approval");
        let approval_id = created["approvalId"].as_str().expect("id").to_string();
        let epoch = created["policyEpoch"].as_i64().expect("epoch");
        db.approve_bot_approval_only("bot-bind", &approval_id, "local-human")
            .expect("approve");
        let attempt =
            |run: Option<&str>, step: Option<&str>, sha: Option<&str>, ep: Option<i64>| {
                db.with_conn(|conn| {
                    crate::write::with_write_tx(conn, |tx| {
                        DeskDb::consume_bot_approval_on_tx(
                            tx,
                            &ConsumeBotApprovalInput {
                                bot_id: "bot-bind",
                                approval_id: &approval_id,
                                decision: "approve",
                                run_id: run,
                                step_id: step,
                                expected_payload_sha256: sha,
                                expected_policy_epoch: ep,
                                channel: None,
                                actor: "local-human",
                            },
                            None,
                            true,
                        )
                    })
                })
            };
        for (run, step, sha, ep) in [
            (None, Some("step-bind"), Some(payload.as_str()), Some(epoch)),
            (Some("run-bind"), None, Some(payload.as_str()), Some(epoch)),
            (Some("run-bind"), Some("step-bind"), None, Some(epoch)),
            (
                Some("run-bind"),
                Some("step-bind"),
                Some(payload.as_str()),
                None,
            ),
        ] {
            let err = attempt(run, step, sha, ep).expect_err("incomplete binding");
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "approval_binding_incomplete",
                        ..
                    }
                ),
                "{err:?}"
            );
        }
        let status: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )
                .map_err(DbError::from)
            })
            .expect("status");
        assert_eq!(status, "approved");
        attempt(
            Some("run-bind"),
            Some("step-bind"),
            Some(payload.as_str()),
            Some(epoch),
        )
        .expect("complete binding")
        .expect("consumed");
    }

    #[test]
    fn append_bot_chat_notice_message_persists_completed_assistant_note() {
        let db = open_mem_db();
        let bot = db
            .create_bot(&json!({
                "botId": "bot-notice-1",
                "slug": "coder",
                "displayName": "코더",
                "role": "coding"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("bot id");
        let msg = db
            .append_bot_chat_notice_message(
                bot_id,
                Some("conv-custom-1"),
                "코딩 위임 완료 (run-42)",
                Some("run-42"),
                Some("proj-1"),
            )
            .expect("append notice");
        assert_eq!(msg["conversationId"], "conv-custom-1");
        assert_eq!(msg["phase"], "done");
        assert_eq!(msg["linkedRunId"], "run-42");

        let items = db
            .list_bot_chat_messages(bot_id, Some("conv-custom-1"))
            .expect("list messages");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["content"], "코딩 위임 완료 (run-42)");
    }

    #[test]
    fn c56_delegation_rejects_pending_regression_and_foreign_run_or_seal_hijack() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        let created = db
            .create_af_delegation(&CreateAfDelegationInput {
                delegation_id: Some("del-c56-owned".to_string()),
                request_id: "55555555-5555-4555-8555-555555555555".to_string(),
                bot_id: "bot-c56".to_string(),
                run_id: "bot:bot-c56:step-owned".to_string(),
                step_id: "step-owned".to_string(),
                repo_id: "proj-owned".to_string(),
                task: "Owned independent coding task".to_string(),
                taint: false,
                af_run_id: Some("af-run-owned".to_string()),
                status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                receipt_json: None,
            })
            .expect("create owned delegation");

        let revert_err = db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_PENDING.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: None,
            })
            .expect_err("cannot revert running delegation to pending");
        assert!(matches!(
            revert_err,
            DbError::Conflict {
                code: "invalid_af_delegation_transition",
                ..
            }
        ));

        let foreign_run_err = db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_NEEDS_YOU.to_string(),
                af_run_id: Some("af-run-foreign".to_string()),
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: None,
            })
            .expect_err("cannot overwrite bound af_run_id");
        assert!(matches!(
            foreign_run_err,
            DbError::Conflict {
                code: "af_delegation_run_mismatch",
                ..
            }
        ));

        let valid_seal = AfRunSeal {
            step_id: "step-owned".to_string(),
            af_run_id: "af-run-owned".to_string(),
            repo_id: "proj-owned".to_string(),
            head_commit_sha: "1".repeat(40),
            run_done_event_sha256: "2".repeat(64),
            tamper_verdict_sha256: "3".repeat(64),
            scope_exec_output_sha256: "4".repeat(64),
            composite_artifact_sha256: "5".repeat(64),
            artifact_sha256: "6".repeat(64),
        };

        for (label, bad_seal, expected_code) in [
            (
                "foreign repo",
                AfRunSeal {
                    repo_id: "proj-other".to_string(),
                    ..valid_seal.clone()
                },
                "af_delegation_seal_mismatch",
            ),
            (
                "foreign step",
                AfRunSeal {
                    step_id: "step-other".to_string(),
                    ..valid_seal.clone()
                },
                "af_delegation_seal_mismatch",
            ),
            (
                "foreign af_run_id",
                AfRunSeal {
                    af_run_id: "af-run-other".to_string(),
                    ..valid_seal.clone()
                },
                "af_delegation_run_mismatch",
            ),
            (
                "empty hash",
                AfRunSeal {
                    run_done_event_sha256: "   ".to_string(),
                    ..valid_seal.clone()
                },
                "invalid_af_run_seal",
            ),
        ] {
            let err = db
                .complete_af_delegation_verified(&AfDelegationCompletion {
                    delegation_id: created.delegation_id.clone(),
                    receipt_json: json!({ "case": label }),
                    seal: bad_seal,
                })
                .expect_err(label);
            match err {
                DbError::Conflict { code, .. } | DbError::InvalidInput { code, .. } => {
                    assert_eq!(code, expected_code, "{label}");
                }
                other => panic!("{label}: unexpected {other:?}"),
            }
            assert!(
                db.get_af_run_seal(&created.delegation_id)
                    .expect("seal check")
                    .is_none(),
                "{label} must not persist a seal"
            );
        }

        let (done, transitioned) = db
            .complete_af_delegation_verified(&AfDelegationCompletion {
                delegation_id: created.delegation_id.clone(),
                receipt_json: json!({ "verified": true }),
                seal: valid_seal.clone(),
            })
            .expect("matching seal completes");
        assert!(transitioned);
        assert_eq!(done.status, AF_DELEGATION_STATUS_DONE_VERIFIED);
        assert_eq!(
            db.get_af_run_seal(&created.delegation_id)
                .expect("read seal"),
            Some(valid_seal)
        );
    }

    #[test]
    fn c56_submit_delegation_rejects_inactive_bot_without_consuming_approval() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        db.create_bot(&json!({
            "botId": "bot-c56-paused",
            "slug": "bot-c56-paused",
            "displayName": "Paused Coder",
            "kind": "specialist",
            "role": "coding"
        }))
        .expect("create bot");
        let payload = af_delegate_payload_sha256("proj-c56", "independent task");
        let run_id = "bot:bot-c56-paused:step-c56-1";
        let step_id = "step-c56-1";
        let created_approval = db
            .create_bot_approval_bound(crate::write_bots::CreateBotApprovalBoundInput {
                bot_id: "bot-c56-paused",
                run_id,
                action_id: step_id,
                action_class: "af_delegate",
                reversible: false,
                tainted: false,
                payload_sha256: &payload,
                ttl_sec: 600,
                channel: None,
            })
            .expect("create approval");
        let approval_id = created_approval["approvalId"]
            .as_str()
            .expect("approval id")
            .to_string();
        let policy_epoch = created_approval["policyEpoch"].as_i64().expect("epoch");
        db.approve_bot_approval_only("bot-c56-paused", &approval_id, "local-human")
            .expect("approve");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'paused' WHERE bot_id = 'bot-c56-paused'",
                [],
            )?;
            Ok(())
        })
        .expect("pause bot");

        let input = CreateAfDelegationInput {
            delegation_id: None,
            request_id: af_protocol::af_delegation_request_id(run_id, step_id),
            bot_id: "bot-c56-paused".to_string(),
            run_id: run_id.to_string(),
            step_id: step_id.to_string(),
            repo_id: "proj-c56".to_string(),
            task: "independent task".to_string(),
            taint: false,
            af_run_id: None,
            status: AF_DELEGATION_STATUS_PENDING.to_string(),
            receipt_json: None,
        };
        let consume = AfDelegationApprovalConsume {
            approval_id: approval_id.clone(),
            actor: "local-human".to_string(),
            payload_sha256: payload,
            policy_epoch,
        };
        let err = db
            .submit_af_delegation(&input, &json!({ "startBody": {} }), Some(&consume))
            .expect_err("paused bot must not submit delegation");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "bot_not_active",
                ..
            }
        ));
        assert!(
            db.list_af_delegations(Some("proj-c56"), Some("bot-c56-paused"))
                .expect("list")
                .is_empty()
        );
        let consumed_at: Option<i64> = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT consumed_at FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )
                .map_err(DbError::from)
            })
            .expect("read approval");
        assert!(
            consumed_at.is_none(),
            "paused bot refusal must not consume approval"
        );

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'active' WHERE bot_id = 'bot-c56-paused'",
                [],
            )?;
            Ok(())
        })
        .expect("resume bot");
        let submitted = db
            .submit_af_delegation(&input, &json!({ "startBody": {} }), Some(&consume))
            .expect("active bot submits once");
        assert_eq!(submitted.status, AF_DELEGATION_STATUS_PENDING);
        assert_eq!(
            db.list_af_delegations(Some("proj-c56"), Some("bot-c56-paused"))
                .expect("list after")
                .len(),
            1
        );
    }

    #[test]
    fn c56_append_notice_enforces_owner_and_purge_boundaries() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        for (bot_id, slug) in [("bot-owner-a", "owner-a"), ("bot-owner-b", "owner-b")] {
            db.create_bot(&json!({
                "botId": bot_id,
                "slug": slug,
                "displayName": slug,
                "role": "coding"
            }))
            .expect("create bot");
        }
        db.append_bot_chat_notice_message(
            "bot-owner-a",
            Some("conv-owner-a"),
            "owned notice",
            Some("run-owned-1"),
            Some("proj-1"),
        )
        .expect("owner writes notice");
        let cross_owner = db
            .append_bot_chat_notice_message(
                "bot-owner-b",
                Some("conv-owner-a"),
                "foreign notice",
                Some("run-foreign-1"),
                Some("proj-1"),
            )
            .expect_err("foreign bot cannot write into another bot conversation");
        assert!(matches!(
            cross_owner,
            DbError::Conflict {
                code: "bot_conversation_mismatch",
                ..
            }
        ));
        assert_eq!(
            db.list_bot_chat_messages("bot-owner-a", Some("conv-owner-a"))
                .expect("list")
                .len(),
            1
        );
        db.enqueue_history_purge("bot_conversation", "conv-owner-a")
            .expect("enqueue purge");
        let purged_err = db
            .append_bot_chat_notice_message(
                "bot-owner-a",
                Some("conv-owner-a"),
                "post-purge notice",
                Some("run-owned-2"),
                Some("proj-1"),
            )
            .expect_err("purging conversation rejects late notice");
        assert!(matches!(
            purged_err,
            DbError::NotFound {
                code: "conversation_not_found",
                ..
            }
        ));
    }
}
