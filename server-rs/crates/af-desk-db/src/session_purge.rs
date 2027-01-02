use crate::migrate::DeskDb;
use crate::pm_swarm::work::DeleteWork;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::session_purge::*;
use af_desk_db_sessions::session_schedules::DeleteSchedules;

impl DeskDb {
    pub fn delete_session(
        &self,
        session_id: &str,
        open_work: impl FnOnce(DeleteWork) -> Option<(&'static str, &'static str)>,
    ) -> Result<DeletedSession, DbError> {
        self.delete_session_with_schedules(session_id, DeleteSchedules::RefuseActive, open_work)
    }

    pub fn delete_session_with_schedules(
        &self,
        session_id: &str,
        schedules: DeleteSchedules<'_>,
        open_work: impl FnOnce(DeleteWork) -> Option<(&'static str, &'static str)>,
    ) -> Result<DeletedSession, DbError> {
        SessionsDb(&self.handle).delete_session(
            session_id,
            schedules,
            open_work,
            |dir, project_id, project_path, run| {
                crate::projection::ProjectionReader::for_data_dir(dir)
                    .read_run_completion_map()
                    .lookup(project_id, project_path, run)
                    .and_then(|r| r.state.clone())
            },
        )
    }

    pub fn pending_session_purges(&self) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).pending_session_purges()
    }

    pub fn try_pending_session_purges(&self) -> Result<Option<Vec<String>>, DbError> {
        SessionsDb(&self.handle).try_pending_session_purges()
    }

    pub fn try_run_session_purge_batch(
        &self,
        session_id: &str,
        batch_limit: usize,
    ) -> Result<Option<(usize, bool)>, DbError> {
        SessionsDb(&self.handle).try_run_session_purge_batch(session_id, batch_limit)
    }
}
