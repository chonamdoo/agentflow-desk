use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::fmt;

use af_protocol::{
    REMOTE_AEAD_TAG_LEN, REMOTE_NONCE_LEN, REMOTE_PROTOCOL_VERSION, REMOTE_REPLAY_WINDOW_SIZE,
    REMOTE_RESUMPTION_TICKET_TTL_SECS, REMOTE_TICKET_ID_LEN, RedactedArray, RedactedBytes,
    RemoteResumptionTicketEnvelope, RemoteRole, validate_remote_identifier,
};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf::{self, HKDF_SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::SecureError;
use crate::identity::push_len_prefixed_str;

const TICKET_KEY_LEN: usize = 32;
const TICKET_AAD_DOMAIN: &[u8] = b"nara-remote-ticket-v2\0";
const TICKET_KEY_INFO: &[u8] = b"nara-remote-ticket-subkey-v1\0";
pub const MAX_CONSUMED_TICKETS: usize = 65_536;

struct HkdfAes256Key;

impl hkdf::KeyType for HkdfAes256Key {
    fn len(&self) -> usize {
        TICKET_KEY_LEN
    }
}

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

    fn derive_subkey(
        &self,
        ticket_id: &[u8; REMOTE_TICKET_ID_LEN],
    ) -> Result<LessSafeKey, SecureError> {
        let salt = hkdf::Salt::new(HKDF_SHA256, ticket_id);
        let prk = salt.extract(&self.0);
        let info = [TICKET_KEY_INFO];
        let okm = prk
            .expand(&info, HkdfAes256Key)
            .map_err(|_| SecureError::InvalidKey("ticket_subkey"))?;
        let mut raw = Zeroizing::new([0u8; TICKET_KEY_LEN]);
        okm.fill(raw.as_mut_slice())
            .map_err(|_| SecureError::InvalidKey("ticket_subkey"))?;
        let unbound = UnboundKey::new(&AES_256_GCM, raw.as_slice())
            .map_err(|_| SecureError::InvalidKey("ticket_subkey"))?;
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
    pub host_key_epoch: u64,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub role: RemoteRole,
    pub client_seq: u64,
    pub server_seq: u64,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
}

#[derive(Clone, Copy)]
struct TicketBinding<'a> {
    version: u8,
    ticket_id: &'a [u8; REMOTE_TICKET_ID_LEN],
    host_id: &'a str,
    host_key_epoch: u64,
    device_id: &'a str,
    device_key_epoch: u64,
    permission_epoch: u64,
    role: RemoteRole,
    expires_at_ms: u64,
}

fn build_ticket_aad(binding: TicketBinding<'_>) -> Result<Vec<u8>, SecureError> {
    let mut out = Vec::with_capacity(96 + binding.host_id.len() + binding.device_id.len());
    out.extend_from_slice(TICKET_AAD_DOMAIN);
    out.push(binding.version);
    out.extend_from_slice(binding.ticket_id);
    push_len_prefixed_str(&mut out, binding.host_id)
        .map_err(|_| SecureError::TicketMismatch("hostId"))?;
    out.extend_from_slice(&binding.host_key_epoch.to_be_bytes());
    push_len_prefixed_str(&mut out, binding.device_id)
        .map_err(|_| SecureError::TicketMismatch("deviceId"))?;
    out.extend_from_slice(&binding.device_key_epoch.to_be_bytes());
    out.extend_from_slice(&binding.permission_epoch.to_be_bytes());
    out.push(binding.role.as_byte());
    out.extend_from_slice(&binding.expires_at_ms.to_be_bytes());
    Ok(out)
}

fn encode_ticket_plaintext(
    ticket: &VerifiedResumptionTicket,
) -> Result<Zeroizing<Vec<u8>>, SecureError> {
    let mut out = Vec::with_capacity(128 + ticket.host_id.len() + ticket.device_id.len());
    out.push(REMOTE_PROTOCOL_VERSION);
    out.extend_from_slice(&ticket.ticket_id);
    push_len_prefixed_str(&mut out, &ticket.host_id).map_err(|_| SecureError::TicketInvalid)?;
    out.extend_from_slice(&ticket.host_key_epoch.to_be_bytes());
    push_len_prefixed_str(&mut out, &ticket.device_id).map_err(|_| SecureError::TicketInvalid)?;
    out.extend_from_slice(&ticket.device_key_epoch.to_be_bytes());
    out.extend_from_slice(&ticket.permission_epoch.to_be_bytes());
    out.push(ticket.role.as_byte());
    out.extend_from_slice(&ticket.issued_at_ms.to_be_bytes());
    out.extend_from_slice(&ticket.expires_at_ms.to_be_bytes());
    out.extend_from_slice(&ticket.client_seq.to_be_bytes());
    out.extend_from_slice(&ticket.server_seq.to_be_bytes());
    Ok(Zeroizing::new(out))
}

