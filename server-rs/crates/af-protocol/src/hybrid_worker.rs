use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::project_improvement::{is_full_commit_hex, is_sha256_hex};
use crate::remote::{
    REMOTE_MAX_ID_LEN, REMOTE_P256_SIG_LEN, RedactedBytes, validate_remote_identifier,
};

pub const HYBRID_PROTOCOL_VERSION: u8 = 1;
pub const HYBRID_QA_IS_AF_RUN_DONE: bool = false;

pub const HYBRID_DEFAULT_HEARTBEAT_MS: u64 = 5_000;
pub const HYBRID_DEFAULT_LEASE_TTL_MS: u64 = 60_000;

pub const HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES: usize = 256 * 1024;
pub const HYBRID_EVIDENCE_INNER_CHUNK_BYTES: usize = 12 * 1024;
pub const HYBRID_EVIDENCE_RELAY_RECORD_BYTES: usize = 16 * 1024;
pub const HYBRID_EVIDENCE_MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub const HYBRID_EVIDENCE_MAX_JOB_BYTES: u64 = 200 * 1024 * 1024;
pub const HYBRID_EVIDENCE_MAX_TOTAL_BYTES: u64 = 5 * 1024 * 1024 * 1024;
pub const HYBRID_EVIDENCE_MIN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub const HYBRID_MAX_COORDINATOR_HOST_ID_LEN: usize = 64;
pub const HYBRID_MAX_CAPABILITIES: usize = 32;
pub const HYBRID_MAX_ALLOWED_EXECUTORS: usize = 16;
pub const HYBRID_MAX_ALLOWED_PATH_PREFIXES: usize = 64;
pub const HYBRID_MAX_PATH_PREFIX_LEN: usize = 256;

