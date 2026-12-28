use std::future::Future;
use std::pin::Pin;

use af_protocol::{
    ChunkedEvidenceHeader, EvidenceUploadReservation, HybridWorkerError, validate_evidence_budgets,
};
use serde_json::Value;
use thiserror::Error;

use crate::client::{
    ArtifactUploadResponse, ClaimJobRequest, ClaimedJob, ClientError, HealthResponse,
    LeaseActionResponse, QaNodeClient, RegisterNodeRequest, RegisterNodeResponse,
    ReportAttemptRequest,
};

pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const UNSHIP_TRIGGER: &str = "Remove EncryptedRemoteTransportStub once the live encrypted-remote Noise IK outbound adapter replaces this stub and passes end-to-end verification.";
pub const ENCRYPTED_REMOTE_TRANSPORT_DISABLED_CODE: &str = "encrypted_remote_transport_disabled";
pub const ENCRYPTED_REMOTE_TRANSPORT_UNAVAILABLE_CODE: &str =
    "encrypted_remote_transport_unavailable";

pub type TransportFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, ClientError>> + Send + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    HttpTailscale,
    EncryptedRemote,
}

impl TransportKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HttpTailscale => "http_tailscale",
            Self::EncryptedRemote => "encrypted_remote",
        }
    }
}

pub fn is_class_b_disabled() -> bool {
    std::env::var(CLASS_B_OFF_ENV).ok().as_deref() == Some("1")
}

pub trait QaNodeTransport: Send + Sync {
    fn kind(&self) -> TransportKind;

    fn health<'a>(&'a self) -> TransportFuture<'a, HealthResponse>;

    fn register<'a>(
        &'a self,
        req: &'a RegisterNodeRequest,
    ) -> TransportFuture<'a, RegisterNodeResponse>;

    fn claim<'a>(&'a self, req: &'a ClaimJobRequest) -> TransportFuture<'a, Option<ClaimedJob>>;

    fn started<'a>(
        &'a self,
        job: &'a ClaimedJob,
        node_id: &'a str,
        device_id: &'a str,
        lease_ttl_ms: u64,
    ) -> TransportFuture<'a, LeaseActionResponse>;

    fn heartbeat<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        lease_id: &'a str,
        node_id: &'a str,
        lease_ttl_ms: u64,
    ) -> TransportFuture<'a, LeaseActionResponse>;

    fn cancel_ack<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        lease_id: &'a str,
        node_id: &'a str,
    ) -> TransportFuture<'a, Value>;

    fn release<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        lease_id: &'a str,
        node_id: &'a str,
    ) -> TransportFuture<'a, Value>;

    fn upload_artifact<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        rel_path: &'a str,
        content_type: &'a str,
        bytes: Vec<u8>,
    ) -> TransportFuture<'a, ArtifactUploadResponse>;

    fn report<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        req: &'a ReportAttemptRequest,
    ) -> TransportFuture<'a, Value>;
}

#[derive(Debug, Clone)]
pub struct HttpTailscaleTransport {
    client: QaNodeClient,
}

impl HttpTailscaleTransport {
    pub fn new(client: QaNodeClient) -> Self {
        Self { client }
    }

    pub fn client(&self) -> &QaNodeClient {
        &self.client
    }
}

impl QaNodeTransport for HttpTailscaleTransport {
    fn kind(&self) -> TransportKind {
        TransportKind::HttpTailscale
    }

