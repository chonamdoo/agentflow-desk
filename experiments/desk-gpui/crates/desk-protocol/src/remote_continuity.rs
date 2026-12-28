use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use af_protocol::{
    HostKeyRotationCertificate, REMOTE_P256_PUBKEY_LEN, REMOTE_P256_SIG_LEN,
    REMOTE_REKEY_AFTER_BYTES, REMOTE_REKEY_AFTER_MESSAGES, REMOTE_REKEY_AFTER_SECS,
    REMOTE_RESUMPTION_TICKET_TTL_SECS, REMOTE_TICKET_ID_LEN, REMOTE_X25519_KEY_LEN,
    validate_remote_identifier,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::digest::sha256_hex;

pub const HOST_ROTATE_DOMAIN: &[u8] = b"nara-remote-host-rotate-v1\0";
pub const HOST_FINGERPRINT_DOMAIN: &[u8] = b"nara-remote-host-fp-v1\0";
pub const SEC1_UNCOMPRESSED_PREFIX: u8 = 0x04;
pub const DEFAULT_LAN_DWELL_MS: u64 = 2_000;
pub const DEFAULT_RESUME_TICKET_TTL_MS: u64 = REMOTE_RESUMPTION_TICKET_TTL_SECS * 1_000;
pub const DEFAULT_REKEY_AFTER_MS: u64 = REMOTE_REKEY_AFTER_SECS * 1_000;
pub const DEFAULT_MAX_CONSUMED_TICKETS: usize = 1_024;
pub const DEFAULT_MAX_PENDING_TICKETS: usize = 64;

const P256_P: [u64; 4] = [
    0xffff_ffff_ffff_ffff,
    0x0000_0000_ffff_ffff,
    0x0000_0000_0000_0000,
    0xffff_ffff_0000_0001,
];

const P256_B: [u64; 4] = [
    0x3bce_3c3e_27d2_604b,
    0x651d_06b0_cc53_b0f6,
    0xb3eb_bd55_7698_86bc,
    0x5ac6_35d8_aa3a_93e7,
];

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RemoteContinuityError {
    #[error("remote continuity adapter is disabled")]
    Disabled,
    #[error("plaintext fallback is forbidden")]
    PlaintextFallbackForbidden,
    #[error("invalid remote continuity config: {0}")]
    InvalidConfig(&'static str),
    #[error("invalid identifier: {0}")]
    InvalidIdentifier(&'static str),
    #[error("invalid host identity key: {0}")]
    InvalidHostIdentityKey(&'static str),
    #[error("invalid host noise key: {0}")]
    InvalidHostNoiseKey(&'static str),
    #[error("host key is not pinned")]
    HostNotPinned,
    #[error("host key mismatch")]
    HostKeyMismatch,
    #[error("host key epoch downgrade")]
    HostEpochDowngrade,
    #[error("invalid host key rotation: {0}")]
    HostRotationInvalid(&'static str),
    #[error("device has been revoked")]
    DeviceRevoked,
    #[error("candidate route is not authenticated")]
    CandidateNotAuthenticated,
    #[error("lan dwell incomplete: {elapsed_ms}ms < {required_ms}ms")]
    LanDwellIncomplete { elapsed_ms: u64, required_ms: u64 },
    #[error("stale route generation: provided {provided}, active {active}")]
    StaleGeneration { provided: u64, active: u64 },
    #[error("clock rollback detected: observed {observed_ms}ms < high-water {high_water_ms}ms")]
    ClockRollback {
        observed_ms: u64,
        high_water_ms: u64,
    },
    #[error("rekey required: {0:?}")]
    RekeyRequired(RekeyReason),
    #[error("0-RTT write requests are forbidden during resume")]
    ZeroRttWriteForbidden,
    #[error("new noise handshake must complete before consuming resume ticket")]
    HandshakeNotCompleted,
    #[error("resume ticket not found")]
    TicketNotFound,
    #[error("resume ticket expired")]
    TicketExpired,
    #[error("resume ticket already consumed")]
    TicketReplayed,
    #[error("resume ticket mismatch: {0}")]
    TicketMismatch(&'static str),
    #[error("resume ticket store is full")]
    TicketStoreFull,
    #[error("invalid resume ticket: {0}")]
    TicketInvalid(&'static str),
    #[error("permission recheck required before advancing cursor")]
    PermissionRecheckRequired,
    #[error("permission epoch mismatch: expected {expected}, actual {actual}")]
    PermissionEpochMismatch { expected: u64, actual: u64 },
    #[error("invalid cursor format")]
    InvalidCursor,
    #[error("cursor regression detected")]
    CursorRegression,
    #[error("counter overflow")]
    CounterOverflow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteContinuityConfig {
    pub enabled: bool,
    pub lan_dwell_ms: u64,
    pub resume_ticket_ttl_ms: u64,
    pub rekey_after_ms: u64,
    pub rekey_after_bytes: u64,
    pub rekey_after_messages: u64,
    pub max_consumed_tickets: usize,
    pub max_pending_tickets: usize,
    pub allow_plaintext_fallback: bool,
}

impl Default for RemoteContinuityConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            lan_dwell_ms: DEFAULT_LAN_DWELL_MS,
            resume_ticket_ttl_ms: DEFAULT_RESUME_TICKET_TTL_MS,
            rekey_after_ms: DEFAULT_REKEY_AFTER_MS,
            rekey_after_bytes: REMOTE_REKEY_AFTER_BYTES,
            rekey_after_messages: REMOTE_REKEY_AFTER_MESSAGES,
            max_consumed_tickets: DEFAULT_MAX_CONSUMED_TICKETS,
            max_pending_tickets: DEFAULT_MAX_PENDING_TICKETS,
            allow_plaintext_fallback: false,
        }
    }
}

impl RemoteContinuityConfig {
    pub fn validate(&self) -> Result<(), RemoteContinuityError> {
        if self.allow_plaintext_fallback {
            return Err(RemoteContinuityError::PlaintextFallbackForbidden);
        }
        if self.lan_dwell_ms < DEFAULT_LAN_DWELL_MS {
            return Err(RemoteContinuityError::InvalidConfig("lan_dwell_ms"));
        }
        if self.resume_ticket_ttl_ms == 0
            || self.resume_ticket_ttl_ms > DEFAULT_RESUME_TICKET_TTL_MS
        {
            return Err(RemoteContinuityError::InvalidConfig("resume_ticket_ttl_ms"));
        }
        if self.rekey_after_ms == 0 || self.rekey_after_ms > DEFAULT_REKEY_AFTER_MS {
            return Err(RemoteContinuityError::InvalidConfig("rekey_after_ms"));
        }
        if self.rekey_after_bytes == 0 || self.rekey_after_bytes > REMOTE_REKEY_AFTER_BYTES {
            return Err(RemoteContinuityError::InvalidConfig("rekey_after_bytes"));
        }
        if self.rekey_after_messages == 0 || self.rekey_after_messages > REMOTE_REKEY_AFTER_MESSAGES
        {
            return Err(RemoteContinuityError::InvalidConfig("rekey_after_messages"));
        }
        if self.max_consumed_tickets == 0 {
            return Err(RemoteContinuityError::InvalidConfig("max_consumed_tickets"));
        }
        if self.max_pending_tickets == 0 {
            return Err(RemoteContinuityError::InvalidConfig("max_pending_tickets"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceTrustState {
    Trusted,
    Revoked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerWorkState {
    Idle,
    Running,
    AbortRequested,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogicalSessionState {
    Disconnected,
    Establishing,
    Active,
    Suspended,
    Terminated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhysicalSocketState {
    Closed,
    Connecting,
    Open,
    Lost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisconnectKind {
    TransportLost,
    DeviceRevoked,
    UserAbort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct DisconnectEffects {
    pub kind: DisconnectKind,
    pub clear_cursors: bool,
    pub clear_tickets: bool,
    pub clear_routes: bool,
    pub hold_mobile_devices: bool,
    pub invoke_af_abort: bool,
    pub close_physical_socket: bool,
    pub terminate_logical_session: bool,
    pub revoke_device_trust: bool,
}

fn ct_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_all_zero(bytes: &[u8]) -> bool {
    bytes.iter().fold(0u8, |acc, &b| acc | b) == 0
}

fn read_be_u256(bytes: &[u8]) -> [u64; 4] {
    [
        u64::from_be_bytes([
            bytes[24], bytes[25], bytes[26], bytes[27], bytes[28], bytes[29], bytes[30], bytes[31],
        ]),
        u64::from_be_bytes([
            bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22], bytes[23],
        ]),
        u64::from_be_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ]),
        u64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]),
    ]
}

fn u256_lt(a: [u64; 4], b: [u64; 4]) -> bool {
    for idx in (0..4).rev() {
        if a[idx] != b[idx] {
            return a[idx] < b[idx];
        }
    }
    false
}

fn u256_sub_raw(a: [u64; 4], b: [u64; 4]) -> ([u64; 4], bool) {
    let mut out = [0u64; 4];
    let mut borrow = 0u128;
    for idx in 0..4 {
        let lhs = u128::from(a[idx]);
        let rhs = u128::from(b[idx]) + borrow;
        if lhs >= rhs {
            out[idx] = (lhs - rhs) as u64;
            borrow = 0;
        } else {
            out[idx] = ((1u128 << 64) + lhs - rhs) as u64;
            borrow = 1;
        }
    }
    (out, borrow != 0)
}

fn u256_add_mod_p(a: [u64; 4], b: [u64; 4]) -> [u64; 4] {
    let mut sum = [0u64; 4];
    let mut carry = 0u128;
    for idx in 0..4 {
        let total = u128::from(a[idx]) + u128::from(b[idx]) + carry;
        sum[idx] = total as u64;
        carry = total >> 64;
    }
    if carry != 0 || !u256_lt(sum, P256_P) {
        let (reduced, _) = u256_sub_raw(sum, P256_P);
        reduced
    } else {
        sum
    }
}

fn u256_sub_mod_p(a: [u64; 4], b: [u64; 4]) -> [u64; 4] {
    let (diff, borrow) = u256_sub_raw(a, b);
    if borrow {
        let mut out = [0u64; 4];
        let mut carry = 0u128;
        for idx in 0..4 {
            let total = u128::from(diff[idx]) + u128::from(P256_P[idx]) + carry;
            out[idx] = total as u64;
            carry = total >> 64;
        }
        out
    } else {
        diff
    }
}

fn u256_mul_mod_p(a: [u64; 4], b: [u64; 4]) -> [u64; 4] {
    let mut acc = [0u64; 4];
    for limb_idx in (0..4).rev() {
        for bit in (0..64).rev() {
            acc = u256_add_mod_p(acc, acc);
            if ((b[limb_idx] >> bit) & 1) == 1 {
                acc = u256_add_mod_p(acc, a);
            }
        }
    }
    acc
}

fn is_on_p256_curve(x: [u64; 4], y: [u64; 4]) -> bool {
    if !u256_lt(x, P256_P) || !u256_lt(y, P256_P) {
        return false;
    }
    let y2 = u256_mul_mod_p(y, y);
    let x2 = u256_mul_mod_p(x, x);
    let x3 = u256_mul_mod_p(x2, x);
    let two_x = u256_add_mod_p(x, x);
    let three_x = u256_add_mod_p(two_x, x);
    let rhs = u256_add_mod_p(u256_sub_mod_p(x3, three_x), P256_B);
    y2 == rhs
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HostIdentityKey([u8; REMOTE_P256_PUBKEY_LEN]);

impl HostIdentityKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, RemoteContinuityError> {
        let arr: [u8; REMOTE_P256_PUBKEY_LEN] = bytes
            .try_into()
            .map_err(|_| RemoteContinuityError::InvalidHostIdentityKey("length"))?;
        if arr[0] != SEC1_UNCOMPRESSED_PREFIX {
            return Err(RemoteContinuityError::InvalidHostIdentityKey("prefix"));
        }
        let x = read_be_u256(&arr[1..33]);
        let y = read_be_u256(&arr[33..65]);
        if !u256_lt(x, P256_P) || !u256_lt(y, P256_P) {
            return Err(RemoteContinuityError::InvalidHostIdentityKey(
                "coordinate_out_of_range",
            ));
        }
        if !is_on_p256_curve(x, y) {
            return Err(RemoteContinuityError::InvalidHostIdentityKey("off_curve"));
        }
        Ok(Self(arr))
    }

    pub const fn as_bytes(&self) -> &[u8; REMOTE_P256_PUBKEY_LEN] {
        &self.0
    }

    pub fn ct_eq(&self, other: &Self) -> bool {
        ct_eq_bytes(&self.0, &other.0)
    }
}

impl fmt::Debug for HostIdentityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostIdentityKey")
            .field("len", &self.0.len())
            .finish()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HostNoiseKey([u8; REMOTE_X25519_KEY_LEN]);

impl HostNoiseKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, RemoteContinuityError> {
        let arr: [u8; REMOTE_X25519_KEY_LEN] = bytes
            .try_into()
            .map_err(|_| RemoteContinuityError::InvalidHostNoiseKey("length"))?;
        if is_all_zero(&arr) {
            return Err(RemoteContinuityError::InvalidHostNoiseKey("all_zero"));
        }
        Ok(Self(arr))
    }

    pub const fn as_bytes(&self) -> &[u8; REMOTE_X25519_KEY_LEN] {
        &self.0
    }

    pub fn ct_eq(&self, other: &Self) -> bool {
        ct_eq_bytes(&self.0, &other.0)
    }
}

impl fmt::Debug for HostNoiseKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostNoiseKey")
            .field("len", &self.0.len())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKeyPin {
    pub host_id: String,
    pub host_key_epoch: u64,
    pub identity_key: HostIdentityKey,
    pub noise_key: HostNoiseKey,
}

impl HostKeyPin {
    pub fn new(
        host_id: String,
        host_key_epoch: u64,
        identity_key: HostIdentityKey,
        noise_key: HostNoiseKey,
    ) -> Result<Self, RemoteContinuityError> {
        validate_remote_identifier(&host_id, "hostId")
            .map_err(|_| RemoteContinuityError::InvalidIdentifier("hostId"))?;
        Ok(Self {
            host_id,
            host_key_epoch,
            identity_key,
            noise_key,
        })
    }

    pub fn fingerprint_hex(&self) -> String {
        let mut buf = Vec::with_capacity(
            HOST_FINGERPRINT_DOMAIN.len() + REMOTE_P256_PUBKEY_LEN + REMOTE_X25519_KEY_LEN,
        );
        buf.extend_from_slice(HOST_FINGERPRINT_DOMAIN);
        buf.extend_from_slice(self.identity_key.as_bytes());
        buf.extend_from_slice(self.noise_key.as_bytes());
        sha256_hex(&buf)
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

pub fn host_key_rotation_transcript(
    cert: &HostKeyRotationCertificate,
    prev_host_identity_key: &HostIdentityKey,
    role: HostKeyRotationRole,
) -> Result<Vec<u8>, RemoteContinuityError> {
    validate_remote_identifier(&cert.host_id, "hostId")
        .map_err(|_| RemoteContinuityError::InvalidIdentifier("hostId"))?;
    let host_len = u16::try_from(cert.host_id.len())
        .map_err(|_| RemoteContinuityError::HostRotationInvalid("host_id_len"))?;
    let mut out = Vec::with_capacity(280);
    out.extend_from_slice(HOST_ROTATE_DOMAIN);
    out.extend_from_slice(role.tag());
    out.push(cert.protocol_version);
    out.extend_from_slice(&host_len.to_be_bytes());
    out.extend_from_slice(cert.host_id.as_bytes());
    out.extend_from_slice(&cert.prev_host_key_epoch.to_be_bytes());
    out.extend_from_slice(&cert.new_host_key_epoch.to_be_bytes());
    out.extend_from_slice(prev_host_identity_key.as_bytes());
    out.extend_from_slice(cert.new_host_identity_pubkey.as_bytes());
    out.extend_from_slice(cert.new_host_noise_pubkey.as_bytes());
    out.extend_from_slice(&cert.issued_at_ms.to_be_bytes());
    Ok(out)
}

pub trait HostSignatureVerifier {
    fn verify_p256_sha256(
        &self,
        public_key: &HostIdentityKey,
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), RemoteContinuityError>;
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct HostKeyPinStore {
    pins: BTreeMap<String, HostKeyPin>,
}

impl HostKeyPinStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pin_initial(&mut self, pin: HostKeyPin) -> Result<(), RemoteContinuityError> {
        validate_remote_identifier(&pin.host_id, "hostId")
            .map_err(|_| RemoteContinuityError::InvalidIdentifier("hostId"))?;
        if let Some(existing) = self.pins.get(&pin.host_id) {
            if existing.host_key_epoch == pin.host_key_epoch
                && existing.identity_key.ct_eq(&pin.identity_key)
                && existing.noise_key.ct_eq(&pin.noise_key)
            {
                return Ok(());
            }
            return Err(RemoteContinuityError::HostKeyMismatch);
        }
        self.pins.insert(pin.host_id.clone(), pin);
        Ok(())
    }

    pub fn get(&self, host_id: &str) -> Option<&HostKeyPin> {
        self.pins.get(host_id)
    }

    pub fn verify_host(
        &self,
        host_id: &str,
        host_key_epoch: u64,
        identity_key: &HostIdentityKey,
        noise_key: &HostNoiseKey,
    ) -> Result<(), RemoteContinuityError> {
        let pin = self
            .pins
            .get(host_id)
            .ok_or(RemoteContinuityError::HostNotPinned)?;
        if host_key_epoch < pin.host_key_epoch {
            return Err(RemoteContinuityError::HostEpochDowngrade);
        }
        if host_key_epoch != pin.host_key_epoch {
            return Err(RemoteContinuityError::HostKeyMismatch);
        }
        if !pin.identity_key.ct_eq(identity_key) {
            return Err(RemoteContinuityError::HostKeyMismatch);
        }
        if !pin.noise_key.ct_eq(noise_key) {
            return Err(RemoteContinuityError::HostKeyMismatch);
        }
        Ok(())
    }

    pub fn apply_rotation(
        &mut self,
        cert: &HostKeyRotationCertificate,
        verifier: &dyn HostSignatureVerifier,
    ) -> Result<HostKeyPin, RemoteContinuityError> {
        let pin = self
            .pins
            .get(&cert.host_id)
            .ok_or(RemoteContinuityError::HostNotPinned)?;
        if cert.prev_host_key_epoch < pin.host_key_epoch {
            return Err(RemoteContinuityError::HostEpochDowngrade);
        }
        if cert.new_host_key_epoch <= pin.host_key_epoch {
            return Err(RemoteContinuityError::HostEpochDowngrade);
        }
        if cert.prev_host_key_epoch != pin.host_key_epoch {
            return Err(RemoteContinuityError::HostRotationInvalid(
                "prev_epoch_mismatch",
            ));
        }
        if pin.host_key_epoch.checked_add(1) != Some(cert.new_host_key_epoch) {
            return Err(RemoteContinuityError::HostRotationInvalid(
                "non_monotonic_epoch",
            ));
        }
        cert.validate()
            .map_err(|_| RemoteContinuityError::HostRotationInvalid("invalid_certificate"))?;
        if cert.old_key_signature.len() != REMOTE_P256_SIG_LEN
            || cert.new_key_signature.len() != REMOTE_P256_SIG_LEN
        {
            return Err(RemoteContinuityError::HostRotationInvalid(
                "signature_length",
            ));
        }
        let new_identity = HostIdentityKey::from_bytes(cert.new_host_identity_pubkey.as_bytes())?;
        let new_noise = HostNoiseKey::from_bytes(cert.new_host_noise_pubkey.as_bytes())?;
        if new_identity.ct_eq(&pin.identity_key) {
            return Err(RemoteContinuityError::HostRotationInvalid(
                "unchanged_identity_key",
            ));
        }
        let old_transcript =
            host_key_rotation_transcript(cert, &pin.identity_key, HostKeyRotationRole::OldKey)?;
        let new_transcript =
            host_key_rotation_transcript(cert, &pin.identity_key, HostKeyRotationRole::NewKey)?;
        verifier
            .verify_p256_sha256(
                &pin.identity_key,
                &old_transcript,
                cert.old_key_signature.as_slice(),
            )
            .map_err(|_| RemoteContinuityError::HostRotationInvalid("old_signature_invalid"))?;
        verifier
            .verify_p256_sha256(
                &new_identity,
                &new_transcript,
                cert.new_key_signature.as_slice(),
            )
            .map_err(|_| RemoteContinuityError::HostRotationInvalid("new_signature_invalid"))?;
        let next_pin = HostKeyPin::new(
            cert.host_id.clone(),
            cert.new_host_key_epoch,
            new_identity,
            new_noise,
        )?;
        self.pins.insert(cert.host_id.clone(), next_pin.clone());
        Ok(next_pin)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutePathKind {
    Relay,
    P2p,
    LanDirect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RekeyReason {
    MaxAge,
    MaxBytes,
    MaxMessages,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateRoute {
    pub generation: u64,
    pub path: RoutePathKind,
    pub verified_host_key_matches_pin: bool,
    pub candidate_authenticated: bool,
    pub established_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteController {
    active_generation: Option<u64>,
    active_path: Option<RoutePathKind>,
    active_started_at_ms: u64,
    bytes_tx: u64,
    bytes_rx: u64,
    messages_sent: u64,
    lan_dwell_started_at_ms: Option<u64>,
    high_water_now_ms: u64,
    lan_dwell_required_ms: u64,
    rekey_after_ms: u64,
    rekey_after_bytes: u64,
    rekey_after_messages: u64,
}

impl RouteController {
    pub fn new(config: &RemoteContinuityConfig) -> Result<Self, RemoteContinuityError> {
        config.validate()?;
        Ok(Self {
            active_generation: None,
            active_path: None,
            active_started_at_ms: 0,
            bytes_tx: 0,
            bytes_rx: 0,
            messages_sent: 0,
            lan_dwell_started_at_ms: None,
            high_water_now_ms: 0,
            lan_dwell_required_ms: config.lan_dwell_ms,
            rekey_after_ms: config.rekey_after_ms,
            rekey_after_bytes: config.rekey_after_bytes,
            rekey_after_messages: config.rekey_after_messages,
        })
    }

    pub const fn active_generation(&self) -> Option<u64> {
        self.active_generation
    }

    pub const fn active_path(&self) -> Option<RoutePathKind> {
        self.active_path
    }

    pub const fn bytes_tx(&self) -> u64 {
        self.bytes_tx
    }

    pub const fn bytes_rx(&self) -> u64 {
        self.bytes_rx
    }

    pub const fn messages_sent(&self) -> u64 {
        self.messages_sent
    }

    pub const fn high_water_now_ms(&self) -> u64 {
        self.high_water_now_ms
    }

    pub const fn lan_dwell_started_at_ms(&self) -> Option<u64> {
        self.lan_dwell_started_at_ms
    }

    fn advance_clock(&mut self, now_ms: u64) -> Result<u64, RemoteContinuityError> {
        if now_ms < self.high_water_now_ms {
            return Err(RemoteContinuityError::ClockRollback {
                observed_ms: now_ms,
                high_water_ms: self.high_water_now_ms,
            });
        }
        self.high_water_now_ms = now_ms;
        Ok(now_ms)
    }

    pub fn reset_lan_dwell(&mut self) {
        self.lan_dwell_started_at_ms = None;
    }

    pub fn on_transport_lost(&mut self) {
        self.reset_lan_dwell();
    }

    pub fn observe_lan_stability(
        &mut self,
        on_lan: bool,
        verified_host_key_matches_pin: bool,
        now_ms: u64,
    ) -> Result<u64, RemoteContinuityError> {
        self.advance_clock(now_ms)?;
        if !on_lan || !verified_host_key_matches_pin {
            self.reset_lan_dwell();
            return Ok(0);
        }
        let started = *self.lan_dwell_started_at_ms.get_or_insert(now_ms);
        Ok(now_ms.saturating_sub(started))
    }

    pub fn cutover(
        &mut self,
        candidate: &CandidateRoute,
        now_ms: u64,
    ) -> Result<u64, RemoteContinuityError> {
        self.advance_clock(now_ms)?;
        if !candidate.verified_host_key_matches_pin {
            self.reset_lan_dwell();
            return Err(RemoteContinuityError::HostKeyMismatch);
        }
        if !candidate.candidate_authenticated {
            return Err(RemoteContinuityError::CandidateNotAuthenticated);
        }
        if candidate.generation == 0 {
            return Err(RemoteContinuityError::StaleGeneration {
                provided: 0,
                active: self.active_generation.unwrap_or(0),
            });
        }
        if let Some(active) = self.active_generation
            && candidate.generation <= active
        {
            return Err(RemoteContinuityError::StaleGeneration {
                provided: candidate.generation,
                active,
            });
        }
        if candidate.path == RoutePathKind::LanDirect {
            let Some(started) = self.lan_dwell_started_at_ms else {
                return Err(RemoteContinuityError::LanDwellIncomplete {
                    elapsed_ms: 0,
                    required_ms: self.lan_dwell_required_ms,
                });
            };
            let elapsed = now_ms.saturating_sub(started);
            if elapsed < self.lan_dwell_required_ms {
                return Err(RemoteContinuityError::LanDwellIncomplete {
                    elapsed_ms: elapsed,
                    required_ms: self.lan_dwell_required_ms,
                });
            }
        } else {
            self.reset_lan_dwell();
        }
        self.active_generation = Some(candidate.generation);
        self.active_path = Some(candidate.path);
        self.active_started_at_ms = now_ms;
        self.bytes_tx = 0;
        self.bytes_rx = 0;
        self.messages_sent = 0;
        Ok(candidate.generation)
    }

    pub fn check_write_allowed(&self, generation: u64) -> Result<(), RemoteContinuityError> {
        match self.active_generation {
            Some(active) if active == generation => Ok(()),
            active => Err(RemoteContinuityError::StaleGeneration {
                provided: generation,
                active: active.unwrap_or(0),
            }),
        }
    }

    pub fn rekey_reason(
        &mut self,
        now_ms: u64,
    ) -> Result<Option<RekeyReason>, RemoteContinuityError> {
        self.advance_clock(now_ms)?;
        if self.active_generation.is_none() {
            return Ok(None);
        }
        if now_ms.saturating_sub(self.active_started_at_ms) >= self.rekey_after_ms {
            return Ok(Some(RekeyReason::MaxAge));
        }
        if self.bytes_tx >= self.rekey_after_bytes || self.bytes_rx >= self.rekey_after_bytes {
            return Ok(Some(RekeyReason::MaxBytes));
        }
        if self.messages_sent >= self.rekey_after_messages {
            return Ok(Some(RekeyReason::MaxMessages));
        }
        Ok(None)
    }

    pub fn record_traffic(
        &mut self,
        generation: u64,
        tx_bytes: u64,
        rx_bytes: u64,
        messages: u64,
        now_ms: u64,
    ) -> Result<(), RemoteContinuityError> {
        self.advance_clock(now_ms)?;
        self.check_write_allowed(generation)?;
        if let Some(reason) = self.rekey_reason(now_ms)? {
            return Err(RemoteContinuityError::RekeyRequired(reason));
        }
        let next_tx = self
            .bytes_tx
            .checked_add(tx_bytes)
            .ok_or(RemoteContinuityError::CounterOverflow)?;
        let next_rx = self
            .bytes_rx
            .checked_add(rx_bytes)
            .ok_or(RemoteContinuityError::CounterOverflow)?;
        let next_msgs = self
            .messages_sent
            .checked_add(messages)
            .ok_or(RemoteContinuityError::CounterOverflow)?;
        if next_tx > self.rekey_after_bytes || next_rx > self.rekey_after_bytes {
            return Err(RemoteContinuityError::RekeyRequired(RekeyReason::MaxBytes));
        }
        if next_msgs > self.rekey_after_messages {
            return Err(RemoteContinuityError::RekeyRequired(
                RekeyReason::MaxMessages,
            ));
        }
        self.bytes_tx = next_tx;
        self.bytes_rx = next_rx;
        self.messages_sent = next_msgs;
        Ok(())
    }

    pub fn clear_all(&mut self) {
        self.active_generation = None;
        self.active_path = None;
        self.active_started_at_ms = 0;
        self.bytes_tx = 0;
        self.bytes_rx = 0;
        self.messages_sent = 0;
        self.lan_dwell_started_at_ms = None;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeTicketRecord {
    pub ticket_id: [u8; REMOTE_TICKET_ID_LEN],
    pub host_id: String,
    pub host_key_epoch: u64,
    pub device_id: String,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsumedResumeTicket {
    pub ticket_id: [u8; REMOTE_TICKET_ID_LEN],
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedResumeTicketState {
    pub high_water_now_ms: u64,
    pub pending: Vec<ResumeTicketRecord>,
    pub consumed: Vec<ConsumedResumeTicket>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeExpectation<'a> {
    pub host_id: &'a str,
    pub host_key_epoch: u64,
    pub device_id: &'a str,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub new_noise_handshake_completed: bool,
    pub is_write_request: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeTicketStore {
    max_ttl_ms: u64,
    max_pending: usize,
    max_consumed: usize,
    high_water_now_ms: u64,
    pending: BTreeMap<[u8; REMOTE_TICKET_ID_LEN], ResumeTicketRecord>,
    consumed: BTreeMap<[u8; REMOTE_TICKET_ID_LEN], u64>,
    consumed_order: VecDeque<[u8; REMOTE_TICKET_ID_LEN]>,
}

impl ResumeTicketStore {
    pub fn new(config: &RemoteContinuityConfig) -> Result<Self, RemoteContinuityError> {
        config.validate()?;
        Ok(Self {
            max_ttl_ms: config.resume_ticket_ttl_ms,
            max_pending: config.max_pending_tickets,
            max_consumed: config.max_consumed_tickets,
            high_water_now_ms: 0,
            pending: BTreeMap::new(),
            consumed: BTreeMap::new(),
            consumed_order: VecDeque::new(),
        })
    }

    pub const fn high_water_now_ms(&self) -> u64 {
        self.high_water_now_ms
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub fn consumed_count(&self) -> usize {
        self.consumed.len()
    }

    fn advance_clock(&mut self, now_ms: u64) -> Result<u64, RemoteContinuityError> {
        if now_ms < self.high_water_now_ms {
            return Err(RemoteContinuityError::ClockRollback {
                observed_ms: now_ms,
                high_water_ms: self.high_water_now_ms,
            });
        }
        self.high_water_now_ms = now_ms;
        Ok(now_ms)
    }

    fn prune_expired(&mut self, now_ms: u64) {
        self.pending
            .retain(|_, ticket| ticket.expires_at_ms > now_ms);
        self.consumed.retain(|_, &mut exp| exp > now_ms);
        self.consumed_order
            .retain(|id| self.consumed.contains_key(id));
    }

    pub fn store_ticket(
        &mut self,
        ticket: ResumeTicketRecord,
        now_ms: u64,
    ) -> Result<(), RemoteContinuityError> {
        self.advance_clock(now_ms)?;
        validate_remote_identifier(&ticket.host_id, "hostId")
            .map_err(|_| RemoteContinuityError::InvalidIdentifier("hostId"))?;
        validate_remote_identifier(&ticket.device_id, "deviceId")
            .map_err(|_| RemoteContinuityError::InvalidIdentifier("deviceId"))?;
        if ticket.expires_at_ms <= ticket.issued_at_ms {
            return Err(RemoteContinuityError::TicketInvalid("non_positive_ttl"));
        }
        if ticket.expires_at_ms.saturating_sub(ticket.issued_at_ms) > self.max_ttl_ms {
            return Err(RemoteContinuityError::TicketInvalid("ttl_exceeds_limit"));
        }
        if ticket.issued_at_ms > now_ms {
            return Err(RemoteContinuityError::TicketInvalid("future_issued_at"));
        }
        if now_ms >= ticket.expires_at_ms {
            return Err(RemoteContinuityError::TicketExpired);
        }
        self.prune_expired(now_ms);
        if self.consumed.contains_key(&ticket.ticket_id) {
            return Err(RemoteContinuityError::TicketReplayed);
        }
        if self.pending.contains_key(&ticket.ticket_id) {
            return Err(RemoteContinuityError::TicketInvalid("duplicate_ticket_id"));
        }
        if self.pending.len() >= self.max_pending {
            return Err(RemoteContinuityError::TicketStoreFull);
        }
        self.pending.insert(ticket.ticket_id, ticket);
        Ok(())
    }

    pub fn consume_ticket(
        &mut self,
        ticket_id: &[u8; REMOTE_TICKET_ID_LEN],
        expected: &ResumeExpectation<'_>,
        now_ms: u64,
    ) -> Result<ResumeTicketRecord, RemoteContinuityError> {
        self.advance_clock(now_ms)?;
        if expected.is_write_request {
            return Err(RemoteContinuityError::ZeroRttWriteForbidden);
        }
        if !expected.new_noise_handshake_completed {
            return Err(RemoteContinuityError::HandshakeNotCompleted);
        }
        if self.consumed.contains_key(ticket_id) {
            return Err(RemoteContinuityError::TicketReplayed);
        }
        let ticket = self
            .pending
            .get(ticket_id)
            .ok_or(RemoteContinuityError::TicketNotFound)?
            .clone();
        if ticket.host_id != expected.host_id {
            return Err(RemoteContinuityError::TicketMismatch("hostId"));
        }
        if ticket.host_key_epoch != expected.host_key_epoch {
            return Err(RemoteContinuityError::TicketMismatch("hostKeyEpoch"));
        }
        if ticket.device_id != expected.device_id {
            return Err(RemoteContinuityError::TicketMismatch("deviceId"));
        }
        if ticket.device_key_epoch != expected.device_key_epoch {
            return Err(RemoteContinuityError::TicketMismatch("deviceKeyEpoch"));
        }
        if ticket.permission_epoch != expected.permission_epoch {
            return Err(RemoteContinuityError::TicketMismatch("permissionEpoch"));
        }
        if ticket.issued_at_ms > now_ms {
            return Err(RemoteContinuityError::TicketInvalid("future_issued_at"));
        }
        if now_ms >= ticket.expires_at_ms {
            self.pending.remove(ticket_id);
            return Err(RemoteContinuityError::TicketExpired);
        }
        self.prune_expired(now_ms);
        if self.consumed.len() >= self.max_consumed {
            return Err(RemoteContinuityError::TicketStoreFull);
        }
        self.pending.remove(ticket_id);
        self.consumed.insert(ticket.ticket_id, ticket.expires_at_ms);
        self.consumed_order.push_back(ticket.ticket_id);
        Ok(ticket)
    }

    pub fn snapshot(&self) -> PersistedResumeTicketState {
        let pending = self.pending.values().cloned().collect();
        let consumed = self
            .consumed_order
            .iter()
            .filter_map(|id| {
                self.consumed
                    .get(id)
                    .map(|&expires_at_ms| ConsumedResumeTicket {
                        ticket_id: *id,
                        expires_at_ms,
                    })
            })
            .collect();
        PersistedResumeTicketState {
            high_water_now_ms: self.high_water_now_ms,
            pending,
            consumed,
        }
    }

    pub fn restore(
        &mut self,
        state: PersistedResumeTicketState,
        now_ms: u64,
    ) -> Result<(), RemoteContinuityError> {
        let next_high_water = self.high_water_now_ms.max(state.high_water_now_ms);
        if now_ms < next_high_water {
            self.high_water_now_ms = next_high_water;
            return Err(RemoteContinuityError::ClockRollback {
                observed_ms: now_ms,
                high_water_ms: next_high_water,
            });
        }
        if state.pending.len() > self.max_pending || state.consumed.len() > self.max_consumed {
            return Err(RemoteContinuityError::TicketStoreFull);
        }
        let mut next_pending = BTreeMap::new();
        let mut next_consumed = BTreeMap::new();
        let mut next_order = VecDeque::new();
        for entry in state.consumed {
            if entry.expires_at_ms > now_ms
                && next_consumed
                    .insert(entry.ticket_id, entry.expires_at_ms)
                    .is_none()
            {
                next_order.push_back(entry.ticket_id);
            }
        }
        for ticket in state.pending {
            validate_remote_identifier(&ticket.host_id, "hostId")
                .map_err(|_| RemoteContinuityError::InvalidIdentifier("hostId"))?;
            validate_remote_identifier(&ticket.device_id, "deviceId")
                .map_err(|_| RemoteContinuityError::InvalidIdentifier("deviceId"))?;
            if ticket.expires_at_ms <= ticket.issued_at_ms
                || ticket.expires_at_ms.saturating_sub(ticket.issued_at_ms) > self.max_ttl_ms
            {
                return Err(RemoteContinuityError::TicketInvalid("persisted_ttl"));
            }
            if next_consumed.contains_key(&ticket.ticket_id) {
                return Err(RemoteContinuityError::TicketReplayed);
            }
            if ticket.expires_at_ms > now_ms {
                if next_pending.contains_key(&ticket.ticket_id) {
                    return Err(RemoteContinuityError::TicketInvalid("duplicate_ticket_id"));
                }
                next_pending.insert(ticket.ticket_id, ticket);
            }
        }
        self.high_water_now_ms = now_ms;
        self.pending = next_pending;
        self.consumed = next_consumed;
        self.consumed_order = next_order;
        Ok(())
    }

    pub fn clear_all(&mut self) {
        self.pending.clear();
        self.consumed.clear();
        self.consumed_order.clear();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedSseCursor {
    pub run_seq: Option<u64>,
    pub global_seq: u64,
}

fn parse_ascii_u64(raw: &str) -> Result<u64, RemoteContinuityError> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(RemoteContinuityError::InvalidCursor);
    }
    raw.parse::<u64>()
        .map_err(|_| RemoteContinuityError::InvalidCursor)
}

pub fn parse_strict_sse_cursor(raw: &str) -> Result<ParsedSseCursor, RemoteContinuityError> {
    if let Some(rest) = raw.strip_prefix("g:") {
        let global_seq = parse_ascii_u64(rest)?;
        return Ok(ParsedSseCursor {
            run_seq: None,
            global_seq,
        });
    }
    if let Some(rest) = raw.strip_prefix("r:") {
        let (run_str, g_part) = rest
            .split_once(',')
            .ok_or(RemoteContinuityError::InvalidCursor)?;
        let global_str = g_part
            .strip_prefix("g:")
            .ok_or(RemoteContinuityError::InvalidCursor)?;
        let run_seq = parse_ascii_u64(run_str)?;
        let global_seq = parse_ascii_u64(global_str)?;
        return Ok(ParsedSseCursor {
            run_seq: Some(run_seq),
            global_seq,
        });
    }
    Err(RemoteContinuityError::InvalidCursor)
}

pub fn format_ag_ui_cursor(run_seq: u64, global_seq: u64) -> String {
    format!("r:{run_seq},g:{global_seq}")
}

pub fn format_global_cursor(global_seq: u64) -> String {
    format!("g:{global_seq}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorStore {
    ws_seq: Option<u64>,
    global_seq: Option<u64>,
    run_seqs: BTreeMap<String, u64>,
    current_permission_epoch: u64,
    requires_permission_recheck: bool,
}

impl CursorStore {
    pub fn new(current_permission_epoch: u64) -> Self {
        Self {
            ws_seq: None,
            global_seq: None,
            run_seqs: BTreeMap::new(),
            current_permission_epoch,
            requires_permission_recheck: false,
        }
    }

    pub const fn ws_seq(&self) -> Option<u64> {
        self.ws_seq
    }

    pub const fn global_seq(&self) -> Option<u64> {
        self.global_seq
    }

    pub fn run_seq(&self, scope_id: &str) -> Option<u64> {
        self.run_seqs.get(scope_id).copied()
    }

    pub const fn current_permission_epoch(&self) -> u64 {
        self.current_permission_epoch
    }

    pub const fn requires_permission_recheck(&self) -> bool {
        self.requires_permission_recheck
    }

    pub fn on_permission_changed(
        &mut self,
        new_permission_epoch: u64,
    ) -> Result<(), RemoteContinuityError> {
        if new_permission_epoch <= self.current_permission_epoch {
            return Err(RemoteContinuityError::PermissionEpochMismatch {
                expected: self.current_permission_epoch.saturating_add(1),
                actual: new_permission_epoch,
            });
        }
        self.current_permission_epoch = new_permission_epoch;
        self.requires_permission_recheck = true;
        Ok(())
    }

    pub fn complete_permission_recheck(
        &mut self,
        verified_epoch: u64,
    ) -> Result<(), RemoteContinuityError> {
        if verified_epoch != self.current_permission_epoch {
            return Err(RemoteContinuityError::PermissionEpochMismatch {
                expected: self.current_permission_epoch,
                actual: verified_epoch,
            });
        }
        self.requires_permission_recheck = false;
        Ok(())
    }

    fn check_permission(&self, event_permission_epoch: u64) -> Result<(), RemoteContinuityError> {
        if self.requires_permission_recheck {
            return Err(RemoteContinuityError::PermissionRecheckRequired);
        }
        if event_permission_epoch != self.current_permission_epoch {
            return Err(RemoteContinuityError::PermissionEpochMismatch {
                expected: self.current_permission_epoch,
                actual: event_permission_epoch,
            });
        }
        Ok(())
    }

    pub fn advance_ws(
        &mut self,
        seq: u64,
        event_permission_epoch: u64,
    ) -> Result<(), RemoteContinuityError> {
        self.check_permission(event_permission_epoch)?;
        if self.ws_seq.is_some_and(|cur| seq <= cur) {
            return Err(RemoteContinuityError::CursorRegression);
        }
        self.ws_seq = Some(seq);
        Ok(())
    }

    pub fn advance_sse(
        &mut self,
        scope_id: &str,
        raw_last_event_id: &str,
        event_permission_epoch: u64,
    ) -> Result<ParsedSseCursor, RemoteContinuityError> {
        validate_remote_identifier(scope_id, "scopeId")
            .map_err(|_| RemoteContinuityError::InvalidIdentifier("scopeId"))?;
        self.check_permission(event_permission_epoch)?;
        let parsed = parse_strict_sse_cursor(raw_last_event_id)?;
        let global_advanced = match self.global_seq {
            None => true,
            Some(prev) if parsed.global_seq > prev => true,
            Some(prev) if parsed.global_seq == prev => false,
            Some(_) => return Err(RemoteContinuityError::CursorRegression),
        };
        let run_advanced = match parsed.run_seq {
            None => false,
            Some(run) => match self.run_seqs.get(scope_id).copied() {
                None => true,
                Some(prev) if run > prev => true,
                Some(prev) if run == prev => false,
                Some(_) => return Err(RemoteContinuityError::CursorRegression),
            },
        };
        if !global_advanced && !run_advanced {
            return Err(RemoteContinuityError::CursorRegression);
        }
        self.global_seq = Some(parsed.global_seq);
        if let Some(run) = parsed.run_seq {
            self.run_seqs.insert(scope_id.to_owned(), run);
        }
        Ok(parsed)
    }

    pub fn clear_all(&mut self) {
        self.ws_seq = None;
        self.global_seq = None;
        self.run_seqs.clear();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum RemoteRequestKind {
    Read,
    SendMessage { client_message_id: String },
    StartRun,
    Approve,
    Abort,
    GitCommit,
    GitPush,
    SettingsMutation,
    DeviceEnrollment,
    DeviceRevocation,
    OtherMutation,
}

pub fn can_auto_retry(request: &RemoteRequestKind) -> bool {
    match request {
        RemoteRequestKind::Read => true,
        RemoteRequestKind::SendMessage { client_message_id } => {
            !client_message_id.trim().is_empty()
        }
        RemoteRequestKind::StartRun
        | RemoteRequestKind::Approve
        | RemoteRequestKind::Abort
        | RemoteRequestKind::GitCommit
        | RemoteRequestKind::GitPush
        | RemoteRequestKind::SettingsMutation
        | RemoteRequestKind::DeviceEnrollment
        | RemoteRequestKind::DeviceRevocation
        | RemoteRequestKind::OtherMutation => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteContinuityAdapter {
    config: RemoteContinuityConfig,
    trust_state: DeviceTrustState,
    work_state: ServerWorkState,
    session_state: LogicalSessionState,
    socket_state: PhysicalSocketState,
    device_key_epoch: u64,
    permission_epoch: u64,
    pin_store: HostKeyPinStore,
    routes: RouteController,
    tickets: ResumeTicketStore,
    cursors: CursorStore,
}

impl RemoteContinuityAdapter {
    pub fn new(
        config: RemoteContinuityConfig,
        initial_permission_epoch: u64,
    ) -> Result<Self, RemoteContinuityError> {
        let routes = RouteController::new(&config)?;
        let tickets = ResumeTicketStore::new(&config)?;
        Ok(Self {
            config,
            trust_state: DeviceTrustState::Trusted,
            work_state: ServerWorkState::Idle,
            session_state: LogicalSessionState::Disconnected,
            socket_state: PhysicalSocketState::Closed,
            device_key_epoch: 1,
            permission_epoch: initial_permission_epoch,
            pin_store: HostKeyPinStore::new(),
            routes,
            tickets,
            cursors: CursorStore::new(initial_permission_epoch),
        })
    }

    pub fn disabled() -> Self {
        let config = RemoteContinuityConfig::default();
        Self {
            routes: RouteController {
                active_generation: None,
                active_path: None,
                active_started_at_ms: 0,
                bytes_tx: 0,
                bytes_rx: 0,
                messages_sent: 0,
                lan_dwell_started_at_ms: None,
                high_water_now_ms: 0,
                lan_dwell_required_ms: config.lan_dwell_ms,
                rekey_after_ms: config.rekey_after_ms,
                rekey_after_bytes: config.rekey_after_bytes,
                rekey_after_messages: config.rekey_after_messages,
            },
            tickets: ResumeTicketStore {
                max_ttl_ms: config.resume_ticket_ttl_ms,
                max_pending: config.max_pending_tickets,
                max_consumed: config.max_consumed_tickets,
                high_water_now_ms: 0,
                pending: BTreeMap::new(),
                consumed: BTreeMap::new(),
                consumed_order: VecDeque::new(),
            },
            config,
            trust_state: DeviceTrustState::Trusted,
            work_state: ServerWorkState::Idle,
            session_state: LogicalSessionState::Disconnected,
            socket_state: PhysicalSocketState::Closed,
            device_key_epoch: 1,
            permission_epoch: 1,
            pin_store: HostKeyPinStore::new(),
            cursors: CursorStore::new(1),
        }
    }

    pub const fn config(&self) -> &RemoteContinuityConfig {
        &self.config
    }

    pub const fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub const fn trust_state(&self) -> DeviceTrustState {
        self.trust_state
    }

    pub const fn work_state(&self) -> ServerWorkState {
        self.work_state
    }

    pub const fn session_state(&self) -> LogicalSessionState {
        self.session_state
    }

    pub const fn socket_state(&self) -> PhysicalSocketState {
        self.socket_state
    }

    pub const fn device_key_epoch(&self) -> u64 {
        self.device_key_epoch
    }

    pub const fn permission_epoch(&self) -> u64 {
        self.permission_epoch
    }

    pub const fn pin_store(&self) -> &HostKeyPinStore {
        &self.pin_store
    }

    pub const fn routes(&self) -> &RouteController {
        &self.routes
    }

    pub const fn tickets(&self) -> &ResumeTicketStore {
        &self.tickets
    }

    pub const fn cursors(&self) -> &CursorStore {
        &self.cursors
    }

    fn ensure_operational(&self) -> Result<(), RemoteContinuityError> {
        if !self.config.enabled {
            return Err(RemoteContinuityError::Disabled);
        }
        if self.config.allow_plaintext_fallback {
            return Err(RemoteContinuityError::PlaintextFallbackForbidden);
        }
        if self.trust_state == DeviceTrustState::Revoked {
            return Err(RemoteContinuityError::DeviceRevoked);
        }
        Ok(())
    }

    pub fn mark_work_running(&mut self) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.work_state = ServerWorkState::Running;
        Ok(())
    }

    pub fn mark_work_completed(&mut self) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.work_state = ServerWorkState::Completed;
        Ok(())
    }

    pub fn mark_session_active(&mut self) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.session_state = LogicalSessionState::Active;
        self.socket_state = PhysicalSocketState::Open;
        Ok(())
    }

    pub fn disconnect(
        &mut self,
        kind: DisconnectKind,
    ) -> Result<DisconnectEffects, RemoteContinuityError> {
        if !self.config.enabled {
            return Err(RemoteContinuityError::Disabled);
        }
        match kind {
            DisconnectKind::TransportLost => {
                self.ensure_operational()?;
                self.socket_state = PhysicalSocketState::Lost;
                if matches!(
                    self.session_state,
                    LogicalSessionState::Active | LogicalSessionState::Establishing
                ) {
                    self.session_state = LogicalSessionState::Suspended;
                }
                self.routes.on_transport_lost();
                Ok(DisconnectEffects {
                    kind,
                    clear_cursors: false,
                    clear_tickets: false,
                    clear_routes: false,
                    hold_mobile_devices: false,
                    invoke_af_abort: false,
                    close_physical_socket: true,
                    terminate_logical_session: false,
                    revoke_device_trust: false,
                })
            }
            DisconnectKind::DeviceRevoked => {
                self.trust_state = DeviceTrustState::Revoked;
                self.session_state = LogicalSessionState::Terminated;
                self.socket_state = PhysicalSocketState::Closed;
                self.device_key_epoch = self.device_key_epoch.saturating_add(1);
                let next_permission_epoch = self.permission_epoch.saturating_add(1);
                self.permission_epoch = next_permission_epoch;
                self.cursors.clear_all();
                self.cursors.current_permission_epoch = next_permission_epoch;
                self.cursors.requires_permission_recheck = true;
                self.tickets.clear_all();
                self.routes.clear_all();
                Ok(DisconnectEffects {
                    kind,
                    clear_cursors: true,
                    clear_tickets: true,
                    clear_routes: true,
                    hold_mobile_devices: true,
                    invoke_af_abort: false,
                    close_physical_socket: true,
                    terminate_logical_session: true,
                    revoke_device_trust: true,
                })
            }
            DisconnectKind::UserAbort => {
                self.ensure_operational()?;
                self.work_state = ServerWorkState::AbortRequested;
                Ok(DisconnectEffects {
                    kind,
                    clear_cursors: false,
                    clear_tickets: false,
                    clear_routes: false,
                    hold_mobile_devices: false,
                    invoke_af_abort: true,
                    close_physical_socket: false,
                    terminate_logical_session: false,
                    revoke_device_trust: false,
                })
            }
        }
    }

    pub fn pin_initial_host(&mut self, pin: HostKeyPin) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.pin_store.pin_initial(pin)
    }

    pub fn verify_host(
        &self,
        host_id: &str,
        host_key_epoch: u64,
        identity_key: &HostIdentityKey,
        noise_key: &HostNoiseKey,
    ) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.pin_store
            .verify_host(host_id, host_key_epoch, identity_key, noise_key)
    }

    pub fn rotate_host_key(
        &mut self,
        cert: &HostKeyRotationCertificate,
        verifier: &dyn HostSignatureVerifier,
    ) -> Result<HostKeyPin, RemoteContinuityError> {
        self.ensure_operational()?;
        let pin = self.pin_store.apply_rotation(cert, verifier)?;
        self.routes.reset_lan_dwell();
        Ok(pin)
    }

    pub fn observe_lan_stability(
        &mut self,
        on_lan: bool,
        verified_host_key_matches_pin: bool,
        now_ms: u64,
    ) -> Result<u64, RemoteContinuityError> {
        self.ensure_operational()?;
        self.routes
            .observe_lan_stability(on_lan, verified_host_key_matches_pin, now_ms)
    }

    pub fn reset_lan_dwell(&mut self) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.routes.reset_lan_dwell();
        Ok(())
    }

    pub fn cutover_route(
        &mut self,
        candidate: &CandidateRoute,
        now_ms: u64,
    ) -> Result<u64, RemoteContinuityError> {
        self.ensure_operational()?;
        let generation = self.routes.cutover(candidate, now_ms)?;
        self.session_state = LogicalSessionState::Active;
        self.socket_state = PhysicalSocketState::Open;
        Ok(generation)
    }

    pub fn check_write_allowed(&self, generation: u64) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.routes.check_write_allowed(generation)
    }

    pub fn record_traffic(
        &mut self,
        generation: u64,
        tx_bytes: u64,
        rx_bytes: u64,
        messages: u64,
        now_ms: u64,
    ) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.routes
            .record_traffic(generation, tx_bytes, rx_bytes, messages, now_ms)
    }

    pub fn rekey_reason(
        &mut self,
        now_ms: u64,
    ) -> Result<Option<RekeyReason>, RemoteContinuityError> {
        self.ensure_operational()?;
        self.routes.rekey_reason(now_ms)
    }

    pub fn store_resume_ticket(
        &mut self,
        ticket: ResumeTicketRecord,
        now_ms: u64,
    ) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.tickets.store_ticket(ticket, now_ms)
    }

    pub fn consume_resume_ticket(
        &mut self,
        ticket_id: &[u8; REMOTE_TICKET_ID_LEN],
        expected: &ResumeExpectation<'_>,
        now_ms: u64,
    ) -> Result<ResumeTicketRecord, RemoteContinuityError> {
        self.ensure_operational()?;
        self.tickets.consume_ticket(ticket_id, expected, now_ms)
    }

    pub fn on_permission_changed(
        &mut self,
        new_permission_epoch: u64,
    ) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.cursors.on_permission_changed(new_permission_epoch)?;
        self.permission_epoch = new_permission_epoch;
        Ok(())
    }

    pub fn complete_permission_recheck(
        &mut self,
        verified_epoch: u64,
    ) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.cursors.complete_permission_recheck(verified_epoch)
    }

    pub fn advance_ws_cursor(
        &mut self,
        seq: u64,
        event_permission_epoch: u64,
    ) -> Result<(), RemoteContinuityError> {
        self.ensure_operational()?;
        self.cursors.advance_ws(seq, event_permission_epoch)
    }

    pub fn advance_sse_cursor(
        &mut self,
        scope_id: &str,
        raw_last_event_id: &str,
        event_permission_epoch: u64,
    ) -> Result<ParsedSseCursor, RemoteContinuityError> {
        self.ensure_operational()?;
        self.cursors
            .advance_sse(scope_id, raw_last_event_id, event_permission_epoch)
    }

    pub fn can_auto_retry(&self, request: &RemoteRequestKind) -> bool {
        self.ensure_operational().is_ok() && can_auto_retry(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_protocol::{REMOTE_PROTOCOL_VERSION, RedactedArray, RedactedBytes};

    const P256_G: &str = "046b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c2964fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5";
    const P256_2G: &str = "047cf27b188d034f7e8a52380304b51ac3c08969e277f21b35a60b48fc4766997807775510db8ed040293d9ac69f7430dbba7dade63ce982299e04b79d227873d1";

    fn decode_hex(hex: &str) -> Vec<u8> {
        let bytes = hex.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2);
        let mut i = 0;
        while i < bytes.len() {
            let pair = std::str::from_utf8(&bytes[i..i + 2]).unwrap();
            out.push(u8::from_str_radix(pair, 16).unwrap());
            i += 2;
        }
        out
    }

    fn key_g() -> HostIdentityKey {
        HostIdentityKey::from_bytes(&decode_hex(P256_G)).unwrap()
    }

    fn key_2g() -> HostIdentityKey {
        HostIdentityKey::from_bytes(&decode_hex(P256_2G)).unwrap()
    }

    fn noise_key(fill: u8) -> HostNoiseKey {
        HostNoiseKey::from_bytes(&[fill; REMOTE_X25519_KEY_LEN]).unwrap()
    }

    fn enabled_config() -> RemoteContinuityConfig {
        RemoteContinuityConfig {
            enabled: true,
            ..RemoteContinuityConfig::default()
        }
    }

    fn make_ticket(
        id_byte: u8,
        issued_at_ms: u64,
        ttl_ms: u64,
        perm_epoch: u64,
    ) -> ResumeTicketRecord {
        ResumeTicketRecord {
            ticket_id: [id_byte; REMOTE_TICKET_ID_LEN],
            host_id: "host-1".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-1".to_owned(),
            device_key_epoch: 1,
            permission_epoch: perm_epoch,
            issued_at_ms,
            expires_at_ms: issued_at_ms + ttl_ms,
        }
    }

    struct StubVerifier {
        accept_old: bool,
        accept_new: bool,
        old_key_expected: HostIdentityKey,
        new_key_expected: HostIdentityKey,
        expected_old_sig: [u8; REMOTE_P256_SIG_LEN],
        expected_new_sig: [u8; REMOTE_P256_SIG_LEN],
    }

    impl HostSignatureVerifier for StubVerifier {
        fn verify_p256_sha256(
            &self,
            public_key: &HostIdentityKey,
            message: &[u8],
            signature: &[u8],
        ) -> Result<(), RemoteContinuityError> {
            assert!(message.starts_with(HOST_ROTATE_DOMAIN));
            if public_key.ct_eq(&self.old_key_expected) {
                if self.accept_old && signature == self.expected_old_sig {
                    return Ok(());
                }
                return Err(RemoteContinuityError::HostRotationInvalid("bad_old"));
            }
            if public_key.ct_eq(&self.new_key_expected) {
                if self.accept_new && signature == self.expected_new_sig {
                    return Ok(());
                }
                return Err(RemoteContinuityError::HostRotationInvalid("bad_new"));
            }
            Err(RemoteContinuityError::HostKeyMismatch)
        }
    }

    fn sample_rotation_cert(
        prev_epoch: u64,
        new_epoch: u64,
        new_identity: &HostIdentityKey,
        new_noise: &HostNoiseKey,
    ) -> HostKeyRotationCertificate {
        HostKeyRotationCertificate {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-1".to_owned(),
            prev_host_key_epoch: prev_epoch,
            new_host_key_epoch: new_epoch,
            new_host_identity_pubkey: RedactedArray(*new_identity.as_bytes()),
            new_host_noise_pubkey: RedactedArray(*new_noise.as_bytes()),
            issued_at_ms: 5_000,
            old_key_signature: RedactedBytes(vec![0x11; REMOTE_P256_SIG_LEN]),
            new_key_signature: RedactedBytes(vec![0x22; REMOTE_P256_SIG_LEN]),
        }
    }

    #[test]
    fn default_config_is_opt_in_disabled_and_rejects_plaintext_fallback() {
        let cfg = RemoteContinuityConfig::default();
        assert!(!cfg.enabled);
        assert!(!cfg.allow_plaintext_fallback);
        assert_eq!(cfg.lan_dwell_ms, 2_000);
        assert_eq!(cfg.resume_ticket_ttl_ms, 60_000);
        assert_eq!(cfg.rekey_after_ms, 1_800_000);
        assert_eq!(cfg.rekey_after_bytes, 1_073_741_824);
        assert!(cfg.validate().is_ok());

        let disabled = RemoteContinuityAdapter::disabled();
        assert!(!disabled.is_enabled());
        assert_eq!(
            disabled.check_write_allowed(1),
            Err(RemoteContinuityError::Disabled)
        );
        assert!(!disabled.can_auto_retry(&RemoteRequestKind::Read));

        let mut bad = enabled_config();
        bad.allow_plaintext_fallback = true;
        assert_eq!(
            bad.validate(),
            Err(RemoteContinuityError::PlaintextFallbackForbidden)
        );

        let mut short_dwell = enabled_config();
        short_dwell.lan_dwell_ms = 1_999;
        assert!(matches!(
            short_dwell.validate(),
            Err(RemoteContinuityError::InvalidConfig("lan_dwell_ms"))
        ));

        let mut long_ticket = enabled_config();
        long_ticket.resume_ticket_ttl_ms = 60_001;
        assert!(matches!(
            long_ticket.validate(),
            Err(RemoteContinuityError::InvalidConfig("resume_ticket_ttl_ms"))
        ));
    }

    #[test]
    fn four_lifetimes_and_tri_state_disconnect_semantics() {
        let mut adapter = RemoteContinuityAdapter::new(enabled_config(), 1).unwrap();
        adapter.mark_work_running().unwrap();
        adapter
            .cutover_route(
                &CandidateRoute {
                    generation: 1,
                    path: RoutePathKind::Relay,
                    verified_host_key_matches_pin: true,
                    candidate_authenticated: true,
                    established_at_ms: 1_000,
                },
                1_000,
            )
            .unwrap();
        adapter.observe_lan_stability(true, true, 1_100).unwrap();
        adapter.advance_ws_cursor(5, 1).unwrap();
        adapter
            .store_resume_ticket(make_ticket(1, 1_000, 60_000, 1), 1_200)
            .unwrap();

        let lost = adapter.disconnect(DisconnectKind::TransportLost).unwrap();
        assert!(!lost.clear_cursors);
        assert!(!lost.clear_tickets);
        assert!(!lost.clear_routes);
        assert!(!lost.hold_mobile_devices);
        assert!(!lost.invoke_af_abort);
        assert!(lost.close_physical_socket);
        assert!(!lost.terminate_logical_session);
        assert!(!lost.revoke_device_trust);
        assert_eq!(adapter.trust_state(), DeviceTrustState::Trusted);
        assert_eq!(adapter.work_state(), ServerWorkState::Running);
        assert_eq!(adapter.session_state(), LogicalSessionState::Suspended);
        assert_eq!(adapter.socket_state(), PhysicalSocketState::Lost);
        assert_eq!(adapter.routes().lan_dwell_started_at_ms(), None);
        assert_eq!(adapter.cursors().ws_seq(), Some(5));
        assert_eq!(adapter.tickets().pending_count(), 1);

        let abort = adapter.disconnect(DisconnectKind::UserAbort).unwrap();
        assert!(abort.invoke_af_abort);
        assert!(!abort.hold_mobile_devices);
        assert!(!abort.clear_cursors);
        assert_eq!(adapter.work_state(), ServerWorkState::AbortRequested);
        assert_eq!(adapter.trust_state(), DeviceTrustState::Trusted);

        let prev_device_epoch = adapter.device_key_epoch();
        let prev_perm_epoch = adapter.permission_epoch();
        let revoked = adapter.disconnect(DisconnectKind::DeviceRevoked).unwrap();
        assert!(revoked.clear_cursors);
        assert!(revoked.clear_tickets);
        assert!(revoked.clear_routes);
        assert!(revoked.hold_mobile_devices);
        assert!(!revoked.invoke_af_abort);
        assert!(revoked.terminate_logical_session);
        assert!(revoked.revoke_device_trust);
        assert_eq!(adapter.trust_state(), DeviceTrustState::Revoked);
        assert_eq!(adapter.session_state(), LogicalSessionState::Terminated);
        assert_eq!(adapter.socket_state(), PhysicalSocketState::Closed);
        assert_eq!(adapter.device_key_epoch(), prev_device_epoch + 1);
        assert_eq!(adapter.permission_epoch(), prev_perm_epoch + 1);
        assert_eq!(adapter.cursors().ws_seq(), None);
        assert_eq!(adapter.cursors().global_seq(), None);
        assert!(adapter.cursors().requires_permission_recheck());
        assert_eq!(adapter.tickets().pending_count(), 0);
        assert_eq!(adapter.tickets().consumed_count(), 0);
        assert_eq!(adapter.routes().active_generation(), None);

        assert_eq!(
            adapter.disconnect(DisconnectKind::UserAbort),
            Err(RemoteContinuityError::DeviceRevoked)
        );
        assert_eq!(
            adapter.disconnect(DisconnectKind::TransportLost),
            Err(RemoteContinuityError::DeviceRevoked)
        );
        assert_eq!(
            adapter.check_write_allowed(1),
            Err(RemoteContinuityError::DeviceRevoked)
        );
        assert_eq!(
            adapter.cutover_route(
                &CandidateRoute {
                    generation: 2,
                    path: RoutePathKind::Relay,
                    verified_host_key_matches_pin: true,
                    candidate_authenticated: true,
                    established_at_ms: 2_000,
                },
                2_000
            ),
            Err(RemoteContinuityError::DeviceRevoked)
        );
        assert_eq!(
            adapter.advance_ws_cursor(6, adapter.permission_epoch()),
            Err(RemoteContinuityError::DeviceRevoked)
        );
        assert!(!adapter.can_auto_retry(&RemoteRequestKind::Read));
    }

    #[test]
    fn host_identity_and_noise_key_validation_reject_malformed_and_off_curve() {
        assert!(HostIdentityKey::from_bytes(&decode_hex(P256_G)).is_ok());
        assert!(HostIdentityKey::from_bytes(&decode_hex(P256_2G)).is_ok());
        assert_eq!(
            HostIdentityKey::from_bytes(&[0x04; 64]),
            Err(RemoteContinuityError::InvalidHostIdentityKey("length"))
        );
        let mut bad_prefix = decode_hex(P256_G);
        bad_prefix[0] = 0x02;
        assert_eq!(
            HostIdentityKey::from_bytes(&bad_prefix),
            Err(RemoteContinuityError::InvalidHostIdentityKey("prefix"))
        );
        let mut off_curve = decode_hex(P256_G);
        off_curve[64] ^= 0x01;
        assert_eq!(
            HostIdentityKey::from_bytes(&off_curve),
            Err(RemoteContinuityError::InvalidHostIdentityKey("off_curve"))
        );
        let mut out_of_range = [0u8; REMOTE_P256_PUBKEY_LEN];
        out_of_range[0] = 0x04;
        out_of_range[1..33].fill(0xff);
        assert_eq!(
            HostIdentityKey::from_bytes(&out_of_range),
            Err(RemoteContinuityError::InvalidHostIdentityKey(
                "coordinate_out_of_range"
            ))
        );
        assert_eq!(
            HostNoiseKey::from_bytes(&[0u8; 31]),
            Err(RemoteContinuityError::InvalidHostNoiseKey("length"))
        );
        assert_eq!(
            HostNoiseKey::from_bytes(&[0u8; 32]),
            Err(RemoteContinuityError::InvalidHostNoiseKey("all_zero"))
        );
        assert!(HostNoiseKey::from_bytes(&[7u8; 32]).is_ok());
    }

    #[test]
    fn host_pin_store_and_rotation_transcript_enforce_dual_signature_and_epoch() {
        let mut store = HostKeyPinStore::new();
        let old_id = key_g();
        let new_id = key_2g();
        let old_noise = noise_key(0x10);
        let new_noise = noise_key(0x20);
        let pin = HostKeyPin::new("host-1".to_owned(), 1, old_id, old_noise).unwrap();
        assert_eq!(pin.fingerprint_hex().len(), 64);

        store.pin_initial(pin.clone()).unwrap();
        assert!(store.pin_initial(pin).is_ok());
        assert_eq!(
            store.pin_initial(HostKeyPin::new("host-1".to_owned(), 1, new_id, old_noise).unwrap()),
            Err(RemoteContinuityError::HostKeyMismatch)
        );
        assert_eq!(
            store.verify_host("unknown", 1, &old_id, &old_noise),
            Err(RemoteContinuityError::HostNotPinned)
        );
        assert_eq!(
            store.verify_host("host-1", 0, &old_id, &old_noise),
            Err(RemoteContinuityError::HostEpochDowngrade)
        );
        assert_eq!(
            store.verify_host("host-1", 1, &new_id, &old_noise),
            Err(RemoteContinuityError::HostKeyMismatch)
        );
        assert_eq!(
            store.verify_host("host-1", 1, &old_id, &new_noise),
            Err(RemoteContinuityError::HostKeyMismatch)
        );
        assert!(store.verify_host("host-1", 1, &old_id, &old_noise).is_ok());

        let cert = sample_rotation_cert(1, 2, &new_id, &new_noise);
        let old_transcript =
            host_key_rotation_transcript(&cert, &old_id, HostKeyRotationRole::OldKey).unwrap();
        let new_transcript =
            host_key_rotation_transcript(&cert, &old_id, HostKeyRotationRole::NewKey).unwrap();
        assert!(old_transcript.starts_with(b"nara-remote-host-rotate-v1\0old\0"));
        assert!(new_transcript.starts_with(b"nara-remote-host-rotate-v1\0new\0"));
        assert_ne!(old_transcript, new_transcript);
        let mut expected_tail = Vec::new();
        expected_tail.push(REMOTE_PROTOCOL_VERSION);
        expected_tail.extend_from_slice(&(6u16).to_be_bytes());
        expected_tail.extend_from_slice(b"host-1");
        expected_tail.extend_from_slice(&1u64.to_be_bytes());
        expected_tail.extend_from_slice(&2u64.to_be_bytes());
        expected_tail.extend_from_slice(old_id.as_bytes());
        expected_tail.extend_from_slice(new_id.as_bytes());
        expected_tail.extend_from_slice(new_noise.as_bytes());
        expected_tail.extend_from_slice(&5_000u64.to_be_bytes());
        assert_eq!(
            &old_transcript[b"nara-remote-host-rotate-v1\0old\0".len()..],
            expected_tail.as_slice()
        );

        let unchanged = sample_rotation_cert(1, 2, &old_id, &new_noise);
        let bad_verifier = StubVerifier {
            accept_old: true,
            accept_new: true,
            old_key_expected: old_id,
            new_key_expected: old_id,
            expected_old_sig: [0x11; REMOTE_P256_SIG_LEN],
            expected_new_sig: [0x22; REMOTE_P256_SIG_LEN],
        };
        assert_eq!(
            store.apply_rotation(&unchanged, &bad_verifier),
            Err(RemoteContinuityError::HostRotationInvalid(
                "unchanged_identity_key"
            ))
        );

        let stale = sample_rotation_cert(0, 1, &new_id, &new_noise);
        assert_eq!(
            store.apply_rotation(&stale, &bad_verifier),
            Err(RemoteContinuityError::HostEpochDowngrade)
        );

        let skipped = sample_rotation_cert(1, 3, &new_id, &new_noise);
        assert_eq!(
            store.apply_rotation(&skipped, &bad_verifier),
            Err(RemoteContinuityError::HostRotationInvalid(
                "non_monotonic_epoch"
            ))
        );

        let reject_old = StubVerifier {
            accept_old: false,
            accept_new: true,
            old_key_expected: old_id,
            new_key_expected: new_id,
            expected_old_sig: [0x11; REMOTE_P256_SIG_LEN],
            expected_new_sig: [0x22; REMOTE_P256_SIG_LEN],
        };
        assert_eq!(
            store.apply_rotation(&cert, &reject_old),
            Err(RemoteContinuityError::HostRotationInvalid(
                "old_signature_invalid"
            ))
        );

        let reject_new = StubVerifier {
            accept_old: true,
            accept_new: false,
            old_key_expected: old_id,
            new_key_expected: new_id,
            expected_old_sig: [0x11; REMOTE_P256_SIG_LEN],
            expected_new_sig: [0x22; REMOTE_P256_SIG_LEN],
        };
        assert_eq!(
            store.apply_rotation(&cert, &reject_new),
            Err(RemoteContinuityError::HostRotationInvalid(
                "new_signature_invalid"
            ))
        );

        let ok_verifier = StubVerifier {
            accept_old: true,
            accept_new: true,
            old_key_expected: old_id,
            new_key_expected: new_id,
            expected_old_sig: [0x11; REMOTE_P256_SIG_LEN],
            expected_new_sig: [0x22; REMOTE_P256_SIG_LEN],
        };
        let rotated = store.apply_rotation(&cert, &ok_verifier).unwrap();
        assert_eq!(rotated.host_key_epoch, 2);
        assert!(rotated.identity_key.ct_eq(&new_id));
        assert!(rotated.noise_key.ct_eq(&new_noise));
        assert_eq!(
            store.verify_host("host-1", 1, &old_id, &old_noise),
            Err(RemoteContinuityError::HostEpochDowngrade)
        );
        assert!(store.verify_host("host-1", 2, &new_id, &new_noise).is_ok());
    }

    #[test]
    fn route_controller_enforces_dwell_fencing_rekey_and_clock_rollback() {
        let mut rc = RouteController::new(&enabled_config()).unwrap();

        assert_eq!(
            rc.cutover(
                &CandidateRoute {
                    generation: 1,
                    path: RoutePathKind::Relay,
                    verified_host_key_matches_pin: false,
                    candidate_authenticated: true,
                    established_at_ms: 1_000,
                },
                1_000
            ),
            Err(RemoteContinuityError::HostKeyMismatch)
        );
        assert_eq!(
            rc.cutover(
                &CandidateRoute {
                    generation: 1,
                    path: RoutePathKind::Relay,
                    verified_host_key_matches_pin: true,
                    candidate_authenticated: false,
                    established_at_ms: 1_000,
                },
                1_000
            ),
            Err(RemoteContinuityError::CandidateNotAuthenticated)
        );

        rc.cutover(
            &CandidateRoute {
                generation: 1,
                path: RoutePathKind::Relay,
                verified_host_key_matches_pin: true,
                candidate_authenticated: true,
                established_at_ms: 1_000,
            },
            1_000,
        )
        .unwrap();
        assert!(rc.check_write_allowed(1).is_ok());
        assert_eq!(
            rc.check_write_allowed(2),
            Err(RemoteContinuityError::StaleGeneration {
                provided: 2,
                active: 1
            })
        );

        assert_eq!(rc.observe_lan_stability(true, true, 2_000).unwrap(), 0);
        assert_eq!(rc.observe_lan_stability(true, true, 3_999).unwrap(), 1_999);
        assert_eq!(
            rc.cutover(
                &CandidateRoute {
                    generation: 2,
                    path: RoutePathKind::LanDirect,
                    verified_host_key_matches_pin: true,
                    candidate_authenticated: true,
                    established_at_ms: 3_999,
                },
                3_999
            ),
            Err(RemoteContinuityError::LanDwellIncomplete {
                elapsed_ms: 1_999,
                required_ms: 2_000
            })
        );

        rc.on_transport_lost();
        assert_eq!(rc.lan_dwell_started_at_ms(), None);
        assert_eq!(rc.observe_lan_stability(true, true, 5_000).unwrap(), 0);
        assert_eq!(rc.observe_lan_stability(false, true, 5_500).unwrap(), 0);
        assert_eq!(rc.lan_dwell_started_at_ms(), None);
        assert_eq!(rc.observe_lan_stability(true, true, 6_000).unwrap(), 0);
        assert_eq!(
            rc.cutover(
                &CandidateRoute {
                    generation: 2,
                    path: RoutePathKind::LanDirect,
                    verified_host_key_matches_pin: true,
                    candidate_authenticated: true,
                    established_at_ms: 8_000,
                },
                8_000
            )
            .unwrap(),
            2
        );
        assert_eq!(
            rc.check_write_allowed(1),
            Err(RemoteContinuityError::StaleGeneration {
                provided: 1,
                active: 2
            })
        );
        assert!(rc.check_write_allowed(2).is_ok());

        assert_eq!(
            rc.record_traffic(2, u64::MAX, 0, 1, 8_100),
            Err(RemoteContinuityError::RekeyRequired(RekeyReason::MaxBytes))
        );
        rc.record_traffic(2, 100, 100, 1, 8_100).unwrap();
        assert_eq!(
            rc.record_traffic(2, u64::MAX, 0, 1, 8_200),
            Err(RemoteContinuityError::CounterOverflow)
        );
        assert_eq!(
            rc.rekey_reason(8_199),
            Err(RemoteContinuityError::ClockRollback {
                observed_ms: 8_199,
                high_water_ms: 8_200
            })
        );
        assert_eq!(
            rc.record_traffic(2, REMOTE_REKEY_AFTER_BYTES - 99, 0, 1, 9_000),
            Err(RemoteContinuityError::RekeyRequired(RekeyReason::MaxBytes))
        );
        rc.record_traffic(2, REMOTE_REKEY_AFTER_BYTES - 100, 0, 1, 9_000)
            .unwrap();
        assert_eq!(rc.rekey_reason(9_000).unwrap(), Some(RekeyReason::MaxBytes));
        assert_eq!(
            rc.record_traffic(2, 1, 0, 1, 9_001),
            Err(RemoteContinuityError::RekeyRequired(RekeyReason::MaxBytes))
        );

        rc.cutover(
            &CandidateRoute {
                generation: 3,
                path: RoutePathKind::P2p,
                verified_host_key_matches_pin: true,
                candidate_authenticated: true,
                established_at_ms: 10_000,
            },
            10_000,
        )
        .unwrap();
        assert_eq!(rc.lan_dwell_started_at_ms(), None);
        assert_eq!(
            rc.rekey_reason(10_000 + DEFAULT_REKEY_AFTER_MS).unwrap(),
            Some(RekeyReason::MaxAge)
        );
    }

    #[test]
    fn resume_ticket_store_enforces_single_use_ttl_zero_rtt_and_persisted_clock() {
        let mut cfg = enabled_config();
        cfg.max_pending_tickets = 2;
        cfg.max_consumed_tickets = 2;
        let mut store = ResumeTicketStore::new(&cfg).unwrap();

        let t1 = make_ticket(1, 10_000, 60_000, 3);
        let t2 = make_ticket(2, 10_000, 60_000, 3);
        let t3 = make_ticket(3, 10_000, 60_000, 3);
        store.store_ticket(t1.clone(), 10_500).unwrap();
        store.store_ticket(t2.clone(), 10_500).unwrap();
        assert_eq!(
            store.store_ticket(t3, 10_500),
            Err(RemoteContinuityError::TicketStoreFull)
        );

        let expect_write = ResumeExpectation {
            host_id: "host-1",
            host_key_epoch: 1,
            device_id: "dev-1",
            device_key_epoch: 1,
            permission_epoch: 3,
            new_noise_handshake_completed: true,
            is_write_request: true,
        };
        assert_eq!(
            store.consume_ticket(&t1.ticket_id, &expect_write, 11_000),
            Err(RemoteContinuityError::ZeroRttWriteForbidden)
        );

        let expect_no_hs = ResumeExpectation {
            is_write_request: false,
            new_noise_handshake_completed: false,
            ..expect_write
        };
        assert_eq!(
            store.consume_ticket(&t1.ticket_id, &expect_no_hs, 11_000),
            Err(RemoteContinuityError::HandshakeNotCompleted)
        );

        let expect_wrong_perm = ResumeExpectation {
            is_write_request: false,
            new_noise_handshake_completed: true,
            permission_epoch: 4,
            ..expect_write
        };
        assert_eq!(
            store.consume_ticket(&t1.ticket_id, &expect_wrong_perm, 11_000),
            Err(RemoteContinuityError::TicketMismatch("permissionEpoch"))
        );

        let expect_ok = ResumeExpectation {
            is_write_request: false,
            new_noise_handshake_completed: true,
            permission_epoch: 3,
            ..expect_write
        };
        assert_eq!(
            store
                .consume_ticket(&t1.ticket_id, &expect_ok, 11_000)
                .unwrap(),
            t1
        );
        assert_eq!(
            store.consume_ticket(&t1.ticket_id, &expect_ok, 11_001),
            Err(RemoteContinuityError::TicketReplayed)
        );

        let persisted = store.snapshot();
        assert_eq!(persisted.high_water_now_ms, 11_001);
        assert_eq!(persisted.pending.len(), 1);
        assert_eq!(persisted.consumed.len(), 1);

        let mut restored = ResumeTicketStore::new(&cfg).unwrap();
        assert_eq!(
            restored.restore(persisted.clone(), 11_000),
            Err(RemoteContinuityError::ClockRollback {
                observed_ms: 11_000,
                high_water_ms: 11_001
            })
        );
        restored.restore(persisted, 12_000).unwrap();
        assert_eq!(
            restored.consume_ticket(&t1.ticket_id, &expect_ok, 12_001),
            Err(RemoteContinuityError::TicketReplayed)
        );
        assert_eq!(
            restored.consume_ticket(&t2.ticket_id, &expect_ok, 70_000),
            Err(RemoteContinuityError::TicketExpired)
        );

        let over_ttl = make_ticket(4, 70_000, 60_001, 3);
        assert_eq!(
            restored.store_ticket(over_ttl, 70_001),
            Err(RemoteContinuityError::TicketInvalid("ttl_exceeds_limit"))
        );
    }

    #[test]
    fn cursor_store_validates_strict_format_permissions_and_monotonicity() {
        assert_eq!(
            parse_strict_sse_cursor("r:12,g:34").unwrap(),
            ParsedSseCursor {
                run_seq: Some(12),
                global_seq: 34
            }
        );
        assert_eq!(
            parse_strict_sse_cursor("g:0").unwrap(),
            ParsedSseCursor {
                run_seq: None,
                global_seq: 0
            }
        );
        assert_eq!(format_ag_ui_cursor(12, 34), "r:12,g:34");
        assert_eq!(format_global_cursor(34), "g:34");

        for bad in [
            "",
            "34",
            "r:12",
            "g:-1",
            "g:+1",
            "g: 1",
            "r:1, g:2",
            "r:1,g:2 ",
            "r:1_0,g:2",
            "r:١,g:2",
            "run:1,global:2",
            "g:2,r:1",
            "r:1,g:2,x:3",
        ] {
            assert_eq!(
                parse_strict_sse_cursor(bad),
                Err(RemoteContinuityError::InvalidCursor),
                "unexpectedly accepted {bad:?}"
            );
        }

        let mut cursors = CursorStore::new(2);
        cursors.advance_ws(10, 2).unwrap();
        assert_eq!(
            cursors.advance_ws(10, 2),
            Err(RemoteContinuityError::CursorRegression)
        );
        assert_eq!(
            cursors.advance_ws(11, 1),
            Err(RemoteContinuityError::PermissionEpochMismatch {
                expected: 2,
                actual: 1
            })
        );

        cursors.advance_sse("bot-1", "r:1,g:10", 2).unwrap();
        cursors.advance_sse("bot-1", "r:2,g:10", 2).unwrap();
        assert_eq!(
            cursors.advance_sse("bot-1", "r:2,g:10", 2),
            Err(RemoteContinuityError::CursorRegression)
        );
        assert_eq!(
            cursors.advance_sse("bot-1", "r:1,g:11", 2),
            Err(RemoteContinuityError::CursorRegression)
        );
        assert_eq!(
            cursors.advance_sse("bot-1", "r:3,g:9", 2),
            Err(RemoteContinuityError::CursorRegression)
        );
        cursors.advance_sse("bot-2", "g:11", 2).unwrap();

        cursors.on_permission_changed(3).unwrap();
        assert_eq!(
            cursors.advance_ws(12, 3),
            Err(RemoteContinuityError::PermissionRecheckRequired)
        );
        assert_eq!(
            cursors.complete_permission_recheck(2),
            Err(RemoteContinuityError::PermissionEpochMismatch {
                expected: 3,
                actual: 2
            })
        );
        cursors.complete_permission_recheck(3).unwrap();
        cursors.advance_ws(12, 3).unwrap();

        cursors.clear_all();
        assert_eq!(cursors.ws_seq(), None);
        assert_eq!(cursors.global_seq(), None);
        assert_eq!(cursors.run_seq("bot-1"), None);
    }

    #[test]
    fn can_auto_retry_allows_reads_and_idempotent_send_message_only() {
        assert!(can_auto_retry(&RemoteRequestKind::Read));
        assert!(can_auto_retry(&RemoteRequestKind::SendMessage {
            client_message_id: "msg-123".to_owned()
        }));
        assert!(!can_auto_retry(&RemoteRequestKind::SendMessage {
            client_message_id: String::new()
        }));
        assert!(!can_auto_retry(&RemoteRequestKind::SendMessage {
            client_message_id: "   ".to_owned()
        }));
        for disallowed in [
            RemoteRequestKind::StartRun,
            RemoteRequestKind::Approve,
            RemoteRequestKind::Abort,
            RemoteRequestKind::GitCommit,
            RemoteRequestKind::GitPush,
            RemoteRequestKind::SettingsMutation,
            RemoteRequestKind::DeviceEnrollment,
            RemoteRequestKind::DeviceRevocation,
            RemoteRequestKind::OtherMutation,
        ] {
            assert!(!can_auto_retry(&disallowed));
        }
    }
}