fn read_u8(input: &mut &[u8]) -> Result<u8, SecureError> {
    if input.is_empty() {
        return Err(SecureError::TicketInvalid);
    }
    let val = input[0];
    *input = &input[1..];
    Ok(val)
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
    let host_key_epoch = read_u64(&mut rest)?;

    let device_len = read_u16(&mut rest)?;
    if rest.len() < device_len {
        return Err(SecureError::TicketInvalid);
    }
    let device_id = std::str::from_utf8(&rest[..device_len])
        .map_err(|_| SecureError::TicketInvalid)?
        .to_owned();
    rest = &rest[device_len..];
    let device_key_epoch = read_u64(&mut rest)?;
    let permission_epoch = read_u64(&mut rest)?;
    let role =
        RemoteRole::from_byte(read_u8(&mut rest)?).map_err(|_| SecureError::TicketInvalid)?;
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
        host_key_epoch,
        device_key_epoch,
        permission_epoch,
        role,
        client_seq,
        server_seq,
        issued_at_ms,
        expires_at_ms,
    })
}

#[derive(Clone, Copy)]
pub struct TicketScope<'a> {
    pub device_id: &'a str,
    pub host_id: &'a str,
    pub host_key_epoch: u64,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub role: RemoteRole,
}

pub struct TicketIssueRequest<'a> {
    pub device_id: &'a str,
    pub host_key_epoch: u64,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub role: RemoteRole,
    pub client_seq: u64,
    pub server_seq: u64,
    pub now_ms: u64,
}

pub struct ResumptionTicketIssuer {
    key: ResumptionTicketKey,
    host_id: String,
    max_ttl_ms: u64,
    max_consumed: usize,
    high_water_now_ms: u64,
    consumed: HashSet<[u8; REMOTE_TICKET_ID_LEN]>,
    expiry_heap: BinaryHeap<Reverse<(u64, [u8; REMOTE_TICKET_ID_LEN])>>,
}

