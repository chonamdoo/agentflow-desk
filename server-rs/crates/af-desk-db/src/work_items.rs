use crate::migrate::DeskDb;
use af_desk_db_core::DbError;
use af_desk_db_sessions::SessionsDb;
pub use af_desk_db_sessions::work_items::*;

impl DeskDb {
    pub fn list_session_work_items(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionWorkItemRecord>, DbError> {
        SessionsDb(&self.handle).list_session_work_items(session_id)
    }

    pub fn list_session_work_items_with_protections(
        &self,
        session_id: &str,
    ) -> Result<(Vec<SessionWorkItemRecord>, WorkItemProtectionsMap), DbError> {
        SessionsDb(&self.handle).list_session_work_items_with_protections(session_id)
    }

    pub fn get_session_work_item_detail_with_history(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Result<
        (
            SessionWorkItemRecord,
            SessionWorkItemProtectionRecord,
            Vec<SessionWorkItemHistoryEntry>,
        ),
        DbError,
    > {
        SessionsDb(&self.handle).get_session_work_item_detail_with_history(session_id, item_id)
    }

    pub fn list_session_work_item_history(
        &self,
        session_id: &str,
        work_item_id: Option<&str>,
    ) -> Result<Vec<SessionWorkItemHistoryEntry>, DbError> {
        SessionsDb(&self.handle).list_session_work_item_history(session_id, work_item_id)
    }

    pub fn list_open_session_work_items(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionWorkItemRecord>, DbError> {
        SessionsDb(&self.handle).list_open_session_work_items(session_id)
    }

    pub fn upsert_session_work_item(
        &self,
        session_id: &str,
        input: UpsertSessionWorkItemInput,
    ) -> Result<UpsertSessionWorkItemOutcome, DbError> {
        SessionsDb(&self.handle).upsert_session_work_item(session_id, input)
    }

    pub fn upsert_session_work_item_with_list(
        &self,
        session_id: &str,
        input: UpsertSessionWorkItemInput,
    ) -> Result<WorkItemOutcomeWithList<UpsertSessionWorkItemOutcome>, DbError> {
        SessionsDb(&self.handle).upsert_session_work_item_with_list(session_id, input)
    }

    pub fn upsert_session_work_items_batch_with_idempotency(
        &self,
        session_id: &str,
        inputs: Vec<UpsertSessionWorkItemInput>,
        batch_idempotency_key: Option<&str>,
    ) -> Result<BatchUpsertSessionWorkItemsOutcome, DbError> {
        SessionsDb(&self.handle).upsert_session_work_items_batch_with_idempotency(
            session_id,
            inputs,
            batch_idempotency_key,
        )
    }

    pub fn upsert_session_work_items_batch_with_list(
        &self,
        session_id: &str,
        inputs: Vec<UpsertSessionWorkItemInput>,
        batch_idempotency_key: Option<&str>,
    ) -> Result<WorkItemOutcomeWithList<BatchUpsertSessionWorkItemsOutcome>, DbError> {
        SessionsDb(&self.handle).upsert_session_work_items_batch_with_list(
            session_id,
            inputs,
            batch_idempotency_key,
        )
    }

    pub fn transition_session_work_item(
        &self,
        session_id: &str,
        item_id: &str,
        input: TransitionSessionWorkItemInput,
    ) -> Result<(SessionWorkItemRecord, i64), DbError> {
        SessionsDb(&self.handle).transition_session_work_item(session_id, item_id, input)
    }

    pub fn transition_session_work_item_with_outcome(
        &self,
        session_id: &str,
        item_id: &str,
        input: TransitionSessionWorkItemInput,
    ) -> Result<TransitionSessionWorkItemOutcome, DbError> {
        SessionsDb(&self.handle)
            .transition_session_work_item_with_outcome(session_id, item_id, input)
    }

    pub fn transition_session_work_item_with_list(
        &self,
        session_id: &str,
        item_id: &str,
        input: TransitionSessionWorkItemInput,
    ) -> Result<WorkItemOutcomeWithList<TransitionSessionWorkItemOutcome>, DbError> {
        SessionsDb(&self.handle).transition_session_work_item_with_list(session_id, item_id, input)
    }

    #[cfg(test)]
    pub(crate) fn upsert_session_work_items_batch(
        &self,
        session_id: &str,
        inputs: Vec<UpsertSessionWorkItemInput>,
    ) -> Result<Vec<UpsertSessionWorkItemOutcome>, DbError> {
        let batch =
            self.upsert_session_work_items_batch_with_idempotency(session_id, inputs, None)?;
        Ok(batch.outcomes)
    }
}
