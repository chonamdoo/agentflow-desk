use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::approved_recall::*;

impl DeskDb {
    pub fn approve_recall_memory(
        &self,
        input: &ApproveRecallMemoryInput<'_>,
    ) -> Result<ApproveRecallMemoryOutcome, DbError> {
        SessionsDb(&self.handle).approve_recall_memory(input)
    }

    pub fn revoke_recall_memory(
        &self,
        memory_id: &str,
    ) -> Result<RevokeRecallMemoryOutcome, DbError> {
        SessionsDb(&self.handle).revoke_recall_memory(memory_id)
    }

    pub fn get_recall_memory(
        &self,
        memory_id: &str,
    ) -> Result<Option<ApprovedRecallMemory>, DbError> {
        SessionsDb(&self.handle).get_recall_memory(memory_id)
    }

    pub fn list_recall_memories(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<ApprovedRecallMemory>, DbError> {
        SessionsDb(&self.handle).list_recall_memories(project_id)
    }

    pub fn preview_new_session_recall(
        &self,
        project_id: &str,
        exclude_memory_ids: &[String],
    ) -> Result<RecallSelection, DbError> {
        SessionsDb(&self.handle).preview_new_session_recall(project_id, exclude_memory_ids)
    }

    pub fn planned_recall_memory_ids(
        &self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<Vec<String>, DbError> {
        SessionsDb(&self.handle).planned_recall_memory_ids(session_id, turn_id)
    }

    pub fn plan_new_session_recall(
        &self,
        session_id: &str,
        turn_id: &str,
        exclude_memory_ids: &[String],
        quoted_sources: &[(String, String)],
    ) -> Result<NewSessionRecallPlan, DbError> {
        SessionsDb(&self.handle).plan_new_session_recall(
            session_id,
            turn_id,
            exclude_memory_ids,
            quoted_sources,
        )
    }

    pub fn take_turn_recall_memories(
        &self,
        session_id: &str,
        turn_id: &str,
        deliver: bool,
        quoted_sources: &[(String, String)],
    ) -> Result<RecallSelection, DbError> {
        SessionsDb(&self.handle).take_turn_recall_memories(
            session_id,
            turn_id,
            deliver,
            quoted_sources,
        )
    }
}
