use af_protocol::{
    REMOTE_HANDSHAKE_HASH_LEN, REMOTE_HANDSHAKE_MSG1_MAX_BYTES, REMOTE_HANDSHAKE_MSG2_MAX_BYTES,
    REMOTE_NOISE_PATTERN, REMOTE_PROTOCOL_NAME, REMOTE_PROTOCOL_VERSION, REMOTE_SESSION_ID_LEN,
    REMOTE_X25519_KEY_LEN, RemoteAuthPayload, RemoteResumePayload, validate_remote_identifier,
};
use snow::{Builder, HandshakeState};
use subtle::ConstantTimeEq;

use crate::error::SecureError;
use crate::identity::{
    DeviceAllowlist, HostPin, NoiseStaticKeypair, PairedDeviceRecord, auth_signing_transcript,
    noise_params, noise_resolver, push_len_prefixed_str, resume_signing_transcript,
};
use crate::transport::{RekeyPolicy, SecureTransport};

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
    ) -> Result<(SecureTransport, [u8; REMOTE_HANDSHAKE_HASH_LEN]), SecureError> {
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
        let transport_state = self
            .state
            .into_transport_mode()
            .map_err(|_| SecureError::HandshakeFailed)?;
        let transport = SecureTransport::new(
            transport_state,
            session_id,
            initial_epoch,
            true,
            now_secs,
            rekey_policy,
        );
        Ok((transport, handshake_hash))
    }
}

pub struct NoiseResponder {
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
        &mut self,
        msg1: &[u8],
        allowlist: &DeviceAllowlist,
    ) -> Result<VerifiedPeerStatic, SecureError> {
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
        Ok(VerifiedPeerStatic {
            noise_static_public_key,
            device,
        })
    }

    pub fn write_msg2(
        mut self,
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        initial_epoch: u64,
        now_secs: u64,
        rekey_policy: RekeyPolicy,
    ) -> Result<(Vec<u8>, SecureTransport, [u8; REMOTE_HANDSHAKE_HASH_LEN]), SecureError> {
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
        let transport = SecureTransport::new(
            transport_state,
            session_id,
            initial_epoch,
            false,
            now_secs,
            rekey_policy,
        );
        Ok((buf[..len].to_vec(), transport, handshake_hash))
    }
}

pub fn verify_auth_payload(
    payload: &RemoteAuthPayload,
    expected_host_id: &str,
    expected_host_key_epoch: u64,
    expected_handshake_hash: &[u8; REMOTE_HANDSHAKE_HASH_LEN],
    expected_challenge: &[u8; af_protocol::REMOTE_CHALLENGE_LEN],
    peer_device: &PairedDeviceRecord,
    now_ms: u64,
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
    let hash_eq: bool = payload
        .noise_handshake_hash
        .as_bytes()
        .ct_eq(expected_handshake_hash)
        .into();
    if !hash_eq {
        return Err(SecureError::AuthBindingMismatch("noiseHandshakeHash"));
    }
    let challenge_eq: bool = payload
        .challenge
        .as_bytes()
        .ct_eq(expected_challenge)
        .into();
    if !challenge_eq {
        return Err(SecureError::AuthBindingMismatch("challenge"));
    }
    if now_ms >= payload.expires_at_ms {
        return Err(SecureError::AuthExpired);
    }
    let transcript = auth_signing_transcript(payload)?;
    peer_device
        .identity_public_key
        .verify(&transcript, payload.signature.as_slice())
}

pub fn verify_resume_signature(
    payload: &RemoteResumePayload,
    expected_host_id: &str,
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
    if payload.device_id != peer_device.device_id {
        return Err(SecureError::AuthBindingMismatch("deviceId"));
    }
    if payload.key_epoch != peer_device.device_key_epoch {
        return Err(SecureError::DeviceEpochMismatch);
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
