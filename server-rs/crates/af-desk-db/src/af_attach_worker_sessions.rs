use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::af_attach_worker_sessions::*;

impl DeskDb {
    pub fn record_attach_worker_running(&self, start: &AttachWorkerStart) -> Result<(), DbError> {
        SessionsDb(&self.handle).record_attach_worker_running(start)
    }

    pub fn mark_attach_worker_ended(
        &self,
        run_id: &str,
        owner_session_id: &str,
        supervisor_pid: i64,
    ) -> Result<bool, DbError> {
        SessionsDb(&self.handle).mark_attach_worker_ended(run_id, owner_session_id, supervisor_pid)
    }

    pub fn attach_worker_session(
        &self,
        run_id: &str,
        owner_session_id: &str,
    ) -> Result<Option<AttachWorkerSession>, DbError> {
        SessionsDb(&self.handle).attach_worker_session(run_id, owner_session_id)
    }
}
