use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::restart_cut::*;
use std::collections::HashSet;

impl DeskDb {
    pub fn turns_dropped_while_waiting(
        &self,
        session_id: &str,
    ) -> Result<HashSet<String>, DbError> {
        SessionsDb(&self.handle).turns_dropped_while_waiting(session_id)
    }

    pub fn session_cut_by_restart(&self, session_id: &str) -> Result<bool, DbError> {
        SessionsDb(&self.handle).session_cut_by_restart(session_id)
    }
}
