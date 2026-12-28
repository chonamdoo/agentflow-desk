use std::collections::HashMap;
use std::fmt;

use af_protocol::{
    REMOTE_AEAD_TAG_LEN, REMOTE_NONCE_LEN, REMOTE_PROTOCOL_VERSION, REMOTE_REPLAY_WINDOW_SIZE,
    REMOTE_RESUMPTION_TICKET_TTL_SECS, REMOTE_TICKET_ID_LEN, RedactedArray, RedactedBytes,
    RemoteResumptionTicketEnvelope, validate_remote_identifier,
};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::SecureError;
use crate::identity::push_len_prefixed_str;

const TICKET_KEY_LEN: usize = 32;
const TICKET_AAD_DOMAIN: &[u8] = b"nara-remote-ticket-v1\0";

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct ResumptionTicketKey([u8; TICKET_KEY_LEN]);

impl ResumptionTicketKey {
    pub fn generate() -> Result<Self, SecureError> {
        let rng = SystemRandom::new();
        let mut key = [0u8; TICKET_KEY_LEN];
        rng.fill(&mut key).map_err(|_| SecureError::RngFailed)?;
        Ok(Self(key))
    }

    pub fn from_bytes(bytes: [u8; TICKET_KEY_LEN]) -> Result<Self, SecureError> {
        let is_zero: bool = bytes.ct_eq(&[0u8; TICKET_KEY_LEN]).into();
        if is_zero {
            return Err(SecureError::InvalidKey("ticket_key_zero"));
        }
        Ok(Self(bytes))
    }

    fn less_safe_key(&self) -> Result<LessSafeKey, SecureError> {
        let unbound = UnboundKey::new(&AES_256_GCM, &self.0)
            .map_err(|_| SecureError::InvalidKey("ticket_key"))?;
        Ok(LessSafeKey::new(unbound))
    }
}

