use std::fmt;

use af_protocol::{
    REMOTE_AEAD_TAG_LEN, REMOTE_INNER_HEADER_LEN, REMOTE_NOISE_MAX_MESSAGE_BYTES,
    REMOTE_REKEY_AFTER_BYTES, REMOTE_REKEY_AFTER_MESSAGES, REMOTE_REKEY_AFTER_SECS,
    REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES, REMOTE_SESSION_ID_LEN, RemoteDirection,
    RemoteFrameKind, RemoteInnerFrame,
};
use snow::TransportState;
use zeroize::Zeroizing;

use crate::error::SecureError;
use crate::resume::SequenceTracker;

pub const TRANSPORT_AAD_LEN: usize = REMOTE_SESSION_ID_LEN + 8 + 1 + 1;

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
    pub frame_type: RemoteFrameKind,
}

impl TransportAad {
    pub fn encode(self) -> [u8; TRANSPORT_AAD_LEN] {
        let mut out = [0u8; TRANSPORT_AAD_LEN];
        out[0..REMOTE_SESSION_ID_LEN].copy_from_slice(&self.session_id);
        out[REMOTE_SESSION_ID_LEN..REMOTE_SESSION_ID_LEN + 8]
            .copy_from_slice(&self.epoch.to_be_bytes());
        out[REMOTE_SESSION_ID_LEN + 8] = self.direction.as_byte();
        out[REMOTE_SESSION_ID_LEN + 9] = self.frame_type.as_byte();
        out
    }
}

pub struct SecureTransport {
    inner: TransportState,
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
    recv_epoch_started_at_secs: u64,
    rekey_policy: RekeyPolicy,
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
            inner,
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
            recv_epoch_started_at_secs: now_secs,
            rekey_policy,
            closed: false,
        }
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
        self.inner.sending_nonce()
    }

    pub fn receiving_nonce(&self) -> u64 {
        self.inner.receiving_nonce()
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

    pub fn needs_recv_rekey(&self, now_secs: u64, next_payload_len: usize) -> bool {
        self.recv_messages >= self.rekey_policy.max_messages
            || self.recv_bytes.saturating_add(next_payload_len as u64) > self.rekey_policy.max_bytes
            || now_secs.saturating_sub(self.recv_epoch_started_at_secs)
                >= self.rekey_policy.max_age_secs
    }

    pub fn rekey_outgoing(&mut self, now_secs: u64) -> Result<u64, SecureError> {
        if self.closed {
            return Err(SecureError::SessionClosed);
        }
        let next_epoch = self
            .send_epoch
            .checked_add(1)
            .ok_or(SecureError::CounterExhausted)?;
        self.inner.rekey_outgoing();
        self.send_epoch = next_epoch;
        self.send_messages = 0;
        self.send_bytes = 0;
        self.send_epoch_started_at_secs = now_secs;
        Ok(next_epoch)
    }

    pub fn rekey_incoming(&mut self, now_secs: u64) -> Result<u64, SecureError> {
        if self.closed {
            return Err(SecureError::SessionClosed);
        }
        let next_epoch = self
            .recv_epoch
            .checked_add(1)
            .ok_or(SecureError::CounterExhausted)?;
        self.inner.rekey_incoming();
        self.recv_epoch = next_epoch;
        self.recv_messages = 0;
        self.recv_bytes = 0;
        self.recv_epoch_started_at_secs = now_secs;
        Ok(next_epoch)
    }

    pub fn encrypt_frame(
        &mut self,
        kind: RemoteFrameKind,
        flags: u16,
        stream_id: u32,
        payload: &[u8],
        now_secs: u64,
    ) -> Result<Vec<u8>, SecureError> {
        if self.closed {
            return Err(SecureError::SessionClosed);
        }
        if self.needs_send_rekey(now_secs, payload.len()) {
            return Err(SecureError::RekeyRequired);
        }
        let next_seq = self
            .send_seq
            .checked_add(1)
            .ok_or(SecureError::CounterExhausted)?;
        let frame = RemoteInnerFrame::new(kind, flags, stream_id, next_seq, payload.to_vec())?;
        let plaintext = Zeroizing::new(frame.encode()?);
        let cipher_len = plaintext.len().saturating_add(REMOTE_AEAD_TAG_LEN);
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
        let aad = TransportAad {
            session_id: self.session_id,
            epoch: self.send_epoch,
            direction: self.outgoing_direction(),
            frame_type: kind,
        }
        .encode();
        let mut out = vec![0u8; cipher_len];
        let written = self
            .inner
            .write_message_with_additional_data(&aad, &plaintext, &mut out)
            .map_err(|_| SecureError::EncryptFailed)?;
        out.truncate(written);
        self.send_seq = next_seq;
        self.send_messages = self.send_messages.saturating_add(1);
        self.send_bytes = self.send_bytes.saturating_add(payload.len() as u64);
        Ok(out)
    }

    pub fn decrypt_frame(
        &mut self,
        expected_kind: RemoteFrameKind,
        ciphertext: &[u8],
        now_secs: u64,
    ) -> Result<RemoteInnerFrame, SecureError> {
        if self.closed {
            return Err(SecureError::SessionClosed);
        }
        let min_len = REMOTE_INNER_HEADER_LEN + REMOTE_AEAD_TAG_LEN;
        if ciphertext.len() < min_len {
            self.closed = true;
            return Err(SecureError::DecryptFailed);
        }
        if ciphertext.len() > REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES
            || ciphertext.len() > REMOTE_NOISE_MAX_MESSAGE_BYTES
        {
            self.closed = true;
            return Err(SecureError::Wire(
                af_protocol::RemoteWireError::FrameTooLarge {
                    kind: "relay_record",
                    len: ciphertext.len(),
                    max: REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES,
                },
            ));
        }
        let expected_payload_len = ciphertext.len() - min_len;
        if self.needs_recv_rekey(now_secs, expected_payload_len) {
            return Err(SecureError::RekeyRequired);
        }
        let aad = TransportAad {
            session_id: self.session_id,
            epoch: self.recv_epoch,
            direction: self.incoming_direction(),
            frame_type: expected_kind,
        }
        .encode();
        let mut plain = Zeroizing::new(vec![0u8; ciphertext.len() - REMOTE_AEAD_TAG_LEN]);
        let plain_len = match self
            .inner
            .read_message_with_additional_data(&aad, ciphertext, &mut plain)
        {
            Ok(len) => len,
            Err(_) => {
                self.closed = true;
                return Err(SecureError::DecryptFailed);
            }
        };
        let frame = match RemoteInnerFrame::decode(&plain[..plain_len]) {
            Ok(frame) => frame,
            Err(err) => {
                self.closed = true;
                return Err(SecureError::Wire(err));
            }
        };
        if frame.header.kind != expected_kind {
            self.closed = true;
            return Err(SecureError::FrameTypeMismatch);
        }
        if let Err(err) = self.recv_tracker.accept(frame.header.sequence) {
            self.closed = true;
            return Err(err);
        }
        self.recv_messages = self.recv_messages.saturating_add(1);
        self.recv_bytes = self.recv_bytes.saturating_add(frame.payload.len() as u64);
        Ok(frame)
    }

    pub fn close(&mut self) {
        self.closed = true;
    }
}
