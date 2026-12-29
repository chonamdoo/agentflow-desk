use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use af_protocol::{
    REMOTE_HANDSHAKE_HASH_LEN, REMOTE_HANDSHAKE_MSG1_MAX_BYTES, REMOTE_HANDSHAKE_MSG2_MAX_BYTES,
    REMOTE_NOISE_PATTERN, REMOTE_PROTOCOL_NAME, REMOTE_PROTOCOL_VERSION, REMOTE_SESSION_ID_LEN,
    REMOTE_X25519_KEY_LEN, RemoteAuthPayload, RemoteResumePayload, validate_remote_identifier,
};
use snow::{Builder, HandshakeState};
use subtle::ConstantTimeEq;

use crate::error::SecureError;
use crate::identity::{
    DeviceAllowlist, HostPin, IdentityPublicKey, NoiseStaticKeypair, PairedDeviceRecord,
    auth_signing_transcript, noise_params, noise_resolver, push_len_prefixed_str,
    resume_signing_transcript,
};
use crate::transport::{RekeyPolicy, SecureTransport, UnauthenticatedTransport};

static NEXT_HANDSHAKE_PROOF_SEQ: AtomicU64 = AtomicU64::new(1);

fn allocate_handshake_proof_seq() -> Result<u64, SecureError> {
    NEXT_HANDSHAKE_PROOF_SEQ
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .map_err(|_| SecureError::CounterExhausted)
}

pub struct VerifiedNoiseHandshakeProof {
    proof_seq: u64,
    host_id: String,
    host_key_epoch: u64,
    host_identity_pubkey: IdentityPublicKey,
    host_noise_pubkey: [u8; REMOTE_X25519_KEY_LEN],
    handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
}

impl fmt::Debug for VerifiedNoiseHandshakeProof {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedNoiseHandshakeProof")
            .field("proof_seq", &self.proof_seq)
            .field("host_id", &self.host_id)
            .field("host_key_epoch", &self.host_key_epoch)
            .field("host_identity_pubkey", &self.host_identity_pubkey)
            .field("host_noise_pubkey", &self.host_noise_pubkey)
            .field("handshake_hash", &"[REDACTED]")
            .finish()
    }
}

impl VerifiedNoiseHandshakeProof {
    fn new(
        host_id: String,
        host_key_epoch: u64,
        host_identity_pubkey: IdentityPublicKey,
        host_noise_pubkey: [u8; REMOTE_X25519_KEY_LEN],
        handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
    ) -> Result<Self, SecureError> {
        let hash_is_zero: bool = handshake_hash
            .ct_eq(&[0u8; REMOTE_HANDSHAKE_HASH_LEN])
            .into();
        if hash_is_zero {
            return Err(SecureError::HandshakeFailed);
        }
        let proof_seq = allocate_handshake_proof_seq()?;
        Ok(Self {
            proof_seq,
            host_id,
            host_key_epoch,
            host_identity_pubkey,
            host_noise_pubkey,
            handshake_hash,
        })
    }