    fn health<'a>(&'a self) -> TransportFuture<'a, HealthResponse> {
        Box::pin(self.client.health())
    }

    fn register<'a>(
        &'a self,
        req: &'a RegisterNodeRequest,
    ) -> TransportFuture<'a, RegisterNodeResponse> {
        Box::pin(self.client.register(req))
    }

    fn claim<'a>(&'a self, req: &'a ClaimJobRequest) -> TransportFuture<'a, Option<ClaimedJob>> {
        Box::pin(self.client.claim(req))
    }

    fn started<'a>(
        &'a self,
        job: &'a ClaimedJob,
        node_id: &'a str,
        device_id: &'a str,
        lease_ttl_ms: u64,
    ) -> TransportFuture<'a, LeaseActionResponse> {
        Box::pin(self.client.started(job, node_id, device_id, lease_ttl_ms))
    }

    fn heartbeat<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        lease_id: &'a str,
        node_id: &'a str,
        lease_ttl_ms: u64,
    ) -> TransportFuture<'a, LeaseActionResponse> {
        Box::pin(self.client.heartbeat(
            request_id,
            platform,
            attempt,
            lease_id,
            node_id,
            lease_ttl_ms,
        ))
    }

    fn cancel_ack<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        lease_id: &'a str,
        node_id: &'a str,
    ) -> TransportFuture<'a, Value> {
        Box::pin(
            self.client
                .cancel_ack(request_id, platform, attempt, lease_id, node_id),
        )
    }

    fn release<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        lease_id: &'a str,
        node_id: &'a str,
    ) -> TransportFuture<'a, Value> {
        Box::pin(
            self.client
                .release(request_id, platform, attempt, lease_id, node_id),
        )
    }

    fn upload_artifact<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        rel_path: &'a str,
        content_type: &'a str,
        bytes: Vec<u8>,
    ) -> TransportFuture<'a, ArtifactUploadResponse> {
        Box::pin(self.client.upload_artifact(
            request_id,
            platform,
            attempt,
            rel_path,
            content_type,
            bytes,
        ))
    }

    fn report<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        req: &'a ReportAttemptRequest,
    ) -> TransportFuture<'a, Value> {
        Box::pin(self.client.report(request_id, platform, attempt, req))
    }
}

#[derive(Debug, Clone)]
pub struct EncryptedRemoteTransportStub {
    coordinator_host_id: String,
    class_b_enabled: bool,
}

impl EncryptedRemoteTransportStub {
    pub fn new(coordinator_host_id: String) -> Self {
        Self {
            coordinator_host_id,
            class_b_enabled: !is_class_b_disabled(),
        }
    }

    pub fn with_class_b_enabled(mut self, enabled: bool) -> Self {
        self.class_b_enabled = enabled;
        self
    }

    pub fn coordinator_host_id(&self) -> &str {
        &self.coordinator_host_id
    }

    fn fail_closed(&self) -> ClientError {
        if !self.class_b_enabled {
            ClientError::Forbidden {
                code: ENCRYPTED_REMOTE_TRANSPORT_DISABLED_CODE.to_string(),
                message: "encrypted-remote transport adapter is disabled".to_string(),
            }
        } else {
            ClientError::Forbidden {
                code: ENCRYPTED_REMOTE_TRANSPORT_UNAVAILABLE_CODE.to_string(),
                message: "encrypted-remote outbound transport is not wired in this build"
                    .to_string(),
            }
        }
    }
}

impl QaNodeTransport for EncryptedRemoteTransportStub {
    fn kind(&self) -> TransportKind {
        TransportKind::EncryptedRemote
    }

