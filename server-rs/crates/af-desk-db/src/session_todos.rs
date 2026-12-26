use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::session_todos::*;
use af_protocol::session_todos::{TodoPlanChangeEnvelope, TodoTrackingMode};

impl SessionTodosStore for DeskDb {
    fn get_session_todos(&self, session_id: &str) -> Result<Option<SessionTodoState>, DbError> {
        SessionsDb(&self.handle).get_session_todos(session_id)
    }

    fn list_session_todo_history(
        &self,
        session_id: &str,
        plan_id: Option<&str>,
    ) -> Result<Vec<SessionTodoHistoryEntry>, DbError> {
        SessionsDb(&self.handle).list_session_todo_history(session_id, plan_id)
    }

    fn apply_session_todo_change(
        &self,
        envelope: &TodoPlanChangeEnvelope,
        tracking_mode: TodoTrackingMode,
    ) -> Result<TodoPlanApplyOutcome, DbError> {
        SessionsDb(&self.handle).apply_session_todo_change(envelope, tracking_mode)
    }
}
