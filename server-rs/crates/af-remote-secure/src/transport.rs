use std::fmt;

use af_protocol::{
    REMOTE_AEAD_TAG_LEN, REMOTE_CHALLENGE_LEN, REMOTE_HANDSHAKE_HASH_LEN,
    REMOTE_INNER_CHUNK_MAX_BYTES, REMOTE_INNER_HEADER_LEN, REMOTE_NOISE_MAX_MESSAGE_BYTES,
    REMOTE_PROTOCOL_VERSION, REMOTE_REKEY_AFTER_BYTES, REMOTE_REKEY_AFTER_MESSAGES,
    REMOTE_REKEY_AFTER_SECS, REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES, REMOTE_SESSION_ID_LEN,
    REMOTE_TICKET_ID_LEN, REMOTE_X25519_KEY_LEN, RemoteAuthOkPayload, RemoteAuthPayload,
    RemoteDirection, RemoteFrameKind, RemoteInnerFrame, RemoteInnerHeader, RemoteResumeOkPayload,
    RemoteResumePayload, RemoteRole,
};
use snow::TransportState;
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

use crate::error::SecureError;
use crate::handshake::{
    AuthVerifyParams, VerifiedNoiseHandshakeProof, verify_auth_payload, verify_resume_signature,
};
use crate::identity::{IdentityPublicKey, PairedDeviceRecord};
use crate::resume::{
    ResumptionTicketIssuer, SequenceTracker, TicketScope, VerifiedResumptionTicket,
};

pub const TRANSPORT_AAD_DOMAIN: &[u8] = b"nara-remote-rec-v1\0";
pub const TRANSPORT_AAD_LEN: usize = TRANSPORT_AAD_DOMAIN.len() + REMOTE_SESSION_ID_LEN + 8 + 1;
const SCRATCH_FIXED_CAPACITY: usize = REMOTE_INNER_HEADER_LEN + REMOTE_INNER_CHUNK_MAX_BYTES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RekeyPolicy {
    pub max_messages: u64,
    pub max_bytes: u64,
    pub max_age_secs: u64,
}

impl Default for RekeyPolicy {
    fn default() -> Self {
        Self {
            max_messages: REMOTE_REKEY_AFTER_MESSAGES,
            max_bytes: REMOTE_REKEY_AFTER_BYTES,
            max_age_secs: REMOTE_REKEY_AFTER_SECS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportAad {
    pub session_id: [u8; REMOTE_SESSION_ID_LEN],
    pub epoch: u64,
    pub direction: RemoteDirection,
}

impl TransportAad {
    pub fn encode(self) -> [u8; TRANSPORT_AAD_LEN] {
        let mut out = [0u8; TRANSPORT_AAD_LEN];
        let domain_len = TRANSPORT_AAD_DOMAIN.len();
        out[0..domain_len].copy_from_slice(TRANSPORT_AAD_DOMAIN);
        out[domain_len..domain_len + REMOTE_SESSION_ID_LEN].copy_from_slice(&self.session_id);
        let epoch_off = domain_len + REMOTE_SESSION_ID_LEN;
        out[epoch_off..epoch_off + 8].copy_from_slice(&self.epoch.to_be_bytes());
        out[epoch_off + 8] = self.direction.as_byte();
        out
    }
}

pub struct VerifiedAuthOk {
    payload: RemoteAuthOkPayload,
    host_id: String,
    host_key_epoch: u64,
    host_identity_pubkey: IdentityPublicKey,
    host_noise_pubkey: [u8; REMOTE_X25519_KEY_LEN],
    handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
    proof_seq: u64,
}

impl fmt::Debug for VerifiedAuthOk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedAuthOk")
            .field("payload", &self.payload)
            .field("host_id", &self.host_id)
            .field("host_key_epoch", &self.host_key_epoch)
            .field("host_identity_pubkey", &self.host_identity_pubkey)
            .field("host_noise_pubkey", &self.host_noise_pubkey)
            .field("handshake_hash", &"[REDACTED]")
            .field("proof_seq", &self.proof_seq)
            .finish()
    }
}

impl VerifiedAuthOk {
    fn new(
        payload: RemoteAuthOkPayload,
        host_id: String,
        host_key_epoch: u64,
        host_identity_pubkey: IdentityPublicKey,
        host_noise_pubkey: [u8; REMOTE_X25519_KEY_LEN],
        handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
        proof_seq: u64,
    ) -> Self {
        Self {
            payload,
            host_id,
            host_key_epoch,
            host_identity_pubkey,
            host_noise_pubkey,
            handshake_hash,
            proof_seq,
        }
    }

    pub const fn payload(&self) -> &RemoteAuthOkPayload {
        &self.payload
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

    pub const fn proof_seq(&self) -> u64 {
        self.proof_seq
    }

    pub const fn connection_generation(&self) -> u64 {
        self.payload.connection_generation
    }

    pub const fn role(&self) -> RemoteRole {
        self.payload.role
    }

    pub fn allowed_project_ids(&self) -> &[String] {
        &self.payload.allowed_project_ids
    }

    pub const fn project_scope_restricted(&self) -> bool {
        self.payload.project_scope_restricted
    }
}

pub struct VerifiedResumeOk {
    payload: RemoteResumeOkPayload,
    handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
    host_noise_pubkey: [u8; REMOTE_X25519_KEY_LEN],
    resumed_ticket_id: [u8; REMOTE_TICKET_ID_LEN],
}

impl fmt::Debug for VerifiedResumeOk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedResumeOk")
            .field("payload", &self.payload)
            .field("handshake_hash", &"[REDACTED]")
            .field("host_noise_pubkey", &self.host_noise_pubkey)
            .field("resumed_ticket_id", &"[REDACTED]")
            .finish()
    }
}

