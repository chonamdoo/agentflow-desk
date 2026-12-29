pub use af_desk_db_delivery::qa_nodes_leases::{
    CANONICAL_QA_REASON_CODES, DEFAULT_QA_LEASE_TTL_MS, QA_NODE_ONLINE_WINDOW_SECS,
    QA_REPORT_ARTIFACT_PREFIX, QA_SUMMARY_JSON_ARTIFACT_ID, QaNodeAttemptAccess, QaNodeBinding,
    normalize_qa_reason_code, now_mono_ms, rearm_qa_leases_on_conn,
};
pub(crate) use af_desk_db_delivery::qa_nodes_leases::{
    is_any_qa_node_online_for_request, sweep_expired_qa_leases_on_conn,
};
use serde_json::Value;
use std::path::Path;

use crate::migrate::DeskDb;
use af_desk_db_delivery::DeliveryDb;

impl DeskDb {
    pub fn register_qa_node(&self, input: &Value) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).register_qa_node(input)
    }

    pub fn list_qa_nodes(&self) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).list_qa_nodes()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn sweep_expired_qa_leases_at(
        &self,
        current_mono_ms: i64,
    ) -> Result<(usize, usize), crate::DbError> {
        DeliveryDb(&self.handle).sweep_expired_qa_leases_at(current_mono_ms)
    }

    pub fn heartbeat_qa_node(&self, input: &Value) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).heartbeat_qa_node(input)
    }

    pub fn claim_qa_job(&self, input: &Value) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).claim_qa_job(input)
    }

    pub fn start_qa_job_lease(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).start_qa_job_lease(request_id, platform, attempt, input)
    }

    pub fn heartbeat_qa_job_lease(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).heartbeat_qa_job_lease(request_id, platform, attempt, input)
    }

    pub fn release_qa_job_lease(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).release_qa_job_lease(request_id, platform, attempt, input)
    }

    pub fn cancel_ack_qa_job_lease(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).cancel_ack_qa_job_lease(request_id, platform, attempt, input)
    }

    pub fn qa_stale_lease_cancel_requested(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
    ) -> Result<bool, crate::DbError> {
        DeliveryDb(&self.handle)
            .qa_stale_lease_cancel_requested(request_id, platform, attempt, input)
    }

    pub fn report_qa_attempt_with_evidence_files(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
        evidence_root: &Path,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).report_qa_attempt_with_evidence_files(
            request_id,
            platform,
            attempt,
            input,
            evidence_root,
        )
    }

    pub fn revoke_qa_node_by_session_id(&self, session_id: &str) -> Result<usize, crate::DbError> {
        DeliveryDb(&self.handle).revoke_qa_node_by_session_id(session_id)
    }

    pub fn revoke_all_qa_nodes(&self) -> Result<usize, crate::DbError> {
        DeliveryDb(&self.handle).revoke_all_qa_nodes()
    }

    pub fn verify_qa_node_session_active(
        &self,
        node_id: &str,
        session_id: &str,
    ) -> Result<(), crate::DbError> {
        DeliveryDb(&self.handle).verify_qa_node_session_active(node_id, session_id)
    }

    pub fn resolve_active_qa_node_by_node_id(
        &self,
        node_id: &str,
    ) -> Result<QaNodeBinding, crate::DbError> {
        DeliveryDb(&self.handle).resolve_active_qa_node_by_node_id(node_id)
    }

    pub fn verify_qa_node_owns_attempt(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        node_id: &str,
        session_id: &str,
    ) -> Result<(), crate::DbError> {
        DeliveryDb(&self.handle)
            .verify_qa_node_owns_attempt(request_id, platform, attempt, node_id, session_id)
    }

    pub fn verify_qa_node_attempt_scope_and_owner(
        &self,
        access: &QaNodeAttemptAccess<'_>,
    ) -> Result<(), crate::DbError> {
        DeliveryDb(&self.handle).verify_qa_node_attempt_scope_and_owner(access)
    }

    pub fn verify_qa_node_lease_scope(
        &self,
        lease_id: &str,
        node_id: &str,
        session_id: &str,
        allowed_project_ids: &[String],
        allowed_platforms: &[String],
    ) -> Result<(), crate::DbError> {
        DeliveryDb(&self.handle).verify_qa_node_lease_scope(
            lease_id,
            node_id,
            session_id,
            allowed_project_ids,
            allowed_platforms,
        )
    }

    pub fn get_qa_artifact_meta(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
        artifact_id: &str,
    ) -> Result<Option<(String, String, i64)>, crate::DbError> {
        DeliveryDb(&self.handle).get_qa_artifact_meta(request_id, platform, attempt, artifact_id)
    }

    pub fn qa_artifact_bytes_totals(
        &self,
        request_id: &str,
        platform: &str,
        attempt: i64,
    ) -> Result<(u64, u64), crate::DbError> {
        DeliveryDb(&self.handle).qa_artifact_bytes_totals(request_id, platform, attempt)
    }

    pub fn record_qa_artifact_idempotent(
        &self,
        input: af_desk_db_core::QaArtifactInput<'_>,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).record_qa_artifact_idempotent(input)
    }

    pub fn record_qa_artifact_if_authorized(
        &self,
        input: af_desk_db_core::QaArtifactInput<'_>,
        access: &QaNodeAttemptAccess<'_>,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).record_qa_artifact_if_authorized(input, access)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn report_qa_attempt_with_evidence_files_at(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
        evidence_root: &Path,
        mono_ms: (i64, i64),
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).report_qa_attempt_with_evidence_files_at(
            request_id,
            platform,
            attempt,
            input,
            evidence_root,
            mono_ms,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn report_qa_attempt_with_evidence_at(
        &self,
        request_id: Option<&str>,
        platform: Option<&str>,
        attempt: Option<i64>,
        input: &Value,
        commit_mono_ms: i64,
    ) -> Result<Value, crate::DbError> {
        DeliveryDb(&self.handle).report_qa_attempt_with_evidence_at(
            request_id,
            platform,
            attempt,
            input,
            commit_mono_ms,
        )
    }
}
