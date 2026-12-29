use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use af_protocol::{
    FixedMacExecutor, HYBRID_QA_IS_AF_RUN_DONE, HybridWorkerError, OwnerApprovedPlan,
    SignedWorkerCapabilities, WorkerCapabilityTag, WorkerNodeRole, is_full_commit_hex,
    validate_lower_sha256,
};
use af_remote_secure::IdentityPublicKey;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use crate::executor::QaVerdict;
use crate::hybrid_auth::{
    HybridAuthError, PinnedOwnerDeviceKey, VerifiedGitBundle, VerifiedHybridLease,
    verify_owner_approved_plan, verify_signed_worker_capabilities,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerState {
    Awake,
    Sleeping,
    Revoked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxLevel {
    Standard,
    Strict,
    Isolated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveLeaseState {
    Leased,
    Running,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PersistedActiveLeaseRecord {
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub target_device_id: String,
    pub lease_epoch: u64,
    pub connection_generation: u64,
    pub status: ActiveLeaseState,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub auth_session_id: Option<String>,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseExpiryOutcome {
    RequeuedPreStart,
    UnknownNoAutoRequeue,
    AlreadyUnknown,
    RevokedInvalidated,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SchedulerError {
    #[error(transparent)]
    Auth(#[from] HybridAuthError),
    #[error(transparent)]
    Protocol(#[from] HybridWorkerError),
    #[error("invalid node id: {0}")]
    InvalidNodeId(String),
    #[error("invalid host key epoch for node {node_id}")]
    InvalidHostKeyEpoch { node_id: String },
    #[error("invalid slice id: {0}")]
    InvalidSliceId(String),
    #[error("invalid permission scope: {0}")]
    InvalidPermissionScope(String),
    #[error("required model must not be empty")]
    InvalidRequiredModel,
    #[error("slice requirement must specify required_tags, required_role, or required_executor")]
    UnderspecifiedSliceRequirement,
    #[error("invalid repo id: {0}")]
    InvalidRepoId(String),
    #[error("invalid commit sha: {0}")]
    InvalidCommitSha(String),
    #[error("node key is not pinned: {node_id}")]
    NodeKeyNotPinned { node_id: String },
    #[error("node public key mismatch for pinned node: {node_id}")]
    NodeKeyMismatch { node_id: String },
    #[error("node host key epoch downgrade for {node_id}: {received_epoch} < {previous_epoch}")]
    NodeEpochDowngrade {
        node_id: String,
        previous_epoch: u64,
        received_epoch: u64,
    },
    #[error("node not registered: {0}")]
    NodeNotFound(String),
    #[error("node is revoked: {node_id}")]
    NodeRevoked { node_id: String },
    #[error("eligible node is sleeping for slice {slice_id}: {node_id}")]
    NodeSleeping { node_id: String, slice_id: String },
    #[error("executor {} is not allowed for role {}", .executor.as_str(), .role.as_str())]
    ExecutorNotAllowed {
        executor: FixedMacExecutor,
        role: WorkerNodeRole,
    },
    #[error(
        "no eligible online awake node for slice {slice_id} (offline_candidates={offline_candidates})"
    )]
    NoEligibleNode {
        slice_id: String,
        offline_candidates: usize,
    },
    #[error("slice commit sha does not match owner approved plan")]
    CommitMismatchWithPlan,
}

#[derive(Debug, Clone)]
pub struct PinnedWorkerNodeKey {
    pub node_id: String,
    pub host_key_epoch: u64,
    pub public_key: IdentityPublicKey,
}

#[derive(Debug, Clone)]
pub struct WorkerNodeRegistration {
    pub node_id: String,
    pub role: WorkerNodeRole,
    pub host_key_epoch: u64,
    pub public_key: IdentityPublicKey,
    pub capabilities: SignedWorkerCapabilities,
    pub allowed_permission_scopes: Vec<String>,
    pub online: bool,
    pub power_state: PowerState,
    pub repo_id: String,
    pub commit_sha: String,
    pub sandbox_level: SandboxLevel,
    pub approved_model: Option<String>,
}

#[derive(Debug, Clone)]
struct RegisteredWorkerNode {
    node_id: String,
    role: WorkerNodeRole,
    host_key_epoch: u64,
    capabilities: BTreeSet<WorkerCapabilityTag>,
    allowed_executors: BTreeSet<FixedMacExecutor>,
    allowed_permission_scopes: BTreeSet<String>,
    issued_at_ms: u64,
    expires_at_ms: u64,
    online: bool,
    power_state: PowerState,
    repo_id: String,
    commit_sha: String,
    sandbox_level: SandboxLevel,
    approved_model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanSliceRequirement {
    pub slice_id: String,
    pub required_tags: Vec<WorkerCapabilityTag>,
    pub required_executor: Option<FixedMacExecutor>,
    pub required_role: Option<WorkerNodeRole>,
    pub required_permission_scope: String,
    pub repo_id: String,
    pub commit_sha: String,
    pub sandbox_level: SandboxLevel,
    pub required_model: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TrustedNodeTrustCheck<'a> {
    pub node_id: &'a str,
    pub role: WorkerNodeRole,
    pub host_key_epoch: u64,
    pub public_key: &'a IdentityPublicKey,
    pub sandbox_level: SandboxLevel,
    pub allowed_permission_scopes: &'a [String],
    pub approved_model: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAssignment {
    pub slice_id: String,
    pub node_id: String,
    pub role: WorkerNodeRole,
    pub executor: Option<FixedMacExecutor>,
    pub repo_id: String,
    pub commit_sha: String,
    pub sandbox_level: SandboxLevel,
}

#[derive(Debug, Default)]
pub struct HybridCapabilityScheduler {
    pinned_keys: BTreeMap<String, PinnedWorkerNodeKey>,
    nodes: BTreeMap<String, RegisteredWorkerNode>,
}

impl HybridCapabilityScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pin_node_key(&mut self, key: PinnedWorkerNodeKey) -> Result<(), SchedulerError> {
        if key.node_id.trim().is_empty() {
            return Err(SchedulerError::InvalidNodeId(key.node_id));
        }
        if key.host_key_epoch < 1 {
            return Err(SchedulerError::InvalidHostKeyEpoch {
                node_id: key.node_id,
            });
        }
        if let Some(existing_node) = self.nodes.get(&key.node_id)
            && existing_node.power_state == PowerState::Revoked
        {
            return Err(SchedulerError::NodeRevoked {
                node_id: key.node_id,
            });
        }
        let rotated_key = if let Some(prev) = self.pinned_keys.get(&key.node_id) {
            if key.host_key_epoch < prev.host_key_epoch {
                return Err(SchedulerError::NodeEpochDowngrade {
                    node_id: key.node_id,
                    previous_epoch: prev.host_key_epoch,
                    received_epoch: key.host_key_epoch,
                });
            }
            if key.host_key_epoch == prev.host_key_epoch && !prev.public_key.ct_eq(&key.public_key)
            {
                return Err(SchedulerError::NodeKeyMismatch {
                    node_id: key.node_id,
                });
            }
            !prev.public_key.ct_eq(&key.public_key) || key.host_key_epoch > prev.host_key_epoch
        } else {
            false
        };
        if rotated_key {
            self.nodes.remove(&key.node_id);
        }
        self.pinned_keys.insert(key.node_id.clone(), key);
        Ok(())
    }

    pub fn register_node(
        &mut self,
        reg: WorkerNodeRegistration,
        now_ms: u64,
    ) -> Result<(), SchedulerError> {
        if reg.node_id.trim().is_empty() {
            return Err(SchedulerError::InvalidNodeId(reg.node_id));
        }
        let pinned = self.pinned_keys.get(&reg.node_id).cloned().ok_or_else(|| {
            SchedulerError::NodeKeyNotPinned {
                node_id: reg.node_id.clone(),
            }
        })?;
        if !pinned.public_key.ct_eq(&reg.public_key) {
            return Err(SchedulerError::NodeKeyMismatch {
                node_id: reg.node_id,
            });
        }
        if reg.host_key_epoch < pinned.host_key_epoch {
            return Err(SchedulerError::NodeEpochDowngrade {
                node_id: reg.node_id,
                previous_epoch: pinned.host_key_epoch,
                received_epoch: reg.host_key_epoch,
            });
        }
        if let Some(existing) = self.nodes.get(&reg.node_id) {
            if existing.power_state == PowerState::Revoked {
                return Err(SchedulerError::NodeRevoked {
                    node_id: reg.node_id,
                });
            }
            if reg.host_key_epoch < existing.host_key_epoch {
                return Err(SchedulerError::NodeEpochDowngrade {
                    node_id: reg.node_id,
                    previous_epoch: existing.host_key_epoch,
                    received_epoch: reg.host_key_epoch,
                });
            }
        }
        verify_signed_worker_capabilities(
            &reg.capabilities,
            &reg.node_id,
            reg.role,
            reg.host_key_epoch,
            &pinned.public_key,
            now_ms,
        )?;
        if reg.repo_id.trim().is_empty() {
            return Err(SchedulerError::InvalidRepoId(reg.repo_id));
        }
        if !is_full_commit_hex(&reg.commit_sha) {
            return Err(SchedulerError::InvalidCommitSha(reg.commit_sha));
        }
        let mut allowed_permission_scopes = BTreeSet::new();
        for scope in reg.allowed_permission_scopes {
            if scope.trim().is_empty() {
                return Err(SchedulerError::InvalidPermissionScope(scope));
            }
            allowed_permission_scopes.insert(scope);
        }
        let online = if reg.power_state == PowerState::Revoked {
            false
        } else {
            reg.online
        };
        if let Some(entry) = self.pinned_keys.get_mut(&reg.node_id)
            && reg.host_key_epoch > entry.host_key_epoch
        {
            entry.host_key_epoch = reg.host_key_epoch;
        }
        let node = RegisteredWorkerNode {
            node_id: reg.node_id.clone(),
            role: reg.role,
            host_key_epoch: reg.host_key_epoch,
            capabilities: reg.capabilities.capabilities.into_iter().collect(),
            allowed_executors: reg.capabilities.allowed_executors.into_iter().collect(),
            allowed_permission_scopes,
            issued_at_ms: reg.capabilities.issued_at_ms,
            expires_at_ms: reg.capabilities.expires_at_ms,
            online,
            power_state: reg.power_state,
            repo_id: reg.repo_id,
            commit_sha: reg.commit_sha,
            sandbox_level: reg.sandbox_level,
            approved_model: reg.approved_model,
        };
        self.nodes.insert(reg.node_id, node);
        Ok(())
    }

    pub fn set_online(&mut self, node_id: &str, online: bool) -> Result<(), SchedulerError> {
        let node = self
            .nodes
            .get_mut(node_id)
            .ok_or_else(|| SchedulerError::NodeNotFound(node_id.to_string()))?;
        if node.power_state == PowerState::Revoked && online {
            return Err(SchedulerError::NodeRevoked {
                node_id: node_id.to_string(),
            });
        }
        node.online = online;
        Ok(())
    }

    pub fn set_power_state(
        &mut self,
        node_id: &str,
        power_state: PowerState,
    ) -> Result<(), SchedulerError> {
        let node = self
            .nodes
            .get_mut(node_id)
            .ok_or_else(|| SchedulerError::NodeNotFound(node_id.to_string()))?;
        if node.power_state == PowerState::Revoked && power_state != PowerState::Revoked {
            return Err(SchedulerError::NodeRevoked {
                node_id: node_id.to_string(),
            });
        }
        node.power_state = power_state;
        if power_state == PowerState::Revoked {
            node.online = false;
        }
        Ok(())
    }

    pub fn verify_node_matches_trust(
        &self,
        expected: &TrustedNodeTrustCheck<'_>,
    ) -> Result<(), SchedulerError> {
        let Some(pinned) = self.pinned_keys.get(expected.node_id) else {
            return Err(SchedulerError::NodeNotFound(expected.node_id.to_string()));
        };
        if pinned.host_key_epoch != expected.host_key_epoch
            || !pinned.public_key.ct_eq(expected.public_key)
        {
            return Err(SchedulerError::NodeNotFound(expected.node_id.to_string()));
        }
        let Some(node) = self.nodes.get(expected.node_id) else {
            return Err(SchedulerError::NodeNotFound(expected.node_id.to_string()));
        };
        if node.power_state == PowerState::Revoked {
            return Err(SchedulerError::NodeRevoked {
                node_id: expected.node_id.to_string(),
            });
        }
        let expected_scopes: BTreeSet<String> =
            expected.allowed_permission_scopes.iter().cloned().collect();
        if node.role != expected.role
            || node.host_key_epoch != expected.host_key_epoch
            || node.sandbox_level != expected.sandbox_level
            || node.approved_model.as_deref() != expected.approved_model
            || node.allowed_permission_scopes != expected_scopes
        {
            return Err(SchedulerError::NodeNotFound(expected.node_id.to_string()));
        }
        Ok(())
    }

    pub fn select_for_approved_plan(
        &self,
        plan: &OwnerApprovedPlan,
        owner_device: &PinnedOwnerDeviceKey,
        current_estop_epoch: u64,
        expected_project_id: &str,
        req: &PlanSliceRequirement,
        now_ms: u64,
    ) -> Result<ScheduledAssignment, SchedulerError> {
        verify_owner_approved_plan(
            plan,
            owner_device,
            current_estop_epoch,
            expected_project_id,
            now_ms,
        )?;
        if req.commit_sha != plan.allowed_commit_sha {
            return Err(SchedulerError::CommitMismatchWithPlan);
        }
        if let Some(exec) = req.required_executor
            && !plan.allowed_executors.contains(&exec)
        {
            return Err(SchedulerError::Auth(
                HybridAuthError::ExecutorNotInApprovedPlan(exec),
            ));
        }
        self.select_node(req, now_ms)
    }

    pub fn select_node(
        &self,
        req: &PlanSliceRequirement,
        now_ms: u64,
    ) -> Result<ScheduledAssignment, SchedulerError> {
        if req.slice_id.trim().is_empty() {
            return Err(SchedulerError::InvalidSliceId(req.slice_id.clone()));
        }
        if req.required_permission_scope.trim().is_empty() {
            return Err(SchedulerError::InvalidPermissionScope(
                req.required_permission_scope.clone(),
            ));
        }
        if matches!(req.required_model.as_deref(), Some(model) if model.trim().is_empty()) {
            return Err(SchedulerError::InvalidRequiredModel);
        }
        if req.required_tags.is_empty()
            && req.required_role.is_none()
            && req.required_executor.is_none()
        {
            return Err(SchedulerError::UnderspecifiedSliceRequirement);
        }
        if req.repo_id.trim().is_empty() {
            return Err(SchedulerError::InvalidRepoId(req.repo_id.clone()));
        }
        if !is_full_commit_hex(&req.commit_sha) {
            return Err(SchedulerError::InvalidCommitSha(req.commit_sha.clone()));
        }

        let explicit_role_or_exec = req.required_role.is_some() || req.required_executor.is_some();
        let mut sleeping_candidate: Option<String> = None;
        let mut revoked_candidate: Option<String> = None;
        let mut rejected_executor: Option<(FixedMacExecutor, WorkerNodeRole)> = None;
        let mut offline_candidates: usize = 0;

        for node in self.nodes.values() {
            if now_ms < node.issued_at_ms || now_ms >= node.expires_at_ms {
                continue;
            }
            let Some(pinned) = self.pinned_keys.get(&node.node_id) else {
                continue;
            };
            if node.host_key_epoch < pinned.host_key_epoch {
                continue;
            }
            if !explicit_role_or_exec
                && matches!(
                    node.role,
                    WorkerNodeRole::MacSurface | WorkerNodeRole::MacWorker
                )
            {
                continue;
            }
            if let Some(expected_role) = req.required_role
                && node.role != expected_role
            {
                continue;
            }
            if node.repo_id != req.repo_id
                || node.commit_sha != req.commit_sha
                || node.sandbox_level != req.sandbox_level
            {
                continue;
            }
            if !node
                .allowed_permission_scopes
                .contains(&req.required_permission_scope)
            {
                continue;
            }
            if let Some(ref model) = req.required_model
                && node.approved_model.as_deref() != Some(model.as_str())
            {
                continue;
            }
            if !req
                .required_tags
                .iter()
                .all(|tag| node.capabilities.contains(tag))
            {
                continue;
            }
            if let Some(exec) = req.required_executor
                && (!node.role.allows_executor(exec) || !node.allowed_executors.contains(&exec))
            {
                if rejected_executor.is_none() {
                    rejected_executor = Some((exec, node.role));
                }
                continue;
            }

            match node.power_state {
                PowerState::Revoked => {
                    if revoked_candidate.is_none() {
                        revoked_candidate = Some(node.node_id.clone());
                    }
                }
                PowerState::Sleeping => {
                    if sleeping_candidate.is_none() {
                        sleeping_candidate = Some(node.node_id.clone());
                    }
                }
                PowerState::Awake => {
                    if !node.online {
                        offline_candidates += 1;
                    } else {
                        return Ok(ScheduledAssignment {
                            slice_id: req.slice_id.clone(),
                            node_id: node.node_id.clone(),
                            role: node.role,
                            executor: req.required_executor,
                            repo_id: node.repo_id.clone(),
                            commit_sha: node.commit_sha.clone(),
                            sandbox_level: node.sandbox_level,
                        });
                    }
                }
            }
        }

        if let Some(node_id) = sleeping_candidate {
            return Err(SchedulerError::NodeSleeping {
                node_id,
                slice_id: req.slice_id.clone(),
            });
        }
        if offline_candidates > 0 {
            return Err(SchedulerError::NoEligibleNode {
                slice_id: req.slice_id.clone(),
                offline_candidates,
            });
        }
        if let Some(node_id) = revoked_candidate {
            return Err(SchedulerError::NodeRevoked { node_id });
        }
        if let Some((executor, role)) = rejected_executor {
            return Err(SchedulerError::ExecutorNotAllowed { executor, role });
        }
        Err(SchedulerError::NoEligibleNode {
            slice_id: req.slice_id.clone(),
            offline_candidates,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseIdentityBinding {
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub target_device_id: String,
    pub lease_epoch: u64,
    pub connection_generation: u64,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AdmissionError {
    #[error("host is sleeping; new leases are paused")]
    HostSleeping,
    #[error("node is revoked; admission is permanently blocked")]
    NodeRevoked,
    #[error("duplicate active lease: {0}")]
    DuplicateLease(String),
    #[error(
        "device {target_device_id} already has active lease {existing_lease_id} (cannot admit {requested_lease_id})"
    )]
    DeviceAlreadyLeased {
        target_device_id: String,
        existing_lease_id: String,
        requested_lease_id: String,
    },
    #[error("lease is invalidated: {0}")]
    LeaseInvalidated(String),
    #[error("lease not found: {0}")]
    LeaseNotFound(String),
    #[error("lease binding mismatch for {lease_id} on field {field}")]
    LeaseBindingMismatch {
        lease_id: String,
        field: &'static str,
    },
    #[error("stale connection generation for {lease_id}: expected {expected}, actual {actual}")]
    StaleConnectionGeneration {
        lease_id: String,
        expected: u64,
        actual: u64,
    },
    #[error("invalid lease state transition for {lease_id}")]
    InvalidTransition { lease_id: String },
    #[error("lease {lease_id} expired at {expires_at_ms} (now {now_ms})")]
    LeaseExpired {
        lease_id: String,
        now_ms: u64,
        expires_at_ms: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLeaseAuthority {
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub target_device_id: String,
    pub lease_epoch: u64,
    pub connection_generation: u64,
    pub node_id: String,
    pub auth_session_id: String,
    pub state: ActiveLeaseState,
    pub power_state: PowerState,
    pub current_connection_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveLeaseRecord {
    pub binding: LeaseIdentityBinding,
    pub state: ActiveLeaseState,
    pub node_id: Option<String>,
    pub auth_session_id: Option<String>,
    pub expires_at_ms: u64,
}

#[derive(Debug)]
struct AdmissionGuardState {
    power_state: PowerState,
    current_connection_generation: u64,
    active_leases: BTreeMap<String, ActiveLeaseRecord>,
    invalidated_leases: BTreeSet<String>,
}

impl Default for AdmissionGuardState {
    fn default() -> Self {
        Self {
            power_state: PowerState::Awake,
            current_connection_generation: 1,
            active_leases: BTreeMap::new(),
            invalidated_leases: BTreeSet::new(),
        }
    }
}

fn validate_binding_shape(binding: &LeaseIdentityBinding) -> Result<(), AdmissionError> {
    if binding.lease_id.trim().is_empty()
        || binding.coordinator_host_id.trim().is_empty()
        || binding.target_device_id.trim().is_empty()
        || binding.lease_epoch < 1
        || binding.connection_generation < 1
    {
        return Err(AdmissionError::LeaseInvalidated(binding.lease_id.clone()));
    }
    Ok(())
}

fn binding_mismatch_field(
    expected: &LeaseIdentityBinding,
    actual: &LeaseIdentityBinding,
) -> Option<&'static str> {
    if expected.coordinator_host_id != actual.coordinator_host_id {
        Some("coordinator_host_id")
    } else if expected.target_device_id != actual.target_device_id {
        Some("target_device_id")
    } else if expected.lease_epoch != actual.lease_epoch {
        Some("lease_epoch")
    } else if expected.connection_generation != actual.connection_generation {
        Some("connection_generation")
    } else {
        None
    }
}

#[derive(Debug, Default)]
pub struct MacSleepAdmissionGuard {
    state: Mutex<AdmissionGuardState>,
}

impl MacSleepAdmissionGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn power_state(&self) -> PowerState {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .power_state
    }

    pub fn current_connection_generation(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .current_connection_generation
    }

    pub fn cutover_connection_generation(&self) -> u64 {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.current_connection_generation = guard.current_connection_generation.saturating_add(1);
        guard.current_connection_generation
    }

    pub fn admit_lease(&self, binding: &LeaseIdentityBinding) -> Result<(), AdmissionError> {
        self.admit_lease_inner(binding, None, None, u64::MAX)
    }

    pub fn admit_lease_with_authority(
        &self,
        binding: &LeaseIdentityBinding,
        node_id: &str,
        auth_session_id: &str,
    ) -> Result<(), AdmissionError> {
        self.admit_lease_with_authority_and_expiry(binding, node_id, auth_session_id, u64::MAX)
    }

    pub fn admit_lease_with_authority_and_expiry(
        &self,
        binding: &LeaseIdentityBinding,
        node_id: &str,
        auth_session_id: &str,
        expires_at_ms: u64,
    ) -> Result<(), AdmissionError> {
        if node_id.trim().is_empty() || auth_session_id.trim().is_empty() {
            return Err(AdmissionError::LeaseInvalidated(binding.lease_id.clone()));
        }
        self.admit_lease_inner(
            binding,
            Some(node_id.to_string()),
            Some(auth_session_id.to_string()),
            expires_at_ms,
        )
    }

    fn admit_lease_inner(
        &self,
        binding: &LeaseIdentityBinding,
        node_id: Option<String>,
        auth_session_id: Option<String>,
        expires_at_ms: u64,
    ) -> Result<(), AdmissionError> {
        validate_binding_shape(binding)?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match guard.power_state {
            PowerState::Revoked => return Err(AdmissionError::NodeRevoked),
            PowerState::Sleeping => return Err(AdmissionError::HostSleeping),
            PowerState::Awake => {}
        }
        if binding.connection_generation != guard.current_connection_generation {
            return Err(AdmissionError::StaleConnectionGeneration {
                lease_id: binding.lease_id.clone(),
                expected: guard.current_connection_generation,
                actual: binding.connection_generation,
            });
        }
        if guard.invalidated_leases.contains(&binding.lease_id) {
            return Err(AdmissionError::LeaseInvalidated(binding.lease_id.clone()));
        }
        if let Some(existing) = guard.active_leases.get(&binding.lease_id) {
            if existing.state == ActiveLeaseState::Unknown {
                return Err(AdmissionError::LeaseInvalidated(binding.lease_id.clone()));
            }
            return Err(AdmissionError::DuplicateLease(binding.lease_id.clone()));
        }
        if let Some((existing_id, _)) = guard.active_leases.iter().find(|(_, record)| {
            matches!(
                record.state,
                ActiveLeaseState::Leased | ActiveLeaseState::Running
            ) && record.binding.target_device_id == binding.target_device_id
        }) {
            return Err(AdmissionError::DeviceAlreadyLeased {
                target_device_id: binding.target_device_id.clone(),
                existing_lease_id: existing_id.clone(),
                requested_lease_id: binding.lease_id.clone(),
            });
        }
        guard.active_leases.insert(
            binding.lease_id.clone(),
            ActiveLeaseRecord {
                binding: binding.clone(),
                state: ActiveLeaseState::Leased,
                node_id,
                auth_session_id,
                expires_at_ms,
            },
        );
        Ok(())
    }

    pub fn rotate_auth_session(
        &self,
        lease_id: &str,
        new_auth_session_id: &str,
    ) -> Result<(), AdmissionError> {
        if new_auth_session_id.trim().is_empty() {
            return Err(AdmissionError::LeaseInvalidated(lease_id.to_string()));
        }
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let record = guard
            .active_leases
            .get_mut(lease_id)
            .ok_or_else(|| AdmissionError::LeaseNotFound(lease_id.to_string()))?;
        record.auth_session_id = Some(new_auth_session_id.to_string());
        Ok(())
    }

    pub fn reassign_lease_node(
        &self,
        lease_id: &str,
        new_node_id: &str,
    ) -> Result<(), AdmissionError> {
        if new_node_id.trim().is_empty() {
            return Err(AdmissionError::LeaseInvalidated(lease_id.to_string()));
        }
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let record = guard
            .active_leases
            .get_mut(lease_id)
            .ok_or_else(|| AdmissionError::LeaseNotFound(lease_id.to_string()))?;
        record.node_id = Some(new_node_id.to_string());
        Ok(())
    }

    pub fn live_lease_authority(
        &self,
        lease_id: &str,
    ) -> Result<LiveLeaseAuthority, AdmissionError> {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match guard.power_state {
            PowerState::Revoked => return Err(AdmissionError::NodeRevoked),
            PowerState::Sleeping => return Err(AdmissionError::HostSleeping),
            PowerState::Awake => {}
        }
        if guard.invalidated_leases.contains(lease_id) {
            return Err(AdmissionError::LeaseInvalidated(lease_id.to_string()));
        }
        let record = guard
            .active_leases
            .get(lease_id)
            .ok_or_else(|| AdmissionError::LeaseNotFound(lease_id.to_string()))?;
        if record.binding.connection_generation != guard.current_connection_generation {
            return Err(AdmissionError::StaleConnectionGeneration {
                lease_id: lease_id.to_string(),
                expected: guard.current_connection_generation,
                actual: record.binding.connection_generation,
            });
        }
        if record.state != ActiveLeaseState::Running {
            return Err(AdmissionError::LeaseInvalidated(lease_id.to_string()));
        }
        let (Some(node_id), Some(auth_session_id)) = (
            record.node_id.as_deref().filter(|v| !v.trim().is_empty()),
            record
                .auth_session_id
                .as_deref()
                .filter(|v| !v.trim().is_empty()),
        ) else {
            return Err(AdmissionError::LeaseInvalidated(lease_id.to_string()));
        };
        Ok(LiveLeaseAuthority {
            lease_id: record.binding.lease_id.clone(),
            coordinator_host_id: record.binding.coordinator_host_id.clone(),
            target_device_id: record.binding.target_device_id.clone(),
            lease_epoch: record.binding.lease_epoch,
            connection_generation: record.binding.connection_generation,
            node_id: node_id.to_string(),
            auth_session_id: auth_session_id.to_string(),
            state: record.state,
            power_state: guard.power_state,
            current_connection_generation: guard.current_connection_generation,
        })
    }

    pub fn restore_state(&self, power_state: PowerState, connection_generation: u64) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.power_state = power_state;
        guard.current_connection_generation = connection_generation.max(1);
    }

    pub fn persisted_active_leases(&self) -> Vec<PersistedActiveLeaseRecord> {
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .active_leases
            .values()
            .map(|record| PersistedActiveLeaseRecord {
                lease_id: record.binding.lease_id.clone(),
                coordinator_host_id: record.binding.coordinator_host_id.clone(),
                target_device_id: record.binding.target_device_id.clone(),
                lease_epoch: record.binding.lease_epoch,
                connection_generation: record.binding.connection_generation,
                status: record.state,
                node_id: record.node_id.clone(),
                auth_session_id: record.auth_session_id.clone(),
                expires_at_ms: record.expires_at_ms,
            })
            .collect()
    }

    pub fn persisted_invalidated_leases(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .invalidated_leases
            .iter()
            .cloned()
            .collect()
    }

    pub fn restore_invalidated_leases(&self, lease_ids: impl IntoIterator<Item = String>) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for lease_id in lease_ids {
            if lease_id.trim().is_empty() {
                continue;
            }
            guard.active_leases.remove(&lease_id);
            guard.invalidated_leases.insert(lease_id);
        }
    }

    pub fn merge_persisted_state(
        &self,
        disk_power_state: PowerState,
        disk_connection_generation: u64,
        disk_active_leases: Vec<PersistedActiveLeaseRecord>,
        disk_invalidated_leases: Vec<String>,
        own_lease_id: Option<&str>,
        now_ms: u64,
    ) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.power_state = match (guard.power_state, disk_power_state) {
            (PowerState::Revoked, _) | (_, PowerState::Revoked) => PowerState::Revoked,
            (PowerState::Sleeping, _) | (_, PowerState::Sleeping) => PowerState::Sleeping,
            (PowerState::Awake, PowerState::Awake) => PowerState::Awake,
        };
        guard.current_connection_generation = guard
            .current_connection_generation
            .max(disk_connection_generation.max(1));
        let preserved_unknown: BTreeMap<String, ActiveLeaseRecord> = guard
            .active_leases
            .iter()
            .filter(|(_, record)| record.state == ActiveLeaseState::Unknown)
            .map(|(id, record)| (id.clone(), record.clone()))
            .collect();
        for lease_id in disk_invalidated_leases {
            if !lease_id.trim().is_empty() {
                if !preserved_unknown.contains_key(&lease_id) {
                    guard.active_leases.remove(&lease_id);
                }
                guard.invalidated_leases.insert(lease_id);
            }
        }
        let own_record = own_lease_id.and_then(|id| guard.active_leases.get(id).cloned());
        let mut own_disk_terminal_unknown = false;
        let mut own_disk_expired_leased = false;
        guard.active_leases.clear();
        for item in disk_active_leases {
            if preserved_unknown.contains_key(&item.lease_id) {
                continue;
            }
            if own_record.is_some() && Some(item.lease_id.as_str()) == own_lease_id {
                let binding = LeaseIdentityBinding {
                    lease_id: item.lease_id.clone(),
                    coordinator_host_id: item.coordinator_host_id,
                    target_device_id: item.target_device_id,
                    lease_epoch: item.lease_epoch,
                    connection_generation: item.connection_generation,
                };
                if validate_binding_shape(&binding).is_err() {
                    guard.invalidated_leases.insert(item.lease_id);
                    continue;
                }
                match item.status {
                    ActiveLeaseState::Unknown => own_disk_terminal_unknown = true,
                    ActiveLeaseState::Running if item.expires_at_ms <= now_ms => {
                        own_disk_terminal_unknown = true;
                    }
                    ActiveLeaseState::Leased if item.expires_at_ms <= now_ms => {
                        own_disk_expired_leased = true;
                    }
                    _ => {}
                }
                continue;
            }
            if guard.invalidated_leases.contains(&item.lease_id)
                && item.status != ActiveLeaseState::Unknown
            {
                continue;
            }
            let binding = LeaseIdentityBinding {
                lease_id: item.lease_id.clone(),
                coordinator_host_id: item.coordinator_host_id,
                target_device_id: item.target_device_id,
                lease_epoch: item.lease_epoch,
                connection_generation: item.connection_generation,
            };
            if validate_binding_shape(&binding).is_err() {
                guard.invalidated_leases.insert(item.lease_id);
                continue;
            }
            let restored_state = match item.status {
                ActiveLeaseState::Leased if item.expires_at_ms <= now_ms => {
                    guard.invalidated_leases.insert(item.lease_id);
                    continue;
                }
                ActiveLeaseState::Running if item.expires_at_ms <= now_ms => {
                    ActiveLeaseState::Unknown
                }
                other => other,
            };
            guard.active_leases.insert(
                item.lease_id,
                ActiveLeaseRecord {
                    binding,
                    state: restored_state,
                    node_id: item.node_id,
                    auth_session_id: item.auth_session_id,
                    expires_at_ms: item.expires_at_ms,
                },
            );
        }
        if let Some(mut own) = own_record
            && !guard.invalidated_leases.contains(&own.binding.lease_id)
            && !preserved_unknown.contains_key(&own.binding.lease_id)
        {
            if own_disk_terminal_unknown
                || own.state == ActiveLeaseState::Unknown
                || (own.state == ActiveLeaseState::Running && own.expires_at_ms <= now_ms)
            {
                own.state = ActiveLeaseState::Unknown;
                guard
                    .active_leases
                    .insert(own.binding.lease_id.clone(), own);
            } else if (own_disk_expired_leased && own.state == ActiveLeaseState::Leased)
                || (own.state == ActiveLeaseState::Leased && own.expires_at_ms <= now_ms)
            {
                guard.invalidated_leases.insert(own.binding.lease_id);
            } else {
                guard
                    .active_leases
                    .insert(own.binding.lease_id.clone(), own);
            }
        }
        for (lease_id, record) in preserved_unknown {
            guard.active_leases.insert(lease_id, record);
        }
    }

    pub fn restore_active_leases(&self, leases: Vec<PersistedActiveLeaseRecord>, now_ms: u64) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for item in leases {
            let binding = LeaseIdentityBinding {
                lease_id: item.lease_id.clone(),
                coordinator_host_id: item.coordinator_host_id,
                target_device_id: item.target_device_id,
                lease_epoch: item.lease_epoch,
                connection_generation: item.connection_generation,
            };
            if validate_binding_shape(&binding).is_err() {
                guard.invalidated_leases.insert(item.lease_id);
                continue;
            }
            if guard.invalidated_leases.contains(&item.lease_id)
                && item.status != ActiveLeaseState::Unknown
            {
                continue;
            }
            let restored_state = match item.status {
                ActiveLeaseState::Leased if item.expires_at_ms <= now_ms => {
                    guard.invalidated_leases.insert(item.lease_id);
                    continue;
                }
                ActiveLeaseState::Running if item.expires_at_ms <= now_ms => {
                    ActiveLeaseState::Unknown
                }
                other => other,
            };
            guard.active_leases.insert(
                item.lease_id,
                ActiveLeaseRecord {
                    binding,
                    state: restored_state,
                    node_id: item.node_id,
                    auth_session_id: item.auth_session_id,
                    expires_at_ms: item.expires_at_ms,
                },
            );
        }
    }

    pub fn mark_running(&self, binding: &LeaseIdentityBinding) -> Result<(), AdmissionError> {
        validate_binding_shape(binding)?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match guard.power_state {
            PowerState::Revoked => return Err(AdmissionError::NodeRevoked),
            PowerState::Sleeping => return Err(AdmissionError::HostSleeping),
            PowerState::Awake => {}
        }
        if guard.invalidated_leases.contains(&binding.lease_id) {
            return Err(AdmissionError::LeaseInvalidated(binding.lease_id.clone()));
        }
        if binding.connection_generation != guard.current_connection_generation {
            return Err(AdmissionError::StaleConnectionGeneration {
                lease_id: binding.lease_id.clone(),
                expected: guard.current_connection_generation,
                actual: binding.connection_generation,
            });
        }
        let record = guard
            .active_leases
            .get_mut(&binding.lease_id)
            .ok_or_else(|| AdmissionError::LeaseNotFound(binding.lease_id.clone()))?;
        if let Some(field) = binding_mismatch_field(&record.binding, binding) {
            return Err(AdmissionError::LeaseBindingMismatch {
                lease_id: binding.lease_id.clone(),
                field,
            });
        }
        if record.state == ActiveLeaseState::Unknown {
            return Err(AdmissionError::LeaseInvalidated(binding.lease_id.clone()));
        }
        if record.state != ActiveLeaseState::Leased {
            return Err(AdmissionError::InvalidTransition {
                lease_id: binding.lease_id.clone(),
            });
        }
        record.state = ActiveLeaseState::Running;
        Ok(())
    }

    pub fn ensure_admissible(&self, binding: &LeaseIdentityBinding) -> Result<(), AdmissionError> {
        validate_binding_shape(binding)?;
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match guard.power_state {
            PowerState::Revoked => return Err(AdmissionError::NodeRevoked),
            PowerState::Sleeping => return Err(AdmissionError::HostSleeping),
            PowerState::Awake => {}
        }
        if guard.invalidated_leases.contains(&binding.lease_id) {
            return Err(AdmissionError::LeaseInvalidated(binding.lease_id.clone()));
        }
        if binding.connection_generation != guard.current_connection_generation {
            return Err(AdmissionError::StaleConnectionGeneration {
                lease_id: binding.lease_id.clone(),
                expected: guard.current_connection_generation,
                actual: binding.connection_generation,
            });
        }
        let record = guard
            .active_leases
            .get(&binding.lease_id)
            .ok_or_else(|| AdmissionError::LeaseNotFound(binding.lease_id.clone()))?;
        if let Some(field) = binding_mismatch_field(&record.binding, binding) {
            return Err(AdmissionError::LeaseBindingMismatch {
                lease_id: binding.lease_id.clone(),
                field,
            });
        }
        match record.state {
            ActiveLeaseState::Leased | ActiveLeaseState::Running => Ok(()),
            ActiveLeaseState::Unknown => {
                Err(AdmissionError::LeaseInvalidated(binding.lease_id.clone()))
            }
        }
    }

    pub fn on_sleep(&self) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.power_state != PowerState::Revoked {
            guard.power_state = PowerState::Sleeping;
        }
    }

    pub fn on_wake(&self) -> Result<(), AdmissionError> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.power_state == PowerState::Revoked {
            return Err(AdmissionError::NodeRevoked);
        }
        guard.power_state = PowerState::Awake;
        Ok(())
    }

    pub fn revoke(&self) -> Vec<String> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.power_state = PowerState::Revoked;
        let invalidated: Vec<String> = guard.active_leases.keys().cloned().collect();
        guard.active_leases.clear();
        for lease_id in &invalidated {
            guard.invalidated_leases.insert(lease_id.clone());
        }
        invalidated
    }

    pub fn expire_lease(&self, lease_id: &str) -> Result<LeaseExpiryOutcome, AdmissionError> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.invalidated_leases.contains(lease_id) {
            return Ok(LeaseExpiryOutcome::RevokedInvalidated);
        }
        let Some(record) = guard.active_leases.get(lease_id).cloned() else {
            return Err(AdmissionError::LeaseNotFound(lease_id.to_string()));
        };
        match record.state {
            ActiveLeaseState::Leased => {
                guard.active_leases.remove(lease_id);
                guard.invalidated_leases.insert(lease_id.to_string());
                Ok(LeaseExpiryOutcome::RequeuedPreStart)
            }
            ActiveLeaseState::Running => {
                guard.active_leases.insert(
                    lease_id.to_string(),
                    ActiveLeaseRecord {
                        binding: record.binding,
                        state: ActiveLeaseState::Unknown,
                        node_id: record.node_id,
                        auth_session_id: record.auth_session_id,
                        expires_at_ms: record.expires_at_ms,
                    },
                );
                Ok(LeaseExpiryOutcome::UnknownNoAutoRequeue)
            }
            ActiveLeaseState::Unknown => Ok(LeaseExpiryOutcome::AlreadyUnknown),
        }
    }

    pub fn mark_lease_unknown(&self, lease_id: &str) -> bool {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(record) = guard.active_leases.get_mut(lease_id) else {
            return false;
        };
        if record.state == ActiveLeaseState::Unknown {
            return false;
        }
        record.state = ActiveLeaseState::Unknown;
        true
    }

    pub fn mark_lease_unknown_and_invalidate(&self, lease_id: &str) -> bool {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(record) = guard.active_leases.get_mut(lease_id) else {
            return false;
        };
        let state_changed = record.state != ActiveLeaseState::Unknown;
        record.state = ActiveLeaseState::Unknown;
        let invalidated_changed = guard.invalidated_leases.insert(lease_id.to_string());
        state_changed || invalidated_changed
    }

    pub fn restore_lease_as_unknown(&self, mut record: ActiveLeaseRecord) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let lease_id = record.binding.lease_id.clone();
        record.state = ActiveLeaseState::Unknown;
        guard.invalidated_leases.insert(lease_id.clone());
        guard.active_leases.insert(lease_id, record);
    }

    pub fn complete_lease(
        &self,
        binding: &LeaseIdentityBinding,
        now_ms: u64,
    ) -> Result<(), AdmissionError> {
        self.complete_lease_returning_record(binding, now_ms)
            .map(|_| ())
    }

    pub fn complete_lease_returning_record(
        &self,
        binding: &LeaseIdentityBinding,
        now_ms: u64,
    ) -> Result<ActiveLeaseRecord, AdmissionError> {
        validate_binding_shape(binding)?;
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.invalidated_leases.contains(&binding.lease_id) {
            return Err(AdmissionError::LeaseInvalidated(binding.lease_id.clone()));
        }
        if binding.connection_generation != guard.current_connection_generation {
            return Err(AdmissionError::StaleConnectionGeneration {
                lease_id: binding.lease_id.clone(),
                expected: guard.current_connection_generation,
                actual: binding.connection_generation,
            });
        }
        let record = guard
            .active_leases
            .get(&binding.lease_id)
            .ok_or_else(|| AdmissionError::LeaseNotFound(binding.lease_id.clone()))?;
        if let Some(field) = binding_mismatch_field(&record.binding, binding) {
            return Err(AdmissionError::LeaseBindingMismatch {
                lease_id: binding.lease_id.clone(),
                field,
            });
        }
        if record.state == ActiveLeaseState::Unknown {
            return Err(AdmissionError::LeaseInvalidated(binding.lease_id.clone()));
        }
        if record.state != ActiveLeaseState::Running {
            return Err(AdmissionError::InvalidTransition {
                lease_id: binding.lease_id.clone(),
            });
        }
        if now_ms >= record.expires_at_ms {
            return Err(AdmissionError::LeaseExpired {
                lease_id: binding.lease_id.clone(),
                now_ms,
                expires_at_ms: record.expires_at_ms,
            });
        }
        let removed = guard
            .active_leases
            .remove(&binding.lease_id)
            .ok_or_else(|| AdmissionError::LeaseNotFound(binding.lease_id.clone()))?;
        guard.invalidated_leases.insert(binding.lease_id.clone());
        Ok(removed)
    }

    pub fn active_lease_ids(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_leases
            .keys()
            .cloned()
            .collect()
    }

    pub fn lease_state(&self, lease_id: &str) -> Option<ActiveLeaseState> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_leases
            .get(lease_id)
            .map(|record| record.state)
    }

    pub fn lease_binding(&self, lease_id: &str) -> Option<LeaseIdentityBinding> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_leases
            .get(lease_id)
            .map(|record| record.binding.clone())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixedExecutorCommandSpec {
    pub executor: FixedMacExecutor,
    pub relative_workdir: &'static str,
    pub program: &'static str,
    pub args: &'static [&'static str],
}

pub const fn fixed_executor_command_spec(executor: FixedMacExecutor) -> FixedExecutorCommandSpec {
    match executor {
        FixedMacExecutor::MacosGpuiBuild => FixedExecutorCommandSpec {
            executor,
            relative_workdir: "experiments/desk-gpui",
            program: "cargo",
            args: &["build", "--locked"],
        },
        FixedMacExecutor::MacosGpuiTest => FixedExecutorCommandSpec {
            executor,
            relative_workdir: "experiments/desk-gpui",
            program: "cargo",
            args: &["test", "--locked"],
        },
        FixedMacExecutor::IosSimulatorBuild => FixedExecutorCommandSpec {
            executor,
            relative_workdir: "mobile/ios",
            program: "xcodebuild",
            args: &[
                "-project",
                "AgentFlow.xcodeproj",
                "-scheme",
                "AgentFlow",
                "-sdk",
                "iphonesimulator",
                "build",
            ],
        },
        FixedMacExecutor::IosSimulatorQa => FixedExecutorCommandSpec {
            executor,
            relative_workdir: "mobile/ios",
            program: "xcodebuild",
            args: &[
                "-project",
                "AgentFlow.xcodeproj",
                "-scheme",
                "AgentFlow",
                "-sdk",
                "iphonesimulator",
                "test",
            ],
        },
        FixedMacExecutor::AndroidEmulatorBuild => FixedExecutorCommandSpec {
            executor,
            relative_workdir: "mobile/android",
            program: "./gradlew",
            args: &["--no-daemon", "assembleDebug"],
        },
        FixedMacExecutor::AndroidEmulatorQa => FixedExecutorCommandSpec {
            executor,
            relative_workdir: "mobile/android",
            program: "./gradlew",
            args: &["--no-daemon", "connectedDebugAndroidTest"],
        },
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum IsolatedExecutorError {
    #[error(transparent)]
    Admission(#[from] AdmissionError),
    #[error("lease is expired at now={now_ms} (expires_at={expires_at_ms})")]
    LeaseExpired { now_ms: u64, expires_at_ms: u64 },
    #[error("executor {} is not allowed for role {}", .executor.as_str(), .role.as_str())]
    ExecutorNotAllowed {
        role: WorkerNodeRole,
        executor: FixedMacExecutor,
    },
    #[error("requested executor {} does not match lease executor {}", .requested.as_str(), .approved.as_str())]
    ExecutorMismatch {
        requested: FixedMacExecutor,
        approved: FixedMacExecutor,
    },
    #[error("verified bundle does not match lease on field: {0}")]
    BundleLeaseMismatch(&'static str),
    #[error("bundle size {size_bytes} exceeds lease max {max_bytes}")]
    BundleExceedsLeaseMaxBytes { size_bytes: u64, max_bytes: u64 },
    #[error("bundle bytes size {actual} does not match verified manifest size {expected}")]
    BundleSizeMismatch { actual: u64, expected: u64 },
    #[error("bundle bytes sha256 digest does not match verified manifest")]
    BundleDigestMismatch,
    #[error("bundle commit sha is invalid")]
    InvalidBundleCommitSha,
    #[error("checkout parent must be an existing non-symlink directory")]
    InvalidCheckoutParent,
    #[error("checkout target already exists or is a symlink")]
    CheckoutTargetUnsafe,
    #[error("bundle does not advertise expected commit sha")]
    BundleCommitMissing,
    #[error("bundle ref is unsafe: {0}")]
    UnsafeBundleRef(String),
    #[error("git tree entry is unsafe ({kind}): {path}")]
    UnsafeGitTreeEntry { kind: &'static str, path: String },
    #[error("git tree entry line is malformed")]
    MalformedGitTreeEntry,
    #[error("git command produced non-utf8 stdout ({step})")]
    NonUtf8GitOutput { step: &'static str },
    #[error("verified commit object missing or mismatched: {actual} != {expected}")]
    HeadCommitMismatch { actual: String, expected: String },
    #[error("changed path is not allowed by manifest prefixes: {0}")]
    ChangedPathNotAllowed(String),
    #[error("git command failed ({step}): {detail}")]
    GitFailed { step: &'static str, detail: String },
    #[error("io error ({step}): {detail}")]
    Io { step: &'static str, detail: String },
    #[error("pass report requires running lease state for {lease_id}")]
    PassReportNotRunning { lease_id: String },
    #[error("mobile qa pass report requires full section 27.3 evidence binding")]
    MissingMobileQaBinding,
    #[error("mobile qa suite version mismatch: expected {expected}, actual {actual}")]
    SuiteMismatch { expected: String, actual: String },
    #[error("execution report binding mismatch on field: {0}")]
    ReportBindingMismatch(&'static str),
    #[error("hybrid execution report must never set is_af_run_done to true")]
    AfRunDoneForbidden,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedHybridExecution {
    lease_binding: LeaseIdentityBinding,
    lease_id: String,
    coordinator_host_id: String,
    plan_sha: String,
    commit_sha: String,
    bundle_sha256: String,
    bundle_max_bytes: u64,
    allowed_path_prefixes: Vec<String>,
    expires_at_ms: u64,
    executor: FixedMacExecutor,
    command_spec: FixedExecutorCommandSpec,
    expected_suite_version: Option<String>,
    is_af_run_done: bool,
}

impl PreparedHybridExecution {
    pub fn with_expected_suite_version(mut self, expected: impl Into<String>) -> Self {
        self.expected_suite_version = Some(expected.into());
        self
    }

    pub fn expected_suite_version(&self) -> Option<&str> {
        self.expected_suite_version.as_deref()
    }

    pub fn lease_binding(&self) -> &LeaseIdentityBinding {
        &self.lease_binding
    }

    pub fn lease_id(&self) -> &str {
        &self.lease_id
    }

    pub fn coordinator_host_id(&self) -> &str {
        &self.coordinator_host_id
    }

    pub fn plan_sha(&self) -> &str {
        &self.plan_sha
    }

    pub fn commit_sha(&self) -> &str {
        &self.commit_sha
    }

    pub fn bundle_sha256(&self) -> &str {
        &self.bundle_sha256
    }

    pub const fn bundle_max_bytes(&self) -> u64 {
        self.bundle_max_bytes
    }

    pub fn allowed_path_prefixes(&self) -> &[String] {
        &self.allowed_path_prefixes
    }

    pub const fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }

    pub const fn executor(&self) -> FixedMacExecutor {
        self.executor
    }

    pub const fn command_spec(&self) -> FixedExecutorCommandSpec {
        self.command_spec
    }

    pub const fn is_af_run_done(&self) -> bool {
        self.is_af_run_done
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MobileQaEvidenceBinding {
    pub artifact_sha256: String,
    pub installed_bundle_sha256: String,
    pub actual_run_id: String,
    pub dedicated_device_id: String,
    pub suite_version: String,
}

pub fn validate_mobile_qa_binding(
    binding: &MobileQaEvidenceBinding,
    target_device_id: &str,
    expected_suite_version: &str,
) -> Result<(), IsolatedExecutorError> {
    if expected_suite_version.trim().is_empty()
        || expected_suite_version.trim() != expected_suite_version
        || expected_suite_version.bytes().any(|b| b.is_ascii_control())
    {
        return Err(IsolatedExecutorError::ReportBindingMismatch(
            "expectedSuiteVersion",
        ));
    }
    validate_lower_sha256(&binding.artifact_sha256, "artifactSha256")
        .map_err(|_| IsolatedExecutorError::ReportBindingMismatch("artifactSha256"))?;
    validate_lower_sha256(&binding.installed_bundle_sha256, "installedBundleSha256")
        .map_err(|_| IsolatedExecutorError::ReportBindingMismatch("installedBundleSha256"))?;
    if binding.artifact_sha256 != binding.installed_bundle_sha256 {
        return Err(IsolatedExecutorError::ReportBindingMismatch(
            "installedBundleSha256",
        ));
    }
    if binding.actual_run_id.len() <= 3
        || !binding.actual_run_id.starts_with("dq-")
        || binding.actual_run_id.trim() != binding.actual_run_id
        || binding
            .actual_run_id
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return Err(IsolatedExecutorError::ReportBindingMismatch("actualRunId"));
    }
    if binding.dedicated_device_id.trim().is_empty()
        || binding.dedicated_device_id != target_device_id
    {
        return Err(IsolatedExecutorError::ReportBindingMismatch(
            "dedicatedDeviceId",
        ));
    }
    if binding.suite_version.trim().is_empty()
        || binding.suite_version.trim() != binding.suite_version
        || binding.suite_version.bytes().any(|b| b.is_ascii_control())
    {
        return Err(IsolatedExecutorError::ReportBindingMismatch("suiteVersion"));
    }
    if binding.suite_version != expected_suite_version {
        return Err(IsolatedExecutorError::SuiteMismatch {
            expected: expected_suite_version.to_string(),
            actual: binding.suite_version.clone(),
        });
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HybridExecutionOutcome {
    pub verdict: QaVerdict,
    pub exit_code: Option<i32>,
    pub target_executor: FixedMacExecutor,
    pub target_device_id: String,
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub checkout_sha: Option<String>,
    pub changed_paths: Vec<String>,
    pub mobile_qa_binding: Option<MobileQaEvidenceBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HybridExecutionReport {
    pub lease_id: String,
    pub coordinator_host_id: String,
    pub target_device_id: String,
    pub executor: FixedMacExecutor,
    pub verdict: QaVerdict,
    pub exit_code: Option<i32>,
    pub checkout_sha: Option<String>,
    pub changed_paths: Vec<String>,
    pub mobile_qa_binding: Option<MobileQaEvidenceBinding>,
    pub is_af_run_done: bool,
}

pub fn assert_not_af_run_done(report: &HybridExecutionReport) -> Result<(), IsolatedExecutorError> {
    if report.is_af_run_done {
        return Err(IsolatedExecutorError::AfRunDoneForbidden);
    }
    Ok(())
}

#[derive(Debug)]
pub struct IsolatedCheckout {
    root_dir: PathBuf,
    repo_dir: PathBuf,
    commit_sha: String,
    changed_paths: Vec<String>,
}

impl IsolatedCheckout {
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn repo_dir(&self) -> &Path {
        &self.repo_dir
    }

    pub fn commit_sha(&self) -> &str {
        &self.commit_sha
    }

    pub fn changed_paths(&self) -> &[String] {
        &self.changed_paths
    }
}

impl Drop for IsolatedCheckout {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root_dir);
    }
}

struct DirCleanupGuard {
    path: PathBuf,
    armed: bool,
}

impl DirCleanupGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for DirCleanupGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct IsolatedBundleExecutor;

impl IsolatedBundleExecutor {
    pub const fn new() -> Self {
        Self
    }

    pub fn prepare_execution(
        &self,
        lease: &VerifiedHybridLease,
        bundle: &VerifiedGitBundle,
        binding: &LeaseIdentityBinding,
        executor: FixedMacExecutor,
        admission: &MacSleepAdmissionGuard,
        now_ms: u64,
    ) -> Result<PreparedHybridExecution, IsolatedExecutorError> {
        if binding.lease_id != lease.lease_id() {
            return Err(IsolatedExecutorError::Admission(
                AdmissionError::LeaseBindingMismatch {
                    lease_id: lease.lease_id().to_string(),
                    field: "lease_id",
                },
            ));
        }
        if binding.coordinator_host_id != lease.coordinator_host_id() {
            return Err(IsolatedExecutorError::Admission(
                AdmissionError::LeaseBindingMismatch {
                    lease_id: lease.lease_id().to_string(),
                    field: "coordinator_host_id",
                },
            ));
        }
        admission.ensure_admissible(binding)?;
        if !lease.is_active_at(now_ms) {
            return Err(IsolatedExecutorError::LeaseExpired {
                now_ms,
                expires_at_ms: lease.expires_at_ms(),
            });
        }
        if !lease.role().allows_executor(executor) {
            return Err(IsolatedExecutorError::ExecutorNotAllowed {
                role: lease.role(),
                executor,
            });
        }
        if lease.executor() != executor {
            return Err(IsolatedExecutorError::ExecutorMismatch {
                requested: executor,
                approved: lease.executor(),
            });
        }
        if bundle.lease_id() != lease.lease_id() {
            return Err(IsolatedExecutorError::BundleLeaseMismatch("leaseId"));
        }
        if bundle.plan_sha() != lease.plan_sha() {
            return Err(IsolatedExecutorError::BundleLeaseMismatch("planSha"));
        }
        if bundle.commit_sha() != lease.commit_sha() {
            return Err(IsolatedExecutorError::BundleLeaseMismatch("commitSha"));
        }
        if bundle.bundle_sha256() != lease.bundle_sha256() {
            return Err(IsolatedExecutorError::BundleLeaseMismatch("bundleSha256"));
        }
        if bundle.size_bytes() > lease.bundle_max_bytes() {
            return Err(IsolatedExecutorError::BundleExceedsLeaseMaxBytes {
                size_bytes: bundle.size_bytes(),
                max_bytes: lease.bundle_max_bytes(),
            });
        }

        Ok(PreparedHybridExecution {
            lease_binding: binding.clone(),
            lease_id: lease.lease_id().to_string(),
            coordinator_host_id: lease.coordinator_host_id().to_string(),
            plan_sha: lease.plan_sha().to_string(),
            commit_sha: lease.commit_sha().to_string(),
            bundle_sha256: lease.bundle_sha256().to_string(),
            bundle_max_bytes: lease.bundle_max_bytes(),
            allowed_path_prefixes: bundle.allowed_path_prefixes().to_vec(),
            expires_at_ms: lease.expires_at_ms(),
            executor,
            command_spec: fixed_executor_command_spec(executor),
            expected_suite_version: None,
            is_af_run_done: HYBRID_QA_IS_AF_RUN_DONE,
        })
    }

    pub fn materialize_isolated_checkout(
        &self,
        prepared: &PreparedHybridExecution,
        admission: &MacSleepAdmissionGuard,
        bundle: &VerifiedGitBundle,
        bundle_bytes: &[u8],
        checkout_parent: &Path,
        now_ms_provider: impl Fn() -> u64,
    ) -> Result<IsolatedCheckout, IsolatedExecutorError> {
        let now_ms = now_ms_provider();
        admission.ensure_admissible(prepared.lease_binding())?;
        if now_ms >= prepared.expires_at_ms() {
            return Err(IsolatedExecutorError::LeaseExpired {
                now_ms,
                expires_at_ms: prepared.expires_at_ms(),
            });
        }
        if bundle.lease_id() != prepared.lease_id {
            return Err(IsolatedExecutorError::BundleLeaseMismatch("leaseId"));
        }
        if bundle.plan_sha() != prepared.plan_sha {
            return Err(IsolatedExecutorError::BundleLeaseMismatch("planSha"));
        }
        if bundle.commit_sha() != prepared.commit_sha {
            return Err(IsolatedExecutorError::BundleLeaseMismatch("commitSha"));
        }
        if bundle.bundle_sha256() != prepared.bundle_sha256 {
            return Err(IsolatedExecutorError::BundleLeaseMismatch("bundleSha256"));
        }
        if bundle.allowed_path_prefixes() != prepared.allowed_path_prefixes.as_slice() {
            return Err(IsolatedExecutorError::BundleLeaseMismatch(
                "allowedPathPrefixes",
            ));
        }
        if !is_full_commit_hex(bundle.commit_sha()) {
            return Err(IsolatedExecutorError::InvalidBundleCommitSha);
        }
        let actual_size = bundle_bytes.len() as u64;
        if actual_size > prepared.bundle_max_bytes {
            return Err(IsolatedExecutorError::BundleExceedsLeaseMaxBytes {
                size_bytes: actual_size,
                max_bytes: prepared.bundle_max_bytes,
            });
        }
        if actual_size != bundle.size_bytes() {
            return Err(IsolatedExecutorError::BundleSizeMismatch {
                actual: actual_size,
                expected: bundle.size_bytes(),
            });
        }
        let actual_sha = af_redact::sha256_hex(bundle_bytes);
        if actual_sha != bundle.bundle_sha256() {
            return Err(IsolatedExecutorError::BundleDigestMismatch);
        }

        let canonical_parent = validate_checkout_parent_no_symlinks(checkout_parent)?;
        let root_name = format!("af-iso-{}", Uuid::new_v4());
        let root_dir = canonical_parent.join(&root_name);
        if fs::symlink_metadata(&root_dir).is_ok() {
            return Err(IsolatedExecutorError::CheckoutTargetUnsafe);
        }
        create_private_dir(&root_dir, "create_root_dir")?;
        let mut cleanup = DirCleanupGuard::new(root_dir.clone());
        let canonical_root =
            fs::canonicalize(&root_dir).map_err(|_| IsolatedExecutorError::CheckoutTargetUnsafe)?;
        if canonical_root != root_dir {
            return Err(IsolatedExecutorError::CheckoutTargetUnsafe);
        }

        let isolated_home = canonical_root.join(".git-env");
        create_private_dir(&isolated_home, "create_git_env_dir")?;

        let bundle_path = canonical_root.join("source.bundle");
        let mut open_opts = OpenOptions::new();
        open_opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open_opts.mode(0o600);
        }
        let mut file = open_opts
            .open(&bundle_path)
            .map_err(|err| IsolatedExecutorError::Io {
                step: "create_bundle_file",
                detail: err.to_string(),
            })?;
        file.write_all(bundle_bytes)
            .map_err(|err| IsolatedExecutorError::Io {
                step: "write_bundle_file",
                detail: err.to_string(),
            })?;
        drop(file);

        let canonical_bundle = fs::canonicalize(&bundle_path)
            .map_err(|_| IsolatedExecutorError::CheckoutTargetUnsafe)?;
        if canonical_bundle != bundle_path {
            return Err(IsolatedExecutorError::CheckoutTargetUnsafe);
        }

        let repo_dir = canonical_root.join("repo");
        create_private_dir(&repo_dir, "create_repo_dir")?;
        let canonical_repo =
            fs::canonicalize(&repo_dir).map_err(|_| IsolatedExecutorError::CheckoutTargetUnsafe)?;
        if canonical_repo != repo_dir {
            return Err(IsolatedExecutorError::CheckoutTargetUnsafe);
        }

        run_git_checked(
            "init",
            &["init", "--quiet", "--template="],
            Some(&canonical_repo),
            &isolated_home,
        )?;

        let bundle_path_str =
            canonical_bundle
                .to_str()
                .ok_or(IsolatedExecutorError::NonUtf8GitOutput {
                    step: "bundle_path",
                })?;
        run_git_checked(
            "bundle_verify",
            &["bundle", "verify", bundle_path_str],
            Some(&canonical_repo),
            &isolated_home,
        )?;

        let heads_out = run_git_checked(
            "bundle_list_heads",
            &["bundle", "list-heads", bundle_path_str],
            Some(&canonical_repo),
            &isolated_home,
        )?;
        let matching_ref = find_bundle_ref_for_commit(&heads_out, bundle.commit_sha())?;

        let refspec = format!("{matching_ref}:refs/bundle/approved");
        run_git_checked(
            "fetch",
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--",
                bundle_path_str,
                &refspec,
            ],
            Some(&canonical_repo),
            &isolated_home,
        )?;

        let commit_spec = format!("{}^{{commit}}", bundle.commit_sha());
        let verified_commit = run_git_checked(
            "rev_parse_verify_commit",
            &["rev-parse", "--verify", &commit_spec],
            Some(&canonical_repo),
            &isolated_home,
        )?;
        let verified_commit = verified_commit.trim().to_string();
        if verified_commit != bundle.commit_sha() {
            return Err(IsolatedExecutorError::HeadCommitMismatch {
                actual: verified_commit,
                expected: bundle.commit_sha().to_string(),
            });
        }

        let allowed_prefixes = prepared.allowed_path_prefixes();
        let ls_tree_out = run_git_checked(
            "ls_tree",
            &["ls-tree", "-r", "-z", bundle.commit_sha()],
            Some(&canonical_repo),
            &isolated_home,
        )?;
        let tree_gitattributes = verify_git_tree_entries(&ls_tree_out, allowed_prefixes)?;
        for (oid, path) in tree_gitattributes {
            let blob = run_git_checked_bytes(
                "cat_file_gitattributes",
                &["cat-file", "blob", &oid],
                Some(&canonical_repo),
                &isolated_home,
            )?;
            validate_gitattributes_content(&path, &blob)?;
        }

        let rev_list_out = run_git_checked(
            "rev_list",
            &["rev-list", bundle.commit_sha()],
            Some(&canonical_repo),
            &isolated_home,
        )?;
        let mut changed_path_set = BTreeSet::new();
        for commit_line in rev_list_out.lines() {
            let commit_id = commit_line.trim();
            if commit_id.is_empty() {
                continue;
            }
            if !is_full_commit_hex(commit_id) {
                return Err(IsolatedExecutorError::MalformedGitTreeEntry);
            }
            let diff_out = run_git_checked(
                "diff_tree",
                &[
                    "diff-tree",
                    "-m",
                    "--no-renames",
                    "--no-commit-id",
                    "--raw",
                    "-r",
                    "--root",
                    "-z",
                    commit_id,
                ],
                Some(&canonical_repo),
                &isolated_home,
            )?;
            let inspection = verify_diff_tree_raw_entries(&diff_out, allowed_prefixes)?;
            for (oid, path) in inspection.gitattributes {
                let blob = run_git_checked_bytes(
                    "cat_file_ancestor_gitattributes",
                    &["cat-file", "blob", &oid],
                    Some(&canonical_repo),
                    &isolated_home,
                )?;
                validate_gitattributes_content(&path, &blob)?;
            }
            for path in inspection.paths {
                changed_path_set.insert(path);
            }
        }
        let changed_paths: Vec<String> = changed_path_set.into_iter().collect();

        admission.ensure_admissible(prepared.lease_binding())?;
        let pre_checkout_now_ms = now_ms_provider();
        if pre_checkout_now_ms >= prepared.expires_at_ms() {
            return Err(IsolatedExecutorError::LeaseExpired {
                now_ms: pre_checkout_now_ms,
                expires_at_ms: prepared.expires_at_ms(),
            });
        }

        ensure_real_dir(&canonical_repo)?;
        run_git_checked(
            "checkout",
            &["checkout", "--detach", "--quiet", bundle.commit_sha()],
            Some(&canonical_repo),
            &isolated_home,
        )?;
        ensure_real_dir(&canonical_repo)?;

        let head_sha = run_git_checked(
            "rev_parse_head",
            &["rev-parse", "HEAD"],
            Some(&canonical_repo),
            &isolated_home,
        )?;
        let head_sha = head_sha.trim().to_string();
        if head_sha != bundle.commit_sha() {
            return Err(IsolatedExecutorError::HeadCommitMismatch {
                actual: head_sha,
                expected: bundle.commit_sha().to_string(),
            });
        }

        let _ = fs::remove_file(&canonical_bundle);
        let _ = fs::remove_dir_all(&isolated_home);
        cleanup.disarm();
        Ok(IsolatedCheckout {
            root_dir: canonical_root,
            repo_dir: canonical_repo,
            commit_sha: head_sha,
            changed_paths,
        })
    }

    pub fn build_execution_report(
        &self,
        prepared: &PreparedHybridExecution,
        admission: &MacSleepAdmissionGuard,
        now_ms: u64,
        outcome: HybridExecutionOutcome,
    ) -> Result<HybridExecutionReport, IsolatedExecutorError> {
        admission.ensure_admissible(prepared.lease_binding())?;
        if now_ms >= prepared.expires_at_ms() {
            return Err(IsolatedExecutorError::LeaseExpired {
                now_ms,
                expires_at_ms: prepared.expires_at_ms(),
            });
        }
        if outcome.target_executor != prepared.executor {
            return Err(IsolatedExecutorError::ReportBindingMismatch("executor"));
        }
        if outcome.target_device_id != prepared.lease_binding.target_device_id {
            return Err(IsolatedExecutorError::ReportBindingMismatch("deviceId"));
        }
        if outcome.lease_id != prepared.lease_id {
            return Err(IsolatedExecutorError::ReportBindingMismatch("leaseId"));
        }
        if outcome.coordinator_host_id != prepared.coordinator_host_id {
            return Err(IsolatedExecutorError::ReportBindingMismatch(
                "coordinatorHostId",
            ));
        }
        if outcome.verdict == QaVerdict::Pass {
            if admission.lease_state(prepared.lease_id()) != Some(ActiveLeaseState::Running) {
                return Err(IsolatedExecutorError::PassReportNotRunning {
                    lease_id: prepared.lease_id.clone(),
                });
            }
            if outcome.checkout_sha.as_deref() != Some(prepared.commit_sha()) {
                return Err(IsolatedExecutorError::ReportBindingMismatch("checkoutSha"));
            }
            if outcome.exit_code != Some(0) {
                return Err(IsolatedExecutorError::ReportBindingMismatch("exitCode"));
            }
            if prepared.executor.is_qa_executor() {
                let qa_binding = outcome
                    .mobile_qa_binding
                    .as_ref()
                    .ok_or(IsolatedExecutorError::MissingMobileQaBinding)?;
                let expected_suite = prepared.expected_suite_version.as_deref().ok_or(
                    IsolatedExecutorError::ReportBindingMismatch("expectedSuiteVersion"),
                )?;
                validate_mobile_qa_binding(
                    qa_binding,
                    &prepared.lease_binding.target_device_id,
                    expected_suite,
                )?;
            }
        }
        Ok(HybridExecutionReport {
            lease_id: prepared.lease_id.clone(),
            coordinator_host_id: prepared.coordinator_host_id.clone(),
            target_device_id: prepared.lease_binding.target_device_id.clone(),
            executor: prepared.executor,
            verdict: outcome.verdict,
            exit_code: outcome.exit_code,
            checkout_sha: outcome.checkout_sha,
            changed_paths: outcome.changed_paths,
            mobile_qa_binding: outcome.mobile_qa_binding,
            is_af_run_done: HYBRID_QA_IS_AF_RUN_DONE,
        })
    }
}

fn create_private_dir(path: &Path, step: &'static str) -> Result<(), IsolatedExecutorError> {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(|err| IsolatedExecutorError::Io {
            step,
            detail: err.to_string(),
        })
}

fn ensure_real_dir(path: &Path) -> Result<(), IsolatedExecutorError> {
    let meta =
        fs::symlink_metadata(path).map_err(|_| IsolatedExecutorError::CheckoutTargetUnsafe)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(IsolatedExecutorError::CheckoutTargetUnsafe);
    }
    Ok(())
}

fn normalize_os_root_symlinks(path: &Path) -> (PathBuf, PathBuf) {
    #[cfg(target_os = "macos")]
    {
        for (link_root, real_root) in [("/var", "/private/var"), ("/tmp", "/private/tmp")] {
            if let Ok(rest) = path.strip_prefix(link_root)
                && !rest.as_os_str().is_empty()
            {
                return (Path::new(real_root).join(rest), PathBuf::from(real_root));
            }
        }
    }
    (path.to_path_buf(), PathBuf::from("/"))
}

fn validate_checkout_parent_no_symlinks(path: &Path) -> Result<PathBuf, IsolatedExecutorError> {
    if !path.is_absolute() {
        return Err(IsolatedExecutorError::InvalidCheckoutParent);
    }
    for component in path.components() {
        if matches!(component, Component::CurDir | Component::ParentDir) {
            return Err(IsolatedExecutorError::InvalidCheckoutParent);
        }
    }
    let meta =
        fs::symlink_metadata(path).map_err(|_| IsolatedExecutorError::InvalidCheckoutParent)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(IsolatedExecutorError::InvalidCheckoutParent);
    }
    let (normalized, check_root) = normalize_os_root_symlinks(path);
    let mut cur = check_root.clone();
    if let Ok(tail) = normalized.strip_prefix(&check_root) {
        for component in tail.components() {
            cur.push(component);
            let comp_meta = fs::symlink_metadata(&cur)
                .map_err(|_| IsolatedExecutorError::InvalidCheckoutParent)?;
            if comp_meta.file_type().is_symlink() || !comp_meta.is_dir() {
                return Err(IsolatedExecutorError::InvalidCheckoutParent);
            }
        }
    }
    let canonical =
        fs::canonicalize(path).map_err(|_| IsolatedExecutorError::InvalidCheckoutParent)?;
    if canonical != normalized {
        return Err(IsolatedExecutorError::InvalidCheckoutParent);
    }
    Ok(canonical)
}

const MAX_GITATTRIBUTES_BYTES: usize = 64 * 1024;

fn run_git_checked_bytes(
    step: &'static str,
    args: &[&str],
    cwd: Option<&Path>,
    isolated_home: &Path,
) -> Result<Vec<u8>, IsolatedExecutorError> {
    let path_val = std::env::var_os("PATH")
        .unwrap_or_else(|| std::ffi::OsString::from("/usr/bin:/bin:/usr/sbin:/sbin"));
    let mut cmd = Command::new("git");
    cmd.env_clear()
        .env("PATH", path_val)
        .env("HOME", isolated_home)
        .env("TMPDIR", isolated_home)
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.attributesFile=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.symlinks=false",
            "-c",
            "submodule.recurse=false",
            "-c",
            "protocol.ext.allow=never",
            "-c",
            "filter.lfs.process=",
            "-c",
            "filter.lfs.smudge=",
            "-c",
            "filter.lfs.clean=",
        ])
        .args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let output = cmd.output().map_err(|err| IsolatedExecutorError::Io {
        step,
        detail: err.to_string(),
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(IsolatedExecutorError::GitFailed {
            step,
            detail: stderr,
        });
    }
    Ok(output.stdout)
}

fn run_git_checked(
    step: &'static str,
    args: &[&str],
    cwd: Option<&Path>,
    isolated_home: &Path,
) -> Result<String, IsolatedExecutorError> {
    let stdout = run_git_checked_bytes(step, args, cwd, isolated_home)?;
    String::from_utf8(stdout).map_err(|_| IsolatedExecutorError::NonUtf8GitOutput { step })
}

fn is_safe_bundle_ref(git_ref: &str) -> bool {
    if git_ref == "HEAD" {
        return true;
    }
    if !git_ref.starts_with("refs/")
        || git_ref.starts_with('-')
        || git_ref.contains(':')
        || git_ref.contains("..")
        || git_ref.contains("//")
        || git_ref.contains('\\')
        || git_ref.contains("@{")
        || git_ref.ends_with('/')
        || git_ref.ends_with('.')
        || git_ref.bytes().any(|b| {
            b.is_ascii_control()
                || b.is_ascii_whitespace()
                || matches!(b, b'~' | b'^' | b'?' | b'*' | b'[')
        })
    {
        return false;
    }
    git_ref.split('/').all(|segment| {
        !segment.is_empty() && !segment.starts_with('.') && !segment.ends_with(".lock")
    })
}

fn find_bundle_ref_for_commit(
    heads_output: &str,
    expected_commit_sha: &str,
) -> Result<String, IsolatedExecutorError> {
    for line in heads_output.lines() {
        let mut parts = line.split_whitespace();
        let Some(sha) = parts.next() else {
            continue;
        };
        let Some(git_ref) = parts.next() else {
            continue;
        };
        if sha == expected_commit_sha {
            if !is_safe_bundle_ref(git_ref) {
                return Err(IsolatedExecutorError::UnsafeBundleRef(git_ref.to_string()));
            }
            return Ok(git_ref.to_string());
        }
    }
    Err(IsolatedExecutorError::BundleCommitMissing)
}

fn is_forbidden_git_control_file(path: &str) -> bool {
    let mut segments = path.split('/').peekable();
    while let Some(segment) = segments.next() {
        if segment.eq_ignore_ascii_case(".git") || segment.eq_ignore_ascii_case(".gitmodules") {
            return true;
        }
        if segment.eq_ignore_ascii_case(".gitattributes") && segments.peek().is_some() {
            return true;
        }
    }
    false
}

fn is_gitattributes_file(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case(".gitattributes"))
}

fn is_safe_linguist_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
}

fn is_safe_gitattribute_token(token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let (has_prefix, core) = if let Some(rest) = token.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = token.strip_prefix('!') {
        (true, rest)
    } else {
        (false, token)
    };
    if core.is_empty() {
        return false;
    }
    let (key, val_opt) = match core.split_once('=') {
        Some((k, v)) => {
            if has_prefix || v.is_empty() {
                return false;
            }
            (k, Some(v))
        }
        None => (core, None),
    };
    match key {
        "text" => matches!(val_opt, None | Some("auto")),
        "eol" => matches!(val_opt, Some("lf" | "crlf")),
        "binary" => val_opt.is_none(),
        "linguist-generated"
        | "linguist-vendored"
        | "linguist-documentation"
        | "linguist-detectable" => matches!(val_opt, None | Some("true" | "false")),
        "linguist-language" => val_opt.is_some_and(is_safe_linguist_value),
        _ => false,
    }
}

fn validate_gitattributes_content(path: &str, bytes: &[u8]) -> Result<(), IsolatedExecutorError> {
    let unsafe_err = || IsolatedExecutorError::UnsafeGitTreeEntry {
        kind: "gitattributes_unsafe",
        path: path.to_string(),
    };
    if bytes.len() > MAX_GITATTRIBUTES_BYTES || bytes.contains(&0) {
        return Err(unsafe_err());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| unsafe_err())?;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut tokens = line.split_ascii_whitespace();
        let Some(pattern) = tokens.next() else {
            return Err(unsafe_err());
        };
        if pattern.starts_with("[attr]") || pattern.starts_with('"') {
            return Err(unsafe_err());
        }
        let mut attr_count = 0usize;
        for attr in tokens {
            if !is_safe_gitattribute_token(attr) {
                return Err(unsafe_err());
            }
            attr_count += 1;
        }
        if attr_count == 0 {
            return Err(unsafe_err());
        }
    }
    Ok(())
}

fn check_git_mode(mode: &str, path: &str, allow_zero: bool) -> Result<(), IsolatedExecutorError> {
    if allow_zero && mode == "000000" {
        return Ok(());
    }
    if mode == "120000" {
        return Err(IsolatedExecutorError::UnsafeGitTreeEntry {
            kind: "symlink",
            path: path.to_string(),
        });
    }
    if mode == "160000" {
        return Err(IsolatedExecutorError::UnsafeGitTreeEntry {
            kind: "submodule",
            path: path.to_string(),
        });
    }
    if !matches!(mode, "100644" | "100755") {
        return Err(IsolatedExecutorError::UnsafeGitTreeEntry {
            kind: "non_regular_mode",
            path: path.to_string(),
        });
    }
    Ok(())
}

fn verify_git_tree_entries(
    ls_tree_output: &str,
    allowed_prefixes: &[String],
) -> Result<Vec<(String, String)>, IsolatedExecutorError> {
    let mut gitattributes = Vec::new();
    for record in ls_tree_output.split('\0').filter(|entry| !entry.is_empty()) {
        let Some((header, path)) = record.split_once('\t') else {
            return Err(IsolatedExecutorError::MalformedGitTreeEntry);
        };
        let mut header_parts = header.split(' ');
        let Some(mode) = header_parts.next() else {
            return Err(IsolatedExecutorError::MalformedGitTreeEntry);
        };
        let Some(obj_type) = header_parts.next() else {
            return Err(IsolatedExecutorError::MalformedGitTreeEntry);
        };
        let Some(oid) = header_parts.next() else {
            return Err(IsolatedExecutorError::MalformedGitTreeEntry);
        };
        if header_parts.next().is_some() || !is_full_commit_hex(oid) {
            return Err(IsolatedExecutorError::MalformedGitTreeEntry);
        }
        if mode == "120000" {
            return Err(IsolatedExecutorError::UnsafeGitTreeEntry {
                kind: "symlink",
                path: path.to_string(),
            });
        }
        if mode == "160000" || obj_type == "commit" {
            return Err(IsolatedExecutorError::UnsafeGitTreeEntry {
                kind: "submodule",
                path: path.to_string(),
            });
        }
        if obj_type != "blob" || !matches!(mode, "100644" | "100755") {
            return Err(IsolatedExecutorError::UnsafeGitTreeEntry {
                kind: "non_regular_mode",
                path: path.to_string(),
            });
        }
        if is_forbidden_git_control_file(path) {
            return Err(IsolatedExecutorError::UnsafeGitTreeEntry {
                kind: "git_config_file",
                path: path.to_string(),
            });
        }
        if !is_valid_relative_git_path(path)
            || !allowed_prefixes
                .iter()
                .any(|prefix| path_matches_allowed_prefix(path, prefix))
        {
            return Err(IsolatedExecutorError::ChangedPathNotAllowed(
                path.to_string(),
            ));
        }
        if is_gitattributes_file(path) {
            gitattributes.push((oid.to_string(), path.to_string()));
        }
    }
    Ok(gitattributes)
}

struct DiffTreeInspection {
    paths: Vec<String>,
    gitattributes: Vec<(String, String)>,
}

fn verify_diff_tree_raw_entries(
    diff_output: &str,
    allowed_prefixes: &[String],
) -> Result<DiffTreeInspection, IsolatedExecutorError> {
    let mut parts = diff_output.split('\0').filter(|entry| !entry.is_empty());
    let mut paths = Vec::new();
    let mut gitattributes = Vec::new();
    while let Some(meta) = parts.next() {
        let Some(path) = parts.next() else {
            return Err(IsolatedExecutorError::MalformedGitTreeEntry);
        };
        let Some(rest) = meta.strip_prefix(':') else {
            return Err(IsolatedExecutorError::MalformedGitTreeEntry);
        };
        let mut fields = rest.split_ascii_whitespace();
        let (Some(src_mode), Some(dst_mode), Some(_src_oid), Some(dst_oid), Some(status)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(IsolatedExecutorError::MalformedGitTreeEntry);
        };
        if fields.next().is_some()
            || !matches!(status, "A" | "M" | "D" | "T")
            || (src_mode == "000000" && dst_mode == "000000")
            || !is_full_commit_hex(dst_oid)
        {
            return Err(IsolatedExecutorError::MalformedGitTreeEntry);
        }
        check_git_mode(src_mode, path, true)?;
        check_git_mode(dst_mode, path, true)?;
        if is_forbidden_git_control_file(path) {
            return Err(IsolatedExecutorError::UnsafeGitTreeEntry {
                kind: "git_config_file",
                path: path.to_string(),
            });
        }
        if !is_valid_relative_git_path(path)
            || !allowed_prefixes
                .iter()
                .any(|prefix| path_matches_allowed_prefix(path, prefix))
        {
            return Err(IsolatedExecutorError::ChangedPathNotAllowed(
                path.to_string(),
            ));
        }
        if is_gitattributes_file(path) && dst_mode != "000000" {
            gitattributes.push((dst_oid.to_string(), path.to_string()));
        }
        paths.push(path.to_string());
    }
    Ok(DiffTreeInspection {
        paths,
        gitattributes,
    })
}

fn is_valid_relative_git_path(path: &str) -> bool {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.trim() != path
        || path.bytes().any(|b| b.is_ascii_control())
    {
        return false;
    }
    path.split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn path_matches_allowed_prefix(path: &str, prefix: &str) -> bool {
    if prefix.ends_with('/') {
        path.starts_with(prefix)
    } else {
        path == prefix
            || path
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    }
}

#[cfg(test)]
mod tests {
    use af_protocol::{
        OwnerApprovedPlan, RedactedBytes, SignedGitBundleManifest, WorkerTaskLease,
        git_bundle_manifest_signing_transcript, owner_approved_plan_signing_transcript,
        worker_capabilities_signing_transcript, worker_task_lease_signing_transcript,
    };
    use af_remote_secure::IdentityKeypair;

    use crate::hybrid_auth::{
        HybridTrustRoots, ObservedGitBundle, PinnedCoordinatorHostKey, PinnedOwnerDeviceKey,
        verify_dual_signed_task_lease, verify_signed_git_bundle_manifest,
    };

    use super::*;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let base = fs::canonicalize(std::env::temp_dir()).unwrap();
            let path = base.join(format!("{prefix}-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn sign_caps(caps: &mut SignedWorkerCapabilities, kp: &IdentityKeypair) {
        let tx = worker_capabilities_signing_transcript(caps).unwrap();
        caps.signature = RedactedBytes(kp.sign(&tx).unwrap().to_vec());
    }

    fn sign_plan(plan: &mut OwnerApprovedPlan, kp: &IdentityKeypair) {
        let tx = owner_approved_plan_signing_transcript(plan).unwrap();
        plan.signature = RedactedBytes(kp.sign(&tx).unwrap().to_vec());
    }

    fn make_registration_with_key(
        node_id: &str,
        role: WorkerNodeRole,
        kp: &IdentityKeypair,
        capabilities: Vec<WorkerCapabilityTag>,
        allowed_executors: Vec<FixedMacExecutor>,
        commit_sha: &str,
        epoch_and_window: (u64, u64, u64),
    ) -> WorkerNodeRegistration {
        let (host_key_epoch, issued_at_ms, expires_at_ms) = epoch_and_window;
        let mut caps = SignedWorkerCapabilities {
            worker_node_id: node_id.to_string(),
            host_key_epoch,
            role,
            capabilities,
            allowed_executors,
            issued_at_ms,
            expires_at_ms,
            signature: RedactedBytes(Vec::new()),
        };
        sign_caps(&mut caps, kp);
        WorkerNodeRegistration {
            node_id: node_id.to_string(),
            role,
            host_key_epoch,
            public_key: kp.public_key(),
            capabilities: caps,
            allowed_permission_scopes: vec!["qa:read".to_string(), "build:isolated".to_string()],
            online: true,
            power_state: PowerState::Awake,
            repo_id: "repo-1".to_string(),
            commit_sha: commit_sha.to_string(),
            sandbox_level: SandboxLevel::Strict,
            approved_model: Some("model-a".to_string()),
        }
    }

    fn pin_and_register(
        sched: &mut HybridCapabilityScheduler,
        node_id: &str,
        role: WorkerNodeRole,
        capabilities: Vec<WorkerCapabilityTag>,
        allowed_executors: Vec<FixedMacExecutor>,
        commit_sha: &str,
    ) -> IdentityKeypair {
        let kp = IdentityKeypair::generate().unwrap();
        sched
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: node_id.to_string(),
                host_key_epoch: 1,
                public_key: kp.public_key(),
            })
            .unwrap();
        let reg = make_registration_with_key(
            node_id,
            role,
            &kp,
            capabilities,
            allowed_executors,
            commit_sha,
            (1, 1_000, 60_000),
        );
        sched.register_node(reg, 5_000).unwrap();
        kp
    }

    fn commit_hex(ch: char) -> String {
        std::iter::repeat_n(ch, 40).collect()
    }

    fn sha_hex(ch: char) -> String {
        std::iter::repeat_n(ch, 64).collect()
    }

    fn test_binding(lease_id: &str) -> LeaseIdentityBinding {
        LeaseIdentityBinding {
            lease_id: lease_id.to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-1".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        }
    }

    fn init_src_repo(repo: &Path, env_dir: &Path) {
        fs::create_dir_all(repo).unwrap();
        run_git_checked(
            "init_src",
            &["init", "--quiet", "--template=", "-b", "main"],
            Some(repo),
            env_dir,
        )
        .unwrap();
        run_git_checked(
            "cfg_email",
            &["config", "user.email", "test@example.com"],
            Some(repo),
            env_dir,
        )
        .unwrap();
        run_git_checked(
            "cfg_name",
            &["config", "user.name", "Test User"],
            Some(repo),
            env_dir,
        )
        .unwrap();
    }

    fn write_repo_file(repo: &Path, rel: &str, content: &str) {
        let file_path = repo.join(rel);
        if let Some(parent) = file_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(file_path, content).unwrap();
    }

    fn bundle_head(dir: &Path, repo: &Path, env_dir: &Path) -> (String, Vec<u8>) {
        let sha = run_git_checked("rev_parse", &["rev-parse", "HEAD"], Some(repo), env_dir)
            .unwrap()
            .trim()
            .to_string();
        let bundle_path = dir.join("fixture.bundle");
        let bundle_str = bundle_path.to_str().unwrap();
        run_git_checked(
            "bundle_create",
            &["bundle", "create", bundle_str, "main"],
            Some(repo),
            env_dir,
        )
        .unwrap();
        let bytes = fs::read(&bundle_path).unwrap();
        (sha, bytes)
    }

    fn create_temp_git_bundle(files: &[(&str, &str)]) -> (TempDir, String, Vec<u8>) {
        let dir = TempDir::new("af-bundle-src");
        let repo = dir.path.join("repo");
        let env_dir = dir.path.join("env");
        fs::create_dir_all(&env_dir).unwrap();
        init_src_repo(&repo, &env_dir);
        for (rel, content) in files {
            write_repo_file(&repo, rel, content);
        }
        run_git_checked("add_all", &["add", "-A"], Some(&repo), &env_dir).unwrap();
        run_git_checked(
            "commit",
            &["commit", "--quiet", "-m", "fixture"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();
        let (sha, bytes) = bundle_head(&dir.path, &repo, &env_dir);
        (dir, sha, bytes)
    }

    fn create_merge_bundle_with_disallowed_history() -> (TempDir, String, Vec<u8>) {
        let dir = TempDir::new("af-bundle-merge");
        let repo = dir.path.join("repo");
        let env_dir = dir.path.join("env");
        fs::create_dir_all(&env_dir).unwrap();
        init_src_repo(&repo, &env_dir);
        write_repo_file(&repo, "server-rs/base.txt", "base");
        run_git_checked("add_base", &["add", "-A"], Some(&repo), &env_dir).unwrap();
        run_git_checked(
            "commit_base",
            &["commit", "--quiet", "-m", "base"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();

        run_git_checked(
            "branch_topic",
            &["checkout", "--quiet", "-b", "topic"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();
        write_repo_file(&repo, "app/forbidden.txt", "bad");
        run_git_checked("add_bad", &["add", "-A"], Some(&repo), &env_dir).unwrap();
        run_git_checked(
            "commit_bad",
            &["commit", "--quiet", "-m", "add bad"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();
        fs::remove_file(repo.join("app/forbidden.txt")).unwrap();
        run_git_checked("rm_bad", &["add", "-A"], Some(&repo), &env_dir).unwrap();
        run_git_checked(
            "commit_rm_bad",
            &["commit", "--quiet", "-m", "remove bad"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();

        run_git_checked(
            "checkout_main",
            &["checkout", "--quiet", "main"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();
        write_repo_file(&repo, "server-rs/main.txt", "main");
        run_git_checked("add_main", &["add", "-A"], Some(&repo), &env_dir).unwrap();
        run_git_checked(
            "commit_main",
            &["commit", "--quiet", "-m", "main"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();
        run_git_checked(
            "merge_topic",
            &["merge", "--no-ff", "--quiet", "topic", "-m", "merge topic"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();

        let (sha, bytes) = bundle_head(&dir.path, &repo, &env_dir);
        (dir, sha, bytes)
    }

    #[cfg(unix)]
    fn create_symlink_git_bundle() -> (TempDir, String, Vec<u8>) {
        let dir = TempDir::new("af-bundle-symlink");
        let repo = dir.path.join("repo");
        let env_dir = dir.path.join("env");
        fs::create_dir_all(&env_dir).unwrap();
        init_src_repo(&repo, &env_dir);
        write_repo_file(&repo, "server-rs/target.txt", "ok");
        std::os::unix::fs::symlink("/etc/passwd", repo.join("server-rs/escape-link")).unwrap();
        run_git_checked("add_sym", &["add", "-A"], Some(&repo), &env_dir).unwrap();
        run_git_checked(
            "commit_sym",
            &["commit", "--quiet", "-m", "symlink"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();
        let (sha, bytes) = bundle_head(&dir.path, &repo, &env_dir);
        (dir, sha, bytes)
    }

    #[cfg(unix)]
    fn create_deleted_ancestor_symlink_bundle() -> (TempDir, String, Vec<u8>) {
        let dir = TempDir::new("af-bundle-anc-sym");
        let repo = dir.path.join("repo");
        let env_dir = dir.path.join("env");
        fs::create_dir_all(&env_dir).unwrap();
        init_src_repo(&repo, &env_dir);
        write_repo_file(&repo, "server-rs/target.txt", "ok");
        std::os::unix::fs::symlink("/etc/passwd", repo.join("server-rs/old-link")).unwrap();
        run_git_checked("add_sym", &["add", "-A"], Some(&repo), &env_dir).unwrap();
        run_git_checked(
            "commit_sym",
            &["commit", "--quiet", "-m", "add symlink"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();
        fs::remove_file(repo.join("server-rs/old-link")).unwrap();
        run_git_checked("rm_sym", &["add", "-A"], Some(&repo), &env_dir).unwrap();
        run_git_checked(
            "commit_rm_sym",
            &["commit", "--quiet", "-m", "remove symlink"],
            Some(&repo),
            &env_dir,
        )
        .unwrap();
        let (sha, bytes) = bundle_head(&dir.path, &repo, &env_dir);
        (dir, sha, bytes)
    }

    fn make_verified_lease_and_bundle(
        commit_sha: &str,
        bundle_bytes: &[u8],
        allowed_prefixes: Vec<String>,
        changed_paths: Vec<String>,
        executor: FixedMacExecutor,
        role: WorkerNodeRole,
    ) -> (VerifiedHybridLease, VerifiedGitBundle) {
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        let target_node_id = match role {
            WorkerNodeRole::MacQaNode => "mac-qa-1",
            WorkerNodeRole::MacWorker => "mac-worker-1",
            WorkerNodeRole::MacSurface => "mac-surface-1",
            WorkerNodeRole::CloudSandbox => "cloud-sandbox-1",
        };
        let roots = HybridTrustRoots {
            expected_node_id: target_node_id.to_string(),
            expected_node_role: role,
            expected_project_id: "proj-1".to_string(),
            current_estop_epoch: 1,
            owner_device: PinnedOwnerDeviceKey {
                owner_device_id: "owner-1".to_string(),
                owner_key_epoch: 1,
                public_key: owner_kp.public_key(),
            },
            coordinator_host: PinnedCoordinatorHostKey {
                coordinator_host_id: "coord-seoul".to_string(),
                host_key_epoch: 1,
                public_key: pm_kp.public_key(),
            },
        };
        let mut plan = OwnerApprovedPlan {
            plan_id: "plan-1".to_string(),
            project_id: "proj-1".to_string(),
            plan_sha: sha_hex('a'),
            estop_epoch: 1,
            allowed_executors: vec![executor],
            allowed_commit_sha: commit_sha.to_string(),
            owner_device_id: "owner-1".to_string(),
            owner_key_epoch: 1,
            issued_at_ms: 1_000,
            expires_at_ms: 60_000,
            signature: RedactedBytes(Vec::new()),
        };
        sign_plan(&mut plan, &owner_kp);

        let bundle_sha = af_redact::sha256_hex(bundle_bytes);
        let mut lease = WorkerTaskLease {
            lease_id: "lease-1".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            coordinator_key_epoch: 1,
            target_node_id: target_node_id.to_string(),
            request_id: "req-lease-1".to_string(),
            platform: "ios".to_string(),
            attempt: 1,
            plan_id: "plan-1".to_string(),
            plan_sha: sha_hex('a'),
            slice_id: "slice-1".to_string(),
            executor,
            commit_sha: commit_sha.to_string(),
            bundle_sha256: bundle_sha.clone(),
            bundle_max_bytes: bundle_bytes.len() as u64,
            issued_at_ms: 2_000,
            expires_at_ms: 30_000,
            pm_host_signature: RedactedBytes(Vec::new()),
        };
        let ltx = worker_task_lease_signing_transcript(&lease).unwrap();
        lease.pm_host_signature = RedactedBytes(pm_kp.sign(&ltx).unwrap().to_vec());

        let verified_lease = verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap();

        let mut manifest = SignedGitBundleManifest {
            bundle_sha256: bundle_sha,
            size_bytes: bundle_bytes.len() as u64,
            commit_sha: commit_sha.to_string(),
            allowed_path_prefixes: allowed_prefixes,
            lease_id: "lease-1".to_string(),
            plan_sha: sha_hex('a'),
            signature: RedactedBytes(Vec::new()),
        };
        let mtx = git_bundle_manifest_signing_transcript(&manifest).unwrap();
        manifest.signature = RedactedBytes(pm_kp.sign(&mtx).unwrap().to_vec());

        let observed = ObservedGitBundle {
            commit_sha,
            changed_paths: &changed_paths,
        };
        let verified_bundle = verify_signed_git_bundle_manifest(
            &manifest,
            &verified_lease,
            &pm_kp.public_key(),
            bundle_bytes,
            &observed,
        )
        .unwrap();

        (verified_lease, verified_bundle)
    }

    fn base_req(sha: &str) -> PlanSliceRequirement {
        PlanSliceRequirement {
            slice_id: "slice-gpui".to_string(),
            required_tags: vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            required_executor: Some(FixedMacExecutor::MacosGpuiBuild),
            required_role: Some(WorkerNodeRole::MacWorker),
            required_permission_scope: "build:isolated".to_string(),
            repo_id: "repo-1".to_string(),
            commit_sha: sha.to_string(),
            sandbox_level: SandboxLevel::Strict,
            required_model: Some("model-a".to_string()),
        }
    }

    #[test]
    fn scheduler_selects_matching_node_and_refuses_silent_substitution() {
        let mut sched = HybridCapabilityScheduler::new();
        let sha = commit_hex('b');
        pin_and_register(
            &mut sched,
            "mac-worker-1",
            WorkerNodeRole::MacWorker,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![
                FixedMacExecutor::MacosGpuiBuild,
                FixedMacExecutor::MacosGpuiTest,
            ],
            &sha,
        );
        pin_and_register(
            &mut sched,
            "cloud-sb-1",
            WorkerNodeRole::CloudSandbox,
            vec![WorkerCapabilityTag::Linux, WorkerCapabilityTag::Rust],
            Vec::new(),
            &sha,
        );

        let mac_req = base_req(&sha);
        let assigned = sched.select_node(&mac_req, 5_000).unwrap();
        assert_eq!(assigned.node_id, "mac-worker-1");
        assert_eq!(assigned.executor, Some(FixedMacExecutor::MacosGpuiBuild));

        let mut wrong_repo = mac_req.clone();
        wrong_repo.repo_id = "repo-other".to_string();
        assert!(matches!(
            sched.select_node(&wrong_repo, 5_000),
            Err(SchedulerError::NoEligibleNode { .. })
        ));

        let mut wrong_commit = mac_req.clone();
        wrong_commit.commit_sha = commit_hex('c');
        assert!(matches!(
            sched.select_node(&wrong_commit, 5_000),
            Err(SchedulerError::NoEligibleNode { .. })
        ));

        let mut wrong_sandbox = mac_req.clone();
        wrong_sandbox.sandbox_level = SandboxLevel::Standard;
        assert!(matches!(
            sched.select_node(&wrong_sandbox, 5_000),
            Err(SchedulerError::NoEligibleNode { .. })
        ));

        let mut wrong_exec = mac_req.clone();
        wrong_exec.required_executor = Some(FixedMacExecutor::IosSimulatorQa);
        assert_eq!(
            sched.select_node(&wrong_exec, 5_000),
            Err(SchedulerError::ExecutorNotAllowed {
                executor: FixedMacExecutor::IosSimulatorQa,
                role: WorkerNodeRole::MacWorker,
            })
        );

        let mut wrong_model = mac_req.clone();
        wrong_model.required_model = Some("model-other".to_string());
        assert!(matches!(
            sched.select_node(&wrong_model, 5_000),
            Err(SchedulerError::NoEligibleNode { .. })
        ));

        let mut wrong_scope = mac_req.clone();
        wrong_scope.required_permission_scope = "admin:all".to_string();
        assert!(matches!(
            sched.select_node(&wrong_scope, 5_000),
            Err(SchedulerError::NoEligibleNode { .. })
        ));

        sched
            .set_power_state("mac-worker-1", PowerState::Sleeping)
            .unwrap();
        assert_eq!(
            sched.select_node(&mac_req, 5_000),
            Err(SchedulerError::NodeSleeping {
                node_id: "mac-worker-1".to_string(),
                slice_id: "slice-gpui".to_string(),
            })
        );

        sched
            .set_power_state("mac-worker-1", PowerState::Revoked)
            .unwrap();
        assert_eq!(
            sched.select_node(&mac_req, 5_000),
            Err(SchedulerError::NodeRevoked {
                node_id: "mac-worker-1".to_string(),
            })
        );
        assert_eq!(
            sched.set_power_state("mac-worker-1", PowerState::Awake),
            Err(SchedulerError::NodeRevoked {
                node_id: "mac-worker-1".to_string(),
            })
        );
    }

    #[test]
    fn scheduler_enforces_pinned_keys_epoch_monotonicity_and_owner_plan_signature() {
        let mut sched = HybridCapabilityScheduler::new();
        let sha = commit_hex('d');
        let kp_v1 = IdentityKeypair::generate().unwrap();
        let kp_attacker = IdentityKeypair::generate().unwrap();

        let unpinned_reg = make_registration_with_key(
            "mac-worker-1",
            WorkerNodeRole::MacWorker,
            &kp_v1,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
            (1, 2_000, 60_000),
        );
        assert_eq!(
            sched.register_node(unpinned_reg, 5_000),
            Err(SchedulerError::NodeKeyNotPinned {
                node_id: "mac-worker-1".to_string(),
            })
        );

        sched
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-1".to_string(),
                host_key_epoch: 2,
                public_key: kp_v1.public_key(),
            })
            .unwrap();

        let bad_key_reg = make_registration_with_key(
            "mac-worker-1",
            WorkerNodeRole::MacWorker,
            &kp_attacker,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
            (2, 2_000, 60_000),
        );
        assert_eq!(
            sched.register_node(bad_key_reg, 5_000),
            Err(SchedulerError::NodeKeyMismatch {
                node_id: "mac-worker-1".to_string(),
            })
        );

        let downgrade_reg = make_registration_with_key(
            "mac-worker-1",
            WorkerNodeRole::MacWorker,
            &kp_v1,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
            (1, 2_000, 60_000),
        );
        assert_eq!(
            sched.register_node(downgrade_reg, 5_000),
            Err(SchedulerError::NodeEpochDowngrade {
                node_id: "mac-worker-1".to_string(),
                previous_epoch: 2,
                received_epoch: 1,
            })
        );

        let valid_reg = make_registration_with_key(
            "mac-worker-1",
            WorkerNodeRole::MacWorker,
            &kp_v1,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
            (2, 10_000, 60_000),
        );
        sched.register_node(valid_reg, 10_000).unwrap();

        let req = base_req(&sha);
        assert!(matches!(
            sched.select_node(&req, 9_999),
            Err(SchedulerError::NoEligibleNode {
                offline_candidates: 0,
                ..
            })
        ));
        assert!(sched.select_node(&req, 10_000).is_ok());

        let kp_v2 = IdentityKeypair::generate().unwrap();
        sched
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-1".to_string(),
                host_key_epoch: 3,
                public_key: kp_v2.public_key(),
            })
            .unwrap();
        assert!(matches!(
            sched.select_node(&req, 10_000),
            Err(SchedulerError::NoEligibleNode {
                offline_candidates: 0,
                ..
            })
        ));
        let stale_key_after_rotate = make_registration_with_key(
            "mac-worker-1",
            WorkerNodeRole::MacWorker,
            &kp_v1,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
            (3, 10_000, 60_000),
        );
        assert_eq!(
            sched.register_node(stale_key_after_rotate, 10_000),
            Err(SchedulerError::NodeKeyMismatch {
                node_id: "mac-worker-1".to_string(),
            })
        );
        let stale_epoch_after_rotate = make_registration_with_key(
            "mac-worker-1",
            WorkerNodeRole::MacWorker,
            &kp_v2,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
            (2, 10_000, 60_000),
        );
        assert_eq!(
            sched.register_node(stale_epoch_after_rotate, 10_000),
            Err(SchedulerError::NodeEpochDowngrade {
                node_id: "mac-worker-1".to_string(),
                previous_epoch: 3,
                received_epoch: 2,
            })
        );
        let rotated_reg = make_registration_with_key(
            "mac-worker-1",
            WorkerNodeRole::MacWorker,
            &kp_v2,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
            (3, 10_000, 60_000),
        );
        sched.register_node(rotated_reg, 10_000).unwrap();
        assert!(sched.select_node(&req, 10_000).is_ok());

        sched
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-1".to_string(),
                host_key_epoch: 4,
                public_key: kp_v2.public_key(),
            })
            .unwrap();
        assert!(matches!(
            sched.select_node(&req, 10_000),
            Err(SchedulerError::NoEligibleNode {
                offline_candidates: 0,
                ..
            })
        ));
        let same_key_old_epoch = make_registration_with_key(
            "mac-worker-1",
            WorkerNodeRole::MacWorker,
            &kp_v2,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
            (3, 10_000, 60_000),
        );
        assert_eq!(
            sched.register_node(same_key_old_epoch, 10_000),
            Err(SchedulerError::NodeEpochDowngrade {
                node_id: "mac-worker-1".to_string(),
                previous_epoch: 4,
                received_epoch: 3,
            })
        );
        let same_key_bumped_reg = make_registration_with_key(
            "mac-worker-1",
            WorkerNodeRole::MacWorker,
            &kp_v2,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
            (4, 10_000, 60_000),
        );
        sched.register_node(same_key_bumped_reg, 10_000).unwrap();
        assert!(sched.select_node(&req, 10_000).is_ok());

        let owner_kp = IdentityKeypair::generate().unwrap();
        let owner_pin = PinnedOwnerDeviceKey {
            owner_device_id: "owner-1".to_string(),
            owner_key_epoch: 1,
            public_key: owner_kp.public_key(),
        };
        let mut plan = OwnerApprovedPlan {
            plan_id: "plan-1".to_string(),
            project_id: "proj-1".to_string(),
            plan_sha: sha_hex('a'),
            estop_epoch: 2,
            allowed_executors: vec![FixedMacExecutor::MacosGpuiBuild],
            allowed_commit_sha: sha.clone(),
            owner_device_id: "owner-1".to_string(),
            owner_key_epoch: 1,
            issued_at_ms: 1_000,
            expires_at_ms: 60_000,
            signature: RedactedBytes(Vec::new()),
        };
        sign_plan(&mut plan, &kp_attacker);
        assert_eq!(
            sched.select_for_approved_plan(&plan, &owner_pin, 2, "proj-1", &req, 10_000),
            Err(SchedulerError::Auth(HybridAuthError::PlanSignatureInvalid))
        );

        sign_plan(&mut plan, &owner_kp);
        assert_eq!(
            sched.select_for_approved_plan(&plan, &owner_pin, 3, "proj-1", &req, 10_000),
            Err(SchedulerError::Auth(HybridAuthError::EstopEpochRevoked {
                plan_epoch: 2,
                current_epoch: 3,
            }))
        );
        assert!(
            sched
                .select_for_approved_plan(&plan, &owner_pin, 2, "proj-1", &req, 10_000)
                .is_ok()
        );
    }

    #[test]
    fn scheduler_rejects_underspecified_requests_and_prioritizes_offline_candidates() {
        let mut sched = HybridCapabilityScheduler::new();
        let sha = commit_hex('e');
        pin_and_register(
            &mut sched,
            "mac-surface-1",
            WorkerNodeRole::MacSurface,
            vec![WorkerCapabilityTag::Macos],
            Vec::new(),
            &sha,
        );
        pin_and_register(
            &mut sched,
            "mac-worker-offline",
            WorkerNodeRole::MacWorker,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
        );
        sched.set_online("mac-worker-offline", false).unwrap();

        let kp_rev = IdentityKeypair::generate().unwrap();
        sched
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-revoked".to_string(),
                host_key_epoch: 1,
                public_key: kp_rev.public_key(),
            })
            .unwrap();
        let mut rev_reg = make_registration_with_key(
            "mac-worker-revoked",
            WorkerNodeRole::MacWorker,
            &kp_rev,
            vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            vec![FixedMacExecutor::MacosGpuiBuild],
            &sha,
            (1, 1_000, 60_000),
        );
        rev_reg.power_state = PowerState::Revoked;
        rev_reg.online = true;
        sched.register_node(rev_reg, 5_000).unwrap();
        assert!(!sched.nodes.get("mac-worker-revoked").unwrap().online);

        let mut blank_slice = base_req(&sha);
        blank_slice.slice_id = "  ".to_string();
        assert!(matches!(
            sched.select_node(&blank_slice, 5_000),
            Err(SchedulerError::InvalidSliceId(_))
        ));

        let mut empty_model = base_req(&sha);
        empty_model.required_model = Some(String::new());
        assert_eq!(
            sched.select_node(&empty_model, 5_000),
            Err(SchedulerError::InvalidRequiredModel)
        );

        let mut empty_scope = base_req(&sha);
        empty_scope.required_permission_scope = String::new();
        assert!(matches!(
            sched.select_node(&empty_scope, 5_000),
            Err(SchedulerError::InvalidPermissionScope(_))
        ));

        let underspecified = PlanSliceRequirement {
            slice_id: "slice-open".to_string(),
            required_tags: Vec::new(),
            required_executor: None,
            required_role: None,
            required_permission_scope: "build:isolated".to_string(),
            repo_id: "repo-1".to_string(),
            commit_sha: sha.clone(),
            sandbox_level: SandboxLevel::Strict,
            required_model: None,
        };
        assert_eq!(
            sched.select_node(&underspecified, 5_000),
            Err(SchedulerError::UnderspecifiedSliceRequirement)
        );

        let tag_only = PlanSliceRequirement {
            slice_id: "slice-tag-only".to_string(),
            required_tags: vec![WorkerCapabilityTag::Macos],
            required_executor: None,
            required_role: None,
            required_permission_scope: "qa:read".to_string(),
            repo_id: "repo-1".to_string(),
            commit_sha: sha.clone(),
            sandbox_level: SandboxLevel::Strict,
            required_model: None,
        };
        assert_eq!(
            sched.select_node(&tag_only, 5_000),
            Err(SchedulerError::NoEligibleNode {
                slice_id: "slice-tag-only".to_string(),
                offline_candidates: 0,
            })
        );

        let mut offline_beats_role = base_req(&sha);
        offline_beats_role.required_tags = vec![WorkerCapabilityTag::Macos];
        offline_beats_role.required_role = None;
        assert_eq!(
            sched.select_node(&offline_beats_role, 5_000),
            Err(SchedulerError::NoEligibleNode {
                slice_id: "slice-gpui".to_string(),
                offline_candidates: 1,
            })
        );
    }

    #[test]
    fn sleep_admission_guard_blocks_new_leases_and_rejects_unknown_and_unregistered() {
        let guard = MacSleepAdmissionGuard::new();
        assert_eq!(guard.power_state(), PowerState::Awake);
        assert_eq!(guard.current_connection_generation(), 1);

        let never = test_binding("never-registered");
        assert_eq!(
            guard.ensure_admissible(&never),
            Err(AdmissionError::LeaseNotFound(
                "never-registered".to_string()
            ))
        );

        let run_binding = test_binding("lease-run");
        guard.admit_lease(&run_binding).unwrap();
        guard.mark_running(&run_binding).unwrap();
        assert!(guard.ensure_admissible(&run_binding).is_ok());
        assert_eq!(
            guard.admit_lease(&run_binding),
            Err(AdmissionError::DuplicateLease("lease-run".to_string()))
        );

        let mut wrong_host = run_binding.clone();
        wrong_host.coordinator_host_id = "other-host".to_string();
        assert_eq!(
            guard.ensure_admissible(&wrong_host),
            Err(AdmissionError::LeaseBindingMismatch {
                lease_id: "lease-run".to_string(),
                field: "coordinator_host_id",
            })
        );
        let mut wrong_device = run_binding.clone();
        wrong_device.target_device_id = "other-device".to_string();
        assert_eq!(
            guard.mark_running(&wrong_device),
            Err(AdmissionError::LeaseBindingMismatch {
                lease_id: "lease-run".to_string(),
                field: "target_device_id",
            })
        );
        let mut wrong_epoch = run_binding.clone();
        wrong_epoch.lease_epoch = 2;
        assert_eq!(
            guard.complete_lease(&wrong_epoch, 5_000),
            Err(AdmissionError::LeaseBindingMismatch {
                lease_id: "lease-run".to_string(),
                field: "lease_epoch",
            })
        );
        let mut wrong_gen = run_binding.clone();
        wrong_gen.connection_generation = 2;
        assert_eq!(
            guard.ensure_admissible(&wrong_gen),
            Err(AdmissionError::StaleConnectionGeneration {
                lease_id: "lease-run".to_string(),
                expected: 1,
                actual: 2,
            })
        );

        guard.on_sleep();
        assert_eq!(guard.power_state(), PowerState::Sleeping);
        let new_binding = test_binding("lease-new");
        assert_eq!(
            guard.admit_lease(&new_binding),
            Err(AdmissionError::HostSleeping)
        );
        assert_eq!(
            guard.lease_state("lease-run"),
            Some(ActiveLeaseState::Running)
        );

        assert_eq!(
            guard.expire_lease("lease-run"),
            Ok(LeaseExpiryOutcome::UnknownNoAutoRequeue)
        );
        assert_eq!(
            guard.lease_state("lease-run"),
            Some(ActiveLeaseState::Unknown)
        );

        guard.on_wake().unwrap();
        assert_eq!(guard.power_state(), PowerState::Awake);
        assert_eq!(
            guard.ensure_admissible(&run_binding),
            Err(AdmissionError::LeaseInvalidated("lease-run".to_string()))
        );
        assert_eq!(
            guard.complete_lease(&run_binding, 5_000),
            Err(AdmissionError::LeaseInvalidated("lease-run".to_string()))
        );
        assert_eq!(
            guard.lease_state("lease-run"),
            Some(ActiveLeaseState::Unknown)
        );
        assert_eq!(
            guard.admit_lease(&run_binding),
            Err(AdmissionError::LeaseInvalidated("lease-run".to_string()))
        );

        let pre_binding = test_binding("lease-pre");
        guard.admit_lease(&pre_binding).unwrap();
        assert_eq!(
            guard.complete_lease(&pre_binding, 5_000),
            Err(AdmissionError::InvalidTransition {
                lease_id: "lease-pre".to_string(),
            })
        );
        assert_eq!(
            guard.expire_lease("lease-pre"),
            Ok(LeaseExpiryOutcome::RequeuedPreStart)
        );
        assert_eq!(guard.lease_state("lease-pre"), None);
        assert_eq!(
            guard.ensure_admissible(&pre_binding),
            Err(AdmissionError::LeaseInvalidated("lease-pre".to_string()))
        );
        assert_eq!(
            guard.admit_lease(&pre_binding),
            Err(AdmissionError::LeaseInvalidated("lease-pre".to_string()))
        );

        let done_binding = test_binding("lease-done");
        guard.admit_lease(&done_binding).unwrap();
        guard.mark_running(&done_binding).unwrap();
        guard.complete_lease(&done_binding, 5_000).unwrap();
        assert_eq!(guard.lease_state("lease-done"), None);
        assert_eq!(
            guard.complete_lease(&done_binding, 5_000),
            Err(AdmissionError::LeaseInvalidated("lease-done".to_string()))
        );
        assert_eq!(
            guard.admit_lease(&done_binding),
            Err(AdmissionError::LeaseInvalidated("lease-done".to_string()))
        );

        let active_binding = test_binding("lease-active");
        guard.admit_lease(&active_binding).unwrap();
        let invalidated = guard.revoke();
        assert!(invalidated.contains(&"lease-active".to_string()));
        assert_eq!(guard.power_state(), PowerState::Revoked);
        assert_eq!(guard.on_wake(), Err(AdmissionError::NodeRevoked));
        assert_eq!(
            guard.admit_lease(&test_binding("lease-after-revoke")),
            Err(AdmissionError::NodeRevoked)
        );
        assert_eq!(
            guard.expire_lease("lease-active"),
            Ok(LeaseExpiryOutcome::RevokedInvalidated)
        );
    }

    #[test]
    fn fixed_executor_specs_cover_all_six_with_accurate_workdirs() {
        for exec in FixedMacExecutor::ALL {
            let spec = fixed_executor_command_spec(*exec);
            assert_eq!(spec.executor, *exec);
            assert!(!spec.relative_workdir.is_empty());
            assert!(!spec.program.is_empty());
            assert!(!matches!(spec.program, "sh" | "bash" | "zsh" | "/bin/sh"));
            assert!(!spec.args.contains(&"-c"));
        }
        let gpui = fixed_executor_command_spec(FixedMacExecutor::MacosGpuiBuild);
        assert_eq!(gpui.relative_workdir, "experiments/desk-gpui");
        let ios_build = fixed_executor_command_spec(FixedMacExecutor::IosSimulatorBuild);
        assert_eq!(ios_build.relative_workdir, "mobile/ios");
        assert!(
            ios_build
                .args
                .windows(2)
                .any(|w| w == ["-project", "AgentFlow.xcodeproj"])
        );
        let ios_qa = fixed_executor_command_spec(FixedMacExecutor::IosSimulatorQa);
        assert_eq!(ios_qa.relative_workdir, "mobile/ios");
        assert!(
            ios_qa
                .args
                .windows(2)
                .any(|w| w == ["-project", "AgentFlow.xcodeproj"])
        );
        let android_build = fixed_executor_command_spec(FixedMacExecutor::AndroidEmulatorBuild);
        assert_eq!(android_build.relative_workdir, "mobile/android");
        assert_eq!(android_build.program, "./gradlew");
        let android_qa = fixed_executor_command_spec(FixedMacExecutor::AndroidEmulatorQa);
        assert_eq!(android_qa.relative_workdir, "mobile/android");
        assert_eq!(android_qa.program, "./gradlew");
    }

    #[test]
    fn isolated_executor_materializes_verified_bundle_and_keeps_af_run_done_false() {
        let (_src, commit_sha, bundle_bytes) = create_temp_git_bundle(&[
            ("server-rs/sample.txt", "hello"),
            ("docs/adr/sample.md", "adr"),
        ]);
        let (lease, bundle) = make_verified_lease_and_bundle(
            &commit_sha,
            &bundle_bytes,
            vec!["server-rs/".to_string(), "docs/adr".to_string()],
            vec![
                "server-rs/sample.txt".to_string(),
                "docs/adr/sample.md".to_string(),
            ],
            FixedMacExecutor::MacosGpuiBuild,
            WorkerNodeRole::MacWorker,
        );
        let binding = test_binding(lease.lease_id());

        let guard = MacSleepAdmissionGuard::new();
        let executor = IsolatedBundleExecutor::new();
        assert_eq!(
            executor.prepare_execution(
                &lease,
                &bundle,
                &binding,
                FixedMacExecutor::MacosGpuiBuild,
                &guard,
                5_000,
            ),
            Err(IsolatedExecutorError::Admission(
                AdmissionError::LeaseNotFound(lease.lease_id().to_string())
            ))
        );

        guard.admit_lease(&binding).unwrap();
        let prepared = executor
            .prepare_execution(
                &lease,
                &bundle,
                &binding,
                FixedMacExecutor::MacosGpuiBuild,
                &guard,
                5_000,
            )
            .unwrap();
        assert!(!prepared.is_af_run_done());
        assert_eq!(prepared.command_spec().program, "cargo");
        assert_eq!(prepared.executor(), FixedMacExecutor::MacosGpuiBuild);

        let checkout_parent = TempDir::new("af-bundle-out");
        let checkout = executor
            .materialize_isolated_checkout(
                &prepared,
                &guard,
                &bundle,
                &bundle_bytes,
                &checkout_parent.path,
                || 5_000,
            )
            .unwrap();
        assert_eq!(checkout.commit_sha(), commit_sha);
        assert_eq!(
            fs::read_to_string(checkout.repo_dir().join("server-rs/sample.txt")).unwrap(),
            "hello"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(checkout.root_dir())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }

        let valid_pass_outcome = HybridExecutionOutcome {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            target_executor: FixedMacExecutor::MacosGpuiBuild,
            target_device_id: binding.target_device_id.clone(),
            lease_id: lease.lease_id().to_string(),
            coordinator_host_id: lease.coordinator_host_id().to_string(),
            checkout_sha: Some(checkout.commit_sha().to_string()),
            changed_paths: checkout.changed_paths().to_vec(),
            mobile_qa_binding: None,
        };
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, valid_pass_outcome.clone())
                .unwrap_err(),
            IsolatedExecutorError::PassReportNotRunning {
                lease_id: lease.lease_id().to_string(),
            }
        );

        guard.mark_running(&binding).unwrap();

        let mut missing_sha = valid_pass_outcome.clone();
        missing_sha.checkout_sha = None;
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, missing_sha)
                .unwrap_err(),
            IsolatedExecutorError::ReportBindingMismatch("checkoutSha")
        );

        let mut wrong_sha = valid_pass_outcome.clone();
        wrong_sha.checkout_sha = Some(commit_hex('f'));
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, wrong_sha)
                .unwrap_err(),
            IsolatedExecutorError::ReportBindingMismatch("checkoutSha")
        );

        let mut wrong_dev = valid_pass_outcome.clone();
        wrong_dev.target_device_id = "other-device".to_string();
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, wrong_dev)
                .unwrap_err(),
            IsolatedExecutorError::ReportBindingMismatch("deviceId")
        );

        let mut wrong_exec = valid_pass_outcome.clone();
        wrong_exec.target_executor = FixedMacExecutor::IosSimulatorQa;
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, wrong_exec)
                .unwrap_err(),
            IsolatedExecutorError::ReportBindingMismatch("executor")
        );

        let root_path = checkout.root_dir().to_path_buf();
        let report = executor
            .build_execution_report(&prepared, &guard, 5_000, valid_pass_outcome.clone())
            .unwrap();
        assert!(!report.is_af_run_done);
        assert!(assert_not_af_run_done(&report).is_ok());

        drop(checkout);
        assert!(!root_path.exists());

        let mut tampered = bundle_bytes.clone();
        tampered[0] ^= 0xff;
        assert_eq!(
            executor
                .materialize_isolated_checkout(
                    &prepared,
                    &guard,
                    &bundle,
                    &tampered,
                    &checkout_parent.path,
                    || 5_000,
                )
                .unwrap_err(),
            IsolatedExecutorError::BundleDigestMismatch
        );

        let (_wider_lease, wider_bundle) = make_verified_lease_and_bundle(
            &commit_sha,
            &bundle_bytes,
            vec![
                "server-rs/".to_string(),
                "docs/adr".to_string(),
                "app/".to_string(),
            ],
            vec!["server-rs/sample.txt".to_string()],
            FixedMacExecutor::MacosGpuiBuild,
            WorkerNodeRole::MacWorker,
        );
        assert_eq!(
            executor
                .materialize_isolated_checkout(
                    &prepared,
                    &guard,
                    &wider_bundle,
                    &bundle_bytes,
                    &checkout_parent.path,
                    || 5_000,
                )
                .unwrap_err(),
            IsolatedExecutorError::BundleLeaseMismatch("allowedPathPrefixes")
        );

        guard.on_sleep();
        assert_eq!(
            guard.expire_lease(lease.lease_id()),
            Ok(LeaseExpiryOutcome::UnknownNoAutoRequeue)
        );
        guard.on_wake().unwrap();
        assert_eq!(
            executor
                .materialize_isolated_checkout(
                    &prepared,
                    &guard,
                    &bundle,
                    &bundle_bytes,
                    &checkout_parent.path,
                    || 5_000,
                )
                .unwrap_err(),
            IsolatedExecutorError::Admission(AdmissionError::LeaseInvalidated(
                lease.lease_id().to_string()
            ))
        );
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, valid_pass_outcome)
                .unwrap_err(),
            IsolatedExecutorError::Admission(AdmissionError::LeaseInvalidated(
                lease.lease_id().to_string()
            ))
        );
    }

    #[test]
    fn isolated_executor_rejects_disallowed_paths_merge_commits_symlinks_and_gitattributes() {
        let executor = IsolatedBundleExecutor::new();

        let (_src, commit_sha, bundle_bytes) = create_temp_git_bundle(&[
            ("server-rs/allowed.txt", "ok"),
            ("app/forbidden.txt", "nope"),
        ]);
        let (lease, bundle) = make_verified_lease_and_bundle(
            &commit_sha,
            &bundle_bytes,
            vec!["server-rs/".to_string()],
            vec!["server-rs/allowed.txt".to_string()],
            FixedMacExecutor::MacosGpuiTest,
            WorkerNodeRole::MacWorker,
        );
        let binding = test_binding(lease.lease_id());
        let guard = MacSleepAdmissionGuard::new();
        guard.admit_lease(&binding).unwrap();
        let prepared = executor
            .prepare_execution(
                &lease,
                &bundle,
                &binding,
                FixedMacExecutor::MacosGpuiTest,
                &guard,
                5_000,
            )
            .unwrap();
        let checkout_parent = TempDir::new("af-bundle-disallowed");
        let err = executor
            .materialize_isolated_checkout(
                &prepared,
                &guard,
                &bundle,
                &bundle_bytes,
                &checkout_parent.path,
                || 5_000,
            )
            .unwrap_err();
        assert_eq!(
            err,
            IsolatedExecutorError::ChangedPathNotAllowed("app/forbidden.txt".to_string())
        );
        assert_eq!(fs::read_dir(&checkout_parent.path).unwrap().count(), 0);

        let (_merge_src, merge_sha, merge_bytes) = create_merge_bundle_with_disallowed_history();
        let (merge_lease, merge_bundle) = make_verified_lease_and_bundle(
            &merge_sha,
            &merge_bytes,
            vec!["server-rs/".to_string()],
            vec!["server-rs/main.txt".to_string()],
            FixedMacExecutor::MacosGpuiTest,
            WorkerNodeRole::MacWorker,
        );
        let merge_binding = test_binding(merge_lease.lease_id());
        let merge_guard = MacSleepAdmissionGuard::new();
        merge_guard.admit_lease(&merge_binding).unwrap();
        let merge_prepared = executor
            .prepare_execution(
                &merge_lease,
                &merge_bundle,
                &merge_binding,
                FixedMacExecutor::MacosGpuiTest,
                &merge_guard,
                5_000,
            )
            .unwrap();
        let merge_parent = TempDir::new("af-bundle-merge-out");
        let merge_err = executor
            .materialize_isolated_checkout(
                &merge_prepared,
                &merge_guard,
                &merge_bundle,
                &merge_bytes,
                &merge_parent.path,
                || 5_000,
            )
            .unwrap_err();
        assert_eq!(
            merge_err,
            IsolatedExecutorError::ChangedPathNotAllowed("app/forbidden.txt".to_string())
        );
        assert_eq!(fs::read_dir(&merge_parent.path).unwrap().count(), 0);

        let (_safe_attr_src, safe_attr_sha, safe_attr_bytes) = create_temp_git_bundle(&[
            ("app/sample.ts", "export const ok = true;\n"),
            (
                "app/.gitattributes",
                "* text=auto eol=lf\n*.ts text eol=lf\n*.png binary\n",
            ),
        ]);
        let (safe_attr_lease, safe_attr_bundle) = make_verified_lease_and_bundle(
            &safe_attr_sha,
            &safe_attr_bytes,
            vec!["app/".to_string()],
            vec![
                "app/sample.ts".to_string(),
                "app/.gitattributes".to_string(),
            ],
            FixedMacExecutor::MacosGpuiTest,
            WorkerNodeRole::MacWorker,
        );
        let safe_attr_binding = test_binding(safe_attr_lease.lease_id());
        let safe_attr_guard = MacSleepAdmissionGuard::new();
        safe_attr_guard.admit_lease(&safe_attr_binding).unwrap();
        let safe_attr_prepared = executor
            .prepare_execution(
                &safe_attr_lease,
                &safe_attr_bundle,
                &safe_attr_binding,
                FixedMacExecutor::MacosGpuiTest,
                &safe_attr_guard,
                5_000,
            )
            .unwrap();
        let safe_attr_parent = TempDir::new("af-bundle-safe-attr-out");
        let safe_checkout = executor
            .materialize_isolated_checkout(
                &safe_attr_prepared,
                &safe_attr_guard,
                &safe_attr_bundle,
                &safe_attr_bytes,
                &safe_attr_parent.path,
                || 5_000,
            )
            .unwrap();
        assert_eq!(safe_checkout.commit_sha(), safe_attr_sha);
        drop(safe_checkout);

        let (_attr_src, attr_sha, attr_bytes) = create_temp_git_bundle(&[
            ("server-rs/allowed.txt", "ok"),
            ("server-rs/.gitattributes", "* filter=evil\n"),
        ]);
        let (attr_lease, attr_bundle) = make_verified_lease_and_bundle(
            &attr_sha,
            &attr_bytes,
            vec!["server-rs/".to_string()],
            vec!["server-rs/allowed.txt".to_string()],
            FixedMacExecutor::MacosGpuiTest,
            WorkerNodeRole::MacWorker,
        );
        let attr_binding = test_binding(attr_lease.lease_id());
        let attr_guard = MacSleepAdmissionGuard::new();
        attr_guard.admit_lease(&attr_binding).unwrap();
        let attr_prepared = executor
            .prepare_execution(
                &attr_lease,
                &attr_bundle,
                &attr_binding,
                FixedMacExecutor::MacosGpuiTest,
                &attr_guard,
                5_000,
            )
            .unwrap();
        let attr_parent = TempDir::new("af-bundle-attr-out");
        let attr_err = executor
            .materialize_isolated_checkout(
                &attr_prepared,
                &attr_guard,
                &attr_bundle,
                &attr_bytes,
                &attr_parent.path,
                || 5_000,
            )
            .unwrap_err();
        assert_eq!(
            attr_err,
            IsolatedExecutorError::UnsafeGitTreeEntry {
                kind: "gitattributes_unsafe",
                path: "server-rs/.gitattributes".to_string(),
            }
        );
        assert_eq!(fs::read_dir(&attr_parent.path).unwrap().count(), 0);

        let (_mod_src, mod_sha, mod_bytes) = create_temp_git_bundle(&[
            ("server-rs/allowed.txt", "ok"),
            ("server-rs/.gitmodules", "[submodule \"x\"]\n"),
        ]);
        let (mod_lease, mod_bundle) = make_verified_lease_and_bundle(
            &mod_sha,
            &mod_bytes,
            vec!["server-rs/".to_string()],
            vec!["server-rs/allowed.txt".to_string()],
            FixedMacExecutor::MacosGpuiTest,
            WorkerNodeRole::MacWorker,
        );
        let mod_binding = test_binding(mod_lease.lease_id());
        let mod_guard = MacSleepAdmissionGuard::new();
        mod_guard.admit_lease(&mod_binding).unwrap();
        let mod_prepared = executor
            .prepare_execution(
                &mod_lease,
                &mod_bundle,
                &mod_binding,
                FixedMacExecutor::MacosGpuiTest,
                &mod_guard,
                5_000,
            )
            .unwrap();
        let mod_parent = TempDir::new("af-bundle-mod-out");
        assert_eq!(
            executor
                .materialize_isolated_checkout(
                    &mod_prepared,
                    &mod_guard,
                    &mod_bundle,
                    &mod_bytes,
                    &mod_parent.path,
                    || 5_000,
                )
                .unwrap_err(),
            IsolatedExecutorError::UnsafeGitTreeEntry {
                kind: "git_config_file",
                path: "server-rs/.gitmodules".to_string(),
            }
        );

        #[cfg(unix)]
        {
            let (_sym_src, sym_sha, sym_bytes) = create_symlink_git_bundle();
            let (sym_lease, sym_bundle) = make_verified_lease_and_bundle(
                &sym_sha,
                &sym_bytes,
                vec!["server-rs/".to_string()],
                vec!["server-rs/target.txt".to_string()],
                FixedMacExecutor::MacosGpuiTest,
                WorkerNodeRole::MacWorker,
            );
            let sym_binding = test_binding(sym_lease.lease_id());
            let sym_guard = MacSleepAdmissionGuard::new();
            sym_guard.admit_lease(&sym_binding).unwrap();
            let sym_prepared = executor
                .prepare_execution(
                    &sym_lease,
                    &sym_bundle,
                    &sym_binding,
                    FixedMacExecutor::MacosGpuiTest,
                    &sym_guard,
                    5_000,
                )
                .unwrap();
            let sym_parent = TempDir::new("af-bundle-sym-out");
            let sym_err = executor
                .materialize_isolated_checkout(
                    &sym_prepared,
                    &sym_guard,
                    &sym_bundle,
                    &sym_bytes,
                    &sym_parent.path,
                    || 5_000,
                )
                .unwrap_err();
            assert_eq!(
                sym_err,
                IsolatedExecutorError::UnsafeGitTreeEntry {
                    kind: "symlink",
                    path: "server-rs/escape-link".to_string(),
                }
            );
            assert_eq!(fs::read_dir(&sym_parent.path).unwrap().count(), 0);

            let (_anc_sym_src, anc_sym_sha, anc_sym_bytes) =
                create_deleted_ancestor_symlink_bundle();
            let (anc_sym_lease, anc_sym_bundle) = make_verified_lease_and_bundle(
                &anc_sym_sha,
                &anc_sym_bytes,
                vec!["server-rs/".to_string()],
                vec!["server-rs/target.txt".to_string()],
                FixedMacExecutor::MacosGpuiTest,
                WorkerNodeRole::MacWorker,
            );
            let anc_sym_binding = test_binding(anc_sym_lease.lease_id());
            let anc_sym_guard = MacSleepAdmissionGuard::new();
            anc_sym_guard.admit_lease(&anc_sym_binding).unwrap();
            let anc_sym_prepared = executor
                .prepare_execution(
                    &anc_sym_lease,
                    &anc_sym_bundle,
                    &anc_sym_binding,
                    FixedMacExecutor::MacosGpuiTest,
                    &anc_sym_guard,
                    5_000,
                )
                .unwrap();
            let anc_sym_parent = TempDir::new("af-bundle-anc-sym-out");
            let anc_sym_err = executor
                .materialize_isolated_checkout(
                    &anc_sym_prepared,
                    &anc_sym_guard,
                    &anc_sym_bundle,
                    &anc_sym_bytes,
                    &anc_sym_parent.path,
                    || 5_000,
                )
                .unwrap_err();
            assert_eq!(
                anc_sym_err,
                IsolatedExecutorError::UnsafeGitTreeEntry {
                    kind: "symlink",
                    path: "server-rs/old-link".to_string(),
                }
            );
            assert_eq!(fs::read_dir(&anc_sym_parent.path).unwrap().count(), 0);
        }

        let oid = commit_hex('1');
        let allowed = vec!["server-rs/".to_string()];
        assert_eq!(
            verify_git_tree_entries(&format!("040000 tree {oid}\tserver-rs/sub\0"), &allowed),
            Err(IsolatedExecutorError::UnsafeGitTreeEntry {
                kind: "non_regular_mode",
                path: "server-rs/sub".to_string(),
            })
        );
        assert_eq!(
            verify_git_tree_entries(&format!("100664 blob {oid}\tserver-rs/f.txt\0"), &allowed),
            Err(IsolatedExecutorError::UnsafeGitTreeEntry {
                kind: "non_regular_mode",
                path: "server-rs/f.txt".to_string(),
            })
        );
        assert!(is_forbidden_git_control_file(".git/config"));
        assert!(is_forbidden_git_control_file("server-rs/.GIT/HEAD"));
        assert!(is_forbidden_git_control_file("server-rs/.gitattributes/x"));
        assert!(is_forbidden_git_control_file("server-rs/.gitmodules"));
        assert!(!is_forbidden_git_control_file("app/.gitattributes"));
    }

    #[test]
    fn isolated_executor_rejects_sleeping_revoked_expired_and_symlink_parent() {
        let (_src, commit_sha, bundle_bytes) =
            create_temp_git_bundle(&[("server-rs/sample.txt", "ok")]);
        let (lease, bundle) = make_verified_lease_and_bundle(
            &commit_sha,
            &bundle_bytes,
            vec!["server-rs/".to_string()],
            vec!["server-rs/sample.txt".to_string()],
            FixedMacExecutor::MacosGpuiBuild,
            WorkerNodeRole::MacWorker,
        );
        let binding = test_binding(lease.lease_id());

        let guard = MacSleepAdmissionGuard::new();
        let executor = IsolatedBundleExecutor::new();
        guard.on_sleep();
        assert_eq!(
            executor.prepare_execution(
                &lease,
                &bundle,
                &binding,
                FixedMacExecutor::MacosGpuiBuild,
                &guard,
                5_000,
            ),
            Err(IsolatedExecutorError::Admission(
                AdmissionError::HostSleeping
            ))
        );
        guard.revoke();
        assert_eq!(
            executor.prepare_execution(
                &lease,
                &bundle,
                &binding,
                FixedMacExecutor::MacosGpuiBuild,
                &guard,
                5_000,
            ),
            Err(IsolatedExecutorError::Admission(
                AdmissionError::NodeRevoked
            ))
        );

        let active_guard = MacSleepAdmissionGuard::new();
        active_guard.admit_lease(&binding).unwrap();
        let prepared = executor
            .prepare_execution(
                &lease,
                &bundle,
                &binding,
                FixedMacExecutor::MacosGpuiBuild,
                &active_guard,
                5_000,
            )
            .unwrap();
        let real_dir = TempDir::new("af-real-parent");
        assert_eq!(
            executor
                .materialize_isolated_checkout(
                    &prepared,
                    &active_guard,
                    &bundle,
                    &bundle_bytes,
                    &real_dir.path,
                    || 30_000,
                )
                .unwrap_err(),
            IsolatedExecutorError::LeaseExpired {
                now_ms: 30_000,
                expires_at_ms: 30_000,
            }
        );

        let clock_calls = std::cell::Cell::new(0_u64);
        assert_eq!(
            executor
                .materialize_isolated_checkout(
                    &prepared,
                    &active_guard,
                    &bundle,
                    &bundle_bytes,
                    &real_dir.path,
                    || {
                        let calls = clock_calls.get();
                        clock_calls.set(calls + 1);
                        if calls == 0 { 5_000 } else { 30_000 }
                    },
                )
                .unwrap_err(),
            IsolatedExecutorError::LeaseExpired {
                now_ms: 30_000,
                expires_at_ms: 30_000,
            }
        );
        assert_eq!(clock_calls.get(), 2);
        assert_eq!(fs::read_dir(&real_dir.path).unwrap().count(), 0);

        #[cfg(unix)]
        {
            let nested_real = real_dir.path.join("nested");
            fs::create_dir(&nested_real).unwrap();
            let link_parent = TempDir::new("af-link-holder");
            let link_path = link_parent.path.join("symlink-parent");
            std::os::unix::fs::symlink(&real_dir.path, &link_path).unwrap();
            assert_eq!(
                executor
                    .materialize_isolated_checkout(
                        &prepared,
                        &active_guard,
                        &bundle,
                        &bundle_bytes,
                        &link_path,
                        || 5_000,
                    )
                    .unwrap_err(),
                IsolatedExecutorError::InvalidCheckoutParent
            );
            assert_eq!(
                executor
                    .materialize_isolated_checkout(
                        &prepared,
                        &active_guard,
                        &bundle,
                        &bundle_bytes,
                        &link_path.join("nested"),
                        || 5_000,
                    )
                    .unwrap_err(),
                IsolatedExecutorError::InvalidCheckoutParent
            );
        }
    }

    #[test]
    fn bundle_ref_validator_rejects_unsafe_refs() {
        assert!(is_safe_bundle_ref("HEAD"));
        assert!(is_safe_bundle_ref("refs/heads/main"));
        assert!(is_safe_bundle_ref("refs/remotes/origin/feature-1"));
        assert!(!is_safe_bundle_ref("-evil"));
        assert!(!is_safe_bundle_ref("refs/heads/a:b"));
        assert!(!is_safe_bundle_ref("refs/heads/a..b"));
        assert!(!is_safe_bundle_ref("refs/heads/a\nb"));
        assert!(!is_safe_bundle_ref("refs/heads/a b"));
        assert!(!is_safe_bundle_ref("refs/heads/.hidden"));
        assert!(!is_safe_bundle_ref("refs/heads/main.lock"));
        assert!(!is_safe_bundle_ref("refs/heads/a.lock/b"));
        assert!(!is_safe_bundle_ref("refs/heads/a/.b"));
    }

    #[test]
    fn admission_guard_enforces_single_active_lease_per_device_and_live_authority() {
        let guard = MacSleepAdmissionGuard::new();
        let lease_a = test_binding("lease-dev-a");
        guard
            .admit_lease_with_authority(&lease_a, "mac-node-a", "sess-a")
            .unwrap();
        assert_eq!(
            guard.live_lease_authority("lease-dev-a"),
            Err(AdmissionError::LeaseInvalidated("lease-dev-a".to_string()))
        );

        let lease_b = LeaseIdentityBinding {
            lease_id: "lease-dev-b".to_string(),
            coordinator_host_id: "coord-other".to_string(),
            target_device_id: lease_a.target_device_id.clone(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        assert_eq!(
            guard.admit_lease(&lease_b),
            Err(AdmissionError::DeviceAlreadyLeased {
                target_device_id: lease_a.target_device_id.clone(),
                existing_lease_id: "lease-dev-a".to_string(),
                requested_lease_id: "lease-dev-b".to_string(),
            })
        );

        guard.mark_running(&lease_a).unwrap();
        let auth = guard.live_lease_authority("lease-dev-a").unwrap();
        assert_eq!(auth.node_id, "mac-node-a");
        assert_eq!(auth.auth_session_id, "sess-a");
        assert_eq!(auth.state, ActiveLeaseState::Running);
        assert_eq!(
            guard.admit_lease(&lease_b),
            Err(AdmissionError::DeviceAlreadyLeased {
                target_device_id: lease_a.target_device_id.clone(),
                existing_lease_id: "lease-dev-a".to_string(),
                requested_lease_id: "lease-dev-b".to_string(),
            })
        );

        guard
            .rotate_auth_session("lease-dev-a", "sess-a-rotated")
            .unwrap();
        guard
            .reassign_lease_node("lease-dev-a", "mac-node-b")
            .unwrap();
        let rotated = guard.live_lease_authority("lease-dev-a").unwrap();
        assert_eq!(rotated.auth_session_id, "sess-a-rotated");
        assert_eq!(rotated.node_id, "mac-node-b");

        guard.complete_lease(&lease_a, 5_000).unwrap();
        assert!(guard.admit_lease(&lease_b).is_ok());

        guard.cutover_connection_generation();
        assert_eq!(
            guard.mark_running(&lease_b),
            Err(AdmissionError::StaleConnectionGeneration {
                lease_id: "lease-dev-b".to_string(),
                expected: 2,
                actual: 1,
            })
        );
        assert_eq!(
            guard.live_lease_authority("lease-dev-b"),
            Err(AdmissionError::StaleConnectionGeneration {
                lease_id: "lease-dev-b".to_string(),
                expected: 2,
                actual: 1,
            })
        );

        guard.revoke();
        assert_eq!(
            guard.live_lease_authority("lease-dev-b"),
            Err(AdmissionError::NodeRevoked)
        );
    }

    #[test]
    fn mobile_qa_pass_report_requires_full_five_tuple_attestation() {
        let (_src, commit_sha, bundle_bytes) =
            create_temp_git_bundle(&[("mobile/ios/App.swift", "ok")]);
        let (lease, bundle) = make_verified_lease_and_bundle(
            &commit_sha,
            &bundle_bytes,
            vec!["mobile/ios/".to_string()],
            vec!["mobile/ios/App.swift".to_string()],
            FixedMacExecutor::IosSimulatorQa,
            WorkerNodeRole::MacQaNode,
        );
        let binding = test_binding(lease.lease_id());
        let guard = MacSleepAdmissionGuard::new();
        guard
            .admit_lease_with_authority(&binding, "mac-qa-1", "sess-qa-1")
            .unwrap();
        guard.mark_running(&binding).unwrap();
        let executor = IsolatedBundleExecutor::new();
        let prepared = executor
            .prepare_execution(
                &lease,
                &bundle,
                &binding,
                FixedMacExecutor::IosSimulatorQa,
                &guard,
                5_000,
            )
            .unwrap()
            .with_expected_suite_version("2026.12.1");
        let valid_qa_binding = MobileQaEvidenceBinding {
            artifact_sha256: sha_hex('1'),
            installed_bundle_sha256: sha_hex('1'),
            actual_run_id: "dq-req1-ios-1".to_string(),
            dedicated_device_id: binding.target_device_id.clone(),
            suite_version: "2026.12.1".to_string(),
        };
        let base_outcome = HybridExecutionOutcome {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            target_executor: FixedMacExecutor::IosSimulatorQa,
            target_device_id: binding.target_device_id.clone(),
            lease_id: lease.lease_id().to_string(),
            coordinator_host_id: lease.coordinator_host_id().to_string(),
            checkout_sha: Some(commit_sha.clone()),
            changed_paths: vec!["mobile/ios/App.swift".to_string()],
            mobile_qa_binding: Some(valid_qa_binding.clone()),
        };

        let mut missing = base_outcome.clone();
        missing.mobile_qa_binding = None;
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, missing)
                .unwrap_err(),
            IsolatedExecutorError::MissingMobileQaBinding
        );

        let mut fail_without_binding = base_outcome.clone();
        fail_without_binding.verdict = QaVerdict::Fail;
        fail_without_binding.exit_code = Some(1);
        fail_without_binding.mobile_qa_binding = None;
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, fail_without_binding)
                .unwrap()
                .verdict,
            QaVerdict::Fail
        );

        let mut bad_art = base_outcome.clone();
        bad_art.mobile_qa_binding = Some(MobileQaEvidenceBinding {
            artifact_sha256: "not-a-sha".to_string(),
            ..valid_qa_binding.clone()
        });
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, bad_art)
                .unwrap_err(),
            IsolatedExecutorError::ReportBindingMismatch("artifactSha256")
        );

        let mut mismatch_installed = base_outcome.clone();
        mismatch_installed.mobile_qa_binding = Some(MobileQaEvidenceBinding {
            installed_bundle_sha256: sha_hex('2'),
            ..valid_qa_binding.clone()
        });
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, mismatch_installed)
                .unwrap_err(),
            IsolatedExecutorError::ReportBindingMismatch("installedBundleSha256")
        );

        let mut empty_run_id = base_outcome.clone();
        empty_run_id.mobile_qa_binding = Some(MobileQaEvidenceBinding {
            actual_run_id: "bad-run-id".to_string(),
            ..valid_qa_binding.clone()
        });
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, empty_run_id)
                .unwrap_err(),
            IsolatedExecutorError::ReportBindingMismatch("actualRunId")
        );

        let mut wrong_dev = base_outcome.clone();
        wrong_dev.mobile_qa_binding = Some(MobileQaEvidenceBinding {
            dedicated_device_id: "other-sim".to_string(),
            ..valid_qa_binding.clone()
        });
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, wrong_dev)
                .unwrap_err(),
            IsolatedExecutorError::ReportBindingMismatch("dedicatedDeviceId")
        );

        let mut empty_suite = base_outcome.clone();
        empty_suite.mobile_qa_binding = Some(MobileQaEvidenceBinding {
            suite_version: "   ".to_string(),
            ..valid_qa_binding.clone()
        });
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, empty_suite)
                .unwrap_err(),
            IsolatedExecutorError::ReportBindingMismatch("suiteVersion")
        );

        let mut wrong_suite = base_outcome.clone();
        wrong_suite.mobile_qa_binding = Some(MobileQaEvidenceBinding {
            suite_version: "2026.12.2".to_string(),
            ..valid_qa_binding.clone()
        });
        assert_eq!(
            executor
                .build_execution_report(&prepared, &guard, 5_000, wrong_suite)
                .unwrap_err(),
            IsolatedExecutorError::SuiteMismatch {
                expected: "2026.12.1".to_string(),
                actual: "2026.12.2".to_string(),
            }
        );

        let prepared_no_catalog = executor
            .prepare_execution(
                &lease,
                &bundle,
                &binding,
                FixedMacExecutor::IosSimulatorQa,
                &guard,
                5_000,
            )
            .unwrap();
        assert_eq!(
            executor
                .build_execution_report(&prepared_no_catalog, &guard, 5_000, base_outcome.clone())
                .unwrap_err(),
            IsolatedExecutorError::ReportBindingMismatch("expectedSuiteVersion")
        );

        let passed = executor
            .build_execution_report(&prepared, &guard, 5_000, base_outcome)
            .unwrap();
        assert_eq!(passed.verdict, QaVerdict::Pass);
        assert_eq!(passed.mobile_qa_binding, Some(valid_qa_binding));
        assert!(!passed.is_af_run_done);
    }

    #[test]
    fn merge_persisted_state_keeps_sleeping_sticky_and_preserves_terminal_unknown() {
        let guard = MacSleepAdmissionGuard::new();
        let binding = LeaseIdentityBinding {
            lease_id: "lease-merge-1".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-dev-1".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        guard
            .admit_lease_with_authority_and_expiry(&binding, "node-a", "sess-1", 30_000)
            .unwrap();
        guard.mark_running(&binding).unwrap();
        guard.on_sleep();

        let disk_unknown = PersistedActiveLeaseRecord {
            lease_id: "lease-merge-1".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-dev-1".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
            status: ActiveLeaseState::Unknown,
            node_id: Some("node-a".to_string()),
            auth_session_id: Some("sess-1".to_string()),
            expires_at_ms: 30_000,
        };
        guard.merge_persisted_state(
            PowerState::Awake,
            1,
            vec![disk_unknown],
            Vec::new(),
            Some("lease-merge-1"),
            10_000,
        );
        assert_eq!(guard.power_state(), PowerState::Sleeping);
        assert_eq!(
            guard.lease_state("lease-merge-1"),
            Some(ActiveLeaseState::Unknown)
        );
        assert!(matches!(
            guard.complete_lease(&binding, 10_000),
            Err(AdmissionError::LeaseInvalidated(ref id)) if id == "lease-merge-1"
        ));

        let guard_complete_exp = MacSleepAdmissionGuard::new();
        let binding_complete_exp = LeaseIdentityBinding {
            lease_id: "lease-complete-exp".to_string(),
            ..binding.clone()
        };
        guard_complete_exp
            .admit_lease_with_authority_and_expiry(
                &binding_complete_exp,
                "node-a",
                "sess-1",
                30_000,
            )
            .unwrap();
        guard_complete_exp
            .mark_running(&binding_complete_exp)
            .unwrap();
        assert_eq!(
            guard_complete_exp.complete_lease(&binding_complete_exp, 30_000),
            Err(AdmissionError::LeaseExpired {
                lease_id: "lease-complete-exp".to_string(),
                now_ms: 30_000,
                expires_at_ms: 30_000,
            })
        );
        assert_eq!(
            guard_complete_exp.lease_state("lease-complete-exp"),
            Some(ActiveLeaseState::Running)
        );

        guard.on_wake().unwrap();
        assert_eq!(guard.power_state(), PowerState::Awake);
        assert_eq!(
            guard.lease_state("lease-merge-1"),
            Some(ActiveLeaseState::Unknown)
        );

        let guard_exp = MacSleepAdmissionGuard::new();
        let binding_exp = LeaseIdentityBinding {
            lease_id: "lease-merge-exp".to_string(),
            ..binding
        };
        guard_exp
            .admit_lease_with_authority_and_expiry(&binding_exp, "node-a", "sess-1", 40_000)
            .unwrap();
        guard_exp.mark_running(&binding_exp).unwrap();
        guard_exp.merge_persisted_state(
            PowerState::Awake,
            1,
            vec![PersistedActiveLeaseRecord {
                lease_id: "lease-merge-exp".to_string(),
                coordinator_host_id: "coord-seoul".to_string(),
                target_device_id: "mac-dev-1".to_string(),
                lease_epoch: 1,
                connection_generation: 1,
                status: ActiveLeaseState::Running,
                node_id: Some("node-a".to_string()),
                auth_session_id: Some("sess-1".to_string()),
                expires_at_ms: 10_000,
            }],
            Vec::new(),
            Some("lease-merge-exp"),
            15_000,
        );
        assert_eq!(
            guard_exp.lease_state("lease-merge-exp"),
            Some(ActiveLeaseState::Unknown)
        );

        let guard_other = MacSleepAdmissionGuard::new();
        guard_other.merge_persisted_state(
            PowerState::Awake,
            1,
            vec![PersistedActiveLeaseRecord {
                lease_id: "lease-disk-only".to_string(),
                coordinator_host_id: "coord-seoul".to_string(),
                target_device_id: "mac-dev-2".to_string(),
                lease_epoch: 1,
                connection_generation: 1,
                status: ActiveLeaseState::Unknown,
                node_id: Some("node-a".to_string()),
                auth_session_id: Some("sess-1".to_string()),
                expires_at_ms: 30_000,
            }],
            Vec::new(),
            Some("lease-disk-only"),
            10_000,
        );
        assert_eq!(
            guard_other.lease_state("lease-disk-only"),
            Some(ActiveLeaseState::Unknown)
        );

        let guard_reconciled = MacSleepAdmissionGuard::new();
        let binding_reconciled = LeaseIdentityBinding {
            lease_id: "lease-reconciled".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-dev-3".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        guard_reconciled
            .admit_lease_with_authority_and_expiry(&binding_reconciled, "node-a", "sess-1", 30_000)
            .unwrap();
        guard_reconciled.mark_running(&binding_reconciled).unwrap();
        let completed_record = guard_reconciled
            .complete_lease_returning_record(&binding_reconciled, 10_000)
            .unwrap();
        guard_reconciled.restore_lease_as_unknown(completed_record);
        assert_eq!(
            guard_reconciled.lease_state("lease-reconciled"),
            Some(ActiveLeaseState::Unknown)
        );
        guard_reconciled.merge_persisted_state(
            PowerState::Awake,
            1,
            vec![PersistedActiveLeaseRecord {
                lease_id: "lease-reconciled".to_string(),
                coordinator_host_id: "coord-seoul".to_string(),
                target_device_id: "mac-dev-3".to_string(),
                lease_epoch: 1,
                connection_generation: 1,
                status: ActiveLeaseState::Running,
                node_id: Some("node-a".to_string()),
                auth_session_id: Some("sess-1".to_string()),
                expires_at_ms: 30_000,
            }],
            vec!["lease-reconciled".to_string()],
            None,
            10_000,
        );
        assert_eq!(
            guard_reconciled.lease_state("lease-reconciled"),
            Some(ActiveLeaseState::Unknown)
        );
        assert!(
            guard_reconciled
                .persisted_invalidated_leases()
                .contains(&"lease-reconciled".to_string())
        );
    }
}