impl fmt::Debug for ResumptionTicketIssuer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResumptionTicketIssuer")
            .field("host_id", &self.host_id)
            .field("max_ttl_ms", &self.max_ttl_ms)
            .field("max_consumed", &self.max_consumed)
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
            max_consumed: MAX_CONSUMED_TICKETS,
            high_water_now_ms: 0,
            consumed: HashSet::new(),
            expiry_heap: BinaryHeap::new(),
        })
    }

    pub fn with_max_consumed(mut self, max_consumed: usize) -> Result<Self, SecureError> {
        if max_consumed == 0 || max_consumed > MAX_CONSUMED_TICKETS {
            return Err(SecureError::TicketInvalid);
        }
        self.max_consumed = max_consumed;
        Ok(self)
    }

    pub fn rotate_key(&mut self, new_key: ResumptionTicketKey) {
        let same_key: bool = self.key.0.ct_eq(&new_key.0).into();
        if same_key {
            return;
        }
        self.key = new_key;
        self.consumed.clear();
        self.expiry_heap.clear();
    }

    pub fn invalidate_all(&mut self) -> Result<(), SecureError> {
        let next = ResumptionTicketKey::generate()?;
        self.rotate_key(next);
        Ok(())
    }

    fn prune_expired(&mut self, effective_now_ms: u64) {
        while let Some(&Reverse((exp, id))) = self.expiry_heap.peek() {
            if exp <= effective_now_ms {
                self.expiry_heap.pop();
                self.consumed.remove(&id);
            } else {
                break;
            }
        }
    }

    pub fn issue_ticket(
        &self,
        req: TicketIssueRequest<'_>,
    ) -> Result<RemoteResumptionTicketEnvelope, SecureError> {
        validate_remote_identifier(req.device_id, "deviceId")?;
        let rng = SystemRandom::new();
        let mut ticket_id = [0u8; REMOTE_TICKET_ID_LEN];
        let mut nonce_bytes = [0u8; REMOTE_NONCE_LEN];
        rng.fill(&mut ticket_id)
            .map_err(|_| SecureError::RngFailed)?;
        rng.fill(&mut nonce_bytes)
            .map_err(|_| SecureError::RngFailed)?;
        let expires_at_ms = req
            .now_ms
            .checked_add(self.max_ttl_ms)
            .ok_or(SecureError::CounterExhausted)?;
        let payload = VerifiedResumptionTicket {
            ticket_id,
            device_id: req.device_id.to_owned(),
            host_id: self.host_id.clone(),
            host_key_epoch: req.host_key_epoch,
            device_key_epoch: req.device_key_epoch,
            permission_epoch: req.permission_epoch,
            role: req.role,
            client_seq: req.client_seq,
            server_seq: req.server_seq,
            issued_at_ms: req.now_ms,
            expires_at_ms,
        };
        let mut buf = encode_ticket_plaintext(&payload)?;
        let aad_bytes = build_ticket_aad(TicketBinding {
            version: REMOTE_PROTOCOL_VERSION,
            ticket_id: &ticket_id,
            host_id: &self.host_id,
            host_key_epoch: req.host_key_epoch,
            device_id: req.device_id,
            device_key_epoch: req.device_key_epoch,
            permission_epoch: req.permission_epoch,
            role: req.role,
            expires_at_ms,
        })?;
        let subkey = self.key.derive_subkey(&ticket_id)?;
        let tag = subkey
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
            host_key_epoch: req.host_key_epoch,
            device_id: req.device_id.to_owned(),
            device_key_epoch: req.device_key_epoch,
            permission_epoch: req.permission_epoch,
            role: req.role,
            expires_at_ms,
            nonce: RedactedArray(nonce_bytes),
            ciphertext: RedactedBytes(ciphertext),
        })
    }

    pub fn consume_ticket(
        &mut self,
        envelope: &RemoteResumptionTicketEnvelope,
        expected: &TicketScope<'_>,
        now_ms: u64,
    ) -> Result<VerifiedResumptionTicket, SecureError> {
        envelope.validate()?;
        let effective_now_ms = now_ms.max(self.high_water_now_ms);
        self.high_water_now_ms = effective_now_ms;

        if envelope.host_id != self.host_id || envelope.host_id != expected.host_id {
            return Err(SecureError::TicketMismatch("hostId"));
        }
        if envelope.host_key_epoch != expected.host_key_epoch {
            return Err(SecureError::TicketMismatch("hostKeyEpoch"));
        }
        if envelope.device_id != expected.device_id {
            return Err(SecureError::TicketMismatch("deviceId"));
        }
        if envelope.device_key_epoch != expected.device_key_epoch {
            return Err(SecureError::TicketMismatch("deviceKeyEpoch"));
        }
        if envelope.permission_epoch != expected.permission_epoch {
            return Err(SecureError::TicketMismatch("permissionEpoch"));
        }
        if envelope.role != expected.role {
            return Err(SecureError::TicketMismatch("role"));
        }
        if effective_now_ms >= envelope.expires_at_ms {
            return Err(SecureError::TicketExpired);
        }
        let aad_bytes = build_ticket_aad(TicketBinding {
            version: envelope.version,
            ticket_id: envelope.ticket_id.as_bytes(),
            host_id: &envelope.host_id,
            host_key_epoch: envelope.host_key_epoch,
            device_id: &envelope.device_id,
            device_key_epoch: envelope.device_key_epoch,
            permission_epoch: envelope.permission_epoch,
            role: envelope.role,
            expires_at_ms: envelope.expires_at_ms,
        })?;
        let mut in_out = Zeroizing::new(envelope.ciphertext.as_slice().to_vec());
        let subkey = self.key.derive_subkey(envelope.ticket_id.as_bytes())?;
        let plain = subkey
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
        if ticket.host_id != self.host_id || ticket.host_id != expected.host_id {
            return Err(SecureError::TicketMismatch("hostId"));
        }
        if ticket.host_key_epoch != expected.host_key_epoch {
            return Err(SecureError::TicketMismatch("hostKeyEpoch"));
        }
        if ticket.device_id != expected.device_id {
            return Err(SecureError::TicketMismatch("deviceId"));
        }
        if ticket.device_key_epoch != expected.device_key_epoch {
            return Err(SecureError::TicketMismatch("deviceKeyEpoch"));
        }
        if ticket.permission_epoch != expected.permission_epoch {
            return Err(SecureError::TicketMismatch("permissionEpoch"));
        }
        if ticket.role != expected.role {
            return Err(SecureError::TicketMismatch("role"));
        }
        if ticket.expires_at_ms != envelope.expires_at_ms {
            return Err(SecureError::TicketInvalid);
        }
        if ticket.issued_at_ms > effective_now_ms {
            return Err(SecureError::TicketInvalid);
        }
        if effective_now_ms >= ticket.expires_at_ms {
            return Err(SecureError::TicketExpired);
        }
        if ticket.expires_at_ms.saturating_sub(ticket.issued_at_ms) > self.max_ttl_ms {
            return Err(SecureError::TicketInvalid);
        }
        self.prune_expired(effective_now_ms);
        if self.consumed.contains(&ticket.ticket_id) {
            return Err(SecureError::TicketReplayed);
        }
        if self.consumed.len() >= self.max_consumed {
            return Err(SecureError::TicketCacheFull);
        }
        self.consumed.insert(ticket.ticket_id);
        self.expiry_heap
            .push(Reverse((ticket.expires_at_ms, ticket.ticket_id)));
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

#[derive(Debug, Clone, PartialEq, Eq)]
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

    pub fn activate_candidate(
        &mut self,
        previous_generation: u64,
        candidate_generation: u64,
    ) -> Result<u64, SecureError> {
        if previous_generation != self.active_generation {
            return Err(SecureError::StaleGeneration);
        }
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
        if claimed_server_seq > self.cursor.server_seq {
            return Err(SecureError::SequenceOutOfWindow);
        }
        let resync_required = claimed_server_seq < self.cursor.server_seq
            || claimed_client_seq != self.cursor.client_seq;
        Ok(resync_required)
    }
}