impl VerifiedResumeOk {
    fn new(
        payload: RemoteResumeOkPayload,
        handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
        host_noise_pubkey: [u8; REMOTE_X25519_KEY_LEN],
        resumed_ticket_id: [u8; REMOTE_TICKET_ID_LEN],
    ) -> Self {
        Self {
            payload,
            handshake_hash,
            host_noise_pubkey,
            resumed_ticket_id,
        }
    }

    pub const fn payload(&self) -> &RemoteResumeOkPayload {
        &self.payload
    }

    pub const fn handshake_hash(&self) -> &[u8; REMOTE_HANDSHAKE_HASH_LEN] {
        &self.handshake_hash
    }

    pub const fn host_noise_pubkey(&self) -> &[u8; REMOTE_X25519_KEY_LEN] {
        &self.host_noise_pubkey
    }

    pub const fn resumed_ticket_id(&self) -> &[u8; REMOTE_TICKET_ID_LEN] {
        &self.resumed_ticket_id
    }
}

pub struct ResumeOkExpectation<'a> {
    pub host_id: &'a str,
    pub host_key_epoch: u64,
    pub device_id: &'a str,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub role: RemoteRole,
}

pub struct AuthExpectation<'a> {
    pub host_id: &'a str,
    pub host_key_epoch: u64,
    pub connection_id: &'a str,
    pub session_generation: u64,
    pub challenge: &'a [u8; REMOTE_CHALLENGE_LEN],
    pub peer_device: &'a PairedDeviceRecord,
    pub now_ms: u64,
}

pub struct UnauthenticatedTransport {
    inner: SecureTransport,
    handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
    handshake_proof: Option<VerifiedNoiseHandshakeProof>,
    pending_resume_ticket_id: Option<[u8; REMOTE_TICKET_ID_LEN]>,
}

impl fmt::Debug for UnauthenticatedTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnauthenticatedTransport")
            .field("inner", &self.inner)
            .field("handshake_hash_len", &self.handshake_hash.len())
            .finish()
    }
}

impl Drop for UnauthenticatedTransport {
    fn drop(&mut self) {
        self.handshake_hash.zeroize();
        self.handshake_proof = None;
        if let Some(id) = self.pending_resume_ticket_id.as_mut() {
            id.zeroize();
        }
        self.pending_resume_ticket_id = None;
    }
}

impl UnauthenticatedTransport {
    pub(crate) fn new(
        inner: SecureTransport,
        handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
    ) -> Self {
        Self {
            inner,
            handshake_hash,
            handshake_proof: None,
            pending_resume_ticket_id: None,
        }
    }

    pub(crate) fn new_initiator(
        inner: SecureTransport,
        handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
        handshake_proof: VerifiedNoiseHandshakeProof,
    ) -> Self {
        Self {
            inner,
            handshake_hash,
            handshake_proof: Some(handshake_proof),
            pending_resume_ticket_id: None,
        }
    }

    pub const fn session_id(&self) -> &[u8; REMOTE_SESSION_ID_LEN] {
        self.inner.session_id()
    }

    pub const fn handshake_hash(&self) -> &[u8; REMOTE_HANDSHAKE_HASH_LEN] {
        &self.handshake_hash
    }

    pub const fn handshake_proof(&self) -> Option<&VerifiedNoiseHandshakeProof> {
        self.handshake_proof.as_ref()
    }

    pub const fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    pub fn close(&mut self) {
        self.inner.close();
        self.handshake_hash.zeroize();
        self.handshake_proof = None;
        if let Some(id) = self.pending_resume_ticket_id.as_mut() {
            id.zeroize();
        }
        self.pending_resume_ticket_id = None;
    }

    fn is_allowed_outgoing(&self, kind: RemoteFrameKind) -> bool {
        if self.inner.is_initiator {
            matches!(kind, RemoteFrameKind::Auth | RemoteFrameKind::Resume)
        } else {
            matches!(kind, RemoteFrameKind::AuthOk | RemoteFrameKind::ResumeOk)
        }
    }

    fn is_allowed_incoming(&self, kind: RemoteFrameKind) -> bool {
        if self.inner.is_initiator {
            matches!(kind, RemoteFrameKind::AuthOk | RemoteFrameKind::ResumeOk)
        } else {
            matches!(kind, RemoteFrameKind::Auth | RemoteFrameKind::Resume)
        }
    }

