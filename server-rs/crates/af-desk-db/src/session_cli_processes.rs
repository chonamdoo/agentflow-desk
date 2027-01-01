use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::session_cli_processes::*;

impl DeskDb {
    pub fn record_session_cli_process(
        &self,
        input: &RecordSessionCliProcessInput<'_>,
    ) -> Result<(), DbError> {
        SessionsDb(&self.handle).record_session_cli_process(input)
    }

    pub fn clear_session_cli_process(
        &self,
        session_id: &str,
        turn_id: &str,
        cli_pid: Option<u32>,
    ) -> Result<usize, DbError> {
        SessionsDb(&self.handle).clear_session_cli_process(session_id, turn_id, cli_pid)
    }

    pub fn mark_session_cli_process_unverified(
        &self,
        session_id: &str,
        turn_id: &str,
        cli_pid: u32,
    ) -> Result<bool, DbError> {
        SessionsDb(&self.handle).mark_session_cli_process_unverified(session_id, turn_id, cli_pid)
    }

    pub fn is_session_stopping(&self, session_id: &str) -> Result<bool, DbError> {
        SessionsDb(&self.handle).is_session_stopping(session_id)
    }

    pub fn list_session_cli_processes(
        &self,
        session_id: Option<&str>,
    ) -> Result<Vec<SessionCliProcessRecord>, DbError> {
        SessionsDb(&self.handle).list_session_cli_processes(session_id)
    }
}
