pub use af_desk_db_access::remote_trust::*;

use af_protocol::hybrid_worker::{
    CloudWebTaskLease, OwnerApprovedCloudPlan, OwnerApprovedPlan, WorkerTaskLease,
};
use af_protocol::remote::{
    ApprovedDeviceRecord, REMOTE_P256_PUBKEY_LEN, REMOTE_TICKET_ID_LEN, REMOTE_X25519_KEY_LEN,
};

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn ensure_remote_host_identity(
        &self,
        host_id: &str,
        host_key_epoch: u64,
        host_identity_pubkey: Option<&[u8; REMOTE_P256_PUBKEY_LEN]>,
        host_noise_pubkey: Option<&[u8; REMOTE_X25519_KEY_LEN]>,
        now_ms: u64,
    ) -> Result<RemoteHostIdentityRow, crate::DbError> {
        AccessDb(&self.handle).ensure_remote_host_identity(
            host_id,
            host_key_epoch,
            host_identity_pubkey,
            host_noise_pubkey,
            now_ms,
        )
    }

    pub fn get_remote_host_identity(
        &self,
        host_id: &str,
    ) -> Result<Option<RemoteHostIdentityRow>, crate::DbError> {
        AccessDb(&self.handle).get_remote_host_identity(host_id)
    }

    pub fn get_remote_estop_epoch(&self) -> Result<u64, crate::DbError> {
        AccessDb(&self.handle).get_remote_estop_epoch()
    }

    pub fn advance_remote_host_key_epoch(
        &self,
        host_id: &str,
        new_epoch: u64,
        new_identity_pubkey: Option<&[u8; REMOTE_P256_PUBKEY_LEN]>,
        new_noise_pubkey: Option<&[u8; REMOTE_X25519_KEY_LEN]>,
        restore_invalidated: bool,
        now_ms: u64,
    ) -> Result<(RemoteHostIdentityRow, usize), crate::DbError> {
        AccessDb(&self.handle).advance_remote_host_key_epoch(
            host_id,
            new_epoch,
            new_identity_pubkey,
            new_noise_pubkey,
            restore_invalidated,
            now_ms,
        )
    }

    pub fn upsert_approved_remote_device(
        &self,
        host_id: &str,
        record: &ApprovedDeviceRecord,
        now_ms: u64,
    ) -> Result<RemoteDevicePermissionRow, crate::DbError> {
        AccessDb(&self.handle).upsert_approved_remote_device(host_id, record, now_ms)
    }

    pub fn update_remote_device_permissions(
        &self,
        input: UpdateRemoteDevicePermissionsInput<'_>,
    ) -> Result<(RemoteDevicePermissionRow, usize), crate::DbError> {
        AccessDb(&self.handle).update_remote_device_permissions(input)
    }

    pub fn revoke_remote_device(
        &self,
        host_id: &str,
        device_id: &str,
        actor: &str,
        revoked_at_ms: u64,
    ) -> Result<RemoteDeviceRevocationReport, crate::DbError> {
        AccessDb(&self.handle).revoke_remote_device(host_id, device_id, actor, revoked_at_ms)
    }

    pub fn get_remote_device_permission(
        &self,
        host_id: &str,
        device_id: &str,
    ) -> Result<Option<RemoteDevicePermissionRow>, crate::DbError> {
        AccessDb(&self.handle).get_remote_device_permission(host_id, device_id)
    }

    pub fn list_remote_device_permissions(
        &self,
        host_id: &str,
    ) -> Result<Vec<RemoteDevicePermissionRow>, crate::DbError> {
        AccessDb(&self.handle).list_remote_device_permissions(host_id)
    }

    pub fn list_remote_device_permission_history(
        &self,
        host_id: &str,
        device_id: &str,
    ) -> Result<Vec<RemoteDevicePermissionHistoryRow>, crate::DbError> {
        AccessDb(&self.handle).list_remote_device_permission_history(host_id, device_id)
    }

    pub fn verify_remote_device_active(
        &self,
        host_id: &str,
        device_id: &str,
        device_key_epoch: u64,
        permission_epoch: Option<u64>,
        now_ms: u64,
    ) -> Result<RemoteDevicePermissionRow, crate::DbError> {
        AccessDb(&self.handle).verify_remote_device_active(
            host_id,
            device_id,
            device_key_epoch,
            permission_epoch,
            now_ms,
        )
    }

    pub fn record_remote_resumption_ticket_issued(
        &self,
        input: RecordRemoteResumptionTicketInput<'_>,
    ) -> Result<RemoteResumptionTicketRow, crate::DbError> {
        AccessDb(&self.handle).record_remote_resumption_ticket_issued(input)
    }

    pub fn consume_remote_resumption_ticket(
        &self,
        input: ConsumeRemoteResumptionTicketInput<'_>,
    ) -> Result<RemoteResumptionTicketRow, crate::DbError> {
        AccessDb(&self.handle).consume_remote_resumption_ticket(input)
    }

    pub fn get_remote_resumption_ticket(
        &self,
        host_id: &str,
        ticket_id: &[u8; REMOTE_TICKET_ID_LEN],
    ) -> Result<Option<RemoteResumptionTicketRow>, crate::DbError> {
        AccessDb(&self.handle).get_remote_resumption_ticket(host_id, ticket_id)
    }

    pub fn list_revoked_remote_resumption_ticket_hashes(
        &self,
        host_id: &str,
        now_ms: u64,
    ) -> Result<Vec<(String, u64)>, crate::DbError> {
        AccessDb(&self.handle).list_revoked_remote_resumption_ticket_hashes(host_id, now_ms)
    }

    pub fn record_remote_approved_plan(
        &self,
        host_id: &str,
        plan: &OwnerApprovedPlan,
        now_ms: u64,
    ) -> Result<RemoteApprovedPlanRow, crate::DbError> {
        AccessDb(&self.handle).record_remote_approved_plan(host_id, plan, now_ms)
    }

    pub fn record_remote_approved_plan_and_issue_lease_with_paths(
        &self,
        host_id: &str,
        plan: &OwnerApprovedPlan,
        lease: &WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<(RemoteApprovedPlanRow, RemoteWorkLeaseRow), crate::DbError> {
        AccessDb(&self.handle).record_remote_approved_plan_and_issue_lease_with_paths(
            host_id,
            plan,
            lease,
            expected_project_id,
            session_id,
            owned_paths,
            now_ms,
        )
    }

    pub fn issue_remote_work_lease_with_paths(
        &self,
        host_id: &str,
        lease: &WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<RemoteWorkLeaseRow, crate::DbError> {
        AccessDb(&self.handle).issue_remote_work_lease_with_paths(
            host_id,
            lease,
            expected_project_id,
            session_id,
            owned_paths,
            now_ms,
        )
    }

    pub fn record_remote_approved_cloud_plan(
        &self,
        host_id: &str,
        plan: &OwnerApprovedCloudPlan,
        now_ms: u64,
    ) -> Result<RemoteApprovedPlanRow, crate::DbError> {
        AccessDb(&self.handle).record_remote_approved_cloud_plan(host_id, plan, now_ms)
    }

    pub fn record_remote_approved_cloud_plan_and_issue_lease(
        &self,
        host_id: &str,
        plan: &OwnerApprovedCloudPlan,
        lease: &CloudWebTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<(RemoteApprovedPlanRow, RemoteWorkLeaseRow), crate::DbError> {
        AccessDb(&self.handle).record_remote_approved_cloud_plan_and_issue_lease(
            host_id,
            plan,
            lease,
            expected_project_id,
            session_id,
            owned_paths,
            now_ms,
        )
    }

    pub fn issue_remote_cloud_work_lease(
        &self,
        host_id: &str,
        lease: &CloudWebTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<RemoteWorkLeaseRow, crate::DbError> {
        AccessDb(&self.handle).issue_remote_cloud_work_lease(
            host_id,
            lease,
            expected_project_id,
            session_id,
            owned_paths,
            now_ms,
        )
    }

    pub fn record_remote_work_lease_evidence(
        &self,
        input: RecordRemoteWorkLeaseEvidenceInput<'_>,
    ) -> Result<RemoteWorkLeaseEvidenceRow, crate::DbError> {
        AccessDb(&self.handle).record_remote_work_lease_evidence(input)
    }

    pub fn record_remote_work_lease_evidence_with_clock(
        &self,
        input: RecordRemoteWorkLeaseEvidenceInput<'_>,
        now_fn: impl FnOnce() -> u64,
    ) -> Result<RemoteWorkLeaseEvidenceRow, crate::DbError> {
        AccessDb(&self.handle).record_remote_work_lease_evidence_with_clock(input, now_fn)
    }

    pub fn list_remote_work_lease_evidence(
        &self,
        host_id: &str,
        lease_id: &str,
    ) -> Result<Vec<RemoteWorkLeaseEvidenceRow>, crate::DbError> {
        AccessDb(&self.handle).list_remote_work_lease_evidence(host_id, lease_id)
    }

    pub fn remote_work_evidence_usage_bytes(
        &self,
        host_id: &str,
        lease_id: &str,
        now_ms: u64,
    ) -> Result<RemoteWorkEvidenceUsage, crate::DbError> {
        AccessDb(&self.handle).remote_work_evidence_usage_bytes(host_id, lease_id, now_ms)
    }

    pub fn record_remote_approved_plan_and_issue_lease(
        &self,
        host_id: &str,
        plan: &OwnerApprovedPlan,
        lease: &WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        now_ms: u64,
    ) -> Result<(RemoteApprovedPlanRow, RemoteWorkLeaseRow), crate::DbError> {
        AccessDb(&self.handle).record_remote_approved_plan_and_issue_lease(
            host_id,
            plan,
            lease,
            expected_project_id,
            session_id,
            now_ms,
        )
    }

    pub fn revoke_remote_approved_plan(
        &self,
        host_id: &str,
        plan_id: &str,
        now_ms: u64,
    ) -> Result<RemoteApprovedPlanRow, crate::DbError> {
        AccessDb(&self.handle).revoke_remote_approved_plan(host_id, plan_id, now_ms)
    }

    pub fn get_remote_approved_plan(
        &self,
        host_id: &str,
        plan_id: &str,
    ) -> Result<Option<RemoteApprovedPlanRow>, crate::DbError> {
        AccessDb(&self.handle).get_remote_approved_plan(host_id, plan_id)
    }

    pub fn list_remote_approved_plans(
        &self,
        host_id: &str,
    ) -> Result<Vec<RemoteApprovedPlanRow>, crate::DbError> {
        AccessDb(&self.handle).list_remote_approved_plans(host_id)
    }

    pub fn issue_remote_work_lease(
        &self,
        host_id: &str,
        lease: &WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        now_ms: u64,
    ) -> Result<RemoteWorkLeaseRow, crate::DbError> {
        AccessDb(&self.handle).issue_remote_work_lease(
            host_id,
            lease,
            expected_project_id,
            session_id,
            now_ms,
        )
    }

    pub fn start_remote_work_lease(
        &self,
        host_id: &str,
        lease_id: &str,
        node_id: &str,
        node_key_epoch: u64,
        now_ms: u64,
    ) -> Result<RemoteWorkLeaseRow, crate::DbError> {
        AccessDb(&self.handle).start_remote_work_lease(
            host_id,
            lease_id,
            node_id,
            node_key_epoch,
            now_ms,
        )
    }

    pub fn start_remote_work_lease_with_clock(
        &self,
        host_id: &str,
        lease_id: &str,
        node_id: &str,
        node_key_epoch: u64,
        now_fn: impl FnOnce() -> u64,
    ) -> Result<RemoteWorkLeaseRow, crate::DbError> {
        AccessDb(&self.handle).start_remote_work_lease_with_clock(
            host_id,
            lease_id,
            node_id,
            node_key_epoch,
            now_fn,
        )
    }

    pub fn submit_remote_work_lease_result(
        &self,
        input: SubmitRemoteWorkLeaseResultInput<'_>,
    ) -> Result<SubmitRemoteWorkLeaseResultOutcome, crate::DbError> {
        AccessDb(&self.handle).submit_remote_work_lease_result(input)
    }

    pub fn submit_remote_work_lease_result_with_clock(
        &self,
        input: SubmitRemoteWorkLeaseResultInput<'_>,
        now_fn: impl FnOnce() -> u64,
    ) -> Result<SubmitRemoteWorkLeaseResultOutcome, crate::DbError> {
        AccessDb(&self.handle).submit_remote_work_lease_result_with_clock(input, now_fn)
    }

    pub fn request_remote_work_lease_stop(
        &self,
        host_id: &str,
        lease_id: &str,
        actor: &str,
        now_ms: u64,
    ) -> Result<RemoteWorkLeaseRow, crate::DbError> {
        AccessDb(&self.handle).request_remote_work_lease_stop(host_id, lease_id, actor, now_ms)
    }

    pub fn sweep_expired_remote_work_leases(
        &self,
        host_id: &str,
        now_ms: u64,
    ) -> Result<SweepExpiredRemoteWorkLeasesReport, crate::DbError> {
        AccessDb(&self.handle).sweep_expired_remote_work_leases(host_id, now_ms)
    }

    pub fn get_remote_work_lease(
        &self,
        host_id: &str,
        lease_id: &str,
    ) -> Result<Option<RemoteWorkLeaseRow>, crate::DbError> {
        AccessDb(&self.handle).get_remote_work_lease(host_id, lease_id)
    }

    pub fn list_remote_work_leases(
        &self,
        host_id: &str,
        plan_id: Option<&str>,
    ) -> Result<Vec<RemoteWorkLeaseRow>, crate::DbError> {
        AccessDb(&self.handle).list_remote_work_leases(host_id, plan_id)
    }

    pub fn count_remote_work_leases(
        &self,
        host_id: &str,
    ) -> Result<RemoteWorkLeaseCounts, crate::DbError> {
        AccessDb(&self.handle).count_remote_work_leases(host_id)
    }

    pub fn list_active_remote_work_leases(
        &self,
        host_id: &str,
    ) -> Result<Vec<RemoteWorkLeaseRow>, crate::DbError> {
        AccessDb(&self.handle).list_active_remote_work_leases(host_id)
    }

    pub fn list_remote_work_leases_for_target_node(
        &self,
        host_id: &str,
        target_node_id: &str,
    ) -> Result<Vec<RemoteWorkLeaseRow>, crate::DbError> {
        AccessDb(&self.handle).list_remote_work_leases_for_target_node(host_id, target_node_id)
    }

    pub fn list_remote_work_lease_history(
        &self,
        host_id: &str,
        lease_id: &str,
    ) -> Result<Vec<RemoteWorkLeaseHistoryRow>, crate::DbError> {
        AccessDb(&self.handle).list_remote_work_lease_history(host_id, lease_id)
    }

    pub fn list_remote_work_lease_responses(
        &self,
        host_id: &str,
        lease_id: &str,
    ) -> Result<Vec<RemoteWorkLeaseResponseRow>, crate::DbError> {
        AccessDb(&self.handle).list_remote_work_lease_responses(host_id, lease_id)
    }
}