    pub fn encrypt_control_frame(
        &mut self,
        kind: RemoteFrameKind,
        payload: &[u8],
        now_secs: u64,
    ) -> Result<Vec<u8>, SecureError> {
        if self.inner.is_closed() {
            return Err(SecureError::SessionClosed);
        }
        if !self.is_allowed_outgoing(kind) {
            return Err(SecureError::UnauthenticatedFrame);
        }
        if self.inner.is_initiator && kind == RemoteFrameKind::Resume {
            if self.pending_resume_ticket_id.is_some() {
                return Err(SecureError::ProtocolViolation("duplicate_resume"));
            }
            let resume = RemoteResumePayload::decode_and_validate(payload)?;
            let hash_eq: bool = resume
                .noise_handshake_hash
                .as_bytes()
                .ct_eq(&self.handshake_hash)
                .into();
            if !hash_eq {
                return Err(SecureError::AuthBindingMismatch("noiseHandshakeHash"));
            }
            let out = self.inner.encrypt_frame(kind, 0, 0, payload, now_secs)?;
            self.pending_resume_ticket_id = Some(*resume.ticket.ticket_id.as_bytes());
            return Ok(out);
        }
        self.inner.encrypt_frame(kind, 0, 0, payload, now_secs)
    }

    pub fn decrypt_control_frame(
        &mut self,
        ciphertext: &[u8],
    ) -> Result<RemoteInnerFrame, SecureError> {
        if self.inner.is_closed() {
            return Err(SecureError::SessionClosed);
        }
        let frame = match self.inner.decrypt_frame(ciphertext) {
            Ok(frame) => frame,
            Err(err) => {
                self.close();
                return Err(err);
            }
        };
        if !self.is_allowed_incoming(frame.header.kind) {
            self.close();
            return Err(SecureError::UnauthenticatedFrame);
        }
        Ok(frame)
    }

    pub fn complete_auth(
        mut self,
        payload: &RemoteAuthPayload,
        expected: &AuthExpectation<'_>,
    ) -> Result<SecureTransport, SecureError> {
        if self.inner.is_closed() {
            return Err(SecureError::SessionClosed);
        }
        if self.inner.is_initiator {
            return Err(SecureError::AuthBindingMismatch("role"));
        }
        verify_auth_payload(
            payload,
            &AuthVerifyParams {
                host_id: expected.host_id,
                host_key_epoch: expected.host_key_epoch,
                handshake_hash: &self.handshake_hash,
                connection_id: expected.connection_id,
                session_generation: expected.session_generation,
                challenge: expected.challenge,
                peer_device: expected.peer_device,
                now_ms: expected.now_ms,
            },
        )?;
        self.handshake_hash.zeroize();
        let inner = std::mem::replace(&mut self.inner, SecureTransport::new_closed());
        Ok(inner)
    }

    pub fn complete_resume_payload(
        mut self,
        payload: RemoteResumePayload,
        expected_host_id: &str,
        expected_host_key_epoch: u64,
        peer_device: &PairedDeviceRecord,
        issuer: &mut ResumptionTicketIssuer,
        now_ms: u64,
    ) -> Result<
        (
            SecureTransport,
            RemoteResumePayload,
            VerifiedResumptionTicket,
        ),
        SecureError,
    > {
        if self.inner.is_closed() {
            return Err(SecureError::SessionClosed);
        }
        if self.inner.is_initiator {
            self.close();
            return Err(SecureError::AuthBindingMismatch("role"));
        }
        if let Err(err) = verify_resume_signature(
            &payload,
            expected_host_id,
            expected_host_key_epoch,
            &self.handshake_hash,
            peer_device,
        ) {
            self.close();
            return Err(err);
        }
        let scope = TicketScope {
            device_id: &peer_device.device_id,
            host_id: expected_host_id,
            host_key_epoch: expected_host_key_epoch,
            device_key_epoch: peer_device.device_key_epoch,
            permission_epoch: peer_device.permission_epoch,
            role: peer_device.role,
        };
        let ticket = match issuer.consume_ticket(&payload.ticket, &scope, now_ms) {
            Ok(ticket) => ticket,
            Err(err) => {
                self.close();
                return Err(err);
            }
        };
        let id_match: bool = ticket
            .ticket_id
            .ct_eq(payload.ticket.ticket_id.as_bytes())
            .into();
        if !id_match {
            self.close();
            return Err(SecureError::TicketInvalid);
        }
        if ticket.host_id != payload.host_id || ticket.host_id != expected_host_id {
            self.close();
            return Err(SecureError::TicketMismatch("hostId"));
        }
        if ticket.device_id != payload.device_id || ticket.device_id != peer_device.device_id {
            self.close();
            return Err(SecureError::TicketMismatch("deviceId"));
        }
        if ticket.host_key_epoch != payload.host_key_epoch
            || ticket.host_key_epoch != expected_host_key_epoch
        {
            self.close();
            return Err(SecureError::TicketMismatch("hostKeyEpoch"));
        }
        if ticket.device_key_epoch != payload.device_key_epoch
            || ticket.device_key_epoch != peer_device.device_key_epoch
        {
            self.close();
            return Err(SecureError::TicketMismatch("deviceKeyEpoch"));
        }
        if ticket.permission_epoch != payload.permission_epoch
            || ticket.permission_epoch != peer_device.permission_epoch
        {
            self.close();
            return Err(SecureError::TicketMismatch("permissionEpoch"));
        }
        if ticket.role != payload.role || ticket.role != peer_device.role {
            self.close();
            return Err(SecureError::TicketMismatch("role"));
        }
        self.handshake_hash.zeroize();
        let inner = std::mem::replace(&mut self.inner, SecureTransport::new_closed());
        Ok((inner, payload, ticket))
    }