impl fmt::Debug for ResumptionTicketKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResumptionTicketKey")
            .field("key", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedResumptionTicket {
    pub ticket_id: [u8; REMOTE_TICKET_ID_LEN],
    pub device_id: String,
    pub host_id: String,
    pub key_epoch: u64,
    pub client_seq: u64,
    pub server_seq: u64,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
}

fn build_ticket_aad(
    version: u8,
    ticket_id: &[u8; REMOTE_TICKET_ID_LEN],
    host_id: &str,
    device_id: &str,
    key_epoch: u64,
    expires_at_ms: u64,
) -> Result<Vec<u8>, SecureError> {
    let mut out = Vec::with_capacity(64 + host_id.len() + device_id.len());
    out.extend_from_slice(TICKET_AAD_DOMAIN);
    out.push(version);
    out.extend_from_slice(ticket_id);
    push_len_prefixed_str(&mut out, host_id).map_err(|_| SecureError::TicketMismatch("hostId"))?;
    push_len_prefixed_str(&mut out, device_id)
        .map_err(|_| SecureError::TicketMismatch("deviceId"))?;
    out.extend_from_slice(&key_epoch.to_be_bytes());
    out.extend_from_slice(&expires_at_ms.to_be_bytes());
    Ok(out)
}

fn encode_ticket_plaintext(
    ticket: &VerifiedResumptionTicket,
) -> Result<Zeroizing<Vec<u8>>, SecureError> {
    let mut out = Vec::with_capacity(96 + ticket.host_id.len() + ticket.device_id.len());
    out.push(REMOTE_PROTOCOL_VERSION);
    out.extend_from_slice(&ticket.ticket_id);
    push_len_prefixed_str(&mut out, &ticket.host_id).map_err(|_| SecureError::TicketInvalid)?;
    push_len_prefixed_str(&mut out, &ticket.device_id).map_err(|_| SecureError::TicketInvalid)?;
    out.extend_from_slice(&ticket.key_epoch.to_be_bytes());
    out.extend_from_slice(&ticket.issued_at_ms.to_be_bytes());
    out.extend_from_slice(&ticket.expires_at_ms.to_be_bytes());
    out.extend_from_slice(&ticket.client_seq.to_be_bytes());
    out.extend_from_slice(&ticket.server_seq.to_be_bytes());
    Ok(Zeroizing::new(out))
}

fn read_u16(input: &mut &[u8]) -> Result<usize, SecureError> {
    if input.len() < 2 {
        return Err(SecureError::TicketInvalid);
    }
    let val = u16::from_be_bytes([input[0], input[1]]) as usize;
    *input = &input[2..];
    Ok(val)
}

fn read_u64(input: &mut &[u8]) -> Result<u64, SecureError> {
    if input.len() < 8 {
        return Err(SecureError::TicketInvalid);
    }
    let val = u64::from_be_bytes([
        input[0], input[1], input[2], input[3], input[4], input[5], input[6], input[7],
    ]);
    *input = &input[8..];
    Ok(val)
}

fn decode_ticket_plaintext(bytes: &[u8]) -> Result<VerifiedResumptionTicket, SecureError> {
    let mut rest = bytes;
    if rest.len() < 1 + REMOTE_TICKET_ID_LEN {
        return Err(SecureError::TicketInvalid);
    }
    if rest[0] != REMOTE_PROTOCOL_VERSION {
        return Err(SecureError::TicketInvalid);
    }
    rest = &rest[1..];
    let mut ticket_id = [0u8; REMOTE_TICKET_ID_LEN];
    ticket_id.copy_from_slice(&rest[..REMOTE_TICKET_ID_LEN]);
    rest = &rest[REMOTE_TICKET_ID_LEN..];

    let host_len = read_u16(&mut rest)?;
    if rest.len() < host_len {
        return Err(SecureError::TicketInvalid);
    }
    let host_id = std::str::from_utf8(&rest[..host_len])
        .map_err(|_| SecureError::TicketInvalid)?
        .to_owned();
    rest = &rest[host_len..];

    let device_len = read_u16(&mut rest)?;
    if rest.len() < device_len {
        return Err(SecureError::TicketInvalid);
    }
    let device_id = std::str::from_utf8(&rest[..device_len])
        .map_err(|_| SecureError::TicketInvalid)?
        .to_owned();
    rest = &rest[device_len..];

    let key_epoch = read_u64(&mut rest)?;
    let issued_at_ms = read_u64(&mut rest)?;
    let expires_at_ms = read_u64(&mut rest)?;
    let client_seq = read_u64(&mut rest)?;
    let server_seq = read_u64(&mut rest)?;
    if !rest.is_empty() {
        return Err(SecureError::TicketInvalid);
    }
    Ok(VerifiedResumptionTicket {
        ticket_id,
        device_id,
        host_id,
        key_epoch,
        client_seq,
        server_seq,
        issued_at_ms,
        expires_at_ms,
    })
}

pub struct ResumptionTicketIssuer {
    key: ResumptionTicketKey,
    host_id: String,
    max_ttl_ms: u64,
    consumed: HashMap<[u8; REMOTE_TICKET_ID_LEN], u64>,
}

impl fmt::Debug for ResumptionTicketIssuer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResumptionTicketIssuer")
            .field("host_id", &self.host_id)
            .field("max_ttl_ms", &self.max_ttl_ms)
            .field("consumed_count", &self.consumed.len())
            .finish()
    }
}

impl ResumptionTicketIssuer {
    pub fn new(
        host_id: String,
        key: ResumptionTicketKey,
        max_ttl_secs: u64,
    ) -> Result<Self, SecureError> {
        validate_remote_identifier(&host_id, "hostId")?;
        if max_ttl_secs == 0 || max_ttl_secs > REMOTE_RESUMPTION_TICKET_TTL_SECS {
            return Err(SecureError::TicketInvalid);
        }
        Ok(Self {
            key,
            host_id,
            max_ttl_ms: max_ttl_secs.saturating_mul(1_000),
            consumed: HashMap::new(),
        })
    }

    pub fn rotate_key(&mut self, new_key: ResumptionTicketKey) {
        self.key = new_key;
        self.consumed.clear();
    }

    pub fn invalidate_all(&mut self) -> Result<(), SecureError> {
        let next = ResumptionTicketKey::generate()?;
        self.rotate_key(next);
        Ok(())
    }

