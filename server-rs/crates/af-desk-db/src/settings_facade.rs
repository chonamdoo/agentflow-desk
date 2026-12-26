use std::path::Path;

pub use af_desk_db_base::settings::*;
use af_desk_db_core::DbError;
use serde_json::Value;

use crate::migrate::DeskDb;

impl SessionProviderLookup for DeskDb {
    fn get_project(
        &self,
        project_id: &str,
    ) -> Result<af_desk_db_core::models::ProjectRecord, DbError> {
        DeskDb::get_project(self, project_id)
    }

    fn list_provider_accounts(&self) -> Result<Vec<Value>, DbError> {
        DeskDb::list_provider_accounts(self)
    }

    fn get_provider_account(&self, account_id: &str) -> Result<Value, DbError> {
        DeskDb::get_provider_account(self, account_id)
    }
}

pub fn resolve_session_body_with_enabled_provider(
    db: &DeskDb,
    data_dir: &Path,
    role: &str,
    project_id: Option<&str>,
    preferred_provider: Option<&str>,
    body: &Value,
) -> Result<Value, DbError> {
    resolve_session_body_with_enabled_provider_with(
        db,
        data_dir,
        role,
        project_id,
        preferred_provider,
        body,
    )
}

pub fn resolve_session_body_from_settings(
    db: &DeskDb,
    settings: &Value,
    disabled: &[String],
    role: &str,
    project_id: Option<&str>,
    preferred_provider: Option<&str>,
    body: &Value,
) -> Result<Value, DbError> {
    resolve_session_body_from_settings_with(
        db,
        settings,
        disabled,
        role,
        project_id,
        preferred_provider,
        body,
    )
}