    pub const fn proof_seq(&self) -> u64 {
        self.proof_seq
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub const fn host_key_epoch(&self) -> u64 {
        self.host_key_epoch
    }

    pub const fn host_identity_pubkey(&self) -> &IdentityPublicKey {
        &self.host_identity_pubkey
    }

    pub const fn host_noise_pubkey(&self) -> &[u8; REMOTE_X25519_KEY_LEN] {
        &self.host_noise_pubkey
    }

    pub const fn handshake_hash(&self) -> &[u8; REMOTE_HANDSHAKE_HASH_LEN] {
        &self.handshake_hash
    }
}

pub fn build_prologue(host_id: &str, host_key_epoch: u64) -> Result<Vec<u8>, SecureError> {
    validate_remote_identifier(host_id, "hostId")?;
    let mut out = Vec::with_capacity(96 + host_id.len());
    push_len_prefixed_str(&mut out, REMOTE_PROTOCOL_NAME)?;
    out.push(REMOTE_PROTOCOL_VERSION);
    push_len_prefixed_str(&mut out, REMOTE_NOISE_PATTERN)?;
    push_len_prefixed_str(&mut out, host_id)?;
    out.extend_from_slice(&host_key_epoch.to_be_bytes());
    Ok(out)
}

pub struct VerifiedPeerStatic {
    pub noise_static_public_key: [u8; REMOTE_X25519_KEY_LEN],
    pub device: PairedDeviceRecord,
}

pub struct NoiseInitiator {
    state: HandshakeState,
    host_pin: HostPin,
}

impl NoiseInitiator {
    pub fn new(local_static: &NoiseStaticKeypair, host_pin: HostPin) -> Result<Self, SecureError> {
        let prologue = build_prologue(&host_pin.host_id, host_pin.host_key_epoch)?;
        let params = noise_params()?;
        let state = Builder::with_resolver(params, noise_resolver())
            .local_private_key(local_static.private_bytes())
            .map_err(|_| SecureError::InvalidKey("client_static"))?
            .remote_public_key(&host_pin.noise_static_public_key)
            .map_err(|_| SecureError::InvalidKey("host_static"))?
            .prologue(&prologue)
            .map_err(|_| SecureError::HandshakeFailed)?
            .build_initiator()
            .map_err(|_| SecureError::HandshakeFailed)?;
        Ok(Self { state, host_pin })
    }

    pub fn write_msg1(&mut self) -> Result<Vec<u8>, SecureError> {
        let mut buf = [0u8; REMOTE_HANDSHAKE_MSG1_MAX_BYTES];
        let len = self
            .state
            .write_message(&[], &mut buf)
            .map_err(|_| SecureError::HandshakeFailed)?;
        Ok(buf[..len].to_vec())
    }

    pub fn read_msg2(
        mut self,
        msg2: &[u8],
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        initial_epoch: u64,
        now_secs: u64,
        rekey_policy: RekeyPolicy,
    ) -> Result<(UnauthenticatedTransport, [u8; REMOTE_HANDSHAKE_HASH_LEN]), SecureError> {
        if msg2.is_empty() || msg2.len() > REMOTE_HANDSHAKE_MSG2_MAX_BYTES {
            return Err(SecureError::HandshakeFailed);
        }
        let mut payload = [0u8; REMOTE_HANDSHAKE_MSG2_MAX_BYTES];
        let payload_len = self
            .state
            .read_message(msg2, &mut payload)
            .map_err(|_| SecureError::HandshakeFailed)?;
        if payload_len != 0 {
            return Err(SecureError::HandshakePayloadForbidden);
        }
        let remote_static = self
            .state
            .get_remote_static()
            .ok_or(SecureError::HostKeyMismatch)?;
        self.host_pin.verify_host(
            &self.host_pin.host_id,
            self.host_pin.host_key_epoch,
            remote_static,
        )?;
        let handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN] = self
            .state
            .get_handshake_hash()
            .try_into()
            .map_err(|_| SecureError::HandshakeFailed)?;
        let verified_noise_pubkey: [u8; REMOTE_X25519_KEY_LEN] = remote_static
            .try_into()
            .map_err(|_| SecureError::HostKeyMismatch)?;
        let proof = VerifiedNoiseHandshakeProof::new(
            self.host_pin.host_id.clone(),
            self.host_pin.host_key_epoch,
            self.host_pin.identity_public_key,
            verified_noise_pubkey,
            handshake_hash,
        )?;
        let transport_state = self
            .state
            .into_transport_mode()
            .map_err(|_| SecureError::HandshakeFailed)?;
        let inner = SecureTransport::new(
            transport_state,
            session_id,
            initial_epoch,
            true,
            now_secs,
            rekey_policy,
        );
        Ok((
            UnauthenticatedTransport::new_initiator(inner, handshake_hash, proof),
            handshake_hash,
        ))
    }
}

