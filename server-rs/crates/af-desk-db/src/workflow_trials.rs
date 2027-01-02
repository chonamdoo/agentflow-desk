pub use af_desk_db_bots::workflow_trials::*;
use af_desk_db_core::DbError;
use serde_json::Value;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn get_workflow_trial_policy_epoch(&self, bot_id: &str) -> Result<(String, i64), DbError> {
        self.bots().get_workflow_trial_policy_epoch(bot_id)
    }

    pub fn get_workflow_trial_meta(
        &self,
        bot_id: &str,
        trial_id: &str,
    ) -> Result<TrialMeta, DbError> {
        self.bots().get_workflow_trial_meta(bot_id, trial_id)
    }

    pub fn create_workflow_trial(
        &self,
        input: &CreateTrialInput,
    ) -> Result<(Value, bool), DbError> {
        self.bots().create_workflow_trial(input)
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
        self.bots().begin_workflow_trial_confirm(
            bot_id,
            trial_id,
            expected_revision,
            locked_spec_sha256,
            live_tools_sha256,
            override_initial_state,
            override_stubs,
        )
    }

    pub fn fail_active_workflow_trial(
        &self,
        bot_id: &str,
        trial_id: &str,
        expected_generation: i64,
        status: &str,
        reason_code: &str,
    ) -> Result<(), DbError> {
        self.bots().fail_active_workflow_trial(
            bot_id,
            trial_id,
            expected_generation,
            status,
            reason_code,
        )
    }

    pub fn record_workflow_trial_execution(
        &self,
        input: &RecordTrialExecutionInput,
        live_tools_sha256: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .record_workflow_trial_execution(input, live_tools_sha256)
    }

    pub fn get_workflow_trial_detail(
        &self,
        bot_id: &str,
        trial_id: &str,
        live_tools_sha256: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .get_workflow_trial_detail(bot_id, trial_id, live_tools_sha256)
    }

    pub fn cancel_workflow_trial(
        &self,
        bot_id: &str,
        trial_id: &str,
        live_tools_sha256: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .cancel_workflow_trial(bot_id, trial_id, live_tools_sha256)
    }

    pub fn adopt_workflow_trial(&self, input: &AdoptTrialInput) -> Result<Value, DbError> {
        self.bots().adopt_workflow_trial(input)
    }

    pub fn delete_workflow_trial(&self, bot_id: &str, trial_id: &str) -> Result<Value, DbError> {
        self.bots().delete_workflow_trial(bot_id, trial_id)
    }

    pub fn interrupt_open_workflow_trials_on_boot(&self) -> Result<usize, DbError> {
        self.bots().interrupt_open_workflow_trials_on_boot()
    }
}
