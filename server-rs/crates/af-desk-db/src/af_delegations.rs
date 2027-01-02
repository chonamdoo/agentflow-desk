use af_desk_db_core::DbError;
use rusqlite::OptionalExtension;
use serde_json::Value;

pub use af_desk_db_bots::af_delegations::*;

use crate::migrate::DeskDb;

impl DeskDb {
    #[cfg(any(test, feature = "test-support"))]
    pub fn create_af_delegation(
        &self,
        input: &CreateAfDelegationInput,
    ) -> Result<AfDelegationRecord, DbError> {
        self.bots().create_af_delegation(input)
    }

    pub fn submit_af_delegation(
        &self,
        input: &CreateAfDelegationInput,
        submit_json: &Value,
        approval: Option<&AfDelegationApprovalConsume>,
    ) -> Result<AfDelegationRecord, DbError> {
        self.bots()
            .submit_af_delegation(input, submit_json, approval)
    }

    pub fn get_af_delegation_submit_state(
        &self,
        delegation_id: &str,
    ) -> Result<AfDelegationSubmitState, DbError> {
        self.bots().get_af_delegation_submit_state(delegation_id)
    }

    pub fn begin_af_delegation_start_attempt(
        &self,
        delegation_id: &str,
    ) -> Result<AfDelegationSubmitState, DbError> {
        self.bots().begin_af_delegation_start_attempt(delegation_id)
    }

    pub fn claim_workflow_af_delegation_first_submit(
        &self,
        delegation_id: &str,
    ) -> Result<AfDelegationSubmitState, DbError> {
        self.bots()
            .claim_workflow_af_delegation_first_submit(delegation_id)
    }

    pub fn update_af_delegation_status(
        &self,
        input: &UpdateAfDelegationStatusInput,
    ) -> Result<(AfDelegationRecord, bool), DbError> {
        self.bots().update_af_delegation_status(input)
    }

    pub fn complete_af_delegation_verified(
        &self,
        input: &AfDelegationCompletion,
    ) -> Result<(AfDelegationRecord, bool), DbError> {
        self.bots().complete_af_delegation_verified(input)
    }

    pub fn complete_workflow_af_delegation_verified(
        &self,
        evidence: &WorkflowAfCompletionEvidence,
    ) -> Result<
        (
            AfDelegationRecord,
            crate::bot_workflows::WorkflowDelegationAdvance,
        ),
        DbError,
    > {
        self.bots()
            .complete_workflow_af_delegation_verified(evidence)
    }

    pub fn record_af_abort_outcome(
        &self,
        delegation_id: &str,
        outcome: &str,
        reason: Option<&str>,
    ) -> Result<bool, DbError> {
        self.bots()
            .record_af_abort_outcome(delegation_id, outcome, reason)
    }

    pub fn record_af_abort_unknown_without_run_id(
        &self,
        delegation_id: &str,
        reason: &str,
    ) -> Result<bool, DbError> {
        self.bots()
            .record_af_abort_unknown_without_run_id(delegation_id, reason)
    }

    pub fn record_af_abort_timeout(
        &self,
        delegation_id: &str,
        max_attempts: u32,
        base_backoff_ms: i64,
    ) -> Result<AfAbortTimeoutRecord, DbError> {
        self.bots()
            .record_af_abort_timeout(delegation_id, max_attempts, base_backoff_ms)
    }

    pub fn mark_cancelled_af_delegation_abort_pending(
        &self,
        delegation_id: &str,
        af_run_id: &str,
        reason: &str,
    ) -> Result<bool, DbError> {
        self.bots()
            .mark_cancelled_af_delegation_abort_pending(delegation_id, af_run_id, reason)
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
        self.bots().get_af_delegation(delegation_id)
    }

    pub fn list_active_workflow_af_delegations_for_run(
        &self,
        workflow_run_id: &str,
    ) -> Result<Vec<AfDelegationRecord>, DbError> {
        self.bots()
            .list_active_workflow_af_delegations_for_run(workflow_run_id)
    }

    pub fn list_recoverable_workflow_af_delegations(
        &self,
    ) -> Result<Vec<AfDelegationRecord>, DbError> {
        self.bots().list_recoverable_workflow_af_delegations()
    }

    pub fn list_active_af_delegations_for_resume(
        &self,
    ) -> Result<Vec<AfDelegationRecord>, DbError> {
        self.bots().list_active_af_delegations_for_resume()
    }

    pub fn bind_cancelled_af_delegation_run_id_for_abort(
        &self,
        delegation_id: &str,
        af_run_id: &str,
        reason: &str,
    ) -> Result<bool, DbError> {
        self.bots()
            .bind_cancelled_af_delegation_run_id_for_abort(delegation_id, af_run_id, reason)
    }

    pub fn list_cancelled_workflow_af_delegations_needing_abort(
        &self,
    ) -> Result<Vec<AfDelegationRecord>, DbError> {
        self.bots()
            .list_cancelled_workflow_af_delegations_needing_abort()
    }

    pub fn list_af_delegations_pending_abort(&self) -> Result<Vec<AfDelegationRecord>, DbError> {
        self.bots().list_af_delegations_pending_abort()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_af_delegations(
        &self,
        repo_id: Option<&str>,
        bot_id: Option<&str>,
    ) -> Result<Vec<AfDelegationRecord>, DbError> {
        self.bots().list_af_delegations(repo_id, bot_id)
    }

    pub fn append_bot_chat_notice_message(
        &self,
        bot_id: &str,
        conversation_id: Option<&str>,
        content: &str,
        linked_run_id: Option<&str>,
        linked_project_id: Option<&str>,
    ) -> Result<Value, DbError> {
        self.bots().append_bot_chat_notice_message(
            bot_id,
            conversation_id,
            content,
            linked_run_id,
            linked_project_id,
        )
    }
}