pub struct NoiseResponder {
    state: HandshakeState,
    host_id: String,
    host_key_epoch: u64,
}

pub struct VerifiedNoiseResponder {
    state: HandshakeState,
    host_id: String,
    host_key_epoch: u64,
}

impl NoiseResponder {
    pub fn new(
        local_static: &NoiseStaticKeypair,
        host_id: String,
        host_key_epoch: u64,
    ) -> Result<Self, SecureError> {
        let prologue = build_prologue(&host_id, host_key_epoch)?;
        let params = noise_params()?;
        let state = Builder::with_resolver(params, noise_resolver())
            .local_private_key(local_static.private_bytes())
            .map_err(|_| SecureError::InvalidKey("host_static"))?
            .prologue(&prologue)
            .map_err(|_| SecureError::HandshakeFailed)?
            .build_responder()
            .map_err(|_| SecureError::HandshakeFailed)?;
        Ok(Self {
            state,
            host_id,
            host_key_epoch,
        })
    }

    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub fn host_key_epoch(&self) -> u64 {
        self.host_key_epoch
    }

    pub fn read_msg1(
        mut self,
        msg1: &[u8],
        allowlist: &DeviceAllowlist,
    ) -> Result<(VerifiedNoiseResponder, VerifiedPeerStatic), SecureError> {
        if msg1.is_empty() || msg1.len() > REMOTE_HANDSHAKE_MSG1_MAX_BYTES {
            return Err(SecureError::HandshakeFailed);
        }
        let mut payload = [0u8; REMOTE_HANDSHAKE_MSG1_MAX_BYTES];
        let payload_len = self
            .state
            .read_message(msg1, &mut payload)
            .map_err(|_| SecureError::HandshakeFailed)?;
        if payload_len != 0 {
            return Err(SecureError::HandshakePayloadForbidden);
        }
        let remote_static = self
            .state
            .get_remote_static()
            .ok_or(SecureError::UnauthorizedPeerKey)?;
        let device = allowlist.verify_noise_static(remote_static)?.clone();
        let noise_static_public_key: [u8; REMOTE_X25519_KEY_LEN] = remote_static
            .try_into()
            .map_err(|_| SecureError::UnauthorizedPeerKey)?;
        let verified = VerifiedNoiseResponder {
            state: self.state,
            host_id: self.host_id,
            host_key_epoch: self.host_key_epoch,
        };
        Ok((
            verified,
            VerifiedPeerStatic {
                noise_static_public_key,
                device,
            },
        ))
    }
}

impl VerifiedNoiseResponder {
    pub fn host_id(&self) -> &str {
        &self.host_id
    }

    pub fn host_key_epoch(&self) -> u64 {
        self.host_key_epoch
    }

    pub fn write_msg2(
        mut self,
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        initial_epoch: u64,
        now_secs: u64,
        rekey_policy: RekeyPolicy,
    ) -> Result<
        (
            Vec<u8>,
            UnauthenticatedTransport,
            [u8; REMOTE_HANDSHAKE_HASH_LEN],
        ),
        SecureError,
    > {
        let mut buf = [0u8; REMOTE_HANDSHAKE_MSG2_MAX_BYTES];
        let len = self
            .state
            .write_message(&[], &mut buf)
            .map_err(|_| SecureError::HandshakeFailed)?;
        let handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN] = self
            .state
            .get_handshake_hash()
            .try_into()
            .map_err(|_| SecureError::HandshakeFailed)?;
        let transport_state = self
            .state
            .into_transport_mode()
            .map_err(|_| SecureError::HandshakeFailed)?;
        let inner = SecureTransport::new(
            transport_state,
            session_id,
            initial_epoch,
            false,
            now_secs,
            rekey_policy,
        );
        Ok((
            buf[..len].to_vec(),
            UnauthenticatedTransport::new(inner, handshake_hash),
            handshake_hash,
        ))
    }
}