    fn health<'a>(&'a self) -> TransportFuture<'a, HealthResponse> {
        let err = self.fail_closed();
        Box::pin(async move { Err(err) })
    }

    fn register<'a>(
        &'a self,
        _req: &'a RegisterNodeRequest,
    ) -> TransportFuture<'a, RegisterNodeResponse> {
        let err = self.fail_closed();
        Box::pin(async move { Err(err) })
    }

    fn claim<'a>(&'a self, _req: &'a ClaimJobRequest) -> TransportFuture<'a, Option<ClaimedJob>> {
        let err = self.fail_closed();
        Box::pin(async move { Err(err) })
    }

    fn started<'a>(
        &'a self,
        _job: &'a ClaimedJob,
        _node_id: &'a str,
        _device_id: &'a str,
        _lease_ttl_ms: u64,
    ) -> TransportFuture<'a, LeaseActionResponse> {
        let err = self.fail_closed();
        Box::pin(async move { Err(err) })
    }

    fn heartbeat<'a>(
        &'a self,
        _request_id: &'a str,
        _platform: &'a str,
        _attempt: i64,
        _lease_id: &'a str,
        _node_id: &'a str,
        _lease_ttl_ms: u64,
    ) -> TransportFuture<'a, LeaseActionResponse> {
        let err = self.fail_closed();
        Box::pin(async move { Err(err) })
    }

    fn cancel_ack<'a>(
        &'a self,
        _request_id: &'a str,
        _platform: &'a str,
        _attempt: i64,
        _lease_id: &'a str,
        _node_id: &'a str,
    ) -> TransportFuture<'a, Value> {
        let err = self.fail_closed();
        Box::pin(async move { Err(err) })
    }

    fn release<'a>(
        &'a self,
        _request_id: &'a str,
        _platform: &'a str,
        _attempt: i64,
        _lease_id: &'a str,
        _node_id: &'a str,
    ) -> TransportFuture<'a, Value> {
        let err = self.fail_closed();
        Box::pin(async move { Err(err) })
    }

    fn upload_artifact<'a>(
        &'a self,
        _request_id: &'a str,
        _platform: &'a str,
        _attempt: i64,
        _rel_path: &'a str,
        _content_type: &'a str,
        _bytes: Vec<u8>,
    ) -> TransportFuture<'a, ArtifactUploadResponse> {
        let err = self.fail_closed();
        Box::pin(async move { Err(err) })
    }

    fn report<'a>(
        &'a self,
        _request_id: &'a str,
        _platform: &'a str,
        _attempt: i64,
        _req: &'a ReportAttemptRequest,
    ) -> TransportFuture<'a, Value> {
        let err = self.fail_closed();
        Box::pin(async move { Err(err) })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveLeaseEvidenceSnapshot {
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub auth_session_id: String,
    pub node_id: String,
    pub lease_active: bool,
    pub lease_expires_at_ms: u64,
    pub job_used_bytes: u64,
    pub total_used_bytes: u64,
    pub available_free_bytes: u64,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EvidenceGuardError {
    #[error(transparent)]
    Protocol(#[from] HybridWorkerError),
    #[error("lease is not active")]
    LeaseInactive,
    #[error("lease expired: now={now_ms} >= expiresAtMs={expires_at_ms}")]
    LeaseExpired { now_ms: u64, expires_at_ms: u64 },
    #[error("lease id mismatch")]
    LeaseIdMismatch,
    #[error("coordinator host id mismatch")]
    CoordinatorHostMismatch,
    #[error("auth session id mismatch")]
    AuthSessionMismatch,
    #[error("node id mismatch")]
    NodeIdMismatch,
    #[error("evidence upload already committed")]
    UploadAlreadyCommitted,
    #[error("evidence reservation mismatch on field: {0}")]
    ReservationMismatch(&'static str),
    #[error("chunk byte length does not match header")]
    ChunkSizeMismatch,
    #[error("chunk sha256 digest does not match header")]
    ChunkDigestMismatch,
    #[error("file size {actual} exceeds reserved bytes {reserved}")]
    FileExceedsReservation { actual: u64, reserved: u64 },
    #[error("file sha256 digest mismatch")]
    FileDigestMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceUploadToken {
    upload_id: String,
    lease_id: String,
    coordinator_host_id: String,
    auth_session_id: String,
    node_id: String,
    artifact_rel_path: String,
    reserved_file_bytes: u64,
    committed: bool,
}

impl EvidenceUploadToken {
    pub fn upload_id(&self) -> &str {
        &self.upload_id
    }

    pub fn lease_id(&self) -> &str {
        &self.lease_id
    }

    pub fn coordinator_host_id(&self) -> &str {
        &self.coordinator_host_id
    }

    pub fn auth_session_id(&self) -> &str {
        &self.auth_session_id
    }

    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    pub fn artifact_rel_path(&self) -> &str {
        &self.artifact_rel_path
    }

    pub const fn reserved_file_bytes(&self) -> u64 {
        self.reserved_file_bytes
    }

    pub const fn is_committed(&self) -> bool {
        self.committed
    }
}

pub struct ActiveLeaseEvidenceGuard;

impl ActiveLeaseEvidenceGuard {
    pub fn begin_upload(
        reservation: &EvidenceUploadReservation,
        active: &ActiveLeaseEvidenceSnapshot,
        now_ms: u64,
    ) -> Result<EvidenceUploadToken, EvidenceGuardError> {
        reservation.validate_budgets()?;
        verify_active_binding(
            &reservation.lease_id,
            &reservation.coordinator_host_id,
            &reservation.auth_session_id,
            &reservation.node_id,
            active,
            now_ms,
        )?;
        validate_evidence_budgets(
            reservation.file_bytes,
            active.job_used_bytes,
            active.total_used_bytes,
            active.available_free_bytes,
        )?;
        Ok(EvidenceUploadToken {
            upload_id: reservation.upload_id.clone(),
            lease_id: reservation.lease_id.clone(),
            coordinator_host_id: reservation.coordinator_host_id.clone(),
            auth_session_id: reservation.auth_session_id.clone(),
            node_id: reservation.node_id.clone(),
            artifact_rel_path: reservation.artifact_rel_path.clone(),
            reserved_file_bytes: reservation.file_bytes,
            committed: false,
        })
    }

    pub fn verify_chunk(
        token: &EvidenceUploadToken,
        header: &ChunkedEvidenceHeader,
        chunk_bytes: &[u8],
        active: &ActiveLeaseEvidenceSnapshot,
        now_ms: u64,
    ) -> Result<(), EvidenceGuardError> {
        if token.committed {
            return Err(EvidenceGuardError::UploadAlreadyCommitted);
        }
        header.validate()?;
        if header.upload_id != token.upload_id {
            return Err(EvidenceGuardError::ReservationMismatch("uploadId"));
        }
        if header.artifact_rel_path != token.artifact_rel_path {
            return Err(EvidenceGuardError::ReservationMismatch("artifactRelPath"));
        }
        if header.total_file_bytes != token.reserved_file_bytes {
            return Err(EvidenceGuardError::ReservationMismatch("totalFileBytes"));
        }
        verify_active_binding(
            &token.lease_id,
            &token.coordinator_host_id,
            &token.auth_session_id,
            &token.node_id,
            active,
            now_ms,
        )?;
        if header.lease_id != token.lease_id {
            return Err(EvidenceGuardError::LeaseIdMismatch);
        }
        if header.coordinator_host_id != token.coordinator_host_id {
            return Err(EvidenceGuardError::CoordinatorHostMismatch);
        }
        if header.auth_session_id != token.auth_session_id {
            return Err(EvidenceGuardError::AuthSessionMismatch);
        }
        if header.node_id != token.node_id {
            return Err(EvidenceGuardError::NodeIdMismatch);
        }
        if chunk_bytes.len() as u64 != u64::from(header.chunk_bytes) {
            return Err(EvidenceGuardError::ChunkSizeMismatch);
        }
        let actual_chunk_sha = af_redact::sha256_hex(chunk_bytes);
        if actual_chunk_sha != header.chunk_sha256 {
            return Err(EvidenceGuardError::ChunkDigestMismatch);
        }
        Ok(())
    }

    pub fn commit_upload(
        token: &mut EvidenceUploadToken,
        actual_file_bytes: u64,
        actual_file_sha256: &str,
        expected_file_sha256: &str,
        active: &ActiveLeaseEvidenceSnapshot,
        now_ms: u64,
    ) -> Result<(), EvidenceGuardError> {
        if token.committed {
            return Err(EvidenceGuardError::UploadAlreadyCommitted);
        }
        verify_active_binding(
            &token.lease_id,
            &token.coordinator_host_id,
            &token.auth_session_id,
            &token.node_id,
            active,
            now_ms,
        )?;
        if actual_file_bytes == 0 || actual_file_bytes > token.reserved_file_bytes {
            return Err(EvidenceGuardError::FileExceedsReservation {
                actual: actual_file_bytes,
                reserved: token.reserved_file_bytes,
            });
        }
        validate_evidence_budgets(
            actual_file_bytes,
            active.job_used_bytes,
            active.total_used_bytes,
            active.available_free_bytes,
        )?;
        if actual_file_sha256 != expected_file_sha256 {
            return Err(EvidenceGuardError::FileDigestMismatch);
        }
        token.committed = true;
        Ok(())
    }
}

fn verify_active_binding(
    lease_id: &str,
    coordinator_host_id: &str,
    auth_session_id: &str,
    node_id: &str,
    active: &ActiveLeaseEvidenceSnapshot,
    now_ms: u64,
) -> Result<(), EvidenceGuardError> {
    if !active.lease_active {
        return Err(EvidenceGuardError::LeaseInactive);
    }
    if now_ms >= active.lease_expires_at_ms {
        return Err(EvidenceGuardError::LeaseExpired {
            now_ms,
            expires_at_ms: active.lease_expires_at_ms,
        });
    }
    if active.lease_id != lease_id {
        return Err(EvidenceGuardError::LeaseIdMismatch);
    }
    if active.coordinator_host_id != coordinator_host_id {
        return Err(EvidenceGuardError::CoordinatorHostMismatch);
    }
    if active.auth_session_id != auth_session_id {
        return Err(EvidenceGuardError::AuthSessionMismatch);
    }
    if active.node_id != node_id {
        return Err(EvidenceGuardError::NodeIdMismatch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use af_protocol::{
        HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES, HYBRID_EVIDENCE_MAX_FILE_BYTES,
        HYBRID_EVIDENCE_MAX_JOB_BYTES, HYBRID_EVIDENCE_MAX_TOTAL_BYTES,
        HYBRID_EVIDENCE_MIN_FREE_BYTES,
    };

    use super::*;

    fn sample_reservation(file_bytes: u64) -> EvidenceUploadReservation {
        EvidenceUploadReservation {
            upload_id: "up-1".to_string(),
            lease_id: "lease-1".to_string(),
            coordinator_host_id: "gcp-pm-seoul".to_string(),
            auth_session_id: "auth-sess-1".to_string(),
            node_id: "mac-qa-1".to_string(),
            artifact_rel_path: "shots/home.png".to_string(),
            file_bytes,
            job_used_bytes: 0,
            total_used_bytes: 0,
            available_free_bytes: HYBRID_EVIDENCE_MIN_FREE_BYTES + 100 * 1024 * 1024,
        }
    }

    fn sample_active_snapshot() -> ActiveLeaseEvidenceSnapshot {
        ActiveLeaseEvidenceSnapshot {
            lease_id: "lease-1".to_string(),
            coordinator_host_id: "gcp-pm-seoul".to_string(),
            auth_session_id: "auth-sess-1".to_string(),
            node_id: "mac-qa-1".to_string(),
            lease_active: true,
            lease_expires_at_ms: 60_000,
            job_used_bytes: 0,
            total_used_bytes: 0,
            available_free_bytes: HYBRID_EVIDENCE_MIN_FREE_BYTES + 100 * 1024 * 1024,
        }
    }

    #[test]
    fn evidence_guard_rejects_budget_violations_at_start() {
        let active = sample_active_snapshot();

        let over_file = sample_reservation(HYBRID_EVIDENCE_MAX_FILE_BYTES + 1);
        assert!(matches!(
            ActiveLeaseEvidenceGuard::begin_upload(&over_file, &active, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "file", .. }
            ))
        ));

        let mut over_job = sample_reservation(1024);
        over_job.job_used_bytes = HYBRID_EVIDENCE_MAX_JOB_BYTES;
        assert!(matches!(
            ActiveLeaseEvidenceGuard::begin_upload(&over_job, &active, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "job", .. }
            ))
        ));

        let mut over_total = sample_reservation(1024);
        over_total.total_used_bytes = HYBRID_EVIDENCE_MAX_TOTAL_BYTES;
        assert!(matches!(
            ActiveLeaseEvidenceGuard::begin_upload(&over_total, &active, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "total", .. }
            ))
        ));

        let mut low_free = sample_reservation(1024);
        low_free.available_free_bytes = HYBRID_EVIDENCE_MIN_FREE_BYTES;
        assert!(matches!(
            ActiveLeaseEvidenceGuard::begin_upload(&low_free, &active, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::InsufficientFreeSpace { .. }
            ))
        ));

        let reservation = sample_reservation(1024);
        let mut live_over_job = sample_active_snapshot();
        live_over_job.job_used_bytes = HYBRID_EVIDENCE_MAX_JOB_BYTES;
        assert!(matches!(
            ActiveLeaseEvidenceGuard::begin_upload(&reservation, &live_over_job, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "job", .. }
            ))
        ));
    }

    #[test]
    fn evidence_guard_enforces_active_lease_and_binding_at_commit() {
        let payload = vec![b'x'; 512];
        let payload_sha = af_redact::sha256_hex(&payload);
        let reservation = sample_reservation(payload.len() as u64);
        let active = sample_active_snapshot();

        let mut token =
            ActiveLeaseEvidenceGuard::begin_upload(&reservation, &active, 5_000).unwrap();

        let header = ChunkedEvidenceHeader {
            upload_id: "up-1".to_string(),
            lease_id: "lease-1".to_string(),
            coordinator_host_id: "gcp-pm-seoul".to_string(),
            auth_session_id: "auth-sess-1".to_string(),
            node_id: "mac-qa-1".to_string(),
            artifact_rel_path: "shots/home.png".to_string(),
            chunk_index: 0,
            total_chunks: 1,
            chunk_bytes: payload.len() as u32,
            total_file_bytes: payload.len() as u64,
            file_sha256: payload_sha.clone(),
            chunk_sha256: payload_sha.clone(),
        };
        assert!(header.chunk_bytes as usize <= HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES);
        assert!(
            ActiveLeaseEvidenceGuard::verify_chunk(&token, &header, &payload, &active, 6_000)
                .is_ok()
        );

        let mut bad_payload = payload.clone();
        bad_payload[0] = b'z';
        assert_eq!(
            ActiveLeaseEvidenceGuard::verify_chunk(&token, &header, &bad_payload, &active, 6_000)
                .unwrap_err(),
            EvidenceGuardError::ChunkDigestMismatch
        );

        assert_eq!(
            ActiveLeaseEvidenceGuard::commit_upload(
                &mut token,
                payload.len() as u64,
                &payload_sha,
                &payload_sha,
                &active,
                60_000,
            )
            .unwrap_err(),
            EvidenceGuardError::LeaseExpired {
                now_ms: 60_000,
                expires_at_ms: 60_000,
            }
        );

        let mut inactive = active.clone();
        inactive.lease_active = false;
        assert_eq!(
            ActiveLeaseEvidenceGuard::commit_upload(
                &mut token,
                payload.len() as u64,
                &payload_sha,
                &payload_sha,
                &inactive,
                7_000,
            )
            .unwrap_err(),
            EvidenceGuardError::LeaseInactive
        );

        let mut wrong_session = active.clone();
        wrong_session.auth_session_id = "stolen-sess".to_string();
        assert_eq!(
            ActiveLeaseEvidenceGuard::commit_upload(
                &mut token,
                payload.len() as u64,
                &payload_sha,
                &payload_sha,
                &wrong_session,
                7_000,
            )
            .unwrap_err(),
            EvidenceGuardError::AuthSessionMismatch
        );

        assert!(
            ActiveLeaseEvidenceGuard::commit_upload(
                &mut token,
                payload.len() as u64,
                &payload_sha,
                &payload_sha,
                &active,
                7_000,
            )
            .is_ok()
        );
        assert!(token.is_committed());
        assert_eq!(
            ActiveLeaseEvidenceGuard::commit_upload(
                &mut token,
                payload.len() as u64,
                &payload_sha,
                &payload_sha,
                &active,
                8_000,
            )
            .unwrap_err(),
            EvidenceGuardError::UploadAlreadyCommitted
        );
    }

    #[tokio::test]
    async fn encrypted_remote_stub_fails_closed_regardless_of_class_b_flag() {
        let disabled = EncryptedRemoteTransportStub::new("gcp-pm-seoul".to_string())
            .with_class_b_enabled(false);
        assert_eq!(disabled.kind(), TransportKind::EncryptedRemote);
        let err = disabled.health().await.unwrap_err();
        assert!(matches!(
            err,
            ClientError::Forbidden { ref code, .. }
                if code == ENCRYPTED_REMOTE_TRANSPORT_DISABLED_CODE
        ));

        let enabled = EncryptedRemoteTransportStub::new("gcp-pm-seoul".to_string())
            .with_class_b_enabled(true);
        let err = enabled.health().await.unwrap_err();
        assert!(matches!(
            err,
            ClientError::Forbidden { ref code, .. }
                if code == ENCRYPTED_REMOTE_TRANSPORT_UNAVAILABLE_CODE
        ));
    }
}
