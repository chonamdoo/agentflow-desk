use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use af_protocol::{
    ApprovedDeviceRecord, ChunkedEvidenceHeader, ControlPlaneDirectoryEntry,
    DeviceEnrollmentApproval, DeviceEnrollmentRequest, HostKeyRotationCertificate,
    HybridWorkerError, KeyProtectionLevel, OwnerApprovedPlan, REMOTE_MAX_PROJECT_IDS,
    REMOTE_MAX_SCOPE_LEN, REMOTE_P256_PUBKEY_LEN, REMOTE_PROTOCOL_VERSION,
    REMOTE_QR_INVITE_MAX_TTL_MS, REMOTE_QR_INVITE_SECRET_MAX_LEN, REMOTE_QR_INVITE_SECRET_MIN_LEN,
    REMOTE_SCOPE_MOBILE_READONLY, REMOTE_SHA256_LEN, REMOTE_X25519_KEY_LEN, RedactedArray,
    RedactedBytes, RemoteWireError, WorkerTaskLease, owner_approved_plan_signing_transcript,
    validate_remote_identifier, worker_task_lease_signing_transcript,
};
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::error::SecureError;
use crate::identity::{HostPin, IdentityPublicKey, push_len_prefixed_str};

pub const MAX_ACTIVE_QR_INVITES: usize = 1_024;
pub const MAX_ENROLLMENT_REQUEST_AGE_MS: u64 = 120_000;
pub const MAX_ENROLLMENT_FUTURE_SKEW_MS: u64 = 30_000;
const SCOPE_MOBILE_STANDARD: &str = "mobile:standard";
const SCOPE_OWNER: &str = "owner";
const INVITE_ID_RANDOM_BYTES: usize = 16;
const HOST_FINGERPRINT_DOMAIN: &[u8] = b"nara-remote-host-fp-v1\0";
const ENROLL_PROOF_DOMAIN: &[u8] = b"nara-remote-enroll-proof-v1\0";
const ENROLL_APPROVE_DOMAIN: &[u8] = b"nara-remote-enroll-approve-v1\0";
const HOST_ROTATE_DOMAIN: &[u8] = b"nara-remote-host-rotate-v1\0";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectAccessScope {
    Unrestricted,
    Allowlist(BTreeSet<String>),
}

impl ProjectAccessScope {
    pub fn from_parts(
        allowed_project_ids: impl IntoIterator<Item = String>,
        project_scope_restricted: bool,
    ) -> Self {
        let set: BTreeSet<String> = allowed_project_ids.into_iter().collect();
        if project_scope_restricted || !set.is_empty() {
            Self::Allowlist(set)
        } else {
            Self::Unrestricted
        }
    }

    pub fn allows_project(&self, project_id: &str) -> bool {
        match self {
            Self::Unrestricted => true,
            Self::Allowlist(allowed) => allowed.contains(project_id),
        }
    }

    pub const fn is_restricted(&self) -> bool {
        matches!(self, Self::Allowlist(_))
    }

    pub fn is_within_ceiling(&self, ceiling: &Self) -> bool {
        match (self, ceiling) {
            (_, Self::Unrestricted) => true,
            (Self::Unrestricted, Self::Allowlist(_)) => false,
            (Self::Allowlist(granted), Self::Allowlist(allowed)) => granted.is_subset(allowed),
        }
    }

    pub fn is_narrowed_from(&self, previous: &Self) -> bool {
        match (previous, self) {
            (Self::Unrestricted, Self::Unrestricted) => false,
            (Self::Unrestricted, Self::Allowlist(_)) => true,
            (Self::Allowlist(_), Self::Unrestricted) => false,
            (Self::Allowlist(prev), Self::Allowlist(next)) => !prev.is_subset(next),
        }
    }