    pub fn complete_resume(
        mut self,
        ciphertext: &[u8],
        expected_host_id: &str,
        expected_host_key_epoch: u64,
        peer_device: &PairedDeviceRecord,
        issuer: &mut ResumptionTicketIssuer,
        now_ms: u64,
    ) -> Result<
        (
            SecureTransport,
            RemoteResumePayload,
            VerifiedResumptionTicket,
        ),
        SecureError,
    > {
        if self.inner.is_closed() {
            return Err(SecureError::SessionClosed);
        }
        if self.inner.is_initiator {
            self.close();
            return Err(SecureError::AuthBindingMismatch("role"));
        }
        let frame = self.decrypt_control_frame(ciphertext)?;
        if frame.header.kind != RemoteFrameKind::Resume {
            self.close();
            return Err(SecureError::FrameTypeMismatch);
        }
        let payload = match RemoteResumePayload::decode_and_validate(&frame.payload) {
            Ok(payload) => payload,
            Err(err) => {
                self.close();
                return Err(SecureError::Wire(err));
            }
        };
        self.complete_resume_payload(
            payload,
            expected_host_id,
            expected_host_key_epoch,
            peer_device,
            issuer,
            now_ms,
        )
    }

    pub fn complete_initiator_auth_ok(
        mut self,
        ciphertext: &[u8],
        expected_host_id: &str,
        expected_host_key_epoch: u64,
        expected_device_id: &str,
        expected_device_key_epoch: u64,
    ) -> Result<(SecureTransport, VerifiedAuthOk), SecureError> {
        if self.inner.is_closed() {
            return Err(SecureError::SessionClosed);
        }
        if !self.inner.is_initiator {
            self.close();
            return Err(SecureError::AuthBindingMismatch("role"));
        }
        let frame = self.decrypt_control_frame(ciphertext)?;
        if frame.header.kind != RemoteFrameKind::AuthOk {
            self.close();
            return Err(SecureError::FrameTypeMismatch);
        }
        let auth_ok = match RemoteAuthOkPayload::decode_and_validate(&frame.payload) {
            Ok(payload) => payload,
            Err(err) => {
                self.close();
                return Err(SecureError::Wire(err));
            }
        };
        if auth_ok.host_id != expected_host_id {
            self.close();
            return Err(SecureError::AuthBindingMismatch("hostId"));
        }
        if auth_ok.host_key_epoch != expected_host_key_epoch {
            self.close();
            return Err(SecureError::AuthBindingMismatch("hostKeyEpoch"));
        }
        if auth_ok.device_id != expected_device_id {
            self.close();
            return Err(SecureError::AuthBindingMismatch("deviceId"));
        }
        if auth_ok.device_key_epoch != expected_device_key_epoch {
            self.close();
            return Err(SecureError::DeviceEpochMismatch);
        }
        let Some(proof) = self.handshake_proof.take() else {
            self.close();
            return Err(SecureError::HandshakeFailed);
        };
        if proof.host_id() != expected_host_id {
            self.close();
            return Err(SecureError::AuthBindingMismatch("hostId"));
        }
        if proof.host_key_epoch() != expected_host_key_epoch {
            self.close();
            return Err(SecureError::AuthBindingMismatch("hostKeyEpoch"));
        }
        let verified_auth_ok = VerifiedAuthOk::new(
            auth_ok,
            proof.host_id().to_owned(),
            proof.host_key_epoch(),
            *proof.host_identity_pubkey(),
            *proof.host_noise_pubkey(),
            *proof.handshake_hash(),
            proof.proof_seq(),
        );
        self.handshake_hash.zeroize();
        let mut inner = std::mem::replace(&mut self.inner, SecureTransport::new_closed());
        inner.set_handshake_proof(Some(proof));
        Ok((inner, verified_auth_ok))
    }

    pub fn complete_initiator_resume_ok(
        mut self,
        ciphertext: &[u8],
        expected: &ResumeOkExpectation<'_>,
    ) -> Result<(SecureTransport, VerifiedResumeOk), SecureError> {
        if self.inner.is_closed() {
            return Err(SecureError::SessionClosed);
        }
        if !self.inner.is_initiator {
            self.close();
            return Err(SecureError::AuthBindingMismatch("role"));
        }
        let frame = self.decrypt_control_frame(ciphertext)?;
        if frame.header.kind != RemoteFrameKind::ResumeOk {
            self.close();
            return Err(SecureError::FrameTypeMismatch);
        }
        let resume_ok = match RemoteResumeOkPayload::decode_and_validate(&frame.payload) {
            Ok(payload) => payload,
            Err(err) => {
                self.close();
                return Err(SecureError::Wire(err));
            }
        };
        let ticket = &resume_ok.next_ticket;
        if ticket.host_id != expected.host_id {
            self.close();
            return Err(SecureError::TicketMismatch("hostId"));
        }
        if ticket.host_key_epoch != expected.host_key_epoch {
            self.close();
            return Err(SecureError::TicketMismatch("hostKeyEpoch"));
        }
        if ticket.device_id != expected.device_id {
            self.close();
            return Err(SecureError::TicketMismatch("deviceId"));
        }
        if ticket.device_key_epoch != expected.device_key_epoch {
            self.close();
            return Err(SecureError::TicketMismatch("deviceKeyEpoch"));
        }
        if ticket.permission_epoch != expected.permission_epoch {
            self.close();
            return Err(SecureError::TicketMismatch("permissionEpoch"));
        }
        if ticket.role != expected.role {
            self.close();
            return Err(SecureError::TicketMismatch("role"));
        }
        let Some(proof) = self.handshake_proof.take() else {
            self.close();
            return Err(SecureError::HandshakeFailed);
        };
        if proof.host_id() != expected.host_id {
            self.close();
            return Err(SecureError::TicketMismatch("hostId"));
        }
        if proof.host_key_epoch() != expected.host_key_epoch {
            self.close();
            return Err(SecureError::TicketMismatch("hostKeyEpoch"));
        }
        let Some(resumed_ticket_id) = self.pending_resume_ticket_id.take() else {
            self.close();
            return Err(SecureError::TicketInvalid);
        };
        let verified_ok = VerifiedResumeOk::new(
            resume_ok,
            *proof.handshake_hash(),
            *proof.host_noise_pubkey(),
            resumed_ticket_id,
        );
        self.handshake_hash.zeroize();
        let mut inner = std::mem::replace(&mut self.inner, SecureTransport::new_closed());
        inner.set_handshake_proof(Some(proof));
        Ok((inner, verified_ok))
    }
}