    pub fn issue_ticket(
        &self,
        device_id: &str,
        key_epoch: u64,
        client_seq: u64,
        server_seq: u64,
        now_ms: u64,
    ) -> Result<RemoteResumptionTicketEnvelope, SecureError> {
        validate_remote_identifier(device_id, "deviceId")?;
        let rng = SystemRandom::new();
        let mut ticket_id = [0u8; REMOTE_TICKET_ID_LEN];
        let mut nonce_bytes = [0u8; REMOTE_NONCE_LEN];
        rng.fill(&mut ticket_id)
            .map_err(|_| SecureError::RngFailed)?;
        rng.fill(&mut nonce_bytes)
            .map_err(|_| SecureError::RngFailed)?;
        let expires_at_ms = now_ms
            .checked_add(self.max_ttl_ms)
            .ok_or(SecureError::CounterExhausted)?;
        let payload = VerifiedResumptionTicket {
            ticket_id,
            device_id: device_id.to_owned(),
            host_id: self.host_id.clone(),
            key_epoch,
            client_seq,
            server_seq,
            issued_at_ms: now_ms,
            expires_at_ms,
        };
        let mut buf = encode_ticket_plaintext(&payload)?;
        let aad_bytes = build_ticket_aad(
            REMOTE_PROTOCOL_VERSION,
            &ticket_id,
            &self.host_id,
            device_id,
            key_epoch,
            expires_at_ms,
        )?;
        let key = self.key.less_safe_key()?;
        let tag = key
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(&aad_bytes),
                buf.as_mut_slice(),
            )
            .map_err(|_| SecureError::EncryptFailed)?;
        let mut ciphertext = Vec::with_capacity(buf.len() + REMOTE_AEAD_TAG_LEN);
        ciphertext.extend_from_slice(&buf);
        ciphertext.extend_from_slice(tag.as_ref());
        Ok(RemoteResumptionTicketEnvelope {
            version: REMOTE_PROTOCOL_VERSION,
            ticket_id: RedactedArray(ticket_id),
            host_id: self.host_id.clone(),
            device_id: device_id.to_owned(),
            key_epoch,
            expires_at_ms,
            nonce: RedactedArray(nonce_bytes),
            ciphertext: RedactedBytes(ciphertext),
        })
    }

    pub fn consume_ticket(
        &mut self,
        envelope: &RemoteResumptionTicketEnvelope,
        expected_device_id: &str,
        expected_host_id: &str,
        expected_key_epoch: u64,
        now_ms: u64,
    ) -> Result<VerifiedResumptionTicket, SecureError> {
        envelope.validate()?;
        if envelope.host_id != self.host_id || envelope.host_id != expected_host_id {
            return Err(SecureError::TicketMismatch("hostId"));
        }
        if envelope.device_id != expected_device_id {
            return Err(SecureError::TicketMismatch("deviceId"));
        }
        if envelope.key_epoch != expected_key_epoch {
            return Err(SecureError::TicketMismatch("keyEpoch"));
        }
        if now_ms >= envelope.expires_at_ms {
            return Err(SecureError::TicketExpired);
        }
        let aad_bytes = build_ticket_aad(
            envelope.version,
            envelope.ticket_id.as_bytes(),
            &envelope.host_id,
            &envelope.device_id,
            envelope.key_epoch,
            envelope.expires_at_ms,
        )?;
        let mut in_out = Zeroizing::new(envelope.ciphertext.as_slice().to_vec());
        let key = self.key.less_safe_key()?;
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(*envelope.nonce.as_bytes()),
                Aad::from(&aad_bytes),
                in_out.as_mut_slice(),
            )
            .map_err(|_| SecureError::TicketInvalid)?;
        let ticket = decode_ticket_plaintext(plain)?;
        let id_match: bool = ticket.ticket_id.ct_eq(envelope.ticket_id.as_bytes()).into();
        if !id_match {
            return Err(SecureError::TicketInvalid);
        }
        if ticket.host_id != self.host_id || ticket.host_id != expected_host_id {
            return Err(SecureError::TicketMismatch("hostId"));
        }
        if ticket.device_id != expected_device_id {
            return Err(SecureError::TicketMismatch("deviceId"));
        }
        if ticket.key_epoch != expected_key_epoch {
            return Err(SecureError::TicketMismatch("keyEpoch"));
        }
        if ticket.expires_at_ms != envelope.expires_at_ms {
            return Err(SecureError::TicketInvalid);
        }
        if ticket.issued_at_ms > now_ms {
            return Err(SecureError::TicketInvalid);
        }
        if now_ms >= ticket.expires_at_ms {
            return Err(SecureError::TicketExpired);
        }
        if ticket.expires_at_ms.saturating_sub(ticket.issued_at_ms) > self.max_ttl_ms {
            return Err(SecureError::TicketInvalid);
        }
        self.consumed.retain(|_, exp| *exp > now_ms);
        if self.consumed.contains_key(&ticket.ticket_id) {
            return Err(SecureError::TicketReplayed);
        }
        self.consumed.insert(ticket.ticket_id, ticket.expires_at_ms);
        Ok(ticket)
    }

    pub fn consumed_count(&self) -> usize {
        self.consumed.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SequenceTracker {
    highest: Option<u64>,
    window: u64,
}

impl Default for SequenceTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl SequenceTracker {
    pub const fn new() -> Self {
        Self {
            highest: None,
            window: 0,
        }
    }

    pub const fn highest_seq(&self) -> Option<u64> {
        self.highest
    }

    pub fn accept(&mut self, seq: u64) -> Result<(), SecureError> {
        let Some(highest) = self.highest else {
            self.highest = Some(seq);
            self.window = 1;
            return Ok(());
        };
        if seq > highest {
            let diff = seq - highest;
            if diff >= REMOTE_REPLAY_WINDOW_SIZE {
                self.window = 1;
            } else {
                self.window = (self.window << diff) | 1;
            }
            self.highest = Some(seq);
            return Ok(());
        }
        let diff = highest - seq;
        if diff >= REMOTE_REPLAY_WINDOW_SIZE {
            return Err(SecureError::SequenceOutOfWindow);
        }
        let mask = 1u64 << diff;
        if (self.window & mask) != 0 {
            return Err(SecureError::ReplayDetected);
        }
        self.window |= mask;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorState {
    pub client_seq: u64,
    pub server_seq: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandoverCoordinator {
    active_generation: u64,
    cursor: CursorState,
}

impl HandoverCoordinator {
    pub const fn new(initial_generation: u64) -> Self {
        Self {
            active_generation: initial_generation,
            cursor: CursorState {
                client_seq: 0,
                server_seq: 0,
            },
        }
    }

    pub const fn active_generation(&self) -> u64 {
        self.active_generation
    }

    pub const fn cursor(&self) -> CursorState {
        self.cursor
    }

    pub const fn is_write_allowed(&self, generation: u64) -> bool {
        generation == self.active_generation
    }

    pub fn activate_candidate(&mut self, candidate_generation: u64) -> Result<u64, SecureError> {
        if candidate_generation <= self.active_generation {
            return Err(SecureError::StaleGeneration);
        }
        self.active_generation = candidate_generation;
        Ok(self.active_generation)
    }

    pub fn advance_client_seq(&mut self, generation: u64, seq: u64) -> Result<(), SecureError> {
        if !self.is_write_allowed(generation) {
            return Err(SecureError::StaleGeneration);
        }
        if seq <= self.cursor.client_seq {
            return Err(SecureError::ReplayDetected);
        }
        self.cursor.client_seq = seq;
        Ok(())
    }

    pub fn advance_server_seq(&mut self, generation: u64, seq: u64) -> Result<(), SecureError> {
        if !self.is_write_allowed(generation) {
            return Err(SecureError::StaleGeneration);
        }
        if seq <= self.cursor.server_seq {
            return Err(SecureError::ReplayDetected);
        }
        self.cursor.server_seq = seq;
        Ok(())
    }

    pub fn apply_resumed_cursor(
        &mut self,
        ticket: &VerifiedResumptionTicket,
        claimed_client_seq: u64,
        claimed_server_seq: u64,
    ) -> Result<bool, SecureError> {
        if claimed_client_seq < ticket.client_seq || claimed_server_seq < ticket.server_seq {
            return Err(SecureError::SequenceOutOfWindow);
        }
        let resync_required = claimed_server_seq < self.cursor.server_seq
            || claimed_client_seq < self.cursor.client_seq;
        Ok(resync_required)
    }
}