pub const WORKER_CAPS_SIGNING_DOMAIN: &[u8] = b"nara-hybrid-worker-caps-v1\0";
pub const OWNER_PLAN_SIGNING_DOMAIN: &[u8] = b"nara-hybrid-owner-plan-v1\0";
pub const TASK_LEASE_SIGNING_DOMAIN: &[u8] = b"nara-hybrid-task-lease-v1\0";
pub const CLOUD_CAPS_SIGNING_DOMAIN: &[u8] = b"nara-hybrid-cloud-caps-v1\0";
pub const CLOUD_OWNER_PLAN_SIGNING_DOMAIN: &[u8] = b"nara-hybrid-cloud-plan-v1\0";
pub const CLOUD_TASK_LEASE_SIGNING_DOMAIN: &[u8] = b"nara-hybrid-cloud-lease-v1\0";
pub const GIT_BUNDLE_SIGNING_DOMAIN: &[u8] = b"nara-hybrid-git-bundle-v1\0";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HybridWorkerError {
    InvalidIdentifier(&'static str),
    InvalidCoordinatorHostId(String),
    InvalidDigest(&'static str),
    InvalidCommitSha(&'static str),
    InvalidPathPrefix(String),
    InvalidArtifactPath(String),
    InvalidField(&'static str),
    InvalidSignatureLength(usize),
    InvalidTimeWindow,
    NotYetValid {
        now_ms: u64,
        issued_at_ms: u64,
    },
    Expired {
        now_ms: u64,
        expires_at_ms: u64,
    },
    EmptyList(&'static str),
    ListTooLong {
        field: &'static str,
        len: usize,
        max: usize,
    },
    DuplicateEntry(&'static str),
    ExecutorNotAllowedForRole {
        role: WorkerNodeRole,
        executor: FixedMacExecutor,
    },
    CloudExecutorNotAllowedForRole {
        role: WorkerNodeRole,
        executor: FixedCloudExecutor,
    },
    PlanProjectMismatch,
    EstopEpochMismatch {
        plan_epoch: u64,
        current_epoch: u64,
    },
    PlanIdMismatch,
    PlanShaMismatch,
    CommitShaMismatch,
    LeaseExceedsPlanExpiry {
        lease_expires_at_ms: u64,
        plan_expires_at_ms: u64,
    },
    ExecutorNotApprovedForPlan(FixedMacExecutor),
    CloudExecutorNotApprovedForPlan(FixedCloudExecutor),
    RoleKeyNamespaceMismatch {
        role: WorkerNodeRole,
        expected: &'static str,
    },
    CrossRoleKeyReuse {
        expected: WorkerNodeRole,
        actual: WorkerNodeRole,
    },
    QaRunDoneForbidden,
    BudgetExceeded {
        kind: &'static str,
        actual: u64,
        limit: u64,
    },
    InsufficientFreeSpace {
        remaining: u64,
        min_required: u64,
    },
    ChunkGeometryMismatch(&'static str),
    EncodingOverflow(&'static str),
}

impl fmt::Display for HybridWorkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidIdentifier(field) => write!(f, "invalid identifier field: {field}"),
            Self::InvalidCoordinatorHostId(value) => {
                write!(f, "invalid coordinator_host_id: {value}")
            }
            Self::InvalidDigest(field) => write!(f, "invalid lowercase sha256 digest: {field}"),
            Self::InvalidCommitSha(field) => write!(f, "invalid full commit sha: {field}"),
            Self::InvalidPathPrefix(prefix) => write!(f, "invalid allowed path prefix: {prefix}"),
            Self::InvalidArtifactPath(path) => write!(f, "invalid artifact relative path: {path}"),
            Self::InvalidField(field) => write!(f, "invalid field: {field}"),
            Self::InvalidSignatureLength(len) => {
                write!(
                    f,
                    "invalid p256 signature length {len}, expected {REMOTE_P256_SIG_LEN}"
                )
            }
            Self::InvalidTimeWindow => {
                f.write_str("issuedAtMs must be strictly less than expiresAtMs")
            }
            Self::NotYetValid {
                now_ms,
                issued_at_ms,
            } => write!(f, "not yet valid: now={now_ms} < issuedAtMs={issued_at_ms}"),
            Self::Expired {
                now_ms,
                expires_at_ms,
            } => write!(f, "expired: now={now_ms} >= expiresAtMs={expires_at_ms}"),
            Self::EmptyList(field) => write!(f, "list field must not be empty: {field}"),
            Self::ListTooLong { field, len, max } => {
                write!(f, "list field {field} length {len} exceeds max {max}")
            }
            Self::DuplicateEntry(field) => write!(f, "duplicate entry in list field: {field}"),
            Self::ExecutorNotAllowedForRole { role, executor } => {
                write!(
                    f,
                    "executor {} is not allowed for role {}",
                    executor.as_str(),
                    role.as_str()
                )
            }
            Self::CloudExecutorNotAllowedForRole { role, executor } => {
                write!(
                    f,
                    "cloud executor {} is not allowed for role {}",
                    executor.as_str(),
                    role.as_str()
                )
            }
            Self::PlanProjectMismatch => f.write_str("plan projectId does not match expected"),
            Self::EstopEpochMismatch {
                plan_epoch,
                current_epoch,
            } => write!(
                f,
                "plan estopEpoch {plan_epoch} does not match current {current_epoch}"
            ),
            Self::PlanIdMismatch => f.write_str("lease planId does not match plan"),
            Self::PlanShaMismatch => f.write_str("lease planSha does not match plan"),
            Self::CommitShaMismatch => f.write_str("lease commitSha does not match plan"),
            Self::LeaseExceedsPlanExpiry {
                lease_expires_at_ms,
                plan_expires_at_ms,
            } => write!(
                f,
                "lease expiresAtMs {lease_expires_at_ms} exceeds plan expiresAtMs {plan_expires_at_ms}"
            ),
            Self::ExecutorNotApprovedForPlan(executor) => {
                write!(f, "executor {} is not approved in plan", executor.as_str())
            }
            Self::CloudExecutorNotApprovedForPlan(executor) => {
                write!(
                    f,
                    "cloud executor {} is not approved in plan",
                    executor.as_str()
                )
            }
            Self::RoleKeyNamespaceMismatch { role, expected } => {
                write!(
                    f,
                    "role {} key namespace mismatch, expected {expected}",
                    role.as_str()
                )
            }
            Self::CrossRoleKeyReuse { expected, actual } => {
                write!(
                    f,
                    "cross-role key reuse rejected: {} cannot use key of {}",
                    expected.as_str(),
                    actual.as_str()
                )
            }
            Self::QaRunDoneForbidden => f.write_str("QA completion payload cannot assert run.done"),
            Self::BudgetExceeded {
                kind,
                actual,
                limit,
            } => write!(f, "evidence {kind} budget exceeded: {actual} > {limit}"),
            Self::InsufficientFreeSpace {
                remaining,
                min_required,
            } => write!(
                f,
                "insufficient free space after reservation: {remaining} < {min_required}"
            ),
            Self::ChunkGeometryMismatch(detail) => {
                write!(f, "chunk geometry mismatch: {detail}")
            }
            Self::EncodingOverflow(field) => write!(f, "transcript encoding overflow: {field}"),
        }
    }
}

impl std::error::Error for HybridWorkerError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerCapabilityTag {
    Macos,
    Xcode,
    IosSimulator,
    AndroidEmulator,
    Gpui,
    Linux,
    Rust,
    WebE2e,
}

impl WorkerCapabilityTag {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Macos => "macos",
            Self::Xcode => "xcode",
            Self::IosSimulator => "ios_simulator",
            Self::AndroidEmulator => "android_emulator",
            Self::Gpui => "gpui",
            Self::Linux => "linux",
            Self::Rust => "rust",
            Self::WebE2e => "web_e2e",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FixedMacExecutor {
    #[serde(rename = "macos.gpui.build")]
    MacosGpuiBuild,
    #[serde(rename = "macos.gpui.test")]
    MacosGpuiTest,
    #[serde(rename = "ios.simulator.build")]
    IosSimulatorBuild,
    #[serde(rename = "ios.simulator.qa")]
    IosSimulatorQa,
    #[serde(rename = "android.emulator.build")]
    AndroidEmulatorBuild,
    #[serde(rename = "android.emulator.qa")]
    AndroidEmulatorQa,
}

impl FixedMacExecutor {
    pub const ALL: &'static [FixedMacExecutor] = &[
        Self::MacosGpuiBuild,
        Self::MacosGpuiTest,
        Self::IosSimulatorBuild,
        Self::IosSimulatorQa,
        Self::AndroidEmulatorBuild,
        Self::AndroidEmulatorQa,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MacosGpuiBuild => "macos.gpui.build",
            Self::MacosGpuiTest => "macos.gpui.test",
            Self::IosSimulatorBuild => "ios.simulator.build",
            Self::IosSimulatorQa => "ios.simulator.qa",
            Self::AndroidEmulatorBuild => "android.emulator.build",
            Self::AndroidEmulatorQa => "android.emulator.qa",
        }
    }

    pub const fn is_qa_executor(self) -> bool {
        matches!(self, Self::IosSimulatorQa | Self::AndroidEmulatorQa)
    }

    pub const fn is_worker_build_or_test_executor(self) -> bool {
        matches!(
            self,
            Self::MacosGpuiBuild
                | Self::MacosGpuiTest
                | Self::IosSimulatorBuild
                | Self::AndroidEmulatorBuild
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FixedCloudExecutor {
    #[serde(rename = "cloud.web.e2e")]
    CloudWebE2e,
}

impl FixedCloudExecutor {
    pub const ALL: &'static [FixedCloudExecutor] = &[Self::CloudWebE2e];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CloudWebE2e => "cloud.web.e2e",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerNodeRole {
    MacWorker,
    MacQaNode,
    MacSurface,
    CloudSandbox,
}

impl WorkerNodeRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MacWorker => "mac_worker",
            Self::MacQaNode => "mac_qa_node",
            Self::MacSurface => "mac_surface",
            Self::CloudSandbox => "cloud_sandbox",
        }
    }

    pub const fn allows_executor(self, executor: FixedMacExecutor) -> bool {
        match self {
            Self::MacQaNode => executor.is_qa_executor(),
            Self::MacWorker => executor.is_worker_build_or_test_executor(),
            Self::MacSurface | Self::CloudSandbox => false,
        }
    }

    pub const fn allows_cloud_executor(self, executor: FixedCloudExecutor) -> bool {
        matches!(
            (self, executor),
            (Self::CloudSandbox, FixedCloudExecutor::CloudWebE2e)
        )
    }

    pub const fn select_role_key_namespace(self) -> &'static str {
        match self {
            Self::MacWorker => "hybrid/role/mac-worker",
            Self::MacQaNode => "hybrid/role/mac-qa-node",
            Self::MacSurface => "hybrid/role/mac-surface",
            Self::CloudSandbox => "hybrid/role/cloud-sandbox",
        }
    }
}

pub fn enforce_role_key_isolation(
    role: WorkerNodeRole,
    key_namespace: &str,
    other_role_keys: &[(WorkerNodeRole, &[u8])],
    presented_key: &[u8],
) -> Result<(), HybridWorkerError> {
    if presented_key.is_empty() {
        return Err(HybridWorkerError::InvalidField("roleKey"));
    }
    let expected = role.select_role_key_namespace();
    if key_namespace != expected {
        return Err(HybridWorkerError::RoleKeyNamespaceMismatch { role, expected });
    }
    for (other_role, other_key) in other_role_keys {
        if *other_role != role && ct_eq_bytes(presented_key, other_key) {
            return Err(HybridWorkerError::CrossRoleKeyReuse {
                expected: role,
                actual: *other_role,
            });
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignedWorkerCapabilities {
    pub worker_node_id: String,
    pub host_key_epoch: u64,
    pub role: WorkerNodeRole,
    pub capabilities: Vec<WorkerCapabilityTag>,
    pub allowed_executors: Vec<FixedMacExecutor>,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub signature: RedactedBytes,
}

impl SignedWorkerCapabilities {
    pub fn validate(&self, now_ms: u64) -> Result<(), HybridWorkerError> {
        validate_id(&self.worker_node_id, "workerNodeId")?;
        if self.host_key_epoch < 1 {
            return Err(HybridWorkerError::InvalidField("hostKeyEpoch"));
        }
        validate_time_window(self.issued_at_ms, self.expires_at_ms, now_ms)?;
        validate_unique_bounded_list(
            &self.capabilities,
            "capabilities",
            HYBRID_MAX_CAPABILITIES,
            false,
        )?;
        let allow_empty_executors = matches!(
            self.role,
            WorkerNodeRole::MacSurface | WorkerNodeRole::CloudSandbox
        );
        validate_unique_bounded_list(
            &self.allowed_executors,
            "allowedExecutors",
            HYBRID_MAX_ALLOWED_EXECUTORS,
            allow_empty_executors,
        )?;
        for executor in &self.allowed_executors {
            if !self.role.allows_executor(*executor) {
                return Err(HybridWorkerError::ExecutorNotAllowedForRole {
                    role: self.role,
                    executor: *executor,
                });
            }
        }
        validate_sig_len(&self.signature)?;
        Ok(())
    }

    pub fn encode_json(&self) -> Result<Vec<u8>, HybridWorkerError> {
        serde_json::to_vec(self).map_err(|_| HybridWorkerError::InvalidField("json"))
    }

    pub fn decode_json(bytes: &[u8]) -> Result<Self, HybridWorkerError> {
        serde_json::from_slice(bytes).map_err(|_| HybridWorkerError::InvalidField("json"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnerApprovedPlan {
    pub plan_id: String,
    pub project_id: String,
    pub plan_sha: String,
    pub estop_epoch: u64,
    pub allowed_executors: Vec<FixedMacExecutor>,
    pub allowed_commit_sha: String,
    pub owner_device_id: String,
    pub owner_key_epoch: u64,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub signature: RedactedBytes,
}

impl OwnerApprovedPlan {
    pub fn validate(&self, now_ms: u64) -> Result<(), HybridWorkerError> {
        validate_id(&self.plan_id, "planId")?;
        validate_id(&self.project_id, "projectId")?;
        validate_lower_sha256(&self.plan_sha, "planSha")?;
        validate_commit_sha(&self.allowed_commit_sha, "allowedCommitSha")?;
        validate_id(&self.owner_device_id, "ownerDeviceId")?;
        if self.owner_key_epoch < 1 {
            return Err(HybridWorkerError::InvalidField("ownerKeyEpoch"));
        }
        validate_unique_bounded_list(
            &self.allowed_executors,
            "allowedExecutors",
            HYBRID_MAX_ALLOWED_EXECUTORS,
            false,
        )?;
        validate_time_window(self.issued_at_ms, self.expires_at_ms, now_ms)?;
        validate_sig_len(&self.signature)?;
        Ok(())
    }

    pub fn encode_json(&self) -> Result<Vec<u8>, HybridWorkerError> {
        serde_json::to_vec(self).map_err(|_| HybridWorkerError::InvalidField("json"))
    }

    pub fn decode_json(bytes: &[u8]) -> Result<Self, HybridWorkerError> {
        serde_json::from_slice(bytes).map_err(|_| HybridWorkerError::InvalidField("json"))
    }

    pub fn enforce_lease_within_plan(
        &self,
        lease: &WorkerTaskLease,
        expected_project_id: &str,
        current_estop_epoch: u64,
        now_ms: u64,
    ) -> Result<(), HybridWorkerError> {
        self.validate(now_ms)?;
        lease.validate(now_ms)?;
        if self.project_id != expected_project_id {
            return Err(HybridWorkerError::PlanProjectMismatch);
        }
        if self.estop_epoch != current_estop_epoch {
            return Err(HybridWorkerError::EstopEpochMismatch {
                plan_epoch: self.estop_epoch,
                current_epoch: current_estop_epoch,
            });
        }
        if lease.plan_id != self.plan_id {
            return Err(HybridWorkerError::PlanIdMismatch);
        }
        if lease.plan_sha != self.plan_sha {
            return Err(HybridWorkerError::PlanShaMismatch);
        }
        if lease.commit_sha != self.allowed_commit_sha {
            return Err(HybridWorkerError::CommitShaMismatch);
        }
        if lease.expires_at_ms > self.expires_at_ms {
            return Err(HybridWorkerError::LeaseExceedsPlanExpiry {
                lease_expires_at_ms: lease.expires_at_ms,
                plan_expires_at_ms: self.expires_at_ms,
            });
        }
        if !self.allowed_executors.contains(&lease.executor) {
            return Err(HybridWorkerError::ExecutorNotApprovedForPlan(
                lease.executor,
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QaCompletionPayload {
    pub lease_id: String,
    pub node_id: String,
    pub executor: FixedMacExecutor,
    pub passed: bool,
    pub is_af_run_done: bool,
    pub evidence_sha256: String,
}

pub fn parse_qa_completion_payload_strict(
    json: &str,
) -> Result<QaCompletionPayload, HybridWorkerError> {
    const {
        assert!(!HYBRID_QA_IS_AF_RUN_DONE);
    }
    let payload: QaCompletionPayload =
        serde_json::from_str(json).map_err(|_| HybridWorkerError::InvalidField("qaCompletion"))?;
    validate_id(&payload.lease_id, "leaseId")?;
    validate_id(&payload.node_id, "nodeId")?;
    if !payload.executor.is_qa_executor() {
        return Err(HybridWorkerError::ExecutorNotAllowedForRole {
            role: WorkerNodeRole::MacQaNode,
            executor: payload.executor,
        });
    }
    validate_lower_sha256(&payload.evidence_sha256, "evidenceSha256")?;
    if payload.is_af_run_done != HYBRID_QA_IS_AF_RUN_DONE {
        return Err(HybridWorkerError::QaRunDoneForbidden);
    }
    Ok(payload)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkerTaskLease {
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub coordinator_key_epoch: u64,
    pub target_node_id: String,
    pub request_id: String,
    pub platform: String,
    pub attempt: i64,
    pub plan_id: String,
    pub plan_sha: String,
    pub slice_id: String,
    pub executor: FixedMacExecutor,
    pub commit_sha: String,
    pub bundle_sha256: String,
    pub bundle_max_bytes: u64,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub pm_host_signature: RedactedBytes,
}

impl WorkerTaskLease {
    pub fn validate(&self, now_ms: u64) -> Result<(), HybridWorkerError> {
        validate_id(&self.lease_id, "leaseId")?;
        validate_coordinator_host_id(&self.coordinator_host_id)?;
        if self.coordinator_key_epoch < 1 {
            return Err(HybridWorkerError::InvalidField("coordinatorKeyEpoch"));
        }
        validate_id(&self.target_node_id, "targetNodeId")?;
        validate_id(&self.request_id, "requestId")?;
        validate_id(&self.platform, "platform")?;
        if self.attempt < 1 {
            return Err(HybridWorkerError::InvalidField("attempt"));
        }
        validate_id(&self.plan_id, "planId")?;
        validate_lower_sha256(&self.plan_sha, "planSha")?;
        validate_id(&self.slice_id, "sliceId")?;
        validate_commit_sha(&self.commit_sha, "commitSha")?;
        validate_lower_sha256(&self.bundle_sha256, "bundleSha256")?;
        if self.bundle_max_bytes == 0 {
            return Err(HybridWorkerError::InvalidField("bundleMaxBytes"));
        }
        validate_time_window(self.issued_at_ms, self.expires_at_ms, now_ms)?;
        validate_sig_len(&self.pm_host_signature)?;
        Ok(())
    }

    pub fn encode_json(&self) -> Result<Vec<u8>, HybridWorkerError> {
        serde_json::to_vec(self).map_err(|_| HybridWorkerError::InvalidField("json"))
    }

    pub fn decode_json(bytes: &[u8]) -> Result<Self, HybridWorkerError> {
        serde_json::from_slice(bytes).map_err(|_| HybridWorkerError::InvalidField("json"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignedGitBundleManifest {
    pub bundle_sha256: String,
    pub size_bytes: u64,
    pub commit_sha: String,
    pub allowed_path_prefixes: Vec<String>,
    pub lease_id: String,
    pub plan_sha: String,
    pub signature: RedactedBytes,
}

impl SignedGitBundleManifest {
    pub fn validate(&self) -> Result<(), HybridWorkerError> {
        validate_lower_sha256(&self.bundle_sha256, "bundleSha256")?;
        if self.size_bytes == 0 {
            return Err(HybridWorkerError::InvalidField("sizeBytes"));
        }
        validate_commit_sha(&self.commit_sha, "commitSha")?;
        validate_id(&self.lease_id, "leaseId")?;
        validate_lower_sha256(&self.plan_sha, "planSha")?;
        if self.allowed_path_prefixes.is_empty() {
            return Err(HybridWorkerError::EmptyList("allowedPathPrefixes"));
        }
        if self.allowed_path_prefixes.len() > HYBRID_MAX_ALLOWED_PATH_PREFIXES {
            return Err(HybridWorkerError::ListTooLong {
                field: "allowedPathPrefixes",
                len: self.allowed_path_prefixes.len(),
                max: HYBRID_MAX_ALLOWED_PATH_PREFIXES,
            });
        }
        let mut seen = BTreeSet::new();
        for prefix in &self.allowed_path_prefixes {
            validate_path_prefix(prefix)?;
            if !seen.insert(prefix.as_str()) {
                return Err(HybridWorkerError::DuplicateEntry("allowedPathPrefixes"));
            }
        }
        validate_sig_len(&self.signature)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChunkedEvidenceHeader {
    pub upload_id: String,
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub auth_session_id: String,
    pub node_id: String,
    pub artifact_rel_path: String,
    pub chunk_index: u32,
    pub total_chunks: u32,
    pub chunk_bytes: u32,
    pub total_file_bytes: u64,
    pub file_sha256: String,
    pub chunk_sha256: String,
}

impl ChunkedEvidenceHeader {
    pub fn validate(&self) -> Result<(), HybridWorkerError> {
        validate_id(&self.upload_id, "uploadId")?;
        validate_id(&self.lease_id, "leaseId")?;
        validate_coordinator_host_id(&self.coordinator_host_id)?;
        validate_id(&self.auth_session_id, "authSessionId")?;
        validate_id(&self.node_id, "nodeId")?;
        validate_artifact_rel_path(&self.artifact_rel_path)?;
        if self.total_file_bytes == 0 {
            return Err(HybridWorkerError::InvalidField("totalFileBytes"));
        }
        if self.total_file_bytes > HYBRID_EVIDENCE_MAX_FILE_BYTES {
            return Err(HybridWorkerError::BudgetExceeded {
                kind: "file",
                actual: self.total_file_bytes,
                limit: HYBRID_EVIDENCE_MAX_FILE_BYTES,
            });
        }
        if self.total_chunks == 0 {
            return Err(HybridWorkerError::ChunkGeometryMismatch(
                "totalChunks must be >= 1",
            ));
        }
        if self.chunk_index >= self.total_chunks {
            return Err(HybridWorkerError::ChunkGeometryMismatch(
                "chunkIndex must be < totalChunks",
            ));
        }
        let chunk_max = HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES as u64;
        let expected_chunks = self.total_file_bytes.div_ceil(chunk_max);
        if u64::from(self.total_chunks) != expected_chunks {
            return Err(HybridWorkerError::ChunkGeometryMismatch(
                "totalChunks does not match totalFileBytes",
            ));
        }
        if self.chunk_bytes == 0 || u64::from(self.chunk_bytes) > chunk_max {
            return Err(HybridWorkerError::ChunkGeometryMismatch(
                "chunkBytes out of range",
            ));
        }
        let expected_chunk_bytes = if self.chunk_index + 1 < self.total_chunks {
            chunk_max
        } else {
            self.total_file_bytes - u64::from(self.chunk_index) * chunk_max
        };
        if u64::from(self.chunk_bytes) != expected_chunk_bytes {
            return Err(HybridWorkerError::ChunkGeometryMismatch(
                "chunkBytes does not match logical chunk boundary",
            ));
        }
        validate_lower_sha256(&self.file_sha256, "fileSha256")?;
        validate_lower_sha256(&self.chunk_sha256, "chunkSha256")?;
        Ok(())
    }

    pub fn encode_json(&self) -> Result<Vec<u8>, HybridWorkerError> {
        serde_json::to_vec(self).map_err(|_| HybridWorkerError::InvalidField("json"))
    }

    pub fn decode_json(bytes: &[u8]) -> Result<Self, HybridWorkerError> {
        serde_json::from_slice(bytes).map_err(|_| HybridWorkerError::InvalidField("json"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EvidenceUploadReservation {
    pub upload_id: String,
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub auth_session_id: String,
    pub node_id: String,
    pub artifact_rel_path: String,
    pub file_bytes: u64,
    pub job_used_bytes: u64,
    pub total_used_bytes: u64,
    pub available_free_bytes: u64,
}

impl EvidenceUploadReservation {
    pub fn validate_budgets(&self) -> Result<(), HybridWorkerError> {
        validate_id(&self.upload_id, "uploadId")?;
        validate_id(&self.lease_id, "leaseId")?;
        validate_coordinator_host_id(&self.coordinator_host_id)?;
        validate_id(&self.auth_session_id, "authSessionId")?;
        validate_id(&self.node_id, "nodeId")?;
        validate_artifact_rel_path(&self.artifact_rel_path)?;
        validate_evidence_budgets(
            self.file_bytes,
            self.job_used_bytes,
            self.total_used_bytes,
            self.available_free_bytes,
        )
    }
}

pub fn validate_evidence_budgets(
    file_bytes: u64,
    job_used_bytes: u64,
    total_used_bytes: u64,
    available_free_bytes: u64,
) -> Result<(), HybridWorkerError> {
    if file_bytes == 0 {
        return Err(HybridWorkerError::InvalidField("fileBytes"));
    }
    if file_bytes > HYBRID_EVIDENCE_MAX_FILE_BYTES {
        return Err(HybridWorkerError::BudgetExceeded {
            kind: "file",
            actual: file_bytes,
            limit: HYBRID_EVIDENCE_MAX_FILE_BYTES,
        });
    }
    let next_job =
        job_used_bytes
            .checked_add(file_bytes)
            .ok_or(HybridWorkerError::BudgetExceeded {
                kind: "job",
                actual: u64::MAX,
                limit: HYBRID_EVIDENCE_MAX_JOB_BYTES,
            })?;
    if next_job > HYBRID_EVIDENCE_MAX_JOB_BYTES {
        return Err(HybridWorkerError::BudgetExceeded {
            kind: "job",
            actual: next_job,
            limit: HYBRID_EVIDENCE_MAX_JOB_BYTES,
        });
    }
    let next_total =
        total_used_bytes
            .checked_add(file_bytes)
            .ok_or(HybridWorkerError::BudgetExceeded {
                kind: "total",
                actual: u64::MAX,
                limit: HYBRID_EVIDENCE_MAX_TOTAL_BYTES,
            })?;
    if next_total > HYBRID_EVIDENCE_MAX_TOTAL_BYTES {
        return Err(HybridWorkerError::BudgetExceeded {
            kind: "total",
            actual: next_total,
            limit: HYBRID_EVIDENCE_MAX_TOTAL_BYTES,
        });
    }
    let remaining = available_free_bytes.checked_sub(file_bytes).ok_or(
        HybridWorkerError::InsufficientFreeSpace {
            remaining: 0,
            min_required: HYBRID_EVIDENCE_MIN_FREE_BYTES,
        },
    )?;
    if remaining < HYBRID_EVIDENCE_MIN_FREE_BYTES {
        return Err(HybridWorkerError::InsufficientFreeSpace {
            remaining,
            min_required: HYBRID_EVIDENCE_MIN_FREE_BYTES,
        });
    }
    Ok(())
}

pub fn validate_coordinator_host_id(raw: &str) -> Result<(), HybridWorkerError> {
    if raw.is_empty() || raw.len() > HYBRID_MAX_COORDINATOR_HOST_ID_LEN {
        return Err(HybridWorkerError::InvalidCoordinatorHostId(raw.to_string()));
    }
    if raw.contains("..")
        || raw.contains('/')
        || raw.contains('\\')
        || raw.ends_with('.')
        || raw.bytes().any(|b| b.is_ascii_control())
    {
        return Err(HybridWorkerError::InvalidCoordinatorHostId(raw.to_string()));
    }
    let bytes = raw.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() {
        return Err(HybridWorkerError::InvalidCoordinatorHostId(raw.to_string()));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(HybridWorkerError::InvalidCoordinatorHostId(raw.to_string()));
    }
    Ok(())
}

pub fn validate_path_prefix(prefix: &str) -> Result<(), HybridWorkerError> {
    if prefix.is_empty()
        || prefix.len() > HYBRID_MAX_PATH_PREFIX_LEN
        || prefix.starts_with('/')
        || prefix.contains('\\')
        || prefix.trim() != prefix
        || prefix.bytes().any(|b| b.is_ascii_control())
    {
        return Err(HybridWorkerError::InvalidPathPrefix(prefix.to_string()));
    }
    let trimmed = prefix.strip_suffix('/').unwrap_or(prefix);
    if trimmed.is_empty() {
        return Err(HybridWorkerError::InvalidPathPrefix(prefix.to_string()));
    }
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(HybridWorkerError::InvalidPathPrefix(prefix.to_string()));
        }
    }
    Ok(())
}

pub fn validate_artifact_rel_path(path: &str) -> Result<(), HybridWorkerError> {
    if path.is_empty()
        || path.len() > HYBRID_MAX_PATH_PREFIX_LEN
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return Err(HybridWorkerError::InvalidArtifactPath(path.to_string()));
    }
    for segment in path.split('/') {
        if segment.is_empty()
            || segment == "."
            || segment == ".."
            || !segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(HybridWorkerError::InvalidArtifactPath(path.to_string()));
        }
    }
    Ok(())
}

pub fn worker_capabilities_signing_transcript(
    caps: &SignedWorkerCapabilities,
) -> Result<Vec<u8>, HybridWorkerError> {
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(WORKER_CAPS_SIGNING_DOMAIN);
    out.push(HYBRID_PROTOCOL_VERSION);
    push_str(&mut out, &caps.worker_node_id, "workerNodeId")?;
    out.extend_from_slice(&caps.host_key_epoch.to_be_bytes());
    push_str(&mut out, caps.role.as_str(), "role")?;
    push_count(&mut out, caps.capabilities.len(), "capabilities")?;
    for cap in &caps.capabilities {
        push_str(&mut out, cap.as_str(), "capability")?;
    }
    push_count(&mut out, caps.allowed_executors.len(), "allowedExecutors")?;
    for exec in &caps.allowed_executors {
        push_str(&mut out, exec.as_str(), "executor")?;
    }
    out.extend_from_slice(&caps.issued_at_ms.to_be_bytes());
    out.extend_from_slice(&caps.expires_at_ms.to_be_bytes());
    Ok(out)
}

pub fn owner_approved_plan_signing_transcript(
    plan: &OwnerApprovedPlan,
) -> Result<Vec<u8>, HybridWorkerError> {
    let mut out = Vec::with_capacity(384);
    out.extend_from_slice(OWNER_PLAN_SIGNING_DOMAIN);
    out.push(HYBRID_PROTOCOL_VERSION);
    push_str(&mut out, &plan.plan_id, "planId")?;
    push_str(&mut out, &plan.project_id, "projectId")?;
    push_str(&mut out, &plan.plan_sha, "planSha")?;
    out.extend_from_slice(&plan.estop_epoch.to_be_bytes());
    push_count(&mut out, plan.allowed_executors.len(), "allowedExecutors")?;
    for exec in &plan.allowed_executors {
        push_str(&mut out, exec.as_str(), "executor")?;
    }
    push_str(&mut out, &plan.allowed_commit_sha, "allowedCommitSha")?;
    push_str(&mut out, &plan.owner_device_id, "ownerDeviceId")?;
    out.extend_from_slice(&plan.owner_key_epoch.to_be_bytes());
    out.extend_from_slice(&plan.issued_at_ms.to_be_bytes());
    out.extend_from_slice(&plan.expires_at_ms.to_be_bytes());
    Ok(out)
}

pub fn worker_task_lease_signing_transcript(
    lease: &WorkerTaskLease,
) -> Result<Vec<u8>, HybridWorkerError> {
    let mut out = Vec::with_capacity(384);
    out.extend_from_slice(TASK_LEASE_SIGNING_DOMAIN);
    out.push(HYBRID_PROTOCOL_VERSION);
    push_str(&mut out, &lease.lease_id, "leaseId")?;
    push_str(&mut out, &lease.coordinator_host_id, "coordinatorHostId")?;
    out.extend_from_slice(&lease.coordinator_key_epoch.to_be_bytes());
    push_str(&mut out, &lease.target_node_id, "targetNodeId")?;
    push_str(&mut out, &lease.request_id, "requestId")?;
    push_str(&mut out, &lease.platform, "platform")?;
    out.extend_from_slice(&lease.attempt.to_be_bytes());
    push_str(&mut out, &lease.plan_id, "planId")?;
    push_str(&mut out, &lease.plan_sha, "planSha")?;
    push_str(&mut out, &lease.slice_id, "sliceId")?;
    push_str(&mut out, lease.executor.as_str(), "executor")?;
    push_str(&mut out, &lease.commit_sha, "commitSha")?;
    push_str(&mut out, &lease.bundle_sha256, "bundleSha256")?;
    out.extend_from_slice(&lease.bundle_max_bytes.to_be_bytes());
    out.extend_from_slice(&lease.issued_at_ms.to_be_bytes());
    out.extend_from_slice(&lease.expires_at_ms.to_be_bytes());
    Ok(out)
}

pub fn git_bundle_manifest_signing_transcript(
    manifest: &SignedGitBundleManifest,
) -> Result<Vec<u8>, HybridWorkerError> {
    let mut out = Vec::with_capacity(320);
    out.extend_from_slice(GIT_BUNDLE_SIGNING_DOMAIN);
    out.push(HYBRID_PROTOCOL_VERSION);
    push_str(&mut out, &manifest.bundle_sha256, "bundleSha256")?;
    out.extend_from_slice(&manifest.size_bytes.to_be_bytes());
    push_str(&mut out, &manifest.commit_sha, "commitSha")?;
    push_count(
        &mut out,
        manifest.allowed_path_prefixes.len(),
        "allowedPathPrefixes",
    )?;
    for prefix in &manifest.allowed_path_prefixes {
        push_str(&mut out, prefix, "allowedPathPrefix")?;
    }
    push_str(&mut out, &manifest.lease_id, "leaseId")?;
    push_str(&mut out, &manifest.plan_sha, "planSha")?;
    Ok(out)
}

fn validate_id(value: &str, field: &'static str) -> Result<(), HybridWorkerError> {
    if value.len() > REMOTE_MAX_ID_LEN {
        return Err(HybridWorkerError::InvalidIdentifier(field));
    }
    validate_remote_identifier(value, field)
        .map_err(|_| HybridWorkerError::InvalidIdentifier(field))
}

pub fn validate_lower_sha256(value: &str, field: &'static str) -> Result<(), HybridWorkerError> {
    if !is_sha256_hex(value) || value.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err(HybridWorkerError::InvalidDigest(field));
    }
    Ok(())
}

fn validate_commit_sha(value: &str, field: &'static str) -> Result<(), HybridWorkerError> {
    if !is_full_commit_hex(value) {
        return Err(HybridWorkerError::InvalidCommitSha(field));
    }
    Ok(())
}

fn validate_time_window(
    issued_at_ms: u64,
    expires_at_ms: u64,
    now_ms: u64,
) -> Result<(), HybridWorkerError> {
    if issued_at_ms >= expires_at_ms {
        return Err(HybridWorkerError::InvalidTimeWindow);
    }
    if now_ms < issued_at_ms {
        return Err(HybridWorkerError::NotYetValid {
            now_ms,
            issued_at_ms,
        });
    }
    if now_ms >= expires_at_ms {
        return Err(HybridWorkerError::Expired {
            now_ms,
            expires_at_ms,
        });
    }
    Ok(())
}

fn validate_sig_len(sig: &RedactedBytes) -> Result<(), HybridWorkerError> {
    if sig.len() != REMOTE_P256_SIG_LEN {
        return Err(HybridWorkerError::InvalidSignatureLength(sig.len()));
    }
    Ok(())
}

fn validate_unique_bounded_list<T: Ord>(
    items: &[T],
    field: &'static str,
    max: usize,
    allow_empty: bool,
) -> Result<(), HybridWorkerError> {
    if !allow_empty && items.is_empty() {
        return Err(HybridWorkerError::EmptyList(field));
    }
    if items.len() > max {
        return Err(HybridWorkerError::ListTooLong {
            field,
            len: items.len(),
            max,
        });
    }
    let mut seen = BTreeSet::new();
    for item in items {
        if !seen.insert(item) {
            return Err(HybridWorkerError::DuplicateEntry(field));
        }
    }
    Ok(())
}

fn push_count(
    out: &mut Vec<u8>,
    count: usize,
    field: &'static str,
) -> Result<(), HybridWorkerError> {
    let encoded = u32::try_from(count).map_err(|_| HybridWorkerError::EncodingOverflow(field))?;
    out.extend_from_slice(&encoded.to_be_bytes());
    Ok(())
}

fn push_str(out: &mut Vec<u8>, value: &str, field: &'static str) -> Result<(), HybridWorkerError> {
    let encoded =
        u32::try_from(value.len()).map_err(|_| HybridWorkerError::EncodingOverflow(field))?;
    out.extend_from_slice(&encoded.to_be_bytes());
    out.extend_from_slice(value.as_bytes());
    Ok(())
}

fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignedCloudCapabilities {
    pub worker_node_id: String,
    pub host_key_epoch: u64,
    pub role: WorkerNodeRole,
    pub capabilities: Vec<WorkerCapabilityTag>,
    pub allowed_executors: Vec<FixedCloudExecutor>,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub signature: RedactedBytes,
}

impl SignedCloudCapabilities {
    pub fn validate(&self, now_ms: u64) -> Result<(), HybridWorkerError> {
        validate_id(&self.worker_node_id, "workerNodeId")?;
        if self.host_key_epoch < 1 {
            return Err(HybridWorkerError::InvalidField("hostKeyEpoch"));
        }
        if self.role != WorkerNodeRole::CloudSandbox {
            return Err(HybridWorkerError::InvalidField("role"));
        }
        validate_time_window(self.issued_at_ms, self.expires_at_ms, now_ms)?;
        validate_unique_bounded_list(
            &self.capabilities,
            "capabilities",
            HYBRID_MAX_CAPABILITIES,
            false,
        )?;
        validate_unique_bounded_list(
            &self.allowed_executors,
            "allowedExecutors",
            HYBRID_MAX_ALLOWED_EXECUTORS,
            false,
        )?;
        for executor in &self.allowed_executors {
            if !self.role.allows_cloud_executor(*executor) {
                return Err(HybridWorkerError::CloudExecutorNotAllowedForRole {
                    role: self.role,
                    executor: *executor,
                });
            }
        }
        validate_sig_len(&self.signature)?;
        Ok(())
    }

    pub fn encode_json(&self) -> Result<Vec<u8>, HybridWorkerError> {
        serde_json::to_vec(self).map_err(|_| HybridWorkerError::InvalidField("json"))
    }

    pub fn decode_json(bytes: &[u8]) -> Result<Self, HybridWorkerError> {
        serde_json::from_slice(bytes).map_err(|_| HybridWorkerError::InvalidField("json"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnerApprovedCloudPlan {
    pub plan_id: String,
    pub project_id: String,
    pub plan_sha: String,
    pub estop_epoch: u64,
    pub allowed_executors: Vec<FixedCloudExecutor>,
    pub allowed_commit_sha: String,
    pub owner_device_id: String,
    pub owner_key_epoch: u64,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub signature: RedactedBytes,
}

impl OwnerApprovedCloudPlan {
    pub fn validate(&self, now_ms: u64) -> Result<(), HybridWorkerError> {
        validate_id(&self.plan_id, "planId")?;
        validate_id(&self.project_id, "projectId")?;
        validate_lower_sha256(&self.plan_sha, "planSha")?;
        validate_commit_sha(&self.allowed_commit_sha, "allowedCommitSha")?;
        validate_id(&self.owner_device_id, "ownerDeviceId")?;
        if self.owner_key_epoch < 1 {
            return Err(HybridWorkerError::InvalidField("ownerKeyEpoch"));
        }
        validate_unique_bounded_list(
            &self.allowed_executors,
            "allowedExecutors",
            HYBRID_MAX_ALLOWED_EXECUTORS,
            false,
        )?;
        validate_time_window(self.issued_at_ms, self.expires_at_ms, now_ms)?;
        validate_sig_len(&self.signature)?;
        Ok(())
    }

    pub fn encode_json(&self) -> Result<Vec<u8>, HybridWorkerError> {
        serde_json::to_vec(self).map_err(|_| HybridWorkerError::InvalidField("json"))
    }

    pub fn decode_json(bytes: &[u8]) -> Result<Self, HybridWorkerError> {
        serde_json::from_slice(bytes).map_err(|_| HybridWorkerError::InvalidField("json"))
    }

    pub fn enforce_lease_within_plan(
        &self,
        lease: &CloudWebTaskLease,
        expected_project_id: &str,
        current_estop_epoch: u64,
        now_ms: u64,
    ) -> Result<(), HybridWorkerError> {
        self.validate(now_ms)?;
        lease.validate(now_ms)?;
        if self.project_id != expected_project_id {
            return Err(HybridWorkerError::PlanProjectMismatch);
        }
        if self.estop_epoch != current_estop_epoch {
            return Err(HybridWorkerError::EstopEpochMismatch {
                plan_epoch: self.estop_epoch,
                current_epoch: current_estop_epoch,
            });
        }
        if lease.plan_id != self.plan_id {
            return Err(HybridWorkerError::PlanIdMismatch);
        }
        if lease.plan_sha != self.plan_sha {
            return Err(HybridWorkerError::PlanShaMismatch);
        }
        if lease.commit_sha != self.allowed_commit_sha {
            return Err(HybridWorkerError::CommitShaMismatch);
        }
        if lease.expires_at_ms > self.expires_at_ms {
            return Err(HybridWorkerError::LeaseExceedsPlanExpiry {
                lease_expires_at_ms: lease.expires_at_ms,
                plan_expires_at_ms: self.expires_at_ms,
            });
        }
        if !self.allowed_executors.contains(&lease.executor) {
            return Err(HybridWorkerError::CloudExecutorNotApprovedForPlan(
                lease.executor,
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudWebTaskLease {
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub coordinator_key_epoch: u64,
    pub target_node_id: String,
    pub request_id: String,
    pub platform: String,
    pub attempt: i64,
    pub plan_id: String,
    pub plan_sha: String,
    pub slice_id: String,
    pub executor: FixedCloudExecutor,
    pub commit_sha: String,
    pub bundle_sha256: String,
    pub bundle_max_bytes: u64,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub pm_host_signature: RedactedBytes,
}

impl CloudWebTaskLease {
    pub fn validate(&self, now_ms: u64) -> Result<(), HybridWorkerError> {
        validate_id(&self.lease_id, "leaseId")?;
        validate_coordinator_host_id(&self.coordinator_host_id)?;
        if self.coordinator_key_epoch < 1 {
            return Err(HybridWorkerError::InvalidField("coordinatorKeyEpoch"));
        }
        validate_id(&self.target_node_id, "targetNodeId")?;
        validate_id(&self.request_id, "requestId")?;
        validate_id(&self.platform, "platform")?;
        if self.attempt < 1 {
            return Err(HybridWorkerError::InvalidField("attempt"));
        }
        validate_id(&self.plan_id, "planId")?;
        validate_lower_sha256(&self.plan_sha, "planSha")?;
        validate_id(&self.slice_id, "sliceId")?;
        validate_commit_sha(&self.commit_sha, "commitSha")?;
        validate_lower_sha256(&self.bundle_sha256, "bundleSha256")?;
        if self.bundle_max_bytes == 0 {
            return Err(HybridWorkerError::InvalidField("bundleMaxBytes"));
        }
        validate_time_window(self.issued_at_ms, self.expires_at_ms, now_ms)?;
        validate_sig_len(&self.pm_host_signature)?;
        Ok(())
    }

    pub fn encode_json(&self) -> Result<Vec<u8>, HybridWorkerError> {
        serde_json::to_vec(self).map_err(|_| HybridWorkerError::InvalidField("json"))
    }

    pub fn decode_json(bytes: &[u8]) -> Result<Self, HybridWorkerError> {
        serde_json::from_slice(bytes).map_err(|_| HybridWorkerError::InvalidField("json"))
    }
}

pub fn cloud_capabilities_signing_transcript(
    caps: &SignedCloudCapabilities,
) -> Result<Vec<u8>, HybridWorkerError> {
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(CLOUD_CAPS_SIGNING_DOMAIN);
    out.push(HYBRID_PROTOCOL_VERSION);
    push_str(&mut out, &caps.worker_node_id, "workerNodeId")?;
    out.extend_from_slice(&caps.host_key_epoch.to_be_bytes());
    push_str(&mut out, caps.role.as_str(), "role")?;
    push_count(&mut out, caps.capabilities.len(), "capabilities")?;
    for cap in &caps.capabilities {
        push_str(&mut out, cap.as_str(), "capability")?;
    }
    push_count(&mut out, caps.allowed_executors.len(), "allowedExecutors")?;
    for exec in &caps.allowed_executors {
        push_str(&mut out, exec.as_str(), "executor")?;
    }
    out.extend_from_slice(&caps.issued_at_ms.to_be_bytes());
    out.extend_from_slice(&caps.expires_at_ms.to_be_bytes());
    Ok(out)
}

pub fn owner_approved_cloud_plan_signing_transcript(
    plan: &OwnerApprovedCloudPlan,
) -> Result<Vec<u8>, HybridWorkerError> {
    let mut out = Vec::with_capacity(384);
    out.extend_from_slice(CLOUD_OWNER_PLAN_SIGNING_DOMAIN);
    out.push(HYBRID_PROTOCOL_VERSION);
    push_str(&mut out, &plan.plan_id, "planId")?;
    push_str(&mut out, &plan.project_id, "projectId")?;
    push_str(&mut out, &plan.plan_sha, "planSha")?;
    out.extend_from_slice(&plan.estop_epoch.to_be_bytes());
    push_count(&mut out, plan.allowed_executors.len(), "allowedExecutors")?;
    for exec in &plan.allowed_executors {
        push_str(&mut out, exec.as_str(), "executor")?;
    }
    push_str(&mut out, &plan.allowed_commit_sha, "allowedCommitSha")?;
    push_str(&mut out, &plan.owner_device_id, "ownerDeviceId")?;
    out.extend_from_slice(&plan.owner_key_epoch.to_be_bytes());
    out.extend_from_slice(&plan.issued_at_ms.to_be_bytes());
    out.extend_from_slice(&plan.expires_at_ms.to_be_bytes());
    Ok(out)
}

pub fn cloud_web_task_lease_signing_transcript(
    lease: &CloudWebTaskLease,
) -> Result<Vec<u8>, HybridWorkerError> {
    let mut out = Vec::with_capacity(384);
    out.extend_from_slice(CLOUD_TASK_LEASE_SIGNING_DOMAIN);
    out.push(HYBRID_PROTOCOL_VERSION);
    push_str(&mut out, &lease.lease_id, "leaseId")?;
    push_str(&mut out, &lease.coordinator_host_id, "coordinatorHostId")?;
    out.extend_from_slice(&lease.coordinator_key_epoch.to_be_bytes());
    push_str(&mut out, &lease.target_node_id, "targetNodeId")?;
    push_str(&mut out, &lease.request_id, "requestId")?;
    push_str(&mut out, &lease.platform, "platform")?;
    out.extend_from_slice(&lease.attempt.to_be_bytes());
    push_str(&mut out, &lease.plan_id, "planId")?;
    push_str(&mut out, &lease.plan_sha, "planSha")?;
    push_str(&mut out, &lease.slice_id, "sliceId")?;
    push_str(&mut out, lease.executor.as_str(), "executor")?;
    push_str(&mut out, &lease.commit_sha, "commitSha")?;
    push_str(&mut out, &lease.bundle_sha256, "bundleSha256")?;
    out.extend_from_slice(&lease.bundle_max_bytes.to_be_bytes());
    out.extend_from_slice(&lease.issued_at_ms.to_be_bytes());
    out.extend_from_slice(&lease.expires_at_ms.to_be_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_sha(fill: char) -> String {
        std::iter::repeat_n(fill, 64).collect()
    }

    fn sample_commit(fill: char) -> String {
        std::iter::repeat_n(fill, 40).collect()
    }

    #[test]
    fn fixed_mac_executor_wire_names_and_reject_arbitrary_shell() {
        let cases = [
            (FixedMacExecutor::MacosGpuiBuild, "\"macos.gpui.build\""),
            (FixedMacExecutor::MacosGpuiTest, "\"macos.gpui.test\""),
            (
                FixedMacExecutor::IosSimulatorBuild,
                "\"ios.simulator.build\"",
            ),
            (FixedMacExecutor::IosSimulatorQa, "\"ios.simulator.qa\""),
            (
                FixedMacExecutor::AndroidEmulatorBuild,
                "\"android.emulator.build\"",
            ),
            (
                FixedMacExecutor::AndroidEmulatorQa,
                "\"android.emulator.qa\"",
            ),
        ];
        for (exec, expected_json) in cases {
            assert_eq!(serde_json::to_string(&exec).unwrap(), expected_json);
            let parsed: FixedMacExecutor = serde_json::from_str(expected_json).unwrap();
            assert_eq!(parsed, exec);
        }
        assert!(serde_json::from_str::<FixedMacExecutor>("\"sh -c id\"").is_err());
        assert!(serde_json::from_str::<FixedMacExecutor>("\"bash\"").is_err());
        const {
            assert!(!HYBRID_QA_IS_AF_RUN_DONE);
        }
    }

    #[test]
    fn worker_capabilities_enforce_role_executor_separation() {
        let mut caps = SignedWorkerCapabilities {
            worker_node_id: "mac-qa-1".to_string(),
            host_key_epoch: 1,
            role: WorkerNodeRole::MacQaNode,
            capabilities: vec![
                WorkerCapabilityTag::Macos,
                WorkerCapabilityTag::IosSimulator,
            ],
            allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
            issued_at_ms: 1_000,
            expires_at_ms: 60_000,
            signature: RedactedBytes(vec![0u8; REMOTE_P256_SIG_LEN]),
        };
        assert!(caps.validate(2_000).is_ok());

        caps.allowed_executors = vec![FixedMacExecutor::MacosGpuiBuild];
        assert_eq!(
            caps.validate(2_000),
            Err(HybridWorkerError::ExecutorNotAllowedForRole {
                role: WorkerNodeRole::MacQaNode,
                executor: FixedMacExecutor::MacosGpuiBuild,
            })
        );

        caps.role = WorkerNodeRole::MacWorker;
        assert!(caps.validate(2_000).is_ok());

        caps.allowed_executors = vec![FixedMacExecutor::AndroidEmulatorQa];
        assert_eq!(
            caps.validate(2_000),
            Err(HybridWorkerError::ExecutorNotAllowedForRole {
                role: WorkerNodeRole::MacWorker,
                executor: FixedMacExecutor::AndroidEmulatorQa,
            })
        );

        let mut cloud_caps = SignedWorkerCapabilities {
            worker_node_id: "cloud-sb-1".to_string(),
            host_key_epoch: 1,
            role: WorkerNodeRole::CloudSandbox,
            capabilities: vec![
                WorkerCapabilityTag::Linux,
                WorkerCapabilityTag::Rust,
                WorkerCapabilityTag::WebE2e,
            ],
            allowed_executors: Vec::new(),
            issued_at_ms: 1_000,
            expires_at_ms: 60_000,
            signature: RedactedBytes(vec![0u8; REMOTE_P256_SIG_LEN]),
        };
        assert!(cloud_caps.validate(2_000).is_ok());

        cloud_caps.allowed_executors = vec![FixedMacExecutor::MacosGpuiBuild];
        assert_eq!(
            cloud_caps.validate(2_000),
            Err(HybridWorkerError::ExecutorNotAllowedForRole {
                role: WorkerNodeRole::CloudSandbox,
                executor: FixedMacExecutor::MacosGpuiBuild,
            })
        );
    }

    #[test]
    fn git_bundle_manifest_rejects_traversal_prefixes() {
        for bad in [
            "../etc",
            "/abs/path",
            "src\\lib",
            "src/../secret",
            "./foo",
            "server-rs//",
            "server-rs///",
            "server-rs//crates",
            "",
        ] {
            let manifest = SignedGitBundleManifest {
                bundle_sha256: sample_sha('a'),
                size_bytes: 128,
                commit_sha: sample_commit('b'),
                allowed_path_prefixes: vec![bad.to_string()],
                lease_id: "lease-1".to_string(),
                plan_sha: sample_sha('c'),
                signature: RedactedBytes(vec![1u8; REMOTE_P256_SIG_LEN]),
            };
            assert!(manifest.validate().is_err(), "prefix should fail: {bad}");
        }
        assert!(validate_path_prefix("server-rs/").is_ok());
        assert!(validate_path_prefix("server-rs/crates").is_ok());
    }

    #[test]
    fn worker_task_lease_binds_target_node_id_in_validation_and_transcript() {
        let mut lease = WorkerTaskLease {
            lease_id: "lease-1".to_string(),
            coordinator_host_id: "gcp-pm-seoul".to_string(),
            coordinator_key_epoch: 1,
            target_node_id: "mac-qa-1".to_string(),
            request_id: "req-lease-1".to_string(),
            platform: "ios".to_string(),
            attempt: 1,
            plan_id: "plan-1".to_string(),
            plan_sha: sample_sha('a'),
            slice_id: "slice-1".to_string(),
            executor: FixedMacExecutor::IosSimulatorQa,
            commit_sha: sample_commit('b'),
            bundle_sha256: sample_sha('c'),
            bundle_max_bytes: 1024,
            issued_at_ms: 1_000,
            expires_at_ms: 10_000,
            pm_host_signature: RedactedBytes(vec![1u8; REMOTE_P256_SIG_LEN]),
        };
        assert!(lease.validate(2_000).is_ok());
        let tx_a = worker_task_lease_signing_transcript(&lease).unwrap();
        lease.request_id = "req-other".to_string();
        let tx_req = worker_task_lease_signing_transcript(&lease).unwrap();
        assert_ne!(tx_a, tx_req);
        lease.request_id = "req-lease-1".to_string();
        lease.platform = "android".to_string();
        let tx_plat = worker_task_lease_signing_transcript(&lease).unwrap();
        assert_ne!(tx_a, tx_plat);
        lease.platform = "ios".to_string();
        lease.attempt = 2;
        let tx_att = worker_task_lease_signing_transcript(&lease).unwrap();
        assert_ne!(tx_a, tx_att);
        lease.attempt = 1;
        lease.target_node_id = "mac-qa-2".to_string();
        let tx_b = worker_task_lease_signing_transcript(&lease).unwrap();
        assert_ne!(tx_a, tx_b);
        lease.target_node_id = "bad node!".to_string();
        assert_eq!(
            lease.validate(2_000),
            Err(HybridWorkerError::InvalidIdentifier("targetNodeId"))
        );
        lease.target_node_id = "mac-qa-1".to_string();
        lease.attempt = 0;
        assert_eq!(
            lease.validate(2_000),
            Err(HybridWorkerError::InvalidField("attempt"))
        );
    }

    #[test]
    fn chunked_evidence_header_validates_256kib_geometry_and_20mib_cap() {
        let total_file_bytes = HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES as u64 + 100;
        let first = ChunkedEvidenceHeader {
            upload_id: "up-1".to_string(),
            lease_id: "lease-1".to_string(),
            coordinator_host_id: "gcp-pm-1".to_string(),
            auth_session_id: "sess-1".to_string(),
            node_id: "mac-qa-1".to_string(),
            artifact_rel_path: "shots/login.png".to_string(),
            chunk_index: 0,
            total_chunks: 2,
            chunk_bytes: HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES as u32,
            total_file_bytes,
            file_sha256: sample_sha('1'),
            chunk_sha256: sample_sha('2'),
        };
        assert!(first.validate().is_ok());

        let mut last = first.clone();
        last.chunk_index = 1;
        last.chunk_bytes = 100;
        assert!(last.validate().is_ok());

        let mut oversized = first;
        oversized.total_file_bytes = HYBRID_EVIDENCE_MAX_FILE_BYTES + 1;
        assert!(matches!(
            oversized.validate(),
            Err(HybridWorkerError::BudgetExceeded { kind: "file", .. })
        ));
    }

    #[test]
    fn evidence_budgets_enforce_all_limits() {
        assert!(
            validate_evidence_budgets(
                HYBRID_EVIDENCE_MAX_FILE_BYTES,
                0,
                0,
                HYBRID_EVIDENCE_MIN_FREE_BYTES + HYBRID_EVIDENCE_MAX_FILE_BYTES,
            )
            .is_ok()
        );
        assert!(matches!(
            validate_evidence_budgets(
                HYBRID_EVIDENCE_MAX_FILE_BYTES + 1,
                0,
                0,
                HYBRID_EVIDENCE_MIN_FREE_BYTES + 100 * 1024 * 1024,
            ),
            Err(HybridWorkerError::BudgetExceeded { kind: "file", .. })
        ));
        assert!(matches!(
            validate_evidence_budgets(
                1024,
                HYBRID_EVIDENCE_MAX_JOB_BYTES,
                0,
                HYBRID_EVIDENCE_MIN_FREE_BYTES + 4096,
            ),
            Err(HybridWorkerError::BudgetExceeded { kind: "job", .. })
        ));
        assert!(matches!(
            validate_evidence_budgets(
                1024,
                0,
                HYBRID_EVIDENCE_MAX_TOTAL_BYTES,
                HYBRID_EVIDENCE_MIN_FREE_BYTES + 4096,
            ),
            Err(HybridWorkerError::BudgetExceeded { kind: "total", .. })
        ));
        assert!(matches!(
            validate_evidence_budgets(1024, 0, 0, HYBRID_EVIDENCE_MIN_FREE_BYTES),
            Err(HybridWorkerError::InsufficientFreeSpace { .. })
        ));
    }

    #[test]
    fn cloud_web_executor_is_isolated_from_fixed_mac_executors() {
        assert_eq!(
            serde_json::to_string(&FixedCloudExecutor::CloudWebE2e).unwrap(),
            "\"cloud.web.e2e\""
        );
        assert!(serde_json::from_str::<FixedMacExecutor>("\"cloud.web.e2e\"").is_err());
        assert!(serde_json::from_str::<FixedCloudExecutor>("\"macos.gpui.build\"").is_err());
        assert!(serde_json::from_str::<FixedCloudExecutor>("\"sh -c id\"").is_err());

        for &mac_exec in FixedMacExecutor::ALL {
            assert!(!WorkerNodeRole::CloudSandbox.allows_executor(mac_exec));
        }
        assert!(
            WorkerNodeRole::CloudSandbox.allows_cloud_executor(FixedCloudExecutor::CloudWebE2e)
        );
        assert!(!WorkerNodeRole::MacQaNode.allows_cloud_executor(FixedCloudExecutor::CloudWebE2e));
        assert!(!WorkerNodeRole::MacWorker.allows_cloud_executor(FixedCloudExecutor::CloudWebE2e));
        assert!(!WorkerNodeRole::MacSurface.allows_cloud_executor(FixedCloudExecutor::CloudWebE2e));
    }
}
