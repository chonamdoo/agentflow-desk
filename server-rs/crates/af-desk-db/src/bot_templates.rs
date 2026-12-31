use af_desk_db_core::DbError;
use serde_json::Value;

pub use af_desk_db_bots::bot_templates::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn current_policy_epoch(&self) -> Result<i64, DbError> {
        self.bots().current_policy_epoch()
    }

    pub fn upsert_p45_install_intent(
        &self,
        input: &UpsertInstallIntentInput,
    ) -> Result<InstallIntentRecord, DbError> {
        self.bots().upsert_p45_install_intent(input)
    }

    pub fn create_owner_install_approval(
        &self,
        intent_id: &str,
        payload_sha256: &str,
        policy_epoch: Option<i64>,
    ) -> Result<Value, DbError> {
        self.bots()
            .create_owner_install_approval(intent_id, payload_sha256, policy_epoch)
    }

    pub fn approve_owner_install_approval(
        &self,
        approval_id: &str,
        approved_by: &str,
    ) -> Result<Value, DbError> {
        self.bots()
            .approve_owner_install_approval(approval_id, approved_by)
    }

    pub fn commit_owner_install_pack_with_template(
        &self,
        input: &CommitPackInstallInput,
    ) -> Result<(Value, Option<String>), DbError> {
        self.bots().commit_owner_install_pack_with_template(input)
    }

    pub fn commit_owner_install_pack_checked(
        &self,
        input: &CommitPackInstallInput,
        validate_routine: impl Fn(&Value) -> Result<(), DbError>,
    ) -> Result<(Value, Option<String>), DbError> {
        self.bots()
            .commit_owner_install_pack_checked(input, validate_routine)
    }
}