pub struct SecureTransport {
    inner: Option<TransportState>,
    session_id: [u8; REMOTE_SESSION_ID_LEN],
    is_initiator: bool,
    send_epoch: u64,
    recv_epoch: u64,
    send_seq: u64,
    recv_tracker: SequenceTracker,
    send_messages: u64,
    recv_messages: u64,
    send_bytes: u64,
    recv_bytes: u64,
    send_epoch_started_at_secs: u64,
    rekey_policy: RekeyPolicy,
    handshake_proof: Option<VerifiedNoiseHandshakeProof>,
    send_scratch: Zeroizing<Vec<u8>>,
    recv_scratch: Zeroizing<Vec<u8>>,
    closed: bool,
}

impl fmt::Debug for SecureTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecureTransport")
            .field("is_initiator", &self.is_initiator)
            .field("send_epoch", &self.send_epoch)
            .field("recv_epoch", &self.recv_epoch)
            .field("send_seq", &self.send_seq)
            .field("closed", &self.closed)
            .finish()
    }
}

impl Drop for SecureTransport {
    fn drop(&mut self) {
        self.zeroize_secrets();
    }
}

impl SecureTransport {
    pub(crate) fn new(
        inner: TransportState,
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        initial_epoch: u64,
        is_initiator: bool,
        now_secs: u64,
        rekey_policy: RekeyPolicy,
    ) -> Self {
        Self {
            inner: Some(inner),
            session_id,
            is_initiator,
            send_epoch: initial_epoch,
            recv_epoch: initial_epoch,
            send_seq: 0,
            recv_tracker: SequenceTracker::new(),
            send_messages: 0,
            recv_messages: 0,
            send_bytes: 0,
            recv_bytes: 0,
            send_epoch_started_at_secs: now_secs,
            rekey_policy,
            handshake_proof: None,
            send_scratch: Zeroizing::new(Vec::new()),
            recv_scratch: Zeroizing::new(Vec::new()),
            closed: false,
        }
    }

    fn new_closed() -> Self {
        Self {
            inner: None,
            session_id: [0u8; REMOTE_SESSION_ID_LEN],
            is_initiator: false,
            send_epoch: 0,
            recv_epoch: 0,
            send_seq: 0,
            recv_tracker: SequenceTracker::new(),
            send_messages: 0,
            recv_messages: 0,
            send_bytes: 0,
            recv_bytes: 0,
            send_epoch_started_at_secs: 0,
            rekey_policy: RekeyPolicy::default(),
            handshake_proof: None,
            send_scratch: Zeroizing::new(Vec::new()),
            recv_scratch: Zeroizing::new(Vec::new()),
            closed: true,
        }
    }

    fn set_handshake_proof(&mut self, proof: Option<VerifiedNoiseHandshakeProof>) {
        self.handshake_proof = proof;
    }

    fn ensure_scratch_capacity(scratch: &mut Zeroizing<Vec<u8>>, min_capacity: usize) {
        if scratch.capacity() < min_capacity {
            let old_cap = scratch.capacity();
            if old_cap > 0 {
                scratch.resize(old_cap, 0);
                scratch.zeroize();
            }
            let target_cap = min_capacity.max(SCRATCH_FIXED_CAPACITY);
            scratch.reserve_exact(target_cap);
        }
    }

    fn zeroize_secrets(&mut self) {
        self.closed = true;
        self.session_id.zeroize();
        self.handshake_proof = None;
        let send_cap = self.send_scratch.capacity();
        self.send_scratch.resize(send_cap, 0);
        self.send_scratch.zeroize();
        let recv_cap = self.recv_scratch.capacity();
        self.recv_scratch.resize(recv_cap, 0);
        self.recv_scratch.zeroize();
        if let Some(mut state) = self.inner.take() {
            let zero = [0u8; 32];
            state.rekey_manually(Some(&zero), Some(&zero));
        }
    }

