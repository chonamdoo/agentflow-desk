use super::PmWorkTask;
use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::pm_swarm::work::attempts::*;

impl DeskDb {
    pub fn list_prior_pm_work_attempts(
        &self,
        task_id: &str,
    ) -> Result<Vec<(PmWorkTask, bool)>, DbError> {
        SessionsDb(&self.handle).list_prior_pm_work_attempts(task_id)
    }

    pub fn is_prior_pm_work_attempt_session(&self, session_id: &str) -> Result<bool, DbError> {
        SessionsDb(&self.handle).is_prior_pm_work_attempt_session(session_id)
    }

    pub fn reject_if_prior_pm_work_attempt_session(&self, session_id: &str) -> Result<(), DbError> {
        SessionsDb(&self.handle).reject_if_prior_pm_work_attempt_session(session_id)
    }
}
