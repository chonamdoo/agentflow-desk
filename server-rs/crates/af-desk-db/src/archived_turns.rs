use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_core::UsageInitiatorKind;
use af_desk_db_core::models::SessionRecord;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::archived_turns::*;
use serde_json::Value;

impl DeskDb {
    pub fn open_role_session_ids(
        &self,
        role: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).open_role_session_ids(role, project_id)
    }

    pub fn replace_held_role_sessions(
        &self,
        role: &str,
        project_id: Option<&str>,
        held: &[String],
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64, Vec<String>), DbError> {
        self.start_role_session(role, project_id, true, Some(held), body, initiator)
    }
}
