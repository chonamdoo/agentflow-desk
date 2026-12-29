use af_protocol::{
    FixedMacExecutor, HYBRID_QA_IS_AF_RUN_DONE, HybridWorkerError, OwnerApprovedPlan,
    SignedGitBundleManifest, SignedWorkerCapabilities, WorkerNodeRole, WorkerTaskLease,
    git_bundle_manifest_signing_transcript, is_full_commit_hex,
    owner_approved_plan_signing_transcript, worker_capabilities_signing_transcript,
    worker_task_lease_signing_transcript,
};
use af_remote_secure::IdentityPublicKey;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum HybridAuthError {
    #[error(transparent)]
    Protocol(#[from] HybridWorkerError),
    #[error("owner device public key must differ from coordinator pm host public key")]
    OwnerKeyEqualsPmHostKey,
    #[error("owner device id does not match pinned trust root")]
    OwnerDeviceMismatch,
    #[error("owner key epoch does not match pinned trust root")]
    OwnerKeyEpochMismatch,
    #[error("coordinator host id does not match pinned trust root")]
    CoordinatorHostMismatch,
    #[error("coordinator host key epoch does not match pinned trust root")]
    CoordinatorKeyEpochMismatch,
    #[error("worker task lease target node id does not match local trust root")]
    TargetNodeMismatch,
    #[error("project id does not match expected project")]
    ProjectMismatch,
    #[error("owner plan estop_epoch {plan_epoch} is revoked by current epoch {current_epoch}")]
    EstopEpochRevoked { plan_epoch: u64, current_epoch: u64 },
    #[error("owner approved plan signature is invalid")]
    PlanSignatureInvalid,
    #[error("worker task lease pm host signature is invalid")]
    LeaseSignatureInvalid,
    #[error("worker capabilities signature is invalid")]
    WorkerCapabilitiesSignatureInvalid,
    #[error("worker capabilities node id mismatch")]
    WorkerNodeIdMismatch,
    #[error("worker capabilities host key epoch mismatch")]
    WorkerHostKeyEpochMismatch,
    #[error("worker capabilities role mismatch")]
    WorkerRoleMismatch,
    #[error("git bundle manifest signature is invalid")]
    BundleManifestSignatureInvalid,
    #[error("plan and lease mismatch on field: {0}")]
    PlanLeaseFieldMismatch(&'static str),
    #[error("executor {} is not listed in owner approved plan", .0.as_str())]
    ExecutorNotInApprovedPlan(FixedMacExecutor),
    #[error("executor {} is not allowed for node role {}", .executor.as_str(), .role.as_str())]
    ExecutorNotAllowedForRole {
        role: WorkerNodeRole,
        executor: FixedMacExecutor,
    },
    #[error("owner approved plan is expired")]
    PlanExpired,
    #[error("worker task lease is expired")]
    LeaseExpired,
    #[error("git bundle size {size_bytes} exceeds lease max {max_bytes}")]
    BundleExceedsLeaseMaxBytes { size_bytes: u64, max_bytes: u64 },
    #[error("git bundle manifest mismatch on field: {0}")]
    BundleFieldMismatch(&'static str),
    #[error("git bundle sha256 digest mismatch")]
    BundleDigestMismatch,
    #[error("git bundle observed commit sha does not match lease")]
    BundleCommitMismatch,
    #[error("git bundle changed path is not allowed by manifest prefixes: {0}")]
    BundlePathNotAllowed(String),
}

#[derive(Debug, Clone)]
pub struct PinnedOwnerDeviceKey {
    pub owner_device_id: String,
    pub owner_key_epoch: u64,
    pub public_key: IdentityPublicKey,
}

#[derive(Debug, Clone)]
pub struct PinnedCoordinatorHostKey {
    pub coordinator_host_id: String,
    pub host_key_epoch: u64,
    pub public_key: IdentityPublicKey,
}

#[derive(Debug, Clone)]
pub struct HybridTrustRoots {
    pub expected_node_id: String,
    pub expected_node_role: WorkerNodeRole,
    pub expected_project_id: String,
    pub current_estop_epoch: u64,
    pub owner_device: PinnedOwnerDeviceKey,
    pub coordinator_host: PinnedCoordinatorHostKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedGitBundle<'a> {
    pub commit_sha: &'a str,
    pub changed_paths: &'a [String],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedGitBundle {
    lease_id: String,
    plan_sha: String,
    commit_sha: String,
    bundle_sha256: String,
    size_bytes: u64,
    allowed_path_prefixes: Vec<String>,
    verified_changed_paths: Vec<String>,
}

impl VerifiedGitBundle {
    pub fn lease_id(&self) -> &str {
        &self.lease_id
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

    pub const fn size_bytes(&self) -> u64 {
        self.size_bytes
    }

    pub fn allowed_path_prefixes(&self) -> &[String] {
        &self.allowed_path_prefixes
    }

    pub fn verified_changed_paths(&self) -> &[String] {
        &self.verified_changed_paths
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedHybridLease {
    lease_id: String,
    coordinator_host_id: String,
    coordinator_key_epoch: u64,
    target_node_id: String,
    request_id: String,
    platform: String,
    attempt: i64,
    plan_id: String,
    plan_sha: String,
    slice_id: String,
    project_id: String,
    executor: FixedMacExecutor,
    commit_sha: String,
    bundle_sha256: String,
    bundle_max_bytes: u64,
    role: WorkerNodeRole,
    estop_epoch: u64,
    expires_at_ms: u64,
    is_af_run_done: bool,
}

impl VerifiedHybridLease {
    pub fn lease_id(&self) -> &str {
        &self.lease_id
    }

    pub fn coordinator_host_id(&self) -> &str {
        &self.coordinator_host_id
    }

    pub const fn coordinator_key_epoch(&self) -> u64 {
        self.coordinator_key_epoch
    }

    pub fn target_node_id(&self) -> &str {
        &self.target_node_id
    }

    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn platform(&self) -> &str {
        &self.platform
    }

    pub const fn attempt(&self) -> i64 {
        self.attempt
    }

    pub fn plan_id(&self) -> &str {
        &self.plan_id
    }

    pub fn plan_sha(&self) -> &str {
        &self.plan_sha
    }

    pub fn slice_id(&self) -> &str {
        &self.slice_id
    }

    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    pub const fn executor(&self) -> FixedMacExecutor {
        self.executor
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

    pub const fn role(&self) -> WorkerNodeRole {
        self.role
    }

    pub const fn estop_epoch(&self) -> u64 {
        self.estop_epoch
    }

    pub const fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }

    pub const fn is_active_at(&self, now_ms: u64) -> bool {
        now_ms < self.expires_at_ms
    }

    pub const fn is_af_run_done(&self) -> bool {
        let _ = self.is_af_run_done;
        HYBRID_QA_IS_AF_RUN_DONE
    }
}

pub fn verify_owner_approved_plan(
    plan: &OwnerApprovedPlan,
    owner_device: &PinnedOwnerDeviceKey,
    current_estop_epoch: u64,
    expected_project_id: &str,
    now_ms: u64,
) -> Result<(), HybridAuthError> {
    plan.validate(now_ms).map_err(|err| match err {
        HybridWorkerError::Expired { .. } => HybridAuthError::PlanExpired,
        other => HybridAuthError::Protocol(other),
    })?;
    if plan.owner_device_id != owner_device.owner_device_id {
        return Err(HybridAuthError::OwnerDeviceMismatch);
    }
    if plan.owner_key_epoch != owner_device.owner_key_epoch {
        return Err(HybridAuthError::OwnerKeyEpochMismatch);
    }
    if plan.project_id != expected_project_id {
        return Err(HybridAuthError::ProjectMismatch);
    }
    if plan.estop_epoch < current_estop_epoch {
        return Err(HybridAuthError::EstopEpochRevoked {
            plan_epoch: plan.estop_epoch,
            current_epoch: current_estop_epoch,
        });
    }
    let plan_transcript = owner_approved_plan_signing_transcript(plan)?;
    owner_device
        .public_key
        .verify(&plan_transcript, plan.signature.as_slice())
        .map_err(|_| HybridAuthError::PlanSignatureInvalid)
}

pub fn verify_dual_signed_task_lease(
    roots: &HybridTrustRoots,
    plan: &OwnerApprovedPlan,
    lease: &WorkerTaskLease,
    now_ms: u64,
) -> Result<VerifiedHybridLease, HybridAuthError> {
    if roots
        .owner_device
        .public_key
        .ct_eq(&roots.coordinator_host.public_key)
    {
        return Err(HybridAuthError::OwnerKeyEqualsPmHostKey);
    }

    if !roots.expected_node_role.allows_executor(lease.executor) {
        return Err(HybridAuthError::ExecutorNotAllowedForRole {
            role: roots.expected_node_role,
            executor: lease.executor,
        });
    }

    verify_owner_approved_plan(
        plan,
        &roots.owner_device,
        roots.current_estop_epoch,
        &roots.expected_project_id,
        now_ms,
    )?;
    lease.validate(now_ms).map_err(|err| match err {
        HybridWorkerError::Expired { .. } => HybridAuthError::LeaseExpired,
        other => HybridAuthError::Protocol(other),
    })?;

    if lease.coordinator_host_id != roots.coordinator_host.coordinator_host_id {
        return Err(HybridAuthError::CoordinatorHostMismatch);
    }
    if lease.coordinator_key_epoch != roots.coordinator_host.host_key_epoch {
        return Err(HybridAuthError::CoordinatorKeyEpochMismatch);
    }
    if lease.target_node_id != roots.expected_node_id {
        return Err(HybridAuthError::TargetNodeMismatch);
    }

    let lease_transcript = worker_task_lease_signing_transcript(lease)?;
    roots
        .coordinator_host
        .public_key
        .verify(&lease_transcript, lease.pm_host_signature.as_slice())
        .map_err(|_| HybridAuthError::LeaseSignatureInvalid)?;

    if lease.plan_id != plan.plan_id {
        return Err(HybridAuthError::PlanLeaseFieldMismatch("planId"));
    }
    if lease.plan_sha != plan.plan_sha {
        return Err(HybridAuthError::PlanLeaseFieldMismatch("planSha"));
    }
    if lease.commit_sha != plan.allowed_commit_sha {
        return Err(HybridAuthError::PlanLeaseFieldMismatch("commitSha"));
    }
    if lease.expires_at_ms > plan.expires_at_ms {
        return Err(HybridAuthError::PlanLeaseFieldMismatch("expiresAtMs"));
    }
    if !plan.allowed_executors.contains(&lease.executor) {
        return Err(HybridAuthError::ExecutorNotInApprovedPlan(lease.executor));
    }

    Ok(VerifiedHybridLease {
        lease_id: lease.lease_id.clone(),
        coordinator_host_id: lease.coordinator_host_id.clone(),
        coordinator_key_epoch: lease.coordinator_key_epoch,
        target_node_id: lease.target_node_id.clone(),
        request_id: lease.request_id.clone(),
        platform: lease.platform.clone(),
        attempt: lease.attempt,
        plan_id: lease.plan_id.clone(),
        plan_sha: lease.plan_sha.clone(),
        slice_id: lease.slice_id.clone(),
        project_id: plan.project_id.clone(),
        executor: lease.executor,
        commit_sha: lease.commit_sha.clone(),
        bundle_sha256: lease.bundle_sha256.clone(),
        bundle_max_bytes: lease.bundle_max_bytes,
        role: roots.expected_node_role,
        estop_epoch: plan.estop_epoch,
        expires_at_ms: lease.expires_at_ms,
        is_af_run_done: HYBRID_QA_IS_AF_RUN_DONE,
    })
}

pub fn verify_signed_worker_capabilities(
    caps: &SignedWorkerCapabilities,
    expected_worker_node_id: &str,
    expected_role: WorkerNodeRole,
    expected_host_key_epoch: u64,
    node_public_key: &IdentityPublicKey,
    now_ms: u64,
) -> Result<(), HybridAuthError> {
    caps.validate(now_ms)?;
    if caps.worker_node_id != expected_worker_node_id {
        return Err(HybridAuthError::WorkerNodeIdMismatch);
    }
    if caps.role != expected_role {
        return Err(HybridAuthError::WorkerRoleMismatch);
    }
    if caps.host_key_epoch != expected_host_key_epoch {
        return Err(HybridAuthError::WorkerHostKeyEpochMismatch);
    }
    let transcript = worker_capabilities_signing_transcript(caps)?;
    node_public_key
        .verify(&transcript, caps.signature.as_slice())
        .map_err(|_| HybridAuthError::WorkerCapabilitiesSignatureInvalid)
}

pub fn verify_signed_git_bundle_manifest(
    manifest: &SignedGitBundleManifest,
    lease: &VerifiedHybridLease,
    pm_host_public_key: &IdentityPublicKey,
    bundle_bytes: &[u8],
    observed: &ObservedGitBundle<'_>,
) -> Result<VerifiedGitBundle, HybridAuthError> {
    manifest.validate()?;
    if manifest.lease_id != lease.lease_id {
        return Err(HybridAuthError::BundleFieldMismatch("leaseId"));
    }
    if manifest.plan_sha != lease.plan_sha {
        return Err(HybridAuthError::BundleFieldMismatch("planSha"));
    }
    if manifest.commit_sha != lease.commit_sha {
        return Err(HybridAuthError::BundleFieldMismatch("commitSha"));
    }
    if manifest.bundle_sha256 != lease.bundle_sha256 {
        return Err(HybridAuthError::BundleFieldMismatch("bundleSha256"));
    }
    if manifest.size_bytes > lease.bundle_max_bytes {
        return Err(HybridAuthError::BundleExceedsLeaseMaxBytes {
            size_bytes: manifest.size_bytes,
            max_bytes: lease.bundle_max_bytes,
        });
    }
    if bundle_bytes.len() as u64 != manifest.size_bytes {
        return Err(HybridAuthError::BundleFieldMismatch("sizeBytes"));
    }
    let actual_sha = af_redact::sha256_hex(bundle_bytes);
    if actual_sha != manifest.bundle_sha256 {
        return Err(HybridAuthError::BundleDigestMismatch);
    }
    let transcript = git_bundle_manifest_signing_transcript(manifest)?;
    pm_host_public_key
        .verify(&transcript, manifest.signature.as_slice())
        .map_err(|_| HybridAuthError::BundleManifestSignatureInvalid)?;

    if !is_full_commit_hex(observed.commit_sha) || observed.commit_sha != lease.commit_sha {
        return Err(HybridAuthError::BundleCommitMismatch);
    }
    for path in observed.changed_paths {
        if !is_valid_relative_git_path(path)
            || !manifest
                .allowed_path_prefixes
                .iter()
                .any(|prefix| path_matches_allowed_prefix(path, prefix))
        {
            return Err(HybridAuthError::BundlePathNotAllowed(path.clone()));
        }
    }

    Ok(VerifiedGitBundle {
        lease_id: manifest.lease_id.clone(),
        plan_sha: manifest.plan_sha.clone(),
        commit_sha: observed.commit_sha.to_string(),
        bundle_sha256: actual_sha,
        size_bytes: manifest.size_bytes,
        allowed_path_prefixes: manifest.allowed_path_prefixes.clone(),
        verified_changed_paths: observed.changed_paths.to_vec(),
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
    use af_protocol::{RedactedBytes, WorkerCapabilityTag};
    use af_remote_secure::IdentityKeypair;

    use super::*;

    fn sha(ch: char) -> String {
        std::iter::repeat_n(ch, 64).collect()
    }

    fn commit(ch: char) -> String {
        std::iter::repeat_n(ch, 40).collect()
    }

    fn sign_plan(plan: &mut OwnerApprovedPlan, kp: &IdentityKeypair) {
        let tx = owner_approved_plan_signing_transcript(plan).unwrap();
        plan.signature = RedactedBytes(kp.sign(&tx).unwrap().to_vec());
    }

    fn sign_lease(lease: &mut WorkerTaskLease, kp: &IdentityKeypair) {
        let tx = worker_task_lease_signing_transcript(lease).unwrap();
        lease.pm_host_signature = RedactedBytes(kp.sign(&tx).unwrap().to_vec());
    }

    fn fixture() -> (
        IdentityKeypair,
        IdentityKeypair,
        HybridTrustRoots,
        OwnerApprovedPlan,
        WorkerTaskLease,
    ) {
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        let roots = HybridTrustRoots {
            expected_node_id: "mac-qa-1".to_string(),
            expected_node_role: WorkerNodeRole::MacQaNode,
            expected_project_id: "proj-1".to_string(),
            current_estop_epoch: 3,
            owner_device: PinnedOwnerDeviceKey {
                owner_device_id: "owner-iphone-1".to_string(),
                owner_key_epoch: 2,
                public_key: owner_kp.public_key(),
            },
            coordinator_host: PinnedCoordinatorHostKey {
                coordinator_host_id: "gcp-pm-seoul".to_string(),
                host_key_epoch: 5,
                public_key: pm_kp.public_key(),
            },
        };
        let mut plan = OwnerApprovedPlan {
            plan_id: "plan-1".to_string(),
            project_id: "proj-1".to_string(),
            plan_sha: sha('a'),
            estop_epoch: 3,
            allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
            allowed_commit_sha: commit('b'),
            owner_device_id: "owner-iphone-1".to_string(),
            owner_key_epoch: 2,
            issued_at_ms: 1_000,
            expires_at_ms: 60_000,
            signature: RedactedBytes(Vec::new()),
        };
        sign_plan(&mut plan, &owner_kp);

        let mut lease = WorkerTaskLease {
            lease_id: "lease-1".to_string(),
            coordinator_host_id: "gcp-pm-seoul".to_string(),
            coordinator_key_epoch: 5,
            target_node_id: "mac-qa-1".to_string(),
            request_id: "req-lease-1".to_string(),
            platform: "ios".to_string(),
            attempt: 1,
            plan_id: "plan-1".to_string(),
            plan_sha: sha('a'),
            slice_id: "slice-ios-qa".to_string(),
            executor: FixedMacExecutor::IosSimulatorQa,
            commit_sha: commit('b'),
            bundle_sha256: sha('c'),
            bundle_max_bytes: 1024,
            issued_at_ms: 2_000,
            expires_at_ms: 30_000,
            pm_host_signature: RedactedBytes(Vec::new()),
        };
        sign_lease(&mut lease, &pm_kp);

        (owner_kp, pm_kp, roots, plan, lease)
    }

    #[test]
    fn valid_dual_signed_lease_verifies_and_never_marks_af_run_done() {
        let (_, _, roots, plan, lease) = fixture();
        let verified = verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap();
        assert_eq!(verified.lease_id(), "lease-1");
        assert_eq!(verified.coordinator_host_id(), "gcp-pm-seoul");
        assert_eq!(verified.coordinator_key_epoch(), 5);
        assert_eq!(verified.executor(), FixedMacExecutor::IosSimulatorQa);
        assert!(verified.is_active_at(5_000));
        assert!(!verified.is_active_at(30_000));
        assert!(!verified.is_af_run_done());
    }

    #[test]
    fn rejects_pm_executing_outside_owner_approved_plan() {
        let (_, pm_kp, mut roots, plan, mut lease) = fixture();
        roots.expected_node_role = WorkerNodeRole::MacQaNode;
        lease.executor = FixedMacExecutor::AndroidEmulatorQa;
        sign_lease(&mut lease, &pm_kp);

        let err = verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err();
        assert_eq!(
            err,
            HybridAuthError::ExecutorNotInApprovedPlan(FixedMacExecutor::AndroidEmulatorQa)
        );
    }

    #[test]
    fn rejects_pm_self_signing_owner_plan_and_identical_trust_keys() {
        let (_, pm_kp, mut roots, mut plan, lease) = fixture();

        sign_plan(&mut plan, &pm_kp);
        let err = verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err();
        assert_eq!(err, HybridAuthError::PlanSignatureInvalid);

        roots.owner_device.public_key = pm_kp.public_key();
        let err = verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err();
        assert_eq!(err, HybridAuthError::OwnerKeyEqualsPmHostKey);
    }

    #[test]
    fn rejects_mismatched_commit_sha_or_plan_sha() {
        let (_, pm_kp, roots, plan, mut lease) = fixture();
        lease.commit_sha = commit('f');
        sign_lease(&mut lease, &pm_kp);
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err(),
            HybridAuthError::PlanLeaseFieldMismatch("commitSha")
        );

        lease.commit_sha = commit('b');
        lease.plan_sha = sha('9');
        sign_lease(&mut lease, &pm_kp);
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err(),
            HybridAuthError::PlanLeaseFieldMismatch("planSha")
        );
    }

    #[test]
    fn rejects_revoked_estop_epoch_expired_lease_wrong_coordinator_and_role_violation() {
        let (owner_kp, pm_kp, mut roots, mut plan, mut lease) = fixture();

        roots.current_estop_epoch = 4;
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err(),
            HybridAuthError::EstopEpochRevoked {
                plan_epoch: 3,
                current_epoch: 4,
            }
        );
        roots.current_estop_epoch = 3;

        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 30_000).unwrap_err(),
            HybridAuthError::LeaseExpired
        );
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 60_000).unwrap_err(),
            HybridAuthError::PlanExpired
        );

        plan.allowed_executors = vec![
            FixedMacExecutor::IosSimulatorQa,
            FixedMacExecutor::MacosGpuiBuild,
        ];
        sign_plan(&mut plan, &owner_kp);
        lease.executor = FixedMacExecutor::MacosGpuiBuild;
        sign_lease(&mut lease, &pm_kp);
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err(),
            HybridAuthError::ExecutorNotAllowedForRole {
                role: WorkerNodeRole::MacQaNode,
                executor: FixedMacExecutor::MacosGpuiBuild,
            }
        );

        roots.expected_node_role = WorkerNodeRole::MacWorker;
        assert!(verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).is_ok());

        lease.executor = FixedMacExecutor::IosSimulatorQa;
        sign_lease(&mut lease, &pm_kp);
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err(),
            HybridAuthError::ExecutorNotAllowedForRole {
                role: WorkerNodeRole::MacWorker,
                executor: FixedMacExecutor::IosSimulatorQa,
            }
        );

        roots.expected_node_role = WorkerNodeRole::MacQaNode;
        lease.executor = FixedMacExecutor::IosSimulatorQa;
        lease.coordinator_key_epoch = 6;
        sign_lease(&mut lease, &pm_kp);
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err(),
            HybridAuthError::CoordinatorKeyEpochMismatch
        );

        lease.coordinator_key_epoch = 0;
        sign_lease(&mut lease, &pm_kp);
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err(),
            HybridAuthError::Protocol(HybridWorkerError::InvalidField("coordinatorKeyEpoch"))
        );

        lease.coordinator_key_epoch = 5;
        lease.target_node_id = "other-node".to_string();
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err(),
            HybridAuthError::TargetNodeMismatch
        );
        sign_lease(&mut lease, &pm_kp);
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err(),
            HybridAuthError::TargetNodeMismatch
        );

        lease.target_node_id = "mac-qa-1".to_string();
        lease.coordinator_host_id = "other-host".to_string();
        sign_lease(&mut lease, &pm_kp);
        assert_eq!(
            verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap_err(),
            HybridAuthError::CoordinatorHostMismatch
        );
    }

    #[test]
    fn verifies_signed_worker_capabilities_and_git_bundle_manifest() {
        let (_, pm_kp, roots, plan, mut lease) = fixture();
        let node_kp = IdentityKeypair::generate().unwrap();
        let mut caps = SignedWorkerCapabilities {
            worker_node_id: "mac-qa-1".to_string(),
            host_key_epoch: 7,
            role: WorkerNodeRole::MacQaNode,
            capabilities: vec![
                WorkerCapabilityTag::Macos,
                WorkerCapabilityTag::IosSimulator,
            ],
            allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
            issued_at_ms: 1_000,
            expires_at_ms: 60_000,
            signature: RedactedBytes(Vec::new()),
        };
        let tx = worker_capabilities_signing_transcript(&caps).unwrap();
        caps.signature = RedactedBytes(node_kp.sign(&tx).unwrap().to_vec());
        assert!(
            verify_signed_worker_capabilities(
                &caps,
                "mac-qa-1",
                WorkerNodeRole::MacQaNode,
                7,
                &node_kp.public_key(),
                5_000
            )
            .is_ok()
        );
        assert_eq!(
            verify_signed_worker_capabilities(
                &caps,
                "other-node",
                WorkerNodeRole::MacQaNode,
                7,
                &node_kp.public_key(),
                5_000
            )
            .unwrap_err(),
            HybridAuthError::WorkerNodeIdMismatch
        );
        assert_eq!(
            verify_signed_worker_capabilities(
                &caps,
                "mac-qa-1",
                WorkerNodeRole::MacQaNode,
                8,
                &node_kp.public_key(),
                5_000
            )
            .unwrap_err(),
            HybridAuthError::WorkerHostKeyEpochMismatch
        );

        let bundle = b"signed-git-bundle-bytes";
        let bundle_sha = af_redact::sha256_hex(bundle);
        lease.bundle_sha256 = bundle_sha.clone();
        lease.bundle_max_bytes = bundle.len() as u64;
        sign_lease(&mut lease, &pm_kp);
        let verified = verify_dual_signed_task_lease(&roots, &plan, &lease, 5_000).unwrap();

        let mut manifest = SignedGitBundleManifest {
            bundle_sha256: bundle_sha.clone(),
            size_bytes: bundle.len() as u64,
            commit_sha: commit('b'),
            allowed_path_prefixes: vec!["server-rs/".to_string(), "docs/adr".to_string()],
            lease_id: "lease-1".to_string(),
            plan_sha: sha('a'),
            signature: RedactedBytes(Vec::new()),
        };
        let mtx = git_bundle_manifest_signing_transcript(&manifest).unwrap();
        manifest.signature = RedactedBytes(pm_kp.sign(&mtx).unwrap().to_vec());

        let expected_commit = commit('b');
        let allowed_paths = vec![
            "server-rs/crates/af-qa-node/src/hybrid_auth.rs".to_string(),
            "docs/adr/0044.md".to_string(),
        ];
        let observed = ObservedGitBundle {
            commit_sha: &expected_commit,
            changed_paths: &allowed_paths,
        };
        let verified_bundle = verify_signed_git_bundle_manifest(
            &manifest,
            &verified,
            &pm_kp.public_key(),
            bundle,
            &observed,
        )
        .unwrap();
        assert_eq!(verified_bundle.lease_id(), "lease-1");
        assert_eq!(verified_bundle.commit_sha(), expected_commit);
        assert_eq!(verified_bundle.bundle_sha256(), bundle_sha);
        assert_eq!(verified_bundle.verified_changed_paths(), allowed_paths);

        let tampered = b"signed-git-bundle-byteX";
        assert_eq!(
            verify_signed_git_bundle_manifest(
                &manifest,
                &verified,
                &pm_kp.public_key(),
                tampered,
                &observed,
            )
            .unwrap_err(),
            HybridAuthError::BundleDigestMismatch
        );

        let wrong_commit = commit('e');
        let bad_commit_observed = ObservedGitBundle {
            commit_sha: &wrong_commit,
            changed_paths: &allowed_paths,
        };
        assert_eq!(
            verify_signed_git_bundle_manifest(
                &manifest,
                &verified,
                &pm_kp.public_key(),
                bundle,
                &bad_commit_observed,
            )
            .unwrap_err(),
            HybridAuthError::BundleCommitMismatch
        );

        for bad_path in [
            "app/src/index.ts",
            "server-rs-evil/src/lib.rs",
            "docs/adr-other/file.md",
            "server-rs/../secret.txt",
            "server-rs//crates/lib.rs",
        ] {
            let paths = vec![bad_path.to_string()];
            let bad_path_observed = ObservedGitBundle {
                commit_sha: &expected_commit,
                changed_paths: &paths,
            };
            assert_eq!(
                verify_signed_git_bundle_manifest(
                    &manifest,
                    &verified,
                    &pm_kp.public_key(),
                    bundle,
                    &bad_path_observed,
                )
                .unwrap_err(),
                HybridAuthError::BundlePathNotAllowed(bad_path.to_string())
            );
        }
    }
}