    pub fn intersect(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Unrestricted, Self::Unrestricted) => Self::Unrestricted,
            (Self::Unrestricted, Self::Allowlist(b)) => Self::Allowlist(b.clone()),
            (Self::Allowlist(a), Self::Unrestricted) => Self::Allowlist(a.clone()),
            (Self::Allowlist(a), Self::Allowlist(b)) => {
                Self::Allowlist(a.intersection(b).cloned().collect())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostEnrollmentGrant {
    pub permission_scope: String,
    pub allowed_project_ids: Vec<String>,
    pub project_scope_restricted: bool,
    pub can_enroll_devices: bool,
}

impl HostEnrollmentGrant {
    pub fn project_scope(&self) -> ProjectAccessScope {
        ProjectAccessScope::from_parts(
            self.allowed_project_ids.iter().cloned(),
            self.project_scope_restricted,
        )
    }
}

impl Default for HostEnrollmentGrant {
    fn default() -> Self {
        Self {
            permission_scope: REMOTE_SCOPE_MOBILE_READONLY.to_owned(),
            allowed_project_ids: Vec::new(),
            project_scope_restricted: true,
            can_enroll_devices: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyRotationRole {
    OldKey,
    NewKey,
}

impl HostKeyRotationRole {
    const fn tag(self) -> &'static [u8] {
        match self {
            Self::OldKey => b"old\0",
            Self::NewKey => b"new\0",
        }
    }
}

fn scope_rank(scope: &str) -> Option<u8> {
    match scope {
        REMOTE_SCOPE_MOBILE_READONLY => Some(1),
        SCOPE_MOBILE_STANDARD => Some(2),
        SCOPE_OWNER => Some(3),
        _ => None,
    }
}

fn scope_within_ceiling(granted: &str, ceiling: &str) -> bool {
    if granted == ceiling {
        return true;
    }
    match (scope_rank(granted), scope_rank(ceiling)) {
        (Some(g), Some(c)) => g <= c,
        _ => false,
    }
}

fn is_forbidden_remote_scope(scope: &str) -> bool {
    matches!(
        scope,
        SCOPE_OWNER | "install_token" | "local_loopback" | "localhost"
    ) || scope.starts_with("local:")
        || scope.starts_with("install:")
}

fn validate_host_grant(
    grant: &HostEnrollmentGrant,
    protection: KeyProtectionLevel,
) -> Result<(), SecureError> {
    if grant.permission_scope.is_empty()
        || grant.permission_scope.len() > REMOTE_MAX_SCOPE_LEN
        || !grant.permission_scope.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b':' | b'-' | b'_')
        })
    {
        return Err(RemoteWireError::InvalidField("permissionScope").into());
    }
    if is_forbidden_remote_scope(&grant.permission_scope) {
        return Err(SecureError::EnrollmentUnauthorized);
    }
    if grant.allowed_project_ids.len() > REMOTE_MAX_PROJECT_IDS {
        return Err(RemoteWireError::FrameTooLarge {
            kind: "allowed_project_ids",
            len: grant.allowed_project_ids.len(),
            max: REMOTE_MAX_PROJECT_IDS,
        }
        .into());
    }
    for project_id in &grant.allowed_project_ids {
        validate_remote_identifier(project_id, "allowedProjectIds")?;
    }
    if protection == KeyProtectionLevel::WebNonExtractableSubtle
        && (grant.permission_scope != REMOTE_SCOPE_MOBILE_READONLY || grant.can_enroll_devices)
    {
        return Err(SecureError::EnrollmentUnauthorized);
    }
    Ok(())
}

fn hex_encode_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn sha256_bytes(data: &[u8]) -> [u8; REMOTE_SHA256_LEN] {
    let d = digest(&SHA256, data);
    let mut out = [0u8; REMOTE_SHA256_LEN];
    out.copy_from_slice(d.as_ref());
    out
}

pub fn host_key_fingerprint(
    identity_pubkey: &IdentityPublicKey,
    noise_pubkey: &[u8; REMOTE_X25519_KEY_LEN],
) -> String {
    let mut buf = Vec::with_capacity(HOST_FINGERPRINT_DOMAIN.len() + REMOTE_P256_PUBKEY_LEN + 32);
    buf.extend_from_slice(HOST_FINGERPRINT_DOMAIN);
    buf.extend_from_slice(identity_pubkey.as_bytes());
    buf.extend_from_slice(noise_pubkey);
    hex_encode_lower(&sha256_bytes(&buf))
}

pub fn device_enrollment_proof_transcript(
    req: &DeviceEnrollmentRequest,
) -> Result<Vec<u8>, SecureError> {
    let mut out = Vec::with_capacity(288);
    out.extend_from_slice(ENROLL_PROOF_DOMAIN);
    out.push(req.protocol_version);
    push_len_prefixed_str(&mut out, &req.host_id)?;
    out.extend_from_slice(&req.host_key_epoch.to_be_bytes());
    push_len_prefixed_str(&mut out, &req.device_id)?;
    out.extend_from_slice(req.device_identity_pubkey.as_bytes());
    out.extend_from_slice(req.device_noise_pubkey.as_bytes());
    out.push(req.key_protection_level.as_byte());
    push_len_prefixed_str(&mut out, req.requested_scope.as_deref().unwrap_or(""))?;
    let project_count = u16::try_from(req.requested_project_ids.len())
        .map_err(|_| SecureError::AuthBindingMismatch("requestedProjectIds"))?;
    out.extend_from_slice(&project_count.to_be_bytes());
    for project_id in &req.requested_project_ids {
        push_len_prefixed_str(&mut out, project_id)?;
    }
    out.extend_from_slice(&req.issued_at_ms.to_be_bytes());
    match &req.approval {
        DeviceEnrollmentApproval::QrInvite { invite_id, .. } => {
            out.push(1);
            push_len_prefixed_str(&mut out, invite_id)?;
        }
        DeviceEnrollmentApproval::ApprovedDevice {
            approver_device_id,
            approver_key_epoch,
            ..
        } => {
            out.push(2);
            push_len_prefixed_str(&mut out, approver_device_id)?;
            out.extend_from_slice(&approver_key_epoch.to_be_bytes());
        }
    }
    Ok(out)
}

pub fn device_enrollment_approval_transcript(
    req: &DeviceEnrollmentRequest,
    approver_device_id: &str,
    approver_key_epoch: u64,
    expires_at_ms: Option<u64>,
) -> Result<Vec<u8>, SecureError> {
    let proof_transcript = device_enrollment_proof_transcript(req)?;
    let mut out = Vec::with_capacity(144 + proof_transcript.len() + req.proof_signature.len());
    out.extend_from_slice(ENROLL_APPROVE_DOMAIN);
    push_len_prefixed_str(&mut out, approver_device_id)?;
    out.extend_from_slice(&approver_key_epoch.to_be_bytes());
    out.extend_from_slice(&req.issued_at_ms.to_be_bytes());
    match expires_at_ms {
        Some(exp) => {
            out.push(1);
            out.extend_from_slice(&exp.to_be_bytes());
        }
        None => out.push(0),
    }
    out.extend_from_slice(&proof_transcript);
    out.extend_from_slice(req.proof_signature.as_slice());
    Ok(out)
}

pub fn host_key_rotation_transcript(
    cert: &HostKeyRotationCertificate,
    prev_host_identity_pubkey: &IdentityPublicKey,
    role: HostKeyRotationRole,
) -> Result<Vec<u8>, SecureError> {
    let mut out = Vec::with_capacity(280);
    out.extend_from_slice(HOST_ROTATE_DOMAIN);
    out.extend_from_slice(role.tag());
    out.push(cert.protocol_version);
    push_len_prefixed_str(&mut out, &cert.host_id)?;
    out.extend_from_slice(&cert.prev_host_key_epoch.to_be_bytes());
    out.extend_from_slice(&cert.new_host_key_epoch.to_be_bytes());
    out.extend_from_slice(prev_host_identity_pubkey.as_bytes());
    out.extend_from_slice(cert.new_host_identity_pubkey.as_bytes());
    out.extend_from_slice(cert.new_host_noise_pubkey.as_bytes());
    out.extend_from_slice(&cert.issued_at_ms.to_be_bytes());
    Ok(out)
}

#[derive(Clone)]
struct StoredQrInvite {
    secret_hash: Zeroizing<[u8; REMOTE_SHA256_LEN]>,
    issued_at_ms: u64,
    expires_at_ms: u64,
    consumed: bool,
}

impl fmt::Debug for StoredQrInvite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredQrInvite")
            .field("secret_hash", &"[REDACTED]")
            .field("issued_at_ms", &self.issued_at_ms)
            .field("expires_at_ms", &self.expires_at_ms)
            .field("consumed", &self.consumed)
            .finish()
    }
}

