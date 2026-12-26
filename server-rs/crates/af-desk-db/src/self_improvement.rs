pub use af_desk_db_delivery::self_improvement::*;
use serde_json::Value;

use crate::migrate::DeskDb;
use af_desk_db_delivery::DeliveryDb;

impl DeskDb {
    pub fn list_self_improvement_proposals(
        &self,
        project_id: &str,
    ) -> Result<Vec<Value>, crate::DbError> {
        DeliveryDb(&self.handle).list_self_improvement_proposals(project_id)
    }

    pub fn get_self_improvement_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).get_self_improvement_proposal(project_id, proposal_id)
    }

    pub fn upsert_self_improvement_proposals(
        &self,
        project_id: &str,
        proposals: &[Value],
    ) -> Result<Vec<Value>, crate::DbError> {
        DeliveryDb(&self.handle).upsert_self_improvement_proposals(project_id, proposals)
    }

    pub fn record_impossible_task(
        &self,
        project_id: &str,
        proposal_id: &str,
        dedup_key: Option<&str>,
        proposal: &Value,
    ) -> Result<(Value, bool), crate::DbError> {
        DeliveryDb(&self.handle).record_impossible_task(
            project_id,
            proposal_id,
            dedup_key,
            proposal,
        )
    }

    pub fn update_self_improvement_proposal(
        &self,
        project_id: &str,
        proposal_id: &str,
        update: &ProposalAuditUpdate<'_>,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).update_self_improvement_proposal(project_id, proposal_id, update)
    }

    pub fn record_proposal_review(
        &self,
        project_id: &str,
        proposal_id: &str,
        review_record: &Value,
        next_review_status: &str,
        next_status: Option<&str>,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).record_proposal_review(
            project_id,
            proposal_id,
            review_record,
            next_review_status,
            next_status,
        )
    }

    pub fn record_impossible_replay(
        &self,
        project_id: &str,
        proposal_id: &str,
        attempt: &ReplayAttemptInput<'_>,
    ) -> Result<(Value, Value), crate::DbError> {
        DeliveryDb(&self.handle).record_impossible_replay(project_id, proposal_id, attempt)
    }

    pub fn self_improvement_slop_meter(&self, project_id: &str) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).self_improvement_slop_meter(project_id)
    }

    pub fn list_self_improvement_lessons(
        &self,
        project_id: &str,
    ) -> Result<Vec<Value>, crate::DbError> {
        DeliveryDb(&self.handle).list_self_improvement_lessons(project_id)
    }

    pub fn upsert_self_improvement_lesson(
        &self,
        project_id: &str,
        text: &str,
        source_ref: Option<&str>,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).upsert_self_improvement_lesson(project_id, text, source_ref)
    }

    pub fn upsert_self_improvement_lesson_with_metadata(
        &self,
        project_id: &str,
        text: &str,
        source_ref: Option<&str>,
        rollback_metadata: Option<&Value>,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).upsert_self_improvement_lesson_with_metadata(
            project_id,
            text,
            source_ref,
            rollback_metadata,
        )
    }

    pub fn append_harness_issue_dedup(
        &self,
        session_id: Option<&str>,
        payload: &Value,
    ) -> Result<(i64, bool), crate::DbError> {
        DeliveryDb(&self.handle).append_harness_issue_dedup(session_id, payload)
    }

    pub fn forget_self_improvement_lesson(
        &self,
        project_id: &str,
        lesson_id: &str,
    ) -> Result<bool, crate::DbError> {
        DeliveryDb(&self.handle).forget_self_improvement_lesson(project_id, lesson_id)
    }
}
