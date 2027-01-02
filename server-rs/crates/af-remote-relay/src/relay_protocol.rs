use bytes::{BufMut, Bytes, BytesMut};
use serde::{Deserialize, Serialize};

pub const RELAY_SUBPROTOCOL: &str = "nara-remote-v1";
pub const RELAY_PROTOCOL_VERSION: u8 = 1;
pub const ROUTE_ID_LEN: usize = 16;
pub const RELAY_ENVELOPE_HEADER_LEN: usize = 1 + 1 + ROUTE_ID_LEN + 4;
pub const MAX_IDENTIFIER_LEN: usize = 64;

pub const HOST_PROOF_DOMAIN: &[u8] = b"nara-remote-relay-host-auth-v1";
pub const CLIENT_TICKET_DOMAIN: &[u8] = b"nara-remote-relay-client-ticket-v1";

pub type RouteId = [u8; ROUTE_ID_LEN];

pub fn is_valid_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_IDENTIFIER_LEN {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum EnvelopeKind {
    Data = 0x01,
    ClientAttached = 0x02,
    ClientDetached = 0x03,
    Error = 0x04,
    ActivateRoute = 0x05,
}

impl EnvelopeKind {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0x01 => Some(Self::Data),
            0x02 => Some(Self::ClientAttached),
            0x03 => Some(Self::ClientDetached),
            0x04 => Some(Self::Error),
            0x05 => Some(Self::ActivateRoute),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayEnvelope {
    pub kind: EnvelopeKind,
    pub route_id: RouteId,
    pub payload: Bytes,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EnvelopeError {
    #[error("envelope header too short")]
    TruncatedHeader,
    #[error("unsupported relay protocol version")]
    UnsupportedVersion,
    #[error("unknown relay envelope kind")]
    UnknownKind,
    #[error("envelope payload exceeds configured frame limit")]
    OversizedPayload,
    #[error("envelope payload length does not match frame size")]
    LengthMismatch,
}

impl RelayEnvelope {
    pub fn data(route_id: RouteId, payload: Bytes) -> Self {
        Self {
            kind: EnvelopeKind::Data,
            route_id,
            payload,
        }
    }

    pub fn control(kind: EnvelopeKind, route_id: RouteId, payload: Bytes) -> Self {
        Self {
            kind,
            route_id,
            payload,
        }
    }

    pub fn encode(&self, max_payload_bytes: usize) -> Result<Bytes, EnvelopeError> {
        if self.payload.len() > max_payload_bytes {
            return Err(EnvelopeError::OversizedPayload);
        }
        let payload_len =
            u32::try_from(self.payload.len()).map_err(|_| EnvelopeError::OversizedPayload)?;
        let mut buf = BytesMut::with_capacity(RELAY_ENVELOPE_HEADER_LEN + self.payload.len());
        buf.put_u8(RELAY_PROTOCOL_VERSION);
        buf.put_u8(self.kind as u8);
        buf.put_slice(&self.route_id);
        buf.put_u32(payload_len);
        buf.put_slice(&self.payload);
        Ok(buf.freeze())
    }

    fn decode_header(
        raw: &[u8],
        max_payload_bytes: usize,
    ) -> Result<(EnvelopeKind, RouteId, usize), EnvelopeError> {
        if raw.len() < RELAY_ENVELOPE_HEADER_LEN {
            return Err(EnvelopeError::TruncatedHeader);
        }
        if raw[0] != RELAY_PROTOCOL_VERSION {
            return Err(EnvelopeError::UnsupportedVersion);
        }
        let kind = EnvelopeKind::from_u8(raw[1]).ok_or(EnvelopeError::UnknownKind)?;
        let mut route_id = [0u8; ROUTE_ID_LEN];
        route_id.copy_from_slice(&raw[2..2 + ROUTE_ID_LEN]);
        let len_bytes: [u8; 4] = raw[2 + ROUTE_ID_LEN..RELAY_ENVELOPE_HEADER_LEN]
            .try_into()
            .map_err(|_| EnvelopeError::TruncatedHeader)?;
        let payload_len = u32::from_be_bytes(len_bytes) as usize;
        if payload_len > max_payload_bytes {
            return Err(EnvelopeError::OversizedPayload);
        }
        let remaining = raw.len() - RELAY_ENVELOPE_HEADER_LEN;
        if remaining != payload_len {
            return Err(EnvelopeError::LengthMismatch);
        }
        Ok((kind, route_id, payload_len))
    }

    pub fn decode(raw: &[u8], max_payload_bytes: usize) -> Result<Self, EnvelopeError> {
        let (kind, route_id, _) = Self::decode_header(raw, max_payload_bytes)?;
        let payload = Bytes::copy_from_slice(&raw[RELAY_ENVELOPE_HEADER_LEN..]);
        Ok(Self {
            kind,
            route_id,
            payload,
        })
    }

    pub fn decode_bytes(raw: Bytes, max_payload_bytes: usize) -> Result<Self, EnvelopeError> {
        let (kind, route_id, _) = Self::decode_header(&raw, max_payload_bytes)?;
        let payload = raw.slice(RELAY_ENVELOPE_HEADER_LEN..);
        Ok(Self {
            kind,
            route_id,
            payload,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelayChallenge {
    pub protocol: String,
    pub role: String,
    pub nonce: String,
    pub expires_at_unix_secs: u64,
    pub max_frame_bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostHello {
    pub host_id: String,
    pub timestamp_unix_secs: u64,
    pub expires_at_unix_secs: u64,
    pub signature: String,
    #[serde(default)]
    pub replace_existing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientTicket {
    pub host_id: String,
    pub session_slot: String,
    pub jti: String,
    pub expires_at_unix_secs: u64,
    pub mac: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientHello {
    pub host_id: String,
    pub session_slot: String,
    pub client_conn_id: String,
    #[serde(default)]
    pub ticket: Option<ClientTicket>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostAuthOk {
    pub status: String,
    pub max_frame_bytes: usize,
    pub max_clients: usize,
    pub idle_timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientAuthOk {
    pub status: String,
    pub max_frame_bytes: usize,
    pub idle_timeout_secs: u64,
    pub handover: bool,
    #[serde(default)]
    pub pending_handover: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelayErrorFrame {
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientAttachedPayload {
    pub session_slot: String,
    pub client_conn_id: String,
    pub handover: bool,
    #[serde(default)]
    pub requires_activation: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientDetachedPayload {
    pub session_slot: String,
    pub client_conn_id: String,
    pub reason: String,
}

pub fn host_proof_message(
    host_id: &str,
    challenge_nonce_hex: &str,
    timestamp_unix_secs: u64,
    expires_at_unix_secs: u64,
    replace_existing: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(
        HOST_PROOF_DOMAIN.len() + host_id.len() + challenge_nonce_hex.len() + 32,
    );
    out.extend_from_slice(HOST_PROOF_DOMAIN);
    out.push(0);
    out.extend_from_slice(host_id.as_bytes());
    out.push(0);
    out.extend_from_slice(challenge_nonce_hex.as_bytes());
    out.push(0);
    out.extend_from_slice(&timestamp_unix_secs.to_be_bytes());
    out.extend_from_slice(&expires_at_unix_secs.to_be_bytes());
    out.push(u8::from(replace_existing));
    out
}

pub fn client_ticket_message(
    host_id: &str,
    session_slot: &str,
    jti: &str,
    expires_at_unix_secs: u64,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(
        CLIENT_TICKET_DOMAIN.len() + host_id.len() + session_slot.len() + jti.len() + 16,
    );
    out.extend_from_slice(CLIENT_TICKET_DOMAIN);
    out.push(0);
    out.extend_from_slice(host_id.as_bytes());
    out.push(0);
    out.extend_from_slice(session_slot.as_bytes());
    out.push(0);
    out.extend_from_slice(jti.as_bytes());
    out.push(0);
    out.extend_from_slice(&expires_at_unix_secs.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_roundtrip_and_bounds() {
        let route_id = [0x42u8; ROUTE_ID_LEN];
        let payload = Bytes::from_static(b"\x00\xffopaque\xfe");
        let env = RelayEnvelope::data(route_id, payload.clone());
        let encoded = env.encode(256 * 1024).unwrap();
        let decoded = RelayEnvelope::decode(&encoded, 256 * 1024).unwrap();
        assert_eq!(decoded.kind, EnvelopeKind::Data);
        assert_eq!(decoded.route_id, route_id);
        assert_eq!(decoded.payload, payload);

        let oversized = RelayEnvelope::data(route_id, Bytes::from(vec![7u8; 256 * 1024 + 1]));
        assert_eq!(
            oversized.encode(256 * 1024),
            Err(EnvelopeError::OversizedPayload)
        );
        assert_eq!(
            RelayEnvelope::decode(&encoded[..5], 256 * 1024),
            Err(EnvelopeError::TruncatedHeader)
        );

        let mut bad_ver = encoded.to_vec();
        bad_ver[0] = 9;
        assert_eq!(
            RelayEnvelope::decode(&bad_ver, 256 * 1024),
            Err(EnvelopeError::UnsupportedVersion)
        );

        let mut bad_kind = encoded.to_vec();
        bad_kind[1] = 0x7f;
        assert_eq!(
            RelayEnvelope::decode(&bad_kind, 256 * 1024),
            Err(EnvelopeError::UnknownKind)
        );

        let mut truncated_payload = encoded.to_vec();
        truncated_payload.pop();
        assert_eq!(
            RelayEnvelope::decode(&truncated_payload, 256 * 1024),
            Err(EnvelopeError::LengthMismatch)
        );
    }

    #[test]
    fn decode_bytes_zero_copy_shares_backing_buffer_and_validates_bounds() {
        let route_id = [0x99u8; ROUTE_ID_LEN];
        let payload = Bytes::from(vec![0xABu8; 16 * 1024]);
        let encoded = RelayEnvelope::data(route_id, payload.clone())
            .encode(256 * 1024)
            .unwrap();
        let expected_ptr = encoded.as_ptr() as usize + RELAY_ENVELOPE_HEADER_LEN;
        let decoded = RelayEnvelope::decode_bytes(encoded.clone(), 256 * 1024).unwrap();
        assert_eq!(decoded.kind, EnvelopeKind::Data);
        assert_eq!(decoded.route_id, route_id);
        assert_eq!(decoded.payload, payload);
        assert_eq!(decoded.payload.as_ptr() as usize, expected_ptr);
        assert_eq!(
            RelayEnvelope::decode_bytes(encoded.slice(..5), 256 * 1024),
            Err(EnvelopeError::TruncatedHeader)
        );
        assert_eq!(
            RelayEnvelope::decode_bytes(encoded, 1024),
            Err(EnvelopeError::OversizedPayload)
        );
    }

    #[test]
    fn identifier_validation_rejects_unsafe_values() {
        assert!(is_valid_id("host_01-seoul.node"));
        assert!(!is_valid_id(""));
        assert!(!is_valid_id("bad id"));
        assert!(!is_valid_id("bad/id"));
        assert!(!is_valid_id("bad\nid"));
        assert!(!is_valid_id(&"a".repeat(MAX_IDENTIFIER_LEN + 1)));
    }
}
