use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use af_protocol::{
    ChunkedEvidenceHeader, EvidenceUploadReservation, HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES,
    HYBRID_EVIDENCE_MAX_JOB_BYTES, HYBRID_EVIDENCE_MAX_TOTAL_BYTES, HYBRID_EVIDENCE_MIN_FREE_BYTES,
    HybridWorkerError, validate_evidence_budgets, validate_lower_sha256,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::client::{
    ArtifactUploadResponse, ClaimJobRequest, ClaimedJob, ClientError, HealthResponse,
    LeaseActionResponse, QaNodeClient, RegisterNodeRequest, RegisterNodeResponse,
    ReportAttemptRequest,
};

pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const LEGACY_CLASS_B_OFF_ENV: &str = "AF_B_OFF";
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

fn is_class_b_off_value(raw: Option<&str>) -> bool {
    raw.map(str::trim) == Some("1")
}

pub fn is_class_b_disabled_values(afdesk_b_off: Option<&str>, af_b_off: Option<&str>) -> bool {
    is_class_b_off_value(afdesk_b_off) || is_class_b_off_value(af_b_off)
}

pub fn is_class_b_disabled() -> bool {
    let afdesk = std::env::var(CLASS_B_OFF_ENV).ok();
    let legacy = std::env::var(LEGACY_CLASS_B_OFF_ENV).ok();
    is_class_b_disabled_values(afdesk.as_deref(), legacy.as_deref())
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
    #[error("evidence upload guard mismatch")]
    GuardMismatch,
    #[error("evidence guard state is poisoned")]
    StatePoisoned,
    #[error("evidence reservation mismatch on field: {0}")]
    ReservationMismatch(&'static str),
    #[error("chunk byte length does not match header")]
    ChunkSizeMismatch,
    #[error("chunk sha256 digest does not match header")]
    ChunkDigestMismatch,
    #[error("duplicate chunk index: {index}")]
    DuplicateChunk { index: u32 },
    #[error("out-of-order chunk: expected {expected}, got {actual}")]
    OutOfOrderChunk { expected: u32, actual: u32 },
    #[error("unexpected totalChunks: expected {expected}, got {actual}")]
    TotalChunksMismatch { expected: u32, actual: u32 },
    #[error("incomplete upload: received {received} of {expected} chunks")]
    IncompleteChunks { received: u32, expected: u32 },
    #[error("verified byte count {actual} does not equal reserved bytes {reserved}")]
    IncompleteBytes { actual: u64, reserved: u64 },
    #[error("file sha256 digest mismatch")]
    FileDigestMismatch,
}

#[derive(Debug, Default)]
struct InFlightReservations {
    total_committed_bytes: u64,
    total_reserved_bytes: u64,
    by_job: BTreeMap<(String, String), u64>,
    committed_by_job: BTreeMap<(String, String), u64>,
}

impl InFlightReservations {
    fn check_budgets(
        &self,
        coordinator_host_id: &str,
        lease_id: &str,
        file_bytes: u64,
        exclude_self_bytes: u64,
        active: &ActiveLeaseEvidenceSnapshot,
    ) -> Result<(), EvidenceGuardError> {
        let job_key = (coordinator_host_id.to_string(), lease_id.to_string());
        let in_flight_job = self
            .by_job
            .get(&job_key)
            .copied()
            .unwrap_or(0)
            .saturating_sub(exclude_self_bytes);
        let in_flight_total = self.total_reserved_bytes.saturating_sub(exclude_self_bytes);
        let base_job = self
            .committed_by_job
            .get(&job_key)
            .copied()
            .unwrap_or(0)
            .max(active.job_used_bytes);
        let base_total = self.total_committed_bytes.max(active.total_used_bytes);
        let effective_job_used =
            base_job
                .checked_add(in_flight_job)
                .ok_or(HybridWorkerError::BudgetExceeded {
                    kind: "job",
                    actual: u64::MAX,
                    limit: HYBRID_EVIDENCE_MAX_JOB_BYTES,
                })?;
        let effective_total_used =
            base_total
                .checked_add(in_flight_total)
                .ok_or(HybridWorkerError::BudgetExceeded {
                    kind: "total",
                    actual: u64::MAX,
                    limit: HYBRID_EVIDENCE_MAX_TOTAL_BYTES,
                })?;
        let committed_delta = self
            .total_committed_bytes
            .saturating_sub(active.total_used_bytes);
        let effective_free = active
            .available_free_bytes
            .checked_sub(committed_delta)
            .and_then(|v| v.checked_sub(in_flight_total))
            .ok_or(HybridWorkerError::InsufficientFreeSpace {
                remaining: 0,
                min_required: HYBRID_EVIDENCE_MIN_FREE_BYTES,
            })?;
        validate_evidence_budgets(
            file_bytes,
            effective_job_used,
            effective_total_used,
            effective_free,
        )?;
        Ok(())
    }

    fn reserve(
        &mut self,
        coordinator_host_id: &str,
        lease_id: &str,
        file_bytes: u64,
    ) -> Result<(), EvidenceGuardError> {
        let next_total = self.total_reserved_bytes.checked_add(file_bytes).ok_or(
            HybridWorkerError::BudgetExceeded {
                kind: "total",
                actual: u64::MAX,
                limit: HYBRID_EVIDENCE_MAX_TOTAL_BYTES,
            },
        )?;
        let job_key = (coordinator_host_id.to_string(), lease_id.to_string());
        let current_job = self.by_job.get(&job_key).copied().unwrap_or(0);
        let next_job =
            current_job
                .checked_add(file_bytes)
                .ok_or(HybridWorkerError::BudgetExceeded {
                    kind: "job",
                    actual: u64::MAX,
                    limit: HYBRID_EVIDENCE_MAX_JOB_BYTES,
                })?;
        self.total_reserved_bytes = next_total;
        self.by_job.insert(job_key, next_job);
        Ok(())
    }

    fn commit(
        &mut self,
        coordinator_host_id: &str,
        lease_id: &str,
        file_bytes: u64,
    ) -> Result<(), EvidenceGuardError> {
        let job_key = (coordinator_host_id.to_string(), lease_id.to_string());
        let next_total_committed = self.total_committed_bytes.checked_add(file_bytes).ok_or(
            HybridWorkerError::BudgetExceeded {
                kind: "total",
                actual: u64::MAX,
                limit: HYBRID_EVIDENCE_MAX_TOTAL_BYTES,
            },
        )?;
        let current_job_committed = self.committed_by_job.get(&job_key).copied().unwrap_or(0);
        let next_job_committed = current_job_committed.checked_add(file_bytes).ok_or(
            HybridWorkerError::BudgetExceeded {
                kind: "job",
                actual: u64::MAX,
                limit: HYBRID_EVIDENCE_MAX_JOB_BYTES,
            },
        )?;
        self.release(coordinator_host_id, lease_id, file_bytes);
        self.total_committed_bytes = next_total_committed;
        self.committed_by_job.insert(job_key, next_job_committed);
        Ok(())
    }

    fn release(&mut self, coordinator_host_id: &str, lease_id: &str, file_bytes: u64) {
        self.total_reserved_bytes = self.total_reserved_bytes.saturating_sub(file_bytes);
        let job_key = (coordinator_host_id.to_string(), lease_id.to_string());
        if let Some(job_bytes) = self.by_job.get_mut(&job_key) {
            let next = job_bytes.saturating_sub(file_bytes);
            if next == 0 {
                self.by_job.remove(&job_key);
            } else {
                *job_bytes = next;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedEvidenceUpload {
    pub upload_id: String,
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub auth_session_id: String,
    pub node_id: String,
    pub artifact_rel_path: String,
    pub total_bytes: u64,
    pub total_chunks: u32,
    pub file_sha256: String,
}

#[derive(Debug)]
pub struct EvidenceUploadToken {
    state: Arc<Mutex<InFlightReservations>>,
    upload_id: String,
    lease_id: String,
    coordinator_host_id: String,
    auth_session_id: String,
    node_id: String,
    artifact_rel_path: String,
    reserved_file_bytes: u64,
    expected_total_chunks: u32,
    next_chunk_index: u32,
    verified_bytes: u64,
    pinned_file_sha256: Option<String>,
    hasher: Sha256,
    released: bool,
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

    pub const fn expected_total_chunks(&self) -> u32 {
        self.expected_total_chunks
    }

    pub const fn verified_chunks(&self) -> u32 {
        self.next_chunk_index
    }

    pub const fn verified_bytes(&self) -> u64 {
        self.verified_bytes
    }

    fn release_reservation(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.release(
            &self.coordinator_host_id,
            &self.lease_id,
            self.reserved_file_bytes,
        );
    }
}

impl Drop for EvidenceUploadToken {
    fn drop(&mut self) {
        self.release_reservation();
    }
}

#[derive(Debug, Clone, Default)]
pub struct ActiveLeaseEvidenceGuard {
    state: Arc<Mutex<InFlightReservations>>,
}

impl ActiveLeaseEvidenceGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn in_flight_total_bytes(&self) -> Result<u64, EvidenceGuardError> {
        let state = self
            .state
            .lock()
            .map_err(|_| EvidenceGuardError::StatePoisoned)?;
        Ok(state.total_reserved_bytes)
    }

    pub fn total_committed_bytes(&self) -> Result<u64, EvidenceGuardError> {
        let state = self
            .state
            .lock()
            .map_err(|_| EvidenceGuardError::StatePoisoned)?;
        Ok(state.total_committed_bytes)
    }

    pub fn set_total_committed_bytes(&self, bytes: u64) -> Result<(), EvidenceGuardError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| EvidenceGuardError::StatePoisoned)?;
        state.total_committed_bytes = bytes;
        Ok(())
    }

    pub fn rollback_job_commit(
        &self,
        coordinator_host_id: &str,
        lease_id: &str,
        bytes: u64,
    ) -> Result<(), EvidenceGuardError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| EvidenceGuardError::StatePoisoned)?;
        state.total_committed_bytes = state.total_committed_bytes.saturating_sub(bytes);
        let key = (coordinator_host_id.to_string(), lease_id.to_string());
        if let Some(job_bytes) = state.committed_by_job.get_mut(&key) {
            let next = job_bytes.saturating_sub(bytes);
            if next == 0 {
                state.committed_by_job.remove(&key);
            } else {
                *job_bytes = next;
            }
        }
        Ok(())
    }

    pub fn rollback_job_commit_keep_total(
        &self,
        coordinator_host_id: &str,
        lease_id: &str,
        bytes: u64,
    ) -> Result<(), EvidenceGuardError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| EvidenceGuardError::StatePoisoned)?;
        let key = (coordinator_host_id.to_string(), lease_id.to_string());
        if let Some(job_bytes) = state.committed_by_job.get_mut(&key) {
            let next = job_bytes.saturating_sub(bytes);
            if next == 0 {
                state.committed_by_job.remove(&key);
            } else {
                *job_bytes = next;
            }
        }
        Ok(())
    }

    pub fn committed_job_bytes(
        &self,
        coordinator_host_id: &str,
        lease_id: &str,
    ) -> Result<u64, EvidenceGuardError> {
        let state = self
            .state
            .lock()
            .map_err(|_| EvidenceGuardError::StatePoisoned)?;
        let key = (coordinator_host_id.to_string(), lease_id.to_string());
        Ok(state.committed_by_job.get(&key).copied().unwrap_or(0))
    }

    pub fn in_flight_job_bytes(
        &self,
        coordinator_host_id: &str,
        lease_id: &str,
    ) -> Result<u64, EvidenceGuardError> {
        let state = self
            .state
            .lock()
            .map_err(|_| EvidenceGuardError::StatePoisoned)?;
        let key = (coordinator_host_id.to_string(), lease_id.to_string());
        Ok(state.by_job.get(&key).copied().unwrap_or(0))
    }

    pub fn begin_upload(
        &self,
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
        let chunk_max = HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES as u64;
        let expected_total_chunks = u32::try_from(reservation.file_bytes.div_ceil(chunk_max))
            .map_err(|_| HybridWorkerError::ChunkGeometryMismatch("totalChunks overflow"))?;

        let mut state = self
            .state
            .lock()
            .map_err(|_| EvidenceGuardError::StatePoisoned)?;
        state.check_budgets(
            &reservation.coordinator_host_id,
            &reservation.lease_id,
            reservation.file_bytes,
            0,
            active,
        )?;
        state.reserve(
            &reservation.coordinator_host_id,
            &reservation.lease_id,
            reservation.file_bytes,
        )?;
        drop(state);

        Ok(EvidenceUploadToken {
            state: Arc::clone(&self.state),
            upload_id: reservation.upload_id.clone(),
            lease_id: reservation.lease_id.clone(),
            coordinator_host_id: reservation.coordinator_host_id.clone(),
            auth_session_id: reservation.auth_session_id.clone(),
            node_id: reservation.node_id.clone(),
            artifact_rel_path: reservation.artifact_rel_path.clone(),
            reserved_file_bytes: reservation.file_bytes,
            expected_total_chunks,
            next_chunk_index: 0,
            verified_bytes: 0,
            pinned_file_sha256: None,
            hasher: Sha256::new(),
            released: false,
        })
    }

    pub fn verify_chunk(
        &self,
        token: &mut EvidenceUploadToken,
        header: &ChunkedEvidenceHeader,
        chunk_bytes: &[u8],
        active: &ActiveLeaseEvidenceSnapshot,
        now_ms: u64,
    ) -> Result<(), EvidenceGuardError> {
        if !Arc::ptr_eq(&token.state, &self.state) {
            return Err(EvidenceGuardError::GuardMismatch);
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
        {
            let state = self
                .state
                .lock()
                .map_err(|_| EvidenceGuardError::StatePoisoned)?;
            state.check_budgets(
                &token.coordinator_host_id,
                &token.lease_id,
                token.reserved_file_bytes,
                token.reserved_file_bytes,
                active,
            )?;
        }
        if header.total_chunks != token.expected_total_chunks {
            return Err(EvidenceGuardError::TotalChunksMismatch {
                expected: token.expected_total_chunks,
                actual: header.total_chunks,
            });
        }
        if header.chunk_index < token.next_chunk_index {
            return Err(EvidenceGuardError::DuplicateChunk {
                index: header.chunk_index,
            });
        }
        if header.chunk_index > token.next_chunk_index {
            return Err(EvidenceGuardError::OutOfOrderChunk {
                expected: token.next_chunk_index,
                actual: header.chunk_index,
            });
        }
        if let Some(ref pinned) = token.pinned_file_sha256
            && pinned != &header.file_sha256
        {
            return Err(EvidenceGuardError::FileDigestMismatch);
        }
        let chunk_len = chunk_bytes.len() as u64;
        if chunk_len != u64::from(header.chunk_bytes) {
            return Err(EvidenceGuardError::ChunkSizeMismatch);
        }
        let actual_chunk_sha = af_redact::sha256_hex(chunk_bytes);
        if actual_chunk_sha != header.chunk_sha256 {
            return Err(EvidenceGuardError::ChunkDigestMismatch);
        }
        let next_verified_bytes = token
            .verified_bytes
            .checked_add(chunk_len)
            .filter(|&sum| sum <= token.reserved_file_bytes)
            .ok_or(EvidenceGuardError::IncompleteBytes {
                actual: u64::MAX,
                reserved: token.reserved_file_bytes,
            })?;

        if token.pinned_file_sha256.is_none() {
            token.pinned_file_sha256 = Some(header.file_sha256.clone());
        }
        token.next_chunk_index = header.chunk_index + 1;
        token.verified_bytes = next_verified_bytes;
        token.hasher.update(chunk_bytes);
        Ok(())
    }

    pub fn commit_upload(
        &self,
        mut token: EvidenceUploadToken,
        expected_file_sha256: &str,
        active: &ActiveLeaseEvidenceSnapshot,
        now_ms: u64,
    ) -> Result<VerifiedEvidenceUpload, EvidenceGuardError> {
        if !Arc::ptr_eq(&token.state, &self.state) {
            return Err(EvidenceGuardError::GuardMismatch);
        }
        validate_lower_sha256(expected_file_sha256, "expectedFileSha256")?;
        verify_active_binding(
            &token.lease_id,
            &token.coordinator_host_id,
            &token.auth_session_id,
            &token.node_id,
            active,
            now_ms,
        )?;
        if token.next_chunk_index != token.expected_total_chunks {
            return Err(EvidenceGuardError::IncompleteChunks {
                received: token.next_chunk_index,
                expected: token.expected_total_chunks,
            });
        }
        if token.verified_bytes != token.reserved_file_bytes {
            return Err(EvidenceGuardError::IncompleteBytes {
                actual: token.verified_bytes,
                reserved: token.reserved_file_bytes,
            });
        }
        let pinned_sha = token
            .pinned_file_sha256
            .as_deref()
            .ok_or(EvidenceGuardError::FileDigestMismatch)?;
        if pinned_sha != expected_file_sha256 {
            return Err(EvidenceGuardError::FileDigestMismatch);
        }
        let digest = std::mem::take(&mut token.hasher).finalize();
        let computed_sha = lower_hex(&digest);
        if computed_sha != expected_file_sha256 || computed_sha != pinned_sha {
            return Err(EvidenceGuardError::FileDigestMismatch);
        }
        {
            let mut state = self
                .state
                .lock()
                .map_err(|_| EvidenceGuardError::StatePoisoned)?;
            state.check_budgets(
                &token.coordinator_host_id,
                &token.lease_id,
                token.reserved_file_bytes,
                token.reserved_file_bytes,
                active,
            )?;
            state.commit(
                &token.coordinator_host_id,
                &token.lease_id,
                token.reserved_file_bytes,
            )?;
            token.released = true;
        }
        Ok(VerifiedEvidenceUpload {
            upload_id: token.upload_id.clone(),
            lease_id: token.lease_id.clone(),
            coordinator_host_id: token.coordinator_host_id.clone(),
            auth_session_id: token.auth_session_id.clone(),
            node_id: token.node_id.clone(),
            artifact_rel_path: token.artifact_rel_path.clone(),
            total_bytes: token.verified_bytes,
            total_chunks: token.expected_total_chunks,
            file_sha256: computed_sha,
        })
    }
}