    pub const fn handshake_proof(&self) -> Option<&VerifiedNoiseHandshakeProof> {
        self.handshake_proof.as_ref()
    }

    pub const fn session_id(&self) -> &[u8; REMOTE_SESSION_ID_LEN] {
        &self.session_id
    }

    pub const fn send_epoch(&self) -> u64 {
        self.send_epoch
    }

    pub const fn recv_epoch(&self) -> u64 {
        self.recv_epoch
    }

    pub const fn send_seq(&self) -> u64 {
        self.send_seq
    }

    pub const fn recv_highest_seq(&self) -> Option<u64> {
        self.recv_tracker.highest_seq()
    }

    pub fn sending_nonce(&self) -> u64 {
        self.inner.as_ref().map_or(0, TransportState::sending_nonce)
    }

    pub fn receiving_nonce(&self) -> u64 {
        self.inner
            .as_ref()
            .map_or(0, TransportState::receiving_nonce)
    }

    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    pub const fn outgoing_direction(&self) -> RemoteDirection {
        if self.is_initiator {
            RemoteDirection::ClientToHost
        } else {
            RemoteDirection::HostToClient
        }
    }

    pub const fn incoming_direction(&self) -> RemoteDirection {
        if self.is_initiator {
            RemoteDirection::HostToClient
        } else {
            RemoteDirection::ClientToHost
        }
    }

    pub fn needs_send_rekey(&self, now_secs: u64, next_payload_len: usize) -> bool {
        self.send_messages >= self.rekey_policy.max_messages
            || self.send_bytes.saturating_add(next_payload_len as u64) > self.rekey_policy.max_bytes
            || now_secs.saturating_sub(self.send_epoch_started_at_secs)
                >= self.rekey_policy.max_age_secs
    }

    pub fn needs_recv_rekey(&self, next_payload_len: usize) -> bool {
        self.recv_messages >= self.rekey_policy.max_messages
            || self.recv_bytes.saturating_add(next_payload_len as u64) > self.rekey_policy.max_bytes
    }

    pub fn initiate_rekey(&mut self, now_secs: u64) -> Result<(Vec<u8>, u64), SecureError> {
        if self.closed {
            return Err(SecureError::SessionClosed);
        }
        let next_epoch = self
            .send_epoch
            .checked_add(1)
            .ok_or(SecureError::CounterExhausted)?;
        let payload = next_epoch.to_be_bytes();
        let frame_bytes = self.encrypt_frame_raw(RemoteFrameKind::Rekey, 0, 0, &payload)?;
        let new_epoch = self.rekey_outgoing(now_secs)?;
        Ok((frame_bytes, new_epoch))
    }

    fn rekey_outgoing(&mut self, now_secs: u64) -> Result<u64, SecureError> {
        if self.closed {
            return Err(SecureError::SessionClosed);
        }
        let state = self.inner.as_mut().ok_or(SecureError::SessionClosed)?;
        let next_epoch = self
            .send_epoch
            .checked_add(1)
            .ok_or(SecureError::CounterExhausted)?;
        state.rekey_outgoing();
        self.send_epoch = next_epoch;
        self.send_messages = 0;
        self.send_bytes = 0;
        self.send_epoch_started_at_secs = now_secs;
        Ok(next_epoch)
    }

    fn rekey_incoming(&mut self) -> Result<u64, SecureError> {
        if self.closed {
            return Err(SecureError::SessionClosed);
        }
        let state = self.inner.as_mut().ok_or(SecureError::SessionClosed)?;
        let next_epoch = self
            .recv_epoch
            .checked_add(1)
            .ok_or(SecureError::CounterExhausted)?;
        state.rekey_incoming();
        self.recv_epoch = next_epoch;
        self.recv_messages = 0;
        self.recv_bytes = 0;
        Ok(next_epoch)
    }