#[derive(Clone, Copy)]
pub struct AuthVerifyParams<'a> {
    pub host_id: &'a str,
    pub host_key_epoch: u64,
    pub handshake_hash: &'a [u8; REMOTE_HANDSHAKE_HASH_LEN],
    pub connection_id: &'a str,
    pub session_generation: u64,
    pub challenge: &'a [u8; af_protocol::REMOTE_CHALLENGE_LEN],
    pub peer_device: &'a PairedDeviceRecord,
    pub now_ms: u64,
}

pub fn verify_auth_payload(
    payload: &RemoteAuthPayload,
    expected: &AuthVerifyParams<'_>,
) -> Result<(), SecureError> {
    payload.validate()?;
    if expected.peer_device.revoked {
        return Err(SecureError::DeviceRevoked);
    }
    if payload.host_id != expected.host_id {
        return Err(SecureError::AuthBindingMismatch("hostId"));
    }
    if payload.host_key_epoch != expected.host_key_epoch {
        return Err(SecureError::AuthBindingMismatch("hostKeyEpoch"));
    }
    if payload.device_id != expected.peer_device.device_id {
        return Err(SecureError::AuthBindingMismatch("deviceId"));
    }
    if payload.device_key_epoch != expected.peer_device.device_key_epoch {
        return Err(SecureError::DeviceEpochMismatch);
    }
    if payload.connection_id != expected.connection_id {
        return Err(SecureError::AuthBindingMismatch("connectionId"));
    }
    if payload.session_generation != expected.session_generation {
        return Err(SecureError::AuthBindingMismatch("sessionGeneration"));
    }
    let hash_eq: bool = payload
        .noise_handshake_hash
        .as_bytes()
        .ct_eq(expected.handshake_hash)
        .into();
    if !hash_eq {
        return Err(SecureError::AuthBindingMismatch("noiseHandshakeHash"));
    }
    let challenge_eq: bool = payload
        .challenge
        .as_bytes()
        .ct_eq(expected.challenge)
        .into();
    if !challenge_eq {
        return Err(SecureError::AuthBindingMismatch("challenge"));
    }
    if expected.now_ms >= payload.expires_at_ms {
        return Err(SecureError::AuthExpired);
    }
    let transcript = auth_signing_transcript(payload)?;
    expected
        .peer_device
        .identity_public_key
        .verify(&transcript, payload.signature.as_slice())
}

pub fn verify_resume_signature(
    payload: &RemoteResumePayload,
    expected_host_id: &str,
    expected_host_key_epoch: u64,
    expected_handshake_hash: &[u8; REMOTE_HANDSHAKE_HASH_LEN],
    peer_device: &PairedDeviceRecord,
) -> Result<(), SecureError> {
    payload.validate()?;
    if peer_device.revoked {
        return Err(SecureError::DeviceRevoked);
    }
    if payload.host_id != expected_host_id {
        return Err(SecureError::AuthBindingMismatch("hostId"));
    }
    if payload.host_key_epoch != expected_host_key_epoch {
        return Err(SecureError::AuthBindingMismatch("hostKeyEpoch"));
    }
    if payload.device_id != peer_device.device_id {
        return Err(SecureError::AuthBindingMismatch("deviceId"));
    }
    if payload.device_key_epoch != peer_device.device_key_epoch {
        return Err(SecureError::DeviceEpochMismatch);
    }
    if payload.permission_epoch != peer_device.permission_epoch {
        return Err(SecureError::PermissionEpochMismatch);
    }
    if payload.role != peer_device.role {
        return Err(SecureError::AuthBindingMismatch("role"));
    }
    let hash_eq: bool = payload
        .noise_handshake_hash
        .as_bytes()
        .ct_eq(expected_handshake_hash)
        .into();
    if !hash_eq {
        return Err(SecureError::AuthBindingMismatch("noiseHandshakeHash"));
    }
    let transcript = resume_signing_transcript(payload)?;
    peer_device
        .identity_public_key
        .verify(&transcript, payload.signature.as_slice())
}
