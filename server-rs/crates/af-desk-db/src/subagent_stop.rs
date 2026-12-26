use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::subagent_stop::*;
use std::collections::HashSet;

impl DeskDb {
    pub fn get_subagent_stop_request_for_generation(
        &self,
        session_id: &str,
        item_id: &str,
        turn_id: &str,
        task_id: &str,
    ) -> Result<Option<SubagentStopRecord>, DbError> {
        SessionsDb(&self.handle)
            .get_subagent_stop_request_for_generation(session_id, item_id, turn_id, task_id)
    }

    pub fn get_subagent_stop_request(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Result<Option<SubagentStopRecord>, DbError> {
        SessionsDb(&self.handle).get_subagent_stop_request(session_id, item_id)
    }

    pub fn list_subagent_stop_generations_for_session(
        &self,
        session_id: &str,
    ) -> Result<HashSet<(String, String, String)>, DbError> {
        SessionsDb(&self.handle).list_subagent_stop_generations_for_session(session_id)
    }

    pub fn insert_subagent_stop_in_flight(
        &self,
        p: InsertSubagentStopParams<'_>,
    ) -> Result<bool, DbError> {
        SessionsDb(&self.handle).insert_subagent_stop_in_flight(p)
    }

    pub fn settle_subagent_stop_request(
        &self,
        session_id: &str,
        item_id: &str,
        request_id: &str,
        next_state: SubagentStopState,
    ) -> Result<bool, DbError> {
        SessionsDb(&self.handle)
            .settle_subagent_stop_request(session_id, item_id, request_id, next_state)
    }
}
