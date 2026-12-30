use serde_json::Value;

pub use af_desk_db_usage::multi_account::*;

use crate::migrate::{DbError, DeskDb};

impl DeskDb {
    pub fn bump_provider_account_auth_generation(&self, id: &str) -> Result<i64, DbError> {
        self.handle.bump_provider_account_auth_generation(id)
    }

    pub fn bump_provider_account_auth_generation_at_least(
        &self,
        id: &str,
        min_generation: i64,
    ) -> Result<i64, DbError> {
        self.handle
            .bump_provider_account_auth_generation_at_least(id, min_generation)
    }

    pub fn bump_provider_account_auth_generation_if_eq(
        &self,
        id: &str,
        expected_generation: i64,
        min_generation: i64,
    ) -> Result<Option<i64>, DbError> {
        self.handle.bump_provider_account_auth_generation_if_eq(
            id,
            expected_generation,
            min_generation,
        )
    }

    pub fn clear_account_from_project_defaults(&self, account_id: &str) -> Result<usize, DbError> {
        self.handle.clear_account_from_project_defaults(account_id)
    }

    pub fn get_provider_account_impact(
        &self,
        id: &str,
        individual_logout_supported: bool,
    ) -> Result<AccountImpactSummary, DbError> {
        let account = self.get_provider_account(id)?;
        let provider_raw = account
            .get("providerKind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        get_provider_account_impact_on_handle(
            &self.handle,
            id,
            provider_raw,
            individual_logout_supported,
        )
    }

    pub fn assert_provider_account_idle_on_tx(
        tx: &rusqlite::Connection,
        account_id: &str,
    ) -> Result<(), DbError> {
        assert_provider_account_idle_on_tx(tx, account_id)
    }

    pub fn delete_provider_account_if_idle(&self, account_id: &str) -> Result<(), DbError> {
        self.delete_provider_account_inner(account_id, false, true)
    }

    pub fn has_pending_session_tool_approval(&self, session_id: &str) -> Result<bool, DbError> {
        self.handle.has_pending_session_tool_approval(session_id)
    }

    pub fn get_session_account_version(&self, session_id: &str) -> Result<i64, DbError> {
        self.handle.get_session_account_version(session_id)
    }

    pub fn bump_session_account_version(&self, session_id: &str) -> Result<i64, DbError> {
        self.handle.bump_session_account_version(session_id)
    }

    pub fn record_account_audit(
        &self,
        input: AccountAuditInput<'_>,
    ) -> Result<AccountAuditRecord, DbError> {
        self.handle.record_account_audit(input)
    }

    pub fn list_account_audit_events(
        &self,
        account_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AccountAuditRecord>, DbError> {
        self.handle.list_account_audit_events(account_id, limit)
    }
}