    fn encrypt_frame_raw_into(
        &mut self,
        kind: RemoteFrameKind,
        flags: u16,
        stream_id: u32,
        payload: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<(), SecureError> {
        let next_seq = match self.send_seq.checked_add(1) {
            Some(seq) => seq,
            None => {
                out.clear();
                return Err(SecureError::CounterExhausted);
            }
        };
        let payload_length = match u32::try_from(payload.len()) {
            Ok(len) => len,
            Err(_) => {
                out.clear();
                return Err(SecureError::Wire(
                    af_protocol::RemoteWireError::FrameTooLarge {
                        kind: if kind.is_control() {
                            "control_frame"
                        } else {
                            "inner_chunk"
                        },
                        len: payload.len(),
                        max: kind.max_payload_bytes(),
                    },
                ));
            }
        };
        let header = RemoteInnerHeader {
            version: REMOTE_PROTOCOL_VERSION,
            kind,
            flags,
            stream_id,
            sequence: next_seq,
            payload_length,
        };
        let header_bytes = match header.encode() {
            Ok(bytes) => bytes,
            Err(err) => {
                out.clear();
                return Err(SecureError::Wire(err));
            }
        };
        let plain_len = REMOTE_INNER_HEADER_LEN.saturating_add(payload.len());
        let cipher_len = plain_len.saturating_add(REMOTE_AEAD_TAG_LEN);
        if cipher_len > REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES
            || cipher_len > REMOTE_NOISE_MAX_MESSAGE_BYTES
        {
            out.clear();
            return Err(SecureError::Wire(
                af_protocol::RemoteWireError::FrameTooLarge {
                    kind: "relay_record",
                    len: cipher_len,
                    max: REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES,
                },
            ));
        }
        let aad = TransportAad {
            session_id: self.session_id,
            epoch: self.send_epoch,
            direction: self.outgoing_direction(),
        }
        .encode();
        let Some(state) = self.inner.as_mut() else {
            out.clear();
            return Err(SecureError::SessionClosed);
        };
        Self::ensure_scratch_capacity(&mut self.send_scratch, plain_len);
        self.send_scratch.clear();
        self.send_scratch.extend_from_slice(&header_bytes);
        self.send_scratch.extend_from_slice(payload);
        if out.len() < cipher_len {
            out.resize(cipher_len, 0);
        } else {
            out.truncate(cipher_len);
        }
        let write_res = state.write_message_with_additional_data(&aad, &self.send_scratch, out);
        self.send_scratch.zeroize();
        let written = match write_res {
            Ok(len) => len,
            Err(_) => {
                out.clear();
                return Err(SecureError::EncryptFailed);
            }
        };
        out.truncate(written);
        self.send_seq = next_seq;
        self.send_messages = self.send_messages.saturating_add(1);
        self.send_bytes = self.send_bytes.saturating_add(payload.len() as u64);
        Ok(())
    }

    fn encrypt_frame_raw(
        &mut self,
        kind: RemoteFrameKind,
        flags: u16,
        stream_id: u32,
        payload: &[u8],
    ) -> Result<Vec<u8>, SecureError> {
        let mut out = Vec::new();
        self.encrypt_frame_raw_into(kind, flags, stream_id, payload, &mut out)?;
        Ok(out)
    }

    pub fn encrypt_frame_into(
        &mut self,
        kind: RemoteFrameKind,
        flags: u16,
        stream_id: u32,
        payload: &[u8],
        now_secs: u64,
        out: &mut Vec<u8>,
    ) -> Result<(), SecureError> {
        if self.closed {
            out.clear();
            return Err(SecureError::SessionClosed);
        }
        if kind == RemoteFrameKind::Rekey {
            out.clear();
            return Err(SecureError::FrameTypeMismatch);
        }
        if self.needs_send_rekey(now_secs, payload.len()) {
            out.clear();
            return Err(SecureError::RekeyRequired);
        }
        self.encrypt_frame_raw_into(kind, flags, stream_id, payload, out)
    }

    pub fn encrypt_frame(
        &mut self,
        kind: RemoteFrameKind,
        flags: u16,
        stream_id: u32,
        payload: &[u8],
        now_secs: u64,
    ) -> Result<Vec<u8>, SecureError> {
        let mut out = Vec::new();
        self.encrypt_frame_into(kind, flags, stream_id, payload, now_secs, &mut out)?;
        Ok(out)
    }

    pub fn encrypt_frame_auto_rekey(
        &mut self,
        kind: RemoteFrameKind,
        flags: u16,
        stream_id: u32,
        payload: &[u8],
        now_secs: u64,
    ) -> Result<(Option<Vec<u8>>, Vec<u8>), SecureError> {
        if self.closed || self.inner.is_none() {
            return Err(SecureError::SessionClosed);
        }
        if kind == RemoteFrameKind::Rekey {
            return Err(SecureError::FrameTypeMismatch);
        }
        let payload_length = u32::try_from(payload.len()).map_err(|_| {
            SecureError::Wire(af_protocol::RemoteWireError::FrameTooLarge {
                kind: if kind.is_control() {
                    "control_frame"
                } else {
                    "inner_chunk"
                },
                len: payload.len(),
                max: kind.max_payload_bytes(),
            })
        })?;
        let probe_header = RemoteInnerHeader {
            version: REMOTE_PROTOCOL_VERSION,
            kind,
            flags,
            stream_id,
            sequence: 1,
            payload_length,
        };
        probe_header.validate().map_err(SecureError::Wire)?;
        let plain_len = REMOTE_INNER_HEADER_LEN.saturating_add(payload.len());
        let cipher_len = plain_len.saturating_add(REMOTE_AEAD_TAG_LEN);
        if cipher_len > REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES
            || cipher_len > REMOTE_NOISE_MAX_MESSAGE_BYTES
        {
            return Err(SecureError::Wire(
                af_protocol::RemoteWireError::FrameTooLarge {
                    kind: "relay_record",
                    len: cipher_len,
                    max: REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES,
                },
            ));
        }
        let needs_rekey = self.needs_send_rekey(now_secs, payload.len());
        if needs_rekey {
            if self.send_epoch.checked_add(1).is_none() || self.send_seq.checked_add(2).is_none() {
                return Err(SecureError::CounterExhausted);
            }
            if (payload.len() as u64) > self.rekey_policy.max_bytes {
                return Err(SecureError::RekeyRequired);
            }
        } else if self.send_seq.checked_add(1).is_none() {
            return Err(SecureError::CounterExhausted);
        }
        let rekey_frame = if needs_rekey {
            Some(self.initiate_rekey(now_secs)?.0)
        } else {
            None
        };
        let mut out = Vec::new();
        if let Err(err) =
            self.encrypt_frame_into(kind, flags, stream_id, payload, now_secs, &mut out)
        {
            if rekey_frame.is_some() {
                self.zeroize_secrets();
            }
            return Err(err);
        }
        Ok((rekey_frame, out))
    }

    pub fn decrypt_frame_slice(
        &mut self,
        ciphertext: &[u8],
    ) -> Result<(RemoteInnerHeader, &[u8]), SecureError> {
        if self.closed {
            return Err(SecureError::SessionClosed);
        }
        let min_len = REMOTE_INNER_HEADER_LEN + REMOTE_AEAD_TAG_LEN;
        if ciphertext.len() < min_len {
            self.zeroize_secrets();
            return Err(SecureError::DecryptFailed);
        }
        if ciphertext.len() > REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES
            || ciphertext.len() > REMOTE_NOISE_MAX_MESSAGE_BYTES
        {
            self.zeroize_secrets();
            return Err(SecureError::Wire(
                af_protocol::RemoteWireError::FrameTooLarge {
                    kind: "relay_record",
                    len: ciphertext.len(),
                    max: REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES,
                },
            ));
        }
        let expected_payload_len = ciphertext.len() - min_len;
        let rekey_limit_reached = self.needs_recv_rekey(expected_payload_len);
        let aad = TransportAad {
            session_id: self.session_id,
            epoch: self.recv_epoch,
            direction: self.incoming_direction(),
        }
        .encode();
        let plain_cap = ciphertext.len() - REMOTE_AEAD_TAG_LEN;
        Self::ensure_scratch_capacity(&mut self.recv_scratch, plain_cap);
        if plain_cap < self.recv_scratch.len() {
            self.recv_scratch[plain_cap..].zeroize();
            self.recv_scratch.truncate(plain_cap);
        } else {
            self.recv_scratch.resize(plain_cap, 0);
        }
        let plain_len = {
            let Some(state) = self.inner.as_mut() else {
                self.zeroize_secrets();
                return Err(SecureError::SessionClosed);
            };
            match state.read_message_with_additional_data(&aad, ciphertext, &mut self.recv_scratch)
            {
                Ok(len) => len,
                Err(_) => {
                    self.zeroize_secrets();
                    return Err(SecureError::DecryptFailed);
                }
            }
        };
        let (header, rekey_bytes) =
            match RemoteInnerFrame::decode_borrowed(&self.recv_scratch[..plain_len]) {
                Ok((header, payload)) => {
                    let rekey_bytes = if header.kind == RemoteFrameKind::Rekey {
                        Some(<[u8; 8]>::try_from(payload).ok())
                    } else {
                        None
                    };
                    (header, rekey_bytes)
                }
                Err(err) => {
                    self.zeroize_secrets();
                    return Err(SecureError::Wire(err));
                }
            };
        if let Err(err) = self.recv_tracker.accept(header.sequence) {
            self.zeroize_secrets();
            return Err(err);
        }
        if let Some(maybe_bytes) = rekey_bytes {
            let Some(bytes) = maybe_bytes else {
                self.zeroize_secrets();
                return Err(SecureError::DecryptFailed);
            };
            let target_epoch = u64::from_be_bytes(bytes);
            if Some(target_epoch) != self.recv_epoch.checked_add(1) {
                self.zeroize_secrets();
                return Err(SecureError::DecryptFailed);
            }
            self.rekey_incoming()?;
            return Ok((
                header,
                &self.recv_scratch[REMOTE_INNER_HEADER_LEN..plain_len],
            ));
        }
        if rekey_limit_reached {
            self.zeroize_secrets();
            return Err(SecureError::RekeyRequired);
        }
        let payload_len = plain_len - REMOTE_INNER_HEADER_LEN;
        self.recv_messages = self.recv_messages.saturating_add(1);
        self.recv_bytes = self.recv_bytes.saturating_add(payload_len as u64);
        Ok((
            header,
            &self.recv_scratch[REMOTE_INNER_HEADER_LEN..plain_len],
        ))
    }

    pub fn decrypt_frame_into(
        &mut self,
        ciphertext: &[u8],
        out_payload: &mut Vec<u8>,
    ) -> Result<RemoteInnerHeader, SecureError> {
        out_payload.clear();
        let (header, payload) = self.decrypt_frame_slice(ciphertext)?;
        out_payload.reserve(payload.len());
        out_payload.extend_from_slice(payload);
        self.recv_scratch.zeroize();
        Ok(header)
    }

    pub fn decrypt_frame(&mut self, ciphertext: &[u8]) -> Result<RemoteInnerFrame, SecureError> {
        let mut payload = Vec::new();
        let header = self.decrypt_frame_into(ciphertext, &mut payload)?;
        Ok(RemoteInnerFrame { header, payload })
    }

    pub fn decrypt_expected_control_frame(
        &mut self,
        expected_kind: RemoteFrameKind,
        ciphertext: &[u8],
    ) -> Result<RemoteInnerFrame, SecureError> {
        let frame = self.decrypt_frame(ciphertext)?;
        if frame.header.kind != expected_kind {
            self.zeroize_secrets();
            return Err(SecureError::FrameTypeMismatch);
        }
        Ok(frame)
    }

    pub fn close(&mut self) {
        self.zeroize_secrets();
    }
}