fn lower_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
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
    fn class_b_disabled_checks_both_env_vars_trimmed() {
        assert!(is_class_b_disabled_values(Some("1"), None));
        assert!(is_class_b_disabled_values(Some(" 1 "), None));
        assert!(is_class_b_disabled_values(None, Some("1")));
        assert!(is_class_b_disabled_values(None, Some(" 1 ")));
        assert!(!is_class_b_disabled_values(Some("0"), Some("0")));
        assert!(!is_class_b_disabled_values(Some("true"), None));
        assert!(!is_class_b_disabled_values(None, None));
    }

    #[test]
    fn evidence_guard_rejects_budget_violations_at_start() {
        let guard = ActiveLeaseEvidenceGuard::new();
        let active = sample_active_snapshot();

        let over_file = sample_reservation(HYBRID_EVIDENCE_MAX_FILE_BYTES + 1);
        assert!(matches!(
            guard.begin_upload(&over_file, &active, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "file", .. }
            ))
        ));

        let mut over_job = sample_reservation(1024);
        over_job.job_used_bytes = HYBRID_EVIDENCE_MAX_JOB_BYTES;
        assert!(matches!(
            guard.begin_upload(&over_job, &active, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "job", .. }
            ))
        ));

        let mut over_total = sample_reservation(1024);
        over_total.total_used_bytes = HYBRID_EVIDENCE_MAX_TOTAL_BYTES;
        assert!(matches!(
            guard.begin_upload(&over_total, &active, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "total", .. }
            ))
        ));

        let mut low_free = sample_reservation(1024);
        low_free.available_free_bytes = HYBRID_EVIDENCE_MIN_FREE_BYTES;
        assert!(matches!(
            guard.begin_upload(&low_free, &active, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::InsufficientFreeSpace { .. }
            ))
        ));

        let reservation = sample_reservation(1024);
        let mut live_over_job = sample_active_snapshot();
        live_over_job.job_used_bytes = HYBRID_EVIDENCE_MAX_JOB_BYTES;
        assert!(matches!(
            guard.begin_upload(&reservation, &live_over_job, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "job", .. }
            ))
        ));
        assert_eq!(guard.in_flight_total_bytes().unwrap(), 0);
    }

    #[test]
    fn evidence_guard_tracks_concurrent_in_flight_budgets_and_releases_on_drop() {
        let guard = ActiveLeaseEvidenceGuard::new();
        let file_bytes = HYBRID_EVIDENCE_MAX_FILE_BYTES;
        let mut active = sample_active_snapshot();
        active.job_used_bytes = HYBRID_EVIDENCE_MAX_JOB_BYTES - file_bytes - 1024;
        active.available_free_bytes = HYBRID_EVIDENCE_MIN_FREE_BYTES + 100 * 1024 * 1024;

        let res_1 = sample_reservation(file_bytes);
        let mut res_2 = sample_reservation(file_bytes);
        res_2.upload_id = "up-2".to_string();

        let token_1 = guard.begin_upload(&res_1, &active, 5_000).unwrap();
        assert_eq!(guard.in_flight_total_bytes().unwrap(), file_bytes);
        assert_eq!(
            guard
                .in_flight_job_bytes("gcp-pm-seoul", "lease-1")
                .unwrap(),
            file_bytes
        );

        assert!(matches!(
            guard.begin_upload(&res_2, &active, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "job", .. }
            ))
        ));

        drop(token_1);
        assert_eq!(guard.in_flight_total_bytes().unwrap(), 0);
        assert_eq!(
            guard
                .in_flight_job_bytes("gcp-pm-seoul", "lease-1")
                .unwrap(),
            0
        );

        let token_2 = guard.begin_upload(&res_2, &active, 5_000).unwrap();
        assert_eq!(guard.in_flight_total_bytes().unwrap(), file_bytes);
        drop(token_2);
        assert_eq!(guard.in_flight_total_bytes().unwrap(), 0);

        let mut total_active = sample_active_snapshot();
        total_active.total_used_bytes = HYBRID_EVIDENCE_MAX_TOTAL_BYTES - file_bytes - 512;
        total_active.available_free_bytes = HYBRID_EVIDENCE_MIN_FREE_BYTES + 100 * 1024 * 1024;
        let t_a = guard.begin_upload(&res_1, &total_active, 5_000).unwrap();
        let mut res_other_lease = sample_reservation(file_bytes);
        res_other_lease.lease_id = "lease-2".to_string();
        let mut active_other_lease = total_active.clone();
        active_other_lease.lease_id = "lease-2".to_string();
        assert!(matches!(
            guard.begin_upload(&res_other_lease, &active_other_lease, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "total", .. }
            ))
        ));
        drop(t_a);

        let mut free_active = sample_active_snapshot();
        free_active.available_free_bytes = HYBRID_EVIDENCE_MIN_FREE_BYTES + file_bytes + 512;
        let t_f = guard.begin_upload(&res_1, &free_active, 5_000).unwrap();
        let mut free_other_lease = free_active.clone();
        free_other_lease.lease_id = "lease-2".to_string();
        assert!(matches!(
            guard.begin_upload(&res_other_lease, &free_other_lease, 5_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::InsufficientFreeSpace { .. }
            ))
        ));
        drop(t_f);

        let mut race_active = sample_active_snapshot();
        race_active.job_used_bytes = HYBRID_EVIDENCE_MAX_JOB_BYTES - file_bytes - 1024;
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for idx in 0..2 {
            let guard_clone = guard.clone();
            let active_clone = race_active.clone();
            let barrier_clone = Arc::clone(&barrier);
            let mut req = sample_reservation(file_bytes);
            req.upload_id = format!("race-{idx}");
            handles.push(std::thread::spawn(move || {
                barrier_clone.wait();
                guard_clone.begin_upload(&req, &active_clone, 5_000)
            }));
        }
        let mut ok_tokens = Vec::new();
        let mut job_exceeded = 0usize;
        for handle in handles {
            match handle.join().unwrap() {
                Ok(token) => ok_tokens.push(token),
                Err(EvidenceGuardError::Protocol(HybridWorkerError::BudgetExceeded {
                    kind: "job",
                    ..
                })) => job_exceeded += 1,
                Err(other) => panic!("unexpected concurrent begin_upload error: {other}"),
            }
        }
        assert_eq!(ok_tokens.len(), 1);
        assert_eq!(job_exceeded, 1);
        assert_eq!(guard.in_flight_total_bytes().unwrap(), file_bytes);
        drop(ok_tokens);
        assert_eq!(guard.in_flight_total_bytes().unwrap(), 0);
    }

    #[test]
    fn evidence_guard_enforces_chunks_streaming_sha_and_single_use_commit() {
        let guard = ActiveLeaseEvidenceGuard::new();
        let other_guard = ActiveLeaseEvidenceGuard::new();
        let chunk_0 = vec![b'a'; HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES];
        let chunk_1 = vec![b'b'; 128];
        let mut full = Vec::with_capacity(chunk_0.len() + chunk_1.len());
        full.extend_from_slice(&chunk_0);
        full.extend_from_slice(&chunk_1);
        let full_sha = af_redact::sha256_hex(&full);
        let chunk_0_sha = af_redact::sha256_hex(&chunk_0);
        let chunk_1_sha = af_redact::sha256_hex(&chunk_1);

        let reservation = sample_reservation(full.len() as u64);
        let active = sample_active_snapshot();

        let header_0 = ChunkedEvidenceHeader {
            upload_id: "up-1".to_string(),
            lease_id: "lease-1".to_string(),
            coordinator_host_id: "gcp-pm-seoul".to_string(),
            auth_session_id: "auth-sess-1".to_string(),
            node_id: "mac-qa-1".to_string(),
            artifact_rel_path: "shots/home.png".to_string(),
            chunk_index: 0,
            total_chunks: 2,
            chunk_bytes: chunk_0.len() as u32,
            total_file_bytes: full.len() as u64,
            file_sha256: full_sha.clone(),
            chunk_sha256: chunk_0_sha,
        };
        let header_1 = ChunkedEvidenceHeader {
            chunk_index: 1,
            chunk_bytes: chunk_1.len() as u32,
            chunk_sha256: chunk_1_sha,
            ..header_0.clone()
        };

        let mut token = guard.begin_upload(&reservation, &active, 5_000).unwrap();
        assert_eq!(
            other_guard
                .verify_chunk(&mut token, &header_0, &chunk_0, &active, 6_000)
                .unwrap_err(),
            EvidenceGuardError::GuardMismatch
        );

        assert_eq!(
            guard
                .verify_chunk(&mut token, &header_1, &chunk_1, &active, 6_000)
                .unwrap_err(),
            EvidenceGuardError::OutOfOrderChunk {
                expected: 0,
                actual: 1,
            }
        );

        let mut live_over_job = active.clone();
        live_over_job.job_used_bytes = HYBRID_EVIDENCE_MAX_JOB_BYTES;
        assert!(matches!(
            guard.verify_chunk(&mut token, &header_0, &chunk_0, &live_over_job, 6_000),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "job", .. }
            ))
        ));

        let mut bad_payload = chunk_0.clone();
        bad_payload[0] = b'z';
        assert_eq!(
            guard
                .verify_chunk(&mut token, &header_0, &bad_payload, &active, 6_000)
                .unwrap_err(),
            EvidenceGuardError::ChunkDigestMismatch
        );

        guard
            .verify_chunk(&mut token, &header_0, &chunk_0, &active, 6_000)
            .unwrap();
        assert_eq!(
            guard
                .verify_chunk(&mut token, &header_0, &chunk_0, &active, 6_000)
                .unwrap_err(),
            EvidenceGuardError::DuplicateChunk { index: 0 }
        );

        let mut wrong_file_sha_header = header_1.clone();
        wrong_file_sha_header.file_sha256 = "f".repeat(64);
        assert_eq!(
            guard
                .verify_chunk(&mut token, &wrong_file_sha_header, &chunk_1, &active, 6_000)
                .unwrap_err(),
            EvidenceGuardError::FileDigestMismatch
        );

        assert_eq!(
            guard
                .commit_upload(token, &full_sha, &active, 7_000)
                .unwrap_err(),
            EvidenceGuardError::IncompleteChunks {
                received: 1,
                expected: 2,
            }
        );
        assert_eq!(guard.in_flight_total_bytes().unwrap(), 0);

        let mut token_upper_sha = guard.begin_upload(&reservation, &active, 5_000).unwrap();
        guard
            .verify_chunk(&mut token_upper_sha, &header_0, &chunk_0, &active, 6_000)
            .unwrap();
        guard
            .verify_chunk(&mut token_upper_sha, &header_1, &chunk_1, &active, 6_000)
            .unwrap();
        assert_eq!(
            guard
                .commit_upload(
                    token_upper_sha,
                    &full_sha.to_ascii_uppercase(),
                    &active,
                    7_000
                )
                .unwrap_err(),
            EvidenceGuardError::Protocol(HybridWorkerError::InvalidDigest("expectedFileSha256"))
        );
        assert_eq!(guard.in_flight_total_bytes().unwrap(), 0);

        let mut token_expired = guard.begin_upload(&reservation, &active, 5_000).unwrap();
        guard
            .verify_chunk(&mut token_expired, &header_0, &chunk_0, &active, 6_000)
            .unwrap();
        guard
            .verify_chunk(&mut token_expired, &header_1, &chunk_1, &active, 6_000)
            .unwrap();
        assert_eq!(
            guard
                .commit_upload(token_expired, &full_sha, &active, 60_000)
                .unwrap_err(),
            EvidenceGuardError::LeaseExpired {
                now_ms: 60_000,
                expires_at_ms: 60_000,
            }
        );

        let mut token_inactive = guard.begin_upload(&reservation, &active, 5_000).unwrap();
        guard
            .verify_chunk(&mut token_inactive, &header_0, &chunk_0, &active, 6_000)
            .unwrap();
        guard
            .verify_chunk(&mut token_inactive, &header_1, &chunk_1, &active, 6_000)
            .unwrap();
        let mut inactive = active.clone();
        inactive.lease_active = false;
        assert_eq!(
            guard
                .commit_upload(token_inactive, &full_sha, &inactive, 7_000)
                .unwrap_err(),
            EvidenceGuardError::LeaseInactive
        );

        let mut token_ok = guard.begin_upload(&reservation, &active, 5_000).unwrap();
        guard
            .verify_chunk(&mut token_ok, &header_0, &chunk_0, &active, 6_000)
            .unwrap();
        guard
            .verify_chunk(&mut token_ok, &header_1, &chunk_1, &active, 6_000)
            .unwrap();
        let receipt = guard
            .commit_upload(token_ok, &full_sha, &active, 7_000)
            .unwrap();
        assert_eq!(receipt.total_bytes, full.len() as u64);
        assert_eq!(receipt.total_chunks, 2);
        assert_eq!(receipt.file_sha256, full_sha);
        assert_eq!(guard.in_flight_total_bytes().unwrap(), 0);
        assert_eq!(guard.total_committed_bytes().unwrap(), full.len() as u64);
    }

    #[test]
    fn evidence_guard_atomic_commit_prevents_budget_overcommit_race() {
        let guard = ActiveLeaseEvidenceGuard::new();
        let file_bytes = 1024u64;
        let initial_committed = HYBRID_EVIDENCE_MAX_TOTAL_BYTES - file_bytes;
        guard.set_total_committed_bytes(initial_committed).unwrap();
        let mut active_1 = sample_active_snapshot();
        active_1.total_used_bytes = initial_committed;
        let mut active_2 = sample_active_snapshot();
        active_2.lease_id = "lease-2".to_string();
        active_2.total_used_bytes = initial_committed;
        let mut res_1 = sample_reservation(file_bytes);
        res_1.total_used_bytes = initial_committed;
        let mut res_2 = sample_reservation(file_bytes);
        res_2.upload_id = "up-2".to_string();
        res_2.lease_id = "lease-2".to_string();
        res_2.total_used_bytes = initial_committed;

        let payload = vec![7u8; file_bytes as usize];
        let sha = af_redact::sha256_hex(&payload);
        let header = ChunkedEvidenceHeader {
            upload_id: "up-1".to_string(),
            lease_id: "lease-1".to_string(),
            coordinator_host_id: "gcp-pm-seoul".to_string(),
            auth_session_id: "auth-sess-1".to_string(),
            node_id: "mac-qa-1".to_string(),
            artifact_rel_path: "shots/home.png".to_string(),
            chunk_index: 0,
            total_chunks: 1,
            chunk_bytes: file_bytes as u32,
            total_file_bytes: file_bytes,
            file_sha256: sha.clone(),
            chunk_sha256: sha.clone(),
        };

        let mut token_1 = guard.begin_upload(&res_1, &active_1, 5_000).unwrap();
        guard
            .verify_chunk(&mut token_1, &header, &payload, &active_1, 5_500)
            .unwrap();

        let barrier = Arc::new(std::sync::Barrier::new(2));
        let guard_c = guard.clone();
        let barrier_c = Arc::clone(&barrier);
        let active_1c = active_1.clone();
        let sha_c = sha.clone();
        let committer = std::thread::spawn(move || {
            barrier_c.wait();
            guard_c.commit_upload(token_1, &sha_c, &active_1c, 6_000)
        });

        let guard_b = guard.clone();
        let barrier_b = Arc::clone(&barrier);
        let challenger = std::thread::spawn(move || {
            barrier_b.wait();
            guard_b.begin_upload(&res_2, &active_2, 6_000)
        });

        assert!(committer.join().unwrap().is_ok());
        assert!(matches!(
            challenger.join().unwrap(),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::BudgetExceeded { kind: "total", .. }
            ))
        ));
        assert_eq!(
            guard.total_committed_bytes().unwrap(),
            HYBRID_EVIDENCE_MAX_TOTAL_BYTES
        );
        assert_eq!(guard.in_flight_total_bytes().unwrap(), 0);
    }

    #[test]
    fn check_budgets_deducts_newly_committed_bytes_from_stale_free_space_snapshot() {
        let guard = ActiveLeaseEvidenceGuard::new();
        let file_bytes = 64u64;
        let stale_free = HYBRID_EVIDENCE_MIN_FREE_BYTES + 100;
        let payload = vec![7u8; file_bytes as usize];
        let sha = af_redact::sha256_hex(&payload);
        let res_1 = EvidenceUploadReservation {
            upload_id: "up-free-1".to_string(),
            lease_id: "lease-free-1".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            auth_session_id: "sess-1".to_string(),
            node_id: "node-1".to_string(),
            artifact_rel_path: "a.bin".to_string(),
            file_bytes,
            job_used_bytes: 0,
            total_used_bytes: 0,
            available_free_bytes: stale_free,
        };
        let active_1 = ActiveLeaseEvidenceSnapshot {
            lease_id: "lease-free-1".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            auth_session_id: "sess-1".to_string(),
            node_id: "node-1".to_string(),
            lease_active: true,
            lease_expires_at_ms: 10_000,
            job_used_bytes: 0,
            total_used_bytes: 0,
            available_free_bytes: stale_free,
        };
        let header = ChunkedEvidenceHeader {
            upload_id: "up-free-1".to_string(),
            lease_id: "lease-free-1".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            auth_session_id: "sess-1".to_string(),
            node_id: "node-1".to_string(),
            artifact_rel_path: "a.bin".to_string(),
            chunk_index: 0,
            total_chunks: 1,
            chunk_bytes: file_bytes as u32,
            total_file_bytes: file_bytes,
            file_sha256: sha.clone(),
            chunk_sha256: sha.clone(),
        };
        let mut token_1 = guard.begin_upload(&res_1, &active_1, 5_000).unwrap();
        guard
            .verify_chunk(&mut token_1, &header, &payload, &active_1, 5_500)
            .unwrap();
        guard
            .commit_upload(token_1, &sha, &active_1, 6_000)
            .unwrap();

        let res_2 = EvidenceUploadReservation {
            upload_id: "up-free-2".to_string(),
            lease_id: "lease-free-2".to_string(),
            artifact_rel_path: "b.bin".to_string(),
            ..res_1
        };
        let active_2 = ActiveLeaseEvidenceSnapshot {
            lease_id: "lease-free-2".to_string(),
            ..active_1
        };
        assert!(matches!(
            guard.begin_upload(&res_2, &active_2, 6_100),
            Err(EvidenceGuardError::Protocol(
                HybridWorkerError::InsufficientFreeSpace { .. }
            ))
        ));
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
