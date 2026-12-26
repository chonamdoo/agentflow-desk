use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::session_todos::*;
use af_protocol::session_todos::{TodoPlanChangeEnvelope, TodoTrackingMode};

impl DeskDb {
    pub fn read_session_todos_with_conn<F>(
        &self,
        session_id: &str,
        authorize: F,
    ) -> Result<Option<SessionTodoState>, DbError>
    where
        F: FnOnce(
            &rusqlite::Connection,
            &af_desk_db_core::models::SessionRecord,
        ) -> Result<(), DbError>,
    {
        SessionsDb(&self.handle).read_session_todos_with_conn(session_id, authorize)
    }

    pub fn read_session_todo_history_with_conn<F>(
        &self,
        session_id: &str,
        plan_id: Option<&str>,
        limit: usize,
        authorize: F,
    ) -> Result<Vec<SessionTodoHistoryEntry>, DbError>
    where
        F: FnOnce(
            &rusqlite::Connection,
            &af_desk_db_core::models::SessionRecord,
        ) -> Result<(), DbError>,
    {
        SessionsDb(&self.handle)
            .read_session_todo_history_with_conn(session_id, plan_id, limit, authorize)
    }

    pub fn apply_session_todo_change_with_recheck<F>(
        &self,
        envelope: &TodoPlanChangeEnvelope,
        tracking_mode: TodoTrackingMode,
        recheck: F,
    ) -> Result<TodoPlanApplyOutcome, DbError>
    where
        F: FnOnce(
            &rusqlite::Connection,
            &af_desk_db_core::models::SessionRecord,
        ) -> Result<(), DbError>,
    {
        SessionsDb(&self.handle).apply_session_todo_change_with_recheck(
            envelope,
            tracking_mode,
            recheck,
        )
    }
}

impl SessionTodosStore for DeskDb {
    fn get_session_todos(&self, session_id: &str) -> Result<Option<SessionTodoState>, DbError> {
        SessionsDb(&self.handle).get_session_todos(session_id)
    }

    fn get_session_todos_checked(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionTodoState>, DbError> {
        SessionsDb(&self.handle).get_session_todos_checked(session_id)
    }

    fn list_session_todo_history(
        &self,
        session_id: &str,
        plan_id: Option<&str>,
    ) -> Result<Vec<SessionTodoHistoryEntry>, DbError> {
        SessionsDb(&self.handle).list_session_todo_history(session_id, plan_id)
    }

    fn list_session_todo_history_limited(
        &self,
        session_id: &str,
        plan_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SessionTodoHistoryEntry>, DbError> {
        SessionsDb(&self.handle).list_session_todo_history_limited(session_id, plan_id, limit)
    }

    fn apply_session_todo_change(
        &self,
        envelope: &TodoPlanChangeEnvelope,
        tracking_mode: TodoTrackingMode,
    ) -> Result<TodoPlanApplyOutcome, DbError> {
        SessionsDb(&self.handle).apply_session_todo_change(envelope, tracking_mode)
    }
}