pub struct QrInviteStore {
    host_id: String,
    host_key_epoch: u64,
    host_identity_pubkey: IdentityPublicKey,
    host_noise_pubkey: [u8; REMOTE_X25519_KEY_LEN],
    max_ttl_ms: u64,
    max_active: usize,
    high_water_now_ms: u64,
    entries: BTreeMap<String, StoredQrInvite>,
}

impl fmt::Debug for QrInviteStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QrInviteStore")
            .field("host_id", &self.host_id)
            .field("host_key_epoch", &self.host_key_epoch)
            .field("max_ttl_ms", &self.max_ttl_ms)
            .field("max_active", &self.max_active)
            .field("entry_count", &self.entries.len())
            .finish()
    }
}

impl QrInviteStore {
    pub fn new(
        host_id: String,
        host_key_epoch: u64,
        host_identity_pubkey: IdentityPublicKey,
        host_noise_pubkey: [u8; REMOTE_X25519_KEY_LEN],
        max_ttl_ms: u64,
    ) -> Result<Self, SecureError> {
        validate_remote_identifier(&host_id, "hostId")?;
        if max_ttl_ms == 0 || max_ttl_ms > REMOTE_QR_INVITE_MAX_TTL_MS {
            return Err(SecureError::InviteInvalid);
        }
        let noise_zero: bool = host_noise_pubkey
            .ct_eq(&[0u8; REMOTE_X25519_KEY_LEN])
            .into();
        if noise_zero {
            return Err(SecureError::InvalidKey("x25519_public_zero"));
        }
        Ok(Self {
            host_id,
            host_key_epoch,
            host_identity_pubkey,
            host_noise_pubkey,
            max_ttl_ms,
            max_active: MAX_ACTIVE_QR_INVITES,
            high_water_now_ms: 0,
            entries: BTreeMap::new(),
        })
    }

    pub fn with_max_active(mut self, max_active: usize) -> Result<Self, SecureError> {
        if max_active == 0 || max_active > MAX_ACTIVE_QR_INVITES {
            return Err(SecureError::InviteInvalid);
        }
        self.max_active = max_active;
        Ok(self)
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub fn host_key_epoch(&self) -> u64 {
        self.host_key_epoch
    }

    pub fn active_count(&self) -> usize {
        self.entries.len()
    }

    pub fn update_host_keys(
        &mut self,
        new_epoch: u64,
        new_identity_pubkey: IdentityPublicKey,
        new_noise_pubkey: [u8; REMOTE_X25519_KEY_LEN],
    ) -> Result<(), SecureError> {
        if new_epoch <= self.host_key_epoch {
            return Err(SecureError::HostEpochDowngrade);
        }
        let noise_zero: bool = new_noise_pubkey.ct_eq(&[0u8; REMOTE_X25519_KEY_LEN]).into();
        if noise_zero {
            return Err(SecureError::InvalidKey("x25519_public_zero"));
        }
        self.host_key_epoch = new_epoch;
        self.host_identity_pubkey = new_identity_pubkey;
        self.host_noise_pubkey = new_noise_pubkey;
        self.entries.clear();
        Ok(())
    }

    pub fn prune_expired(&mut self, now_ms: u64) {
        let effective_now_ms = now_ms.max(self.high_water_now_ms);
        self.high_water_now_ms = effective_now_ms;
        self.entries
            .retain(|_, entry| entry.expires_at_ms > effective_now_ms);
    }

    pub fn issue_invite(
        &mut self,
        now_ms: u64,
        ttl_ms: u64,
        relay_hint: Option<String>,
    ) -> Result<af_protocol::QrInvitePayload, SecureError> {
        if ttl_ms == 0 || ttl_ms > self.max_ttl_ms {
            return Err(SecureError::InviteInvalid);
        }
        self.prune_expired(now_ms);
        if self.entries.len() >= self.max_active {
            return Err(SecureError::InviteCacheFull);
        }
        let effective_now_ms = self.high_water_now_ms;
        let expires_at_ms = effective_now_ms
            .checked_add(ttl_ms)
            .ok_or(SecureError::CounterExhausted)?;
        let rng = SystemRandom::new();
        let mut id_bytes = [0u8; INVITE_ID_RANDOM_BYTES];
        rng.fill(&mut id_bytes)
            .map_err(|_| SecureError::RngFailed)?;
        let mut secret_bytes = Zeroizing::new([0u8; REMOTE_QR_INVITE_SECRET_MIN_LEN]);
        rng.fill(secret_bytes.as_mut_slice())
            .map_err(|_| SecureError::RngFailed)?;
        let invite_id = format!("qr-{}", hex_encode_lower(&id_bytes));
        let payload = af_protocol::QrInvitePayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: self.host_id.clone(),
            host_key_epoch: self.host_key_epoch,
            host_identity_pubkey: RedactedArray(*self.host_identity_pubkey.as_bytes()),
            host_noise_pubkey: RedactedArray(self.host_noise_pubkey),
            invite_id: invite_id.clone(),
            invite_secret: RedactedBytes(secret_bytes.to_vec()),
            issued_at_ms: effective_now_ms,
            expires_at_ms,
            relay_hint,
        };
        payload.validate()?;
        let secret_hash = Zeroizing::new(sha256_bytes(secret_bytes.as_slice()));
        self.entries.insert(
            invite_id,
            StoredQrInvite {
                secret_hash,
                issued_at_ms: effective_now_ms,
                expires_at_ms,
                consumed: false,
            },
        );
        Ok(payload)
    }

