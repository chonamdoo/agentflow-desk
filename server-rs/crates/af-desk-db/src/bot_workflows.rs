use af_desk_db_core::{DbError, append_event_on_conn, new_uuid, now_millis, sha256_lower_hex};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

pub use af_desk_db_bots::bot_workflows::*;

use crate::migrate::DeskDb;

pub mod personal;

impl DeskDb {
    pub fn list_bot_workflow_definitions(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_workflow_definitions(bot_id)
    }

    pub fn get_bot_workflow_definition(&self, bot_id: &str, wf_id: &str) -> Result<Value, DbError> {
        self.bots().get_bot_workflow_definition(bot_id, wf_id)
    }

    pub fn get_validated_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .get_validated_bot_workflow_definition(bot_id, wf_id)
    }

    pub fn create_bot_workflow_definition(
        &self,
        bot_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        self.bots().create_bot_workflow_definition(bot_id, body)
    }

    pub fn update_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
        patch: &Value,
    ) -> Result<Value, DbError> {
        self.bots()
            .update_bot_workflow_definition(bot_id, wf_id, patch)
    }

    pub fn delete_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
    ) -> Result<Value, DbError> {
        self.bots().delete_bot_workflow_definition(bot_id, wf_id)
    }

    pub fn dry_run_bot_workflow_definition(
        &self,
        bot_id: &str,
        wf_id: &str,
    ) -> Result<Value, DbError> {
        self.bots().dry_run_bot_workflow_definition(bot_id, wf_id)
    }

    pub fn start_bot_workflow_run(
        &self,
        bot_id: &str,
        wf_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        self.bots()
            .start_bot_workflow_run_inner(bot_id, wf_id, body, false)
    }

    pub fn start_bot_workflow_run_with_delegate_af(
        &self,
        bot_id: &str,
        wf_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        self.bots()
            .start_bot_workflow_run_with_delegate_af(bot_id, wf_id, body)
    }

    pub fn complete_workflow_handoff_and_advance(
        &self,
        run_id: &str,
        handoff_id: &str,
        output: &Value,
    ) -> Result<Value, DbError> {
        let bots = self.bots();
        let files = bots.file_step_scope();
        bots.complete_workflow_handoff_with_now(
            run_id,
            handoff_id,
            output,
            files.as_ref(),
            now_millis,
            false,
        )
    }

    pub fn complete_workflow_handoff_and_advance_with_delegate_af(
        &self,
        run_id: &str,
        handoff_id: &str,
        output: &Value,
    ) -> Result<Value, DbError> {
        self.bots()
            .complete_workflow_handoff_and_advance_with_delegate_af(run_id, handoff_id, output)
    }

    pub fn take_workflow_send(
        &self,
        rid: &str,
        hid: &str,
    ) -> Result<Option<WorkflowSend>, DbError> {
        self.bots().take_workflow_send(rid, hid)
    }

    pub fn finish_workflow_send(&self, rid: &str, lease: &str) -> Result<Value, DbError> {
        self.bots().finish_workflow_send(rid, lease)
    }

    pub fn approve_workflow_af_delegation(
        &self,
        input: &WorkflowAfDelegationInput,
    ) -> Result<WorkflowAfDelegationStarted, DbError> {
        self.bots().approve_workflow_af_delegation(input)
    }

    pub fn resume_workflow_after_verified_delegation(
        &self,
        workflow_run_id: &str,
        expected_state_seq: i64,
    ) -> Result<Value, DbError> {
        self.bots()
            .resume_workflow_after_verified_delegation(workflow_run_id, expected_state_seq)
    }

    pub fn list_workflows_awaiting_verified_step_resume(
        &self,
    ) -> Result<Vec<(String, i64)>, DbError> {
        self.bots().list_workflows_awaiting_verified_step_resume()
    }

    #[cfg(test)]
    pub(crate) fn file_step_scope(&self) -> Option<FileStepScope> {
        self.bots().file_step_scope()
    }

    #[cfg(test)]
    pub(crate) fn complete_workflow_handoff_with_now<F: Fn() -> i64>(
        &self,
        run_id: &str,
        handoff_id: &str,
        output: &Value,
        files: Option<&FileStepScope>,
        now_fn: F,
        allow_delegate_af_handoff: bool,
    ) -> Result<Value, DbError> {
        self.bots().complete_workflow_handoff_with_now(
            run_id,
            handoff_id,
            output,
            files,
            now_fn,
            allow_delegate_af_handoff,
        )
    }
}
