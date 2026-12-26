use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::derived_sessions::*;

impl DeskDb {
    pub fn prior_session_reviews(
        &self,
        source_id: &str,
    ) -> Result<Vec<PriorSessionReview>, DbError> {
        SessionsDb(&self.handle).prior_session_reviews(source_id)
    }

    pub fn list_session_checkpoints(
        &self,
        session_id: &str,
    ) -> Result<Vec<CheckpointRecord>, DbError> {
        SessionsDb(&self.handle).list_session_checkpoints(session_id)
    }

    pub fn next_checkpoint_index(&self, session_id: &str) -> Result<i64, DbError> {
        SessionsDb(&self.handle).next_checkpoint_index(session_id)
    }

    pub fn insert_session_checkpoint(
        &self,
        session_id: &str,
        index: i64,
        ref_name: &str,
        commit_sha: &str,
        turn_id: Option<&str>,
        created_at: &str,
    ) -> Result<(CheckpointRecord, i64), DbError> {
        SessionsDb(&self.handle)
            .insert_session_checkpoint(session_id, index, ref_name, commit_sha, turn_id, created_at)
    }

    pub fn load_derived_source_snapshot(
        &self,
        session_id: &str,
    ) -> Result<DerivedSourceSnapshot, DbError> {
        SessionsDb(&self.handle).load_derived_source_snapshot(session_id)
    }

    pub fn load_conversation_messages_for_promote(
        &self,
        session_id: &str,
    ) -> Result<Vec<(String, String)>, DbError> {
        SessionsDb(&self.handle).load_conversation_messages_for_promote(session_id)
    }
}