    pub fn consume_invite(
        &mut self,
        invite_id: &str,
        invite_secret: &[u8],
        now_ms: u64,
    ) -> Result<(), SecureError> {
        let effective_now_ms = now_ms.max(self.high_water_now_ms);
        self.high_water_now_ms = effective_now_ms;
        if invite_secret.len() < REMOTE_QR_INVITE_SECRET_MIN_LEN
            || invite_secret.len() > REMOTE_QR_INVITE_SECRET_MAX_LEN
        {
            return Err(SecureError::InviteInvalid);
        }
        let entry = self
            .entries
            .get_mut(invite_id)
            .ok_or(SecureError::InviteInvalid)?;
        let candidate_hash = sha256_bytes(invite_secret);
        let secret_matches: bool = candidate_hash.ct_eq(entry.secret_hash.as_slice()).into();
        if !secret_matches {
            return Err(SecureError::InviteInvalid);
        }
        if entry.consumed {
            return Err(SecureError::InviteReplayed);
        }
        if effective_now_ms >= entry.expires_at_ms {
            return Err(SecureError::InviteExpired);
        }
        if entry.issued_at_ms > effective_now_ms {
            return Err(SecureError::InviteInvalid);
        }
        entry.consumed = true;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInvalidationEvent {
    pub device_id: String,
    pub new_device_key_epoch: u64,
    pub revoked_at_ms: u64,
    pub registry_revocation_seq: u64,
}

#[derive(Debug, Clone)]
pub struct DeviceApprovalRegistry {
    host_id: String,
    host_key_epoch: u64,
    records: BTreeMap<String, ApprovedDeviceRecord>,
    by_noise_key: BTreeMap<[u8; REMOTE_X25519_KEY_LEN], String>,
    by_identity_key: BTreeMap<[u8; REMOTE_P256_PUBKEY_LEN], String>,
    revocation_epoch_counter: u64,
    invalidation_events: Vec<DeviceInvalidationEvent>,
}

impl DeviceApprovalRegistry {
    pub fn new(host_id: String, host_key_epoch: u64) -> Result<Self, SecureError> {
        validate_remote_identifier(&host_id, "hostId")?;
        Ok(Self {
            host_id,
            host_key_epoch,
            records: BTreeMap::new(),
            by_noise_key: BTreeMap::new(),
            by_identity_key: BTreeMap::new(),
            revocation_epoch_counter: 0,
            invalidation_events: Vec::new(),
        })
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub fn host_key_epoch(&self) -> u64 {
        self.host_key_epoch
    }

    pub fn revocation_epoch(&self) -> u64 {
        self.revocation_epoch_counter
    }

    pub fn set_host_key_epoch(&mut self, new_epoch: u64) -> Result<(), SecureError> {
        if new_epoch < self.host_key_epoch {
            return Err(SecureError::HostEpochDowngrade);
        }
        self.host_key_epoch = new_epoch;
        Ok(())
    }

    pub fn seed_approved_device(
        &mut self,
        record: ApprovedDeviceRecord,
    ) -> Result<(), SecureError> {
        if !record.key_protection_level.is_allowed() {
            return Err(SecureError::UnprotectedKeyRejected);
        }
        record.validate()?;
        if self.records.contains_key(&record.device_id) {
            return Err(SecureError::DeviceAlreadyRegistered);
        }
        if self
            .by_noise_key
            .contains_key(record.device_noise_pubkey.as_bytes())
        {
            return Err(SecureError::InvalidKey("duplicate_noise_key"));
        }
        if self
            .by_identity_key
            .contains_key(record.device_identity_pubkey.as_bytes())
        {
            return Err(SecureError::InvalidKey("duplicate_identity_key"));
        }
        self.by_noise_key.insert(
            *record.device_noise_pubkey.as_bytes(),
            record.device_id.clone(),
        );
        self.by_identity_key.insert(
            *record.device_identity_pubkey.as_bytes(),
            record.device_id.clone(),
        );
        self.records.insert(record.device_id.clone(), record);
        Ok(())
    }

    pub fn enroll_device(
        &mut self,
        req: &DeviceEnrollmentRequest,
        invite_store: Option<&mut QrInviteStore>,
        host_grant: &HostEnrollmentGrant,
        now_ms: u64,
        expires_at_ms: Option<u64>,
    ) -> Result<ApprovedDeviceRecord, SecureError> {
        if !req.key_protection_level.is_allowed() {
            return Err(SecureError::UnprotectedKeyRejected);
        }
        req.validate()?;
        if req.host_id != self.host_id {
            return Err(SecureError::HostKeyMismatch);
        }
        if req.host_key_epoch != self.host_key_epoch {
            return Err(SecureError::HostKeyMismatch);
        }
        let max_future_ms = now_ms
            .checked_add(MAX_ENROLLMENT_FUTURE_SKEW_MS)
            .ok_or(SecureError::AuthExpired)?;
        if req.issued_at_ms > max_future_ms {
            return Err(SecureError::AuthExpired);
        }
        if now_ms.saturating_sub(req.issued_at_ms) > MAX_ENROLLMENT_REQUEST_AGE_MS {
            return Err(SecureError::AuthExpired);
        }
        if let Some(exp) = expires_at_ms
            && exp <= now_ms
        {
            return Err(SecureError::DeviceExpired);
        }
        validate_host_grant(host_grant, req.key_protection_level)?;
        if self.records.contains_key(&req.device_id) {
            return Err(SecureError::DeviceAlreadyRegistered);
        }
        if self
            .by_noise_key
            .contains_key(req.device_noise_pubkey.as_bytes())
        {
            return Err(SecureError::InvalidKey("duplicate_noise_key"));
        }
        if self
            .by_identity_key
            .contains_key(req.device_identity_pubkey.as_bytes())
        {
            return Err(SecureError::InvalidKey("duplicate_identity_key"));
        }
        let device_identity = IdentityPublicKey::from_bytes(req.device_identity_pubkey.as_bytes())?;
        let proof_transcript = device_enrollment_proof_transcript(req)?;
        device_identity.verify(&proof_transcript, req.proof_signature.as_slice())?;

        let approved_by = match &req.approval {
            DeviceEnrollmentApproval::QrInvite {
                invite_id,
                invite_secret,
            } => {
                let approved_by = format!("qr:{invite_id}");
                validate_remote_identifier(&approved_by, "approvedBy")?;
                let store = invite_store.ok_or(SecureError::InviteInvalid)?;
                if store.host_id() != self.host_id || store.host_key_epoch() != self.host_key_epoch
                {
                    return Err(SecureError::HostKeyMismatch);
                }
                store.consume_invite(invite_id, invite_secret.as_slice(), now_ms)?;
                approved_by
            }
            DeviceEnrollmentApproval::ApprovedDevice {
                approver_device_id,
                approver_key_epoch,
                approver_signature,
            } => {
                let approver = self
                    .records
                    .get(approver_device_id)
                    .ok_or(SecureError::EnrollmentUnauthorized)?;
                if approver.revoked_at_ms.is_some() {
                    return Err(SecureError::DeviceRevoked);
                }
                if !approver.is_active(now_ms) {
                    return Err(SecureError::DeviceExpired);
                }
                if approver.device_key_epoch != *approver_key_epoch {
                    return Err(SecureError::DeviceEpochMismatch);
                }
                if !approver.can_approve_enrollments {
                    return Err(SecureError::EnrollmentUnauthorized);
                }
                if !approver.key_protection_level.is_allowed() {
                    return Err(SecureError::UnprotectedKeyRejected);
                }
                if !scope_within_ceiling(&host_grant.permission_scope, &approver.permission_scope) {
                    return Err(SecureError::EnrollmentUnauthorized);
                }
                let granted_scope = host_grant.project_scope();
                let approver_scope = ProjectAccessScope::from_parts(
                    approver.allowed_project_ids.iter().cloned(),
                    approver.project_scope_restricted,
                );
                if !granted_scope.is_within_ceiling(&approver_scope) {
                    return Err(SecureError::EnrollmentUnauthorized);
                }
                let approver_identity =
                    IdentityPublicKey::from_bytes(approver.device_identity_pubkey.as_bytes())?;
                let approval_transcript = device_enrollment_approval_transcript(
                    req,
                    approver_device_id,
                    *approver_key_epoch,
                    expires_at_ms,
                )?;
                approver_identity.verify(&approval_transcript, approver_signature.as_slice())?;
                approver_device_id.clone()
            }
        };

        let record = ApprovedDeviceRecord {
            device_id: req.device_id.clone(),
            device_key_epoch: 1,
            device_identity_pubkey: req.device_identity_pubkey,
            device_noise_pubkey: req.device_noise_pubkey,
            key_protection_level: req.key_protection_level,
            permission_scope: host_grant.permission_scope.clone(),
            can_approve_enrollments: host_grant.can_enroll_devices,
            allowed_project_ids: host_grant.allowed_project_ids.clone(),
            project_scope_restricted: host_grant.project_scope().is_restricted(),
            approved_by,
            approved_at_ms: now_ms,
            expires_at_ms,
            revoked_at_ms: None,
        };
        record.validate()?;
        self.by_noise_key.insert(
            *record.device_noise_pubkey.as_bytes(),
            record.device_id.clone(),
        );
        self.by_identity_key.insert(
            *record.device_identity_pubkey.as_bytes(),
            record.device_id.clone(),
        );
        self.records
            .insert(record.device_id.clone(), record.clone());
        Ok(record)
    }

    pub fn grant_enrollment_authority(
        &mut self,
        device_id: &str,
        allowed: bool,
    ) -> Result<(), SecureError> {
        let record = self
            .records
            .get_mut(device_id)
            .ok_or(SecureError::DeviceNotFound)?;
        if record.revoked_at_ms.is_some() {
            return Err(SecureError::DeviceRevoked);
        }
        if allowed && record.key_protection_level == KeyProtectionLevel::WebNonExtractableSubtle {
            return Err(SecureError::EnrollmentUnauthorized);
        }
        record.can_approve_enrollments = allowed;
        Ok(())
    }

    pub fn revoke_device(
        &mut self,
        device_id: &str,
        revoked_at_ms: u64,
    ) -> Result<DeviceInvalidationEvent, SecureError> {
        self.revoke_device_with(device_id, revoked_at_ms, |_| {})
    }

    pub fn revoke_device_with<F>(
        &mut self,
        device_id: &str,
        revoked_at_ms: u64,
        on_revoke: F,
    ) -> Result<DeviceInvalidationEvent, SecureError>
    where
        F: FnOnce(&DeviceInvalidationEvent),
    {
        let record = self
            .records
            .get_mut(device_id)
            .ok_or(SecureError::DeviceNotFound)?;
        let next_device_epoch = record
            .device_key_epoch
            .checked_add(1)
            .ok_or(SecureError::CounterExhausted)?;
        let next_registry_seq = self
            .revocation_epoch_counter
            .checked_add(1)
            .ok_or(SecureError::CounterExhausted)?;
        let ts = record.revoked_at_ms.unwrap_or(revoked_at_ms);
        record.revoked_at_ms = Some(ts);
        record.device_key_epoch = next_device_epoch;
        record.can_approve_enrollments = false;
        self.revocation_epoch_counter = next_registry_seq;
        let event = DeviceInvalidationEvent {
            device_id: record.device_id.clone(),
            new_device_key_epoch: next_device_epoch,
            revoked_at_ms: ts,
            registry_revocation_seq: next_registry_seq,
        };
        self.invalidation_events.push(event.clone());
        on_revoke(&event);
        Ok(event)
    }

    pub fn drain_invalidations(&mut self) -> Vec<DeviceInvalidationEvent> {
        std::mem::take(&mut self.invalidation_events)
    }

    pub fn get(&self, device_id: &str) -> Option<&ApprovedDeviceRecord> {
        self.records.get(device_id)
    }

    pub fn records(&self) -> impl Iterator<Item = &ApprovedDeviceRecord> {
        self.records.values()
    }

    pub fn verify_device_binding(
        &self,
        device_id: &str,
        device_key_epoch: u64,
        identity_pubkey: &IdentityPublicKey,
        noise_pubkey: &[u8; REMOTE_X25519_KEY_LEN],
        now_ms: u64,
    ) -> Result<&ApprovedDeviceRecord, SecureError> {
        let record = self
            .records
            .get(device_id)
            .ok_or(SecureError::DeviceNotFound)?;
        if record.revoked_at_ms.is_some() {
            return Err(SecureError::DeviceRevoked);
        }
        if !record.is_active(now_ms) {
            return Err(SecureError::DeviceExpired);
        }
        if record.device_key_epoch != device_key_epoch {
            return Err(SecureError::DeviceEpochMismatch);
        }
        if !record.key_protection_level.is_allowed() {
            return Err(SecureError::UnprotectedKeyRejected);
        }
        let stored_identity =
            IdentityPublicKey::from_bytes(record.device_identity_pubkey.as_bytes())?;
        if !stored_identity.ct_eq(identity_pubkey) {
            return Err(SecureError::AuthBindingMismatch("deviceIdentityPubkey"));
        }
        let noise_matches: bool = record
            .device_noise_pubkey
            .as_bytes()
            .ct_eq(noise_pubkey)
            .into();
        if !noise_matches {
            return Err(SecureError::NoiseKeyMismatch);
        }
        Ok(record)
    }

    pub fn verify_resume_allowed(
        &self,
        device_id: &str,
        device_key_epoch: u64,
        now_ms: u64,
    ) -> Result<&ApprovedDeviceRecord, SecureError> {
        let record = self
            .records
            .get(device_id)
            .ok_or(SecureError::DeviceNotFound)?;
        if record.revoked_at_ms.is_some() {
            return Err(SecureError::DeviceRevoked);
        }
        if !record.is_active(now_ms) {
            return Err(SecureError::DeviceExpired);
        }
        if record.device_key_epoch != device_key_epoch {
            return Err(SecureError::DeviceEpochMismatch);
        }
        Ok(record)
    }
}

#[derive(Debug, Default, Clone)]
pub struct HostKeyPinStore {
    pins: BTreeMap<String, HostPin>,
}

impl HostKeyPinStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pin_initial(&mut self, pin: HostPin) -> Result<(), SecureError> {
        validate_remote_identifier(&pin.host_id, "hostId")?;
        let noise_zero: bool = pin
            .noise_static_public_key
            .ct_eq(&[0u8; REMOTE_X25519_KEY_LEN])
            .into();
        if noise_zero {
            return Err(SecureError::InvalidKey("x25519_public_zero"));
        }
        if let Some(existing) = self.pins.get(&pin.host_id) {
            let same_identity = existing.identity_public_key.ct_eq(&pin.identity_public_key);
            let same_noise: bool = existing
                .noise_static_public_key
                .ct_eq(&pin.noise_static_public_key)
                .into();
            if existing.host_key_epoch == pin.host_key_epoch && same_identity && same_noise {
                return Ok(());
            }
            return Err(SecureError::HostKeyMismatch);
        }
        self.pins.insert(pin.host_id.clone(), pin);
        Ok(())
    }

    pub fn get(&self, host_id: &str) -> Option<&HostPin> {
        self.pins.get(host_id)
    }

    pub fn verify_discovered_host(
        &self,
        host_id: &str,
        host_key_epoch: u64,
        identity_pubkey: &IdentityPublicKey,
        noise_pubkey: &[u8; REMOTE_X25519_KEY_LEN],
    ) -> Result<(), SecureError> {
        let pin = self.pins.get(host_id).ok_or(SecureError::HostKeyMismatch)?;
        if host_key_epoch < pin.host_key_epoch {
            return Err(SecureError::HostEpochDowngrade);
        }
        if host_key_epoch != pin.host_key_epoch {
            return Err(SecureError::HostKeyMismatch);
        }
        if !pin.identity_public_key.ct_eq(identity_pubkey) {
            return Err(SecureError::HostKeyMismatch);
        }
        let noise_ok: bool = pin.noise_static_public_key.ct_eq(noise_pubkey).into();
        if !noise_ok {
            return Err(SecureError::HostKeyMismatch);
        }
        Ok(())
    }

    pub fn verify_directory_entry(
        &self,
        entry: &ControlPlaneDirectoryEntry,
    ) -> Result<(), SecureError> {
        entry.validate()?;
        let pin = self
            .pins
            .get(&entry.host_id)
            .ok_or(SecureError::HostKeyMismatch)?;
        if entry.host_key_epoch < pin.host_key_epoch {
            return Err(SecureError::HostEpochDowngrade);
        }
        if entry.host_key_epoch != pin.host_key_epoch {
            return Err(SecureError::HostKeyMismatch);
        }
        let expected_fp =
            host_key_fingerprint(&pin.identity_public_key, &pin.noise_static_public_key);
        let fp_match: bool = expected_fp
            .as_bytes()
            .ct_eq(entry.key_fingerprint.as_bytes())
            .into();
        if !fp_match {
            return Err(SecureError::HostKeyMismatch);
        }
        Ok(())
    }

    pub fn apply_rotation(
        &mut self,
        cert: &HostKeyRotationCertificate,
    ) -> Result<HostPin, SecureError> {
        let pin = self
            .pins
            .get(&cert.host_id)
            .ok_or(SecureError::HostKeyMismatch)?;
        if cert.prev_host_key_epoch < pin.host_key_epoch {
            return Err(SecureError::HostEpochDowngrade);
        }
        if cert.new_host_key_epoch <= pin.host_key_epoch {
            return Err(SecureError::HostEpochDowngrade);
        }
        if cert.prev_host_key_epoch != pin.host_key_epoch {
            return Err(SecureError::HostKeyRotationInvalid("prev_epoch_mismatch"));
        }
        if pin.host_key_epoch.checked_add(1) != Some(cert.new_host_key_epoch) {
            return Err(SecureError::HostKeyRotationInvalid("non_monotonic_epoch"));
        }
        cert.validate()
            .map_err(|_| SecureError::HostKeyRotationInvalid("invalid_certificate"))?;
        let new_identity = IdentityPublicKey::from_bytes(cert.new_host_identity_pubkey.as_bytes())?;
        if new_identity.ct_eq(&pin.identity_public_key) {
            return Err(SecureError::HostKeyRotationInvalid(
                "unchanged_identity_key",
            ));
        }
        let old_transcript = host_key_rotation_transcript(
            cert,
            &pin.identity_public_key,
            HostKeyRotationRole::OldKey,
        )?;
        let new_transcript = host_key_rotation_transcript(
            cert,
            &pin.identity_public_key,
            HostKeyRotationRole::NewKey,
        )?;
        pin.identity_public_key
            .verify(&old_transcript, cert.old_key_signature.as_slice())
            .map_err(|_| SecureError::HostKeyRotationInvalid("old_signature_invalid"))?;
        new_identity
            .verify(&new_transcript, cert.new_key_signature.as_slice())
            .map_err(|_| SecureError::HostKeyRotationInvalid("new_signature_invalid"))?;
        let next_pin = HostPin::new(
            cert.host_id.clone(),
            cert.new_host_key_epoch,
            new_identity,
            *cert.new_host_noise_pubkey.as_bytes(),
        )?;
        self.pins.insert(cert.host_id.clone(), next_pin.clone());
        Ok(next_pin)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DualSignatureError {
    OwnerEqualsPm,
    ProjectMismatch,
    EstopEpochMismatch,
    PlanIdMismatch,
    PlanShaMismatch,
    CommitShaMismatch,
    LeaseExceedsPlanExpiry,
    ExecutorNotApproved,
    PlanOrLeaseInvalid,
    PlanTranscriptInvalid,
    PlanSignatureInvalid,
    LeaseTranscriptInvalid,
    LeaseSignatureInvalid,
}

pub fn verify_dual_signed_plan_and_lease(
    owner_pub: &IdentityPublicKey,
    pm_pub: &IdentityPublicKey,
    plan: &OwnerApprovedPlan,
    lease: &WorkerTaskLease,
    expected_project_id: &str,
    current_estop_epoch: u64,
    now_ms: u64,
) -> Result<(), DualSignatureError> {
    if owner_pub.ct_eq(pm_pub) {
        return Err(DualSignatureError::OwnerEqualsPm);
    }
    plan.enforce_lease_within_plan(lease, expected_project_id, current_estop_epoch, now_ms)
        .map_err(|err| match err {
            HybridWorkerError::PlanProjectMismatch => DualSignatureError::ProjectMismatch,
            HybridWorkerError::EstopEpochMismatch { .. } => DualSignatureError::EstopEpochMismatch,
            HybridWorkerError::PlanIdMismatch => DualSignatureError::PlanIdMismatch,
            HybridWorkerError::PlanShaMismatch => DualSignatureError::PlanShaMismatch,
            HybridWorkerError::CommitShaMismatch => DualSignatureError::CommitShaMismatch,
            HybridWorkerError::LeaseExceedsPlanExpiry { .. } => {
                DualSignatureError::LeaseExceedsPlanExpiry
            }
            HybridWorkerError::ExecutorNotApprovedForPlan(_) => {
                DualSignatureError::ExecutorNotApproved
            }
            _ => DualSignatureError::PlanOrLeaseInvalid,
        })?;
    let plan_tx = owner_approved_plan_signing_transcript(plan)
        .map_err(|_| DualSignatureError::PlanTranscriptInvalid)?;
    owner_pub
        .verify(&plan_tx, plan.signature.as_slice())
        .map_err(|_| DualSignatureError::PlanSignatureInvalid)?;
    let lease_tx = worker_task_lease_signing_transcript(lease)
        .map_err(|_| DualSignatureError::LeaseTranscriptInvalid)?;
    pm_pub
        .verify(&lease_tx, lease.pm_host_signature.as_slice())
        .map_err(|_| DualSignatureError::LeaseSignatureInvalid)?;
    Ok(())
}

pub fn verify_dual_signed_cloud_plan_and_lease(
    owner_pub: &IdentityPublicKey,
    pm_pub: &IdentityPublicKey,
    plan: &af_protocol::hybrid_worker::OwnerApprovedCloudPlan,
    lease: &af_protocol::hybrid_worker::CloudWebTaskLease,
    expected_project_id: &str,
    current_estop_epoch: u64,
    now_ms: u64,
) -> Result<(), DualSignatureError> {
    if owner_pub.ct_eq(pm_pub) {
        return Err(DualSignatureError::OwnerEqualsPm);
    }
    plan.enforce_lease_within_plan(lease, expected_project_id, current_estop_epoch, now_ms)
        .map_err(|err| match err {
            HybridWorkerError::PlanProjectMismatch => DualSignatureError::ProjectMismatch,
            HybridWorkerError::EstopEpochMismatch { .. } => DualSignatureError::EstopEpochMismatch,
            HybridWorkerError::PlanIdMismatch => DualSignatureError::PlanIdMismatch,
            HybridWorkerError::PlanShaMismatch => DualSignatureError::PlanShaMismatch,
            HybridWorkerError::CommitShaMismatch => DualSignatureError::CommitShaMismatch,
            HybridWorkerError::LeaseExceedsPlanExpiry { .. } => {
                DualSignatureError::LeaseExceedsPlanExpiry
            }
            HybridWorkerError::CloudExecutorNotApprovedForPlan(_) => {
                DualSignatureError::ExecutorNotApproved
            }
            _ => DualSignatureError::PlanOrLeaseInvalid,
        })?;
    let plan_tx = af_protocol::hybrid_worker::owner_approved_cloud_plan_signing_transcript(plan)
        .map_err(|_| DualSignatureError::PlanTranscriptInvalid)?;
    owner_pub
        .verify(&plan_tx, plan.signature.as_slice())
        .map_err(|_| DualSignatureError::PlanSignatureInvalid)?;
    let lease_tx = af_protocol::hybrid_worker::cloud_web_task_lease_signing_transcript(lease)
        .map_err(|_| DualSignatureError::LeaseTranscriptInvalid)?;
    pm_pub
        .verify(&lease_tx, lease.pm_host_signature.as_slice())
        .map_err(|_| DualSignatureError::LeaseSignatureInvalid)?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceIntegrityError {
    InvalidHeader,
    ChunkLengthMismatch,
    ChunkDigestMismatch,
    FileDigestMismatch,
}

pub fn verify_evidence_chunk_integrity(
    header: &ChunkedEvidenceHeader,
    chunk_body: &[u8],
) -> Result<(), EvidenceIntegrityError> {
    header
        .validate()
        .map_err(|_| EvidenceIntegrityError::InvalidHeader)?;
    if chunk_body.len() != header.chunk_bytes as usize {
        return Err(EvidenceIntegrityError::ChunkLengthMismatch);
    }
    let actual_hex = hex_encode_lower(&sha256_bytes(chunk_body));
    let chunk_match: bool = actual_hex
        .as_bytes()
        .ct_eq(header.chunk_sha256.as_bytes())
        .into();
    if !chunk_match {
        return Err(EvidenceIntegrityError::ChunkDigestMismatch);
    }
    if header.total_chunks == 1 {
        let file_match: bool = actual_hex
            .as_bytes()
            .ct_eq(header.file_sha256.as_bytes())
            .into();
        if !file_match {
            return Err(EvidenceIntegrityError::FileDigestMismatch);
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QaWorkerIdentityPosture {
    pub dedicated_account: bool,
    pub has_personal_ssh_keys: bool,
    pub has_signing_identities: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QaWorkerPostureError {
    SharedAccountForbidden,
    PersonalSshKeysForbidden,
    SigningIdentitiesForbidden,
}

pub fn enforce_qa_worker_isolation(
    posture: &QaWorkerIdentityPosture,
) -> Result<(), QaWorkerPostureError> {
    if !posture.dedicated_account {
        return Err(QaWorkerPostureError::SharedAccountForbidden);
    }
    if posture.has_personal_ssh_keys {
        return Err(QaWorkerPostureError::PersonalSshKeysForbidden);
    }
    if posture.has_signing_identities {
        return Err(QaWorkerPostureError::SigningIdentitiesForbidden);
    }
    Ok(())
}
