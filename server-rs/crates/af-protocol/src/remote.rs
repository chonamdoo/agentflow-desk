use std::fmt;

use serde::{Deserialize, Serialize};

pub const REMOTE_PROTOCOL_NAME: &str = "nara-remote-v1";
pub const REMOTE_PROTOCOL_VERSION: u8 = 1;
pub const REMOTE_NOISE_PATTERN: &str = "Noise_IK_25519_AESGCM_SHA256";
pub const REMOTE_CIPHER_SUITE: &str = "Noise_IK_25519_AESGCM_SHA256";

pub const REMOTE_ROUTE_ID_LEN: usize = 16;
pub const REMOTE_SESSION_ID_LEN: usize = 16;
pub const REMOTE_TICKET_ID_LEN: usize = 16;
pub const REMOTE_NONCE_LEN: usize = 12;
pub const REMOTE_AEAD_TAG_LEN: usize = 16;
pub const REMOTE_X25519_KEY_LEN: usize = 32;
pub const REMOTE_HANDSHAKE_HASH_LEN: usize = 32;
pub const REMOTE_CHALLENGE_LEN: usize = 32;
pub const REMOTE_P256_SIG_LEN: usize = 64;
pub const REMOTE_P256_PUBKEY_LEN: usize = 65;

pub const REMOTE_INNER_HEADER_LEN: usize = 20;
pub const REMOTE_RELAY_HEADER_LEN: usize = 18;
pub const REMOTE_OUTER_FRAME_MAX_BYTES: usize = 256 * 1024;
pub const REMOTE_INNER_CHUNK_MAX_BYTES: usize = 16 * 1024;
pub const REMOTE_CONTROL_FRAME_MAX_BYTES: usize = 12 * 1024;
pub const REMOTE_NOISE_MAX_MESSAGE_BYTES: usize = 65_535;
pub const REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES: usize =
    REMOTE_INNER_HEADER_LEN + REMOTE_INNER_CHUNK_MAX_BYTES + REMOTE_AEAD_TAG_LEN;
pub const REMOTE_HANDSHAKE_MSG1_MAX_BYTES: usize = 256;
pub const REMOTE_HANDSHAKE_MSG2_MAX_BYTES: usize = 256;

pub const REMOTE_MAX_ACTIVE_STREAMS: u32 = 64;
pub const REMOTE_MAX_ID_LEN: usize = 128;
pub const REMOTE_MAX_PROJECT_IDS: usize = 256;
pub const REMOTE_MAX_ERROR_MESSAGE_LEN: usize = 256;
pub const REMOTE_MAX_TICKET_CIPHERTEXT_BYTES: usize = 1024;

pub const REMOTE_RESUMPTION_TICKET_TTL_SECS: u64 = 60;
pub const REMOTE_REKEY_AFTER_SECS: u64 = 1_800;
pub const REMOTE_REKEY_AFTER_BYTES: u64 = 1024 * 1024 * 1024;
pub const REMOTE_REKEY_AFTER_MESSAGES: u64 = 1 << 20;
pub const REMOTE_REPLAY_WINDOW_SIZE: u64 = 64;
pub const REMOTE_QR_INVITE_MAX_TTL_MS: u64 = 120_000;
pub const REMOTE_QR_INVITE_SECRET_MIN_LEN: usize = 16;
pub const REMOTE_QR_INVITE_SECRET_MAX_LEN: usize = 64;
pub const REMOTE_MAX_RELAY_ENDPOINT_LEN: usize = 256;
pub const REMOTE_MAX_KEY_FINGERPRINT_LEN: usize = 128;
pub const REMOTE_MAX_SCOPE_LEN: usize = 64;
pub const REMOTE_MAX_ADMISSION_TOKEN_LEN: usize = 1024;
pub const REMOTE_ADMISSION_TOKEN_MIN_LEN: usize = 16;
pub const REMOTE_ADMISSION_TICKET_MAX_TTL_MS: u64 = 300_000;
pub const REMOTE_SCOPE_MOBILE_READONLY: &str = "mobile:readonly";
pub const REMOTE_DEFAULT_DPOP_MAX_AGE_SECS: u64 = 60;
pub const REMOTE_DPOP_MAX_FUTURE_SKEW_SECS: u64 = 30;
pub const REMOTE_SHA256_LEN: usize = 32;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RedactedBytes(pub Vec<u8>);

impl RedactedBytes {
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for RedactedBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[REDACTED; {} bytes]", self.0.len())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RedactedArray<const N: usize>(#[serde(with = "serde_fixed_bytes")] pub [u8; N]);

impl<const N: usize> RedactedArray<N> {
    pub const fn as_bytes(&self) -> &[u8; N] {
        &self.0
    }
}

impl<const N: usize> fmt::Debug for RedactedArray<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[REDACTED; {N} bytes]")
    }
}

mod serde_fixed_bytes {
    use serde::{Deserializer, Serializer, de};

    pub fn serialize<S, const N: usize>(bytes: &[u8; N], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_bytes(bytes)
    }

    pub fn deserialize<'de, D, const N: usize>(deserializer: D) -> Result<[u8; N], D::Error>
    where
        D: Deserializer<'de>,
    {
        struct FixedBytesVisitor<const M: usize>;

        impl<'de, const M: usize> de::Visitor<'de> for FixedBytesVisitor<M> {
            type Value = [u8; M];

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(formatter, "a byte array of length {M}")
            }

            fn visit_bytes<E>(self, v: &[u8]) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                v.try_into().map_err(|_| E::invalid_length(v.len(), &self))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: de::SeqAccess<'de>,
            {
                let mut out = [0u8; M];
                for (idx, slot) in out.iter_mut().enumerate() {
                    *slot = seq
                        .next_element()?
                        .ok_or_else(|| de::Error::invalid_length(idx, &self))?;
                }
                if seq.next_element::<u8>()?.is_some() {
                    return Err(de::Error::invalid_length(M + 1, &self));
                }
                Ok(out)
            }
        }

        deserializer.deserialize_bytes(FixedBytesVisitor::<N>)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteWireError {
    UnsupportedVersion(u8),
    Truncated {
        expected_min: usize,
        actual: usize,
    },
    TrailingBytes(usize),
    InvalidFrameKind(u8),
    InvalidDirection(u8),
    EmptyPayload,
    LengthMismatch {
        declared: usize,
        actual: usize,
    },
    FrameTooLarge {
        kind: &'static str,
        len: usize,
        max: usize,
    },
    InvalidStreamId {
        frame_kind: RemoteFrameKind,
        stream_id: u32,
    },
    InvalidIdentifier(&'static str),
    InvalidField(&'static str),
}

impl fmt::Display for RemoteWireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion(v) => write!(f, "unsupported remote protocol version: {v}"),
            Self::Truncated {
                expected_min,
                actual,
            } => write!(
                f,
                "frame truncated: need >= {expected_min} bytes, got {actual}"
            ),
            Self::TrailingBytes(count) => write!(f, "frame has {count} unexpected trailing bytes"),
            Self::InvalidFrameKind(byte) => write!(f, "unknown remote frame kind: 0x{byte:02x}"),
            Self::InvalidDirection(byte) => write!(f, "unknown remote direction: 0x{byte:02x}"),
            Self::EmptyPayload => f.write_str("frame payload or ciphertext must not be empty"),
            Self::LengthMismatch { declared, actual } => {
                write!(
                    f,
                    "declared length {declared} does not match actual {actual}"
                )
            }
            Self::FrameTooLarge { kind, len, max } => {
                write!(f, "{kind} size {len} exceeds maximum {max}")
            }
            Self::InvalidStreamId {
                frame_kind,
                stream_id,
            } => write!(
                f,
                "invalid stream_id {stream_id} for frame kind {frame_kind:?}"
            ),
            Self::InvalidIdentifier(field) => write!(f, "invalid identifier field: {field}"),
            Self::InvalidField(field) => write!(f, "invalid field: {field}"),
        }
    }
}

impl std::error::Error for RemoteWireError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum RemoteDirection {
    ClientToHost = 1,
    HostToClient = 2,
}

impl RemoteDirection {
    pub const fn as_byte(self) -> u8 {
        self as u8
    }

    pub const fn from_byte(byte: u8) -> Result<Self, RemoteWireError> {
        match byte {
            1 => Ok(Self::ClientToHost),
            2 => Ok(Self::HostToClient),
            _ => Err(RemoteWireError::InvalidDirection(byte)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum RemoteFrameKind {
    Auth = 0x01,
    AuthOk = 0x02,
    Resume = 0x03,
    ResumeOk = 0x04,
    Activate = 0x05,
    ActivateOk = 0x06,
    Rekey = 0x07,
    HttpOpen = 0x10,
    HttpData = 0x11,
    HttpResponse = 0x12,
    HttpDataResponse = 0x13,
    SseOpen = 0x20,
    SseData = 0x21,
    WsOpen = 0x30,
    WsAccept = 0x31,
    WsText = 0x32,
    WsBinary = 0x33,
    WsClose = 0x34,
    WindowUpdate = 0x40,
    Cancel = 0x41,
    End = 0x42,
    Error = 0x43,
    Ping = 0x44,
    Pong = 0x45,
    GoAway = 0x46,
}

impl RemoteFrameKind {
    pub const fn as_byte(self) -> u8 {
        self as u8
    }

    pub const fn from_byte(byte: u8) -> Result<Self, RemoteWireError> {
        match byte {
            0x01 => Ok(Self::Auth),
            0x02 => Ok(Self::AuthOk),
            0x03 => Ok(Self::Resume),
            0x04 => Ok(Self::ResumeOk),
            0x05 => Ok(Self::Activate),
            0x06 => Ok(Self::ActivateOk),
            0x07 => Ok(Self::Rekey),
            0x10 => Ok(Self::HttpOpen),
            0x11 => Ok(Self::HttpData),
            0x12 => Ok(Self::HttpResponse),
            0x13 => Ok(Self::HttpDataResponse),
            0x20 => Ok(Self::SseOpen),
            0x21 => Ok(Self::SseData),
            0x30 => Ok(Self::WsOpen),
            0x31 => Ok(Self::WsAccept),
            0x32 => Ok(Self::WsText),
            0x33 => Ok(Self::WsBinary),
            0x34 => Ok(Self::WsClose),
            0x40 => Ok(Self::WindowUpdate),
            0x41 => Ok(Self::Cancel),
            0x42 => Ok(Self::End),
            0x43 => Ok(Self::Error),
            0x44 => Ok(Self::Ping),
            0x45 => Ok(Self::Pong),
            0x46 => Ok(Self::GoAway),
            _ => Err(RemoteWireError::InvalidFrameKind(byte)),
        }
    }

    pub const fn is_control(self) -> bool {
        matches!(
            self,
            Self::Auth
                | Self::AuthOk
                | Self::Resume
                | Self::ResumeOk
                | Self::Activate
                | Self::ActivateOk
                | Self::Rekey
                | Self::Ping
                | Self::Pong
                | Self::GoAway
        )
    }

    pub const fn requires_zero_stream(self) -> bool {
        self.is_control()
    }

    pub const fn requires_nonzero_stream(self) -> bool {
        !self.is_control() && !matches!(self, Self::Error)
    }

    pub const fn max_payload_bytes(self) -> usize {
        if self.is_control() {
            REMOTE_CONTROL_FRAME_MAX_BYTES
        } else {
            REMOTE_INNER_CHUNK_MAX_BYTES
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum RemoteRole {
    MobileReadonly = 1,
    MobileStandard = 2,
    DesktopAttach = 3,
    QaNode = 4,
    WorkerBuild = 5,
    CloudWebCheck = 6,
}

impl RemoteRole {
    pub const fn as_byte(self) -> u8 {
        self as u8
    }

    pub const fn from_byte(byte: u8) -> Result<Self, RemoteWireError> {
        match byte {
            1 => Ok(Self::MobileReadonly),
            2 => Ok(Self::MobileStandard),
            3 => Ok(Self::DesktopAttach),
            4 => Ok(Self::QaNode),
            5 => Ok(Self::WorkerBuild),
            6 => Ok(Self::CloudWebCheck),
            _ => Err(RemoteWireError::InvalidField("role")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteErrorCode {
    UnsupportedVersion,
    InvalidFrame,
    FrameTooLarge,
    HandshakeFailed,
    AuthFailed,
    KeyMismatch,
    ReplayDetected,
    TicketInvalid,
    TicketExpired,
    TicketReplayed,
    StaleGeneration,
    RekeyRequired,
    DeviceRevoked,
    SessionClosed,
    HostQuarantined,
    HostBootHold,
    RateLimited,
    Forbidden,
    InternalError,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteErrorPayload {
    pub code: RemoteErrorCode,
    pub message: String,
}

impl fmt::Debug for RemoteErrorPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteErrorPayload")
            .field("code", &self.code)
            .field("message", &"[REDACTED]")
            .finish()
    }
}

impl RemoteErrorPayload {
    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.message.len() > REMOTE_MAX_ERROR_MESSAGE_LEN {
            return Err(RemoteWireError::FrameTooLarge {
                kind: "error_message",
                len: self.message.len(),
                max: REMOTE_MAX_ERROR_MESSAGE_LEN,
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteInnerHeader {
    pub version: u8,
    pub kind: RemoteFrameKind,
    pub flags: u16,
    pub stream_id: u32,
    pub sequence: u64,
    pub payload_length: u32,
}

impl RemoteInnerHeader {
    pub fn validate(self) -> Result<(), RemoteWireError> {
        if self.version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.version));
        }
        if self.kind.requires_zero_stream() && self.stream_id != 0 {
            return Err(RemoteWireError::InvalidStreamId {
                frame_kind: self.kind,
                stream_id: self.stream_id,
            });
        }
        if self.kind.requires_nonzero_stream() && self.stream_id == 0 {
            return Err(RemoteWireError::InvalidStreamId {
                frame_kind: self.kind,
                stream_id: self.stream_id,
            });
        }
        let max = self.kind.max_payload_bytes();
        let len = self.payload_length as usize;
        if len > max {
            let label = if self.kind.is_control() {
                "control_frame"
            } else {
                "inner_chunk"
            };
            return Err(RemoteWireError::FrameTooLarge {
                kind: label,
                len,
                max,
            });
        }
        Ok(())
    }

    pub fn encode(self) -> Result<[u8; REMOTE_INNER_HEADER_LEN], RemoteWireError> {
        self.validate()?;
        let mut buf = [0u8; REMOTE_INNER_HEADER_LEN];
        buf[0] = self.version;
        buf[1] = self.kind.as_byte();
        buf[2..4].copy_from_slice(&self.flags.to_be_bytes());
        buf[4..8].copy_from_slice(&self.stream_id.to_be_bytes());
        buf[8..16].copy_from_slice(&self.sequence.to_be_bytes());
        buf[16..20].copy_from_slice(&self.payload_length.to_be_bytes());
        Ok(buf)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        if bytes.len() < REMOTE_INNER_HEADER_LEN {
            return Err(RemoteWireError::Truncated {
                expected_min: REMOTE_INNER_HEADER_LEN,
                actual: bytes.len(),
            });
        }
        let version = bytes[0];
        if version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(version));
        }
        let kind = RemoteFrameKind::from_byte(bytes[1])?;
        let flags = u16::from_be_bytes([bytes[2], bytes[3]]);
        let stream_id = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        let sequence = u64::from_be_bytes([
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ]);
        let payload_length = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let header = Self {
            version,
            kind,
            flags,
            stream_id,
            sequence,
            payload_length,
        };
        header.validate()?;
        Ok(header)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct RemoteInnerFrame {
    pub header: RemoteInnerHeader,
    pub payload: Vec<u8>,
}

impl fmt::Debug for RemoteInnerFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteInnerFrame")
            .field("header", &self.header)
            .field("payload_len", &self.payload.len())
            .finish()
    }
}

impl RemoteInnerFrame {
    pub fn new(
        kind: RemoteFrameKind,
        flags: u16,
        stream_id: u32,
        sequence: u64,
        payload: Vec<u8>,
    ) -> Result<Self, RemoteWireError> {
        let payload_length =
            u32::try_from(payload.len()).map_err(|_| RemoteWireError::FrameTooLarge {
                kind: "inner_chunk",
                len: payload.len(),
                max: kind.max_payload_bytes(),
            })?;
        let header = RemoteInnerHeader {
            version: REMOTE_PROTOCOL_VERSION,
            kind,
            flags,
            stream_id,
            sequence,
            payload_length,
        };
        header.validate()?;
        Ok(Self { header, payload })
    }

    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        if self.payload.len() != self.header.payload_length as usize {
            return Err(RemoteWireError::LengthMismatch {
                declared: self.header.payload_length as usize,
                actual: self.payload.len(),
            });
        }
        let header_bytes = self.header.encode()?;
        let mut out = Vec::with_capacity(REMOTE_INNER_HEADER_LEN + self.payload.len());
        out.extend_from_slice(&header_bytes);
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    pub fn decode_borrowed(bytes: &[u8]) -> Result<(RemoteInnerHeader, &[u8]), RemoteWireError> {
        let max_frame_bytes = REMOTE_INNER_HEADER_LEN + REMOTE_INNER_CHUNK_MAX_BYTES;
        if bytes.len() > max_frame_bytes {
            return Err(RemoteWireError::FrameTooLarge {
                kind: "inner_frame",
                len: bytes.len(),
                max: max_frame_bytes,
            });
        }
        let header = RemoteInnerHeader::decode(bytes)?;
        let rest = &bytes[REMOTE_INNER_HEADER_LEN..];
        let expected = header.payload_length as usize;
        if rest.len() < expected {
            return Err(RemoteWireError::Truncated {
                expected_min: REMOTE_INNER_HEADER_LEN + expected,
                actual: bytes.len(),
            });
        }
        if rest.len() > expected {
            return Err(RemoteWireError::TrailingBytes(rest.len() - expected));
        }
        Ok((header, rest))
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let (header, payload) = Self::decode_borrowed(bytes)?;
        Ok(Self {
            header,
            payload: payload.to_vec(),
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct OuterRelayRecord {
    pub route_id: [u8; REMOTE_ROUTE_ID_LEN],
    pub ciphertext: Vec<u8>,
}

impl fmt::Debug for OuterRelayRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OuterRelayRecord")
            .field("route_id", &"[REDACTED]")
            .field("ciphertext_len", &self.ciphertext.len())
            .finish()
    }
}

impl OuterRelayRecord {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        if self.ciphertext.is_empty() {
            return Err(RemoteWireError::EmptyPayload);
        }
        if self.ciphertext.len() > REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES {
            return Err(RemoteWireError::FrameTooLarge {
                kind: "relay_record",
                len: self.ciphertext.len(),
                max: REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES,
            });
        }
        let len =
            u16::try_from(self.ciphertext.len()).map_err(|_| RemoteWireError::FrameTooLarge {
                kind: "relay_record",
                len: self.ciphertext.len(),
                max: REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES,
            })?;
        let mut out = Vec::with_capacity(REMOTE_RELAY_HEADER_LEN + self.ciphertext.len());
        out.extend_from_slice(&self.route_id);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&self.ciphertext);
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        if bytes.len() < REMOTE_RELAY_HEADER_LEN {
            return Err(RemoteWireError::Truncated {
                expected_min: REMOTE_RELAY_HEADER_LEN,
                actual: bytes.len(),
            });
        }
        let mut route_id = [0u8; REMOTE_ROUTE_ID_LEN];
        route_id.copy_from_slice(&bytes[0..REMOTE_ROUTE_ID_LEN]);
        let declared =
            u16::from_be_bytes([bytes[REMOTE_ROUTE_ID_LEN], bytes[REMOTE_ROUTE_ID_LEN + 1]])
                as usize;
        if declared == 0 {
            return Err(RemoteWireError::EmptyPayload);
        }
        if declared > REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES {
            return Err(RemoteWireError::FrameTooLarge {
                kind: "relay_record",
                len: declared,
                max: REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES,
            });
        }
        let rest = &bytes[REMOTE_RELAY_HEADER_LEN..];
        if rest.len() < declared {
            return Err(RemoteWireError::Truncated {
                expected_min: REMOTE_RELAY_HEADER_LEN + declared,
                actual: bytes.len(),
            });
        }
        if rest.len() > declared {
            return Err(RemoteWireError::TrailingBytes(rest.len() - declared));
        }
        Ok(Self {
            route_id,
            ciphertext: rest.to_vec(),
        })
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteEnvelope {
    pub version: u8,
    pub connection_generation: u64,
    pub stream_id: u32,
    pub kind: RemoteFrameKind,
    pub payload: RedactedBytes,
}

impl fmt::Debug for RemoteEnvelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteEnvelope")
            .field("version", &self.version)
            .field("connection_generation", &self.connection_generation)
            .field("stream_id", &self.stream_id)
            .field("kind", &self.kind)
            .field("payload_len", &self.payload.len())
            .finish()
    }
}

fn encode_json_bounded<T>(
    value: &T,
    max_bytes: usize,
    kind: &'static str,
) -> Result<Vec<u8>, RemoteWireError>
where
    T: Serialize,
{
    let encoded = serde_json::to_vec(value).map_err(|_| RemoteWireError::InvalidField(kind))?;
    if encoded.len() > max_bytes {
        return Err(RemoteWireError::FrameTooLarge {
            kind,
            len: encoded.len(),
            max: max_bytes,
        });
    }
    Ok(encoded)
}

fn decode_json_bounded<T>(
    bytes: &[u8],
    max_bytes: usize,
    kind: &'static str,
) -> Result<T, RemoteWireError>
where
    T: for<'de> Deserialize<'de>,
{
    if bytes.is_empty() {
        return Err(RemoteWireError::EmptyPayload);
    }
    if bytes.len() > max_bytes {
        return Err(RemoteWireError::FrameTooLarge {
            kind,
            len: bytes.len(),
            max: max_bytes,
        });
    }
    serde_json::from_slice(bytes).map_err(|_| RemoteWireError::InvalidField(kind))
}

impl RemoteEnvelope {
    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        validate_outer_frame_size(bytes.len())?;
        let envelope: Self =
            serde_json::from_slice(bytes).map_err(|_| RemoteWireError::InvalidField("envelope"))?;
        envelope.validate()?;
        Ok(envelope)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.version));
        }
        if self.kind.requires_zero_stream() && self.stream_id != 0 {
            return Err(RemoteWireError::InvalidStreamId {
                frame_kind: self.kind,
                stream_id: self.stream_id,
            });
        }
        if self.kind.requires_nonzero_stream() && self.stream_id == 0 {
            return Err(RemoteWireError::InvalidStreamId {
                frame_kind: self.kind,
                stream_id: self.stream_id,
            });
        }
        let (max_len, label) = if self.kind.is_control() {
            (REMOTE_CONTROL_FRAME_MAX_BYTES, "control_frame")
        } else {
            (REMOTE_OUTER_FRAME_MAX_BYTES, "outer_frame")
        };
        if self.payload.len() > max_len {
            return Err(RemoteWireError::FrameTooLarge {
                kind: label,
                len: self.payload.len(),
                max: max_len,
            });
        }
        Ok(())
    }
}

pub fn validate_outer_frame_size(len: usize) -> Result<(), RemoteWireError> {
    if len == 0 {
        return Err(RemoteWireError::EmptyPayload);
    }
    if len > REMOTE_OUTER_FRAME_MAX_BYTES {
        return Err(RemoteWireError::FrameTooLarge {
            kind: "outer_frame",
            len,
            max: REMOTE_OUTER_FRAME_MAX_BYTES,
        });
    }
    Ok(())
}

pub fn validate_remote_identifier(value: &str, field: &'static str) -> Result<(), RemoteWireError> {
    if value.is_empty() || value.len() > REMOTE_MAX_ID_LEN {
        return Err(RemoteWireError::InvalidIdentifier(field));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(RemoteWireError::InvalidIdentifier(field));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteHandshakeInit {
    pub protocol_version: u8,
    pub cipher_suite: String,
    pub message: RedactedBytes,
}

impl RemoteHandshakeInit {
    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        if self.cipher_suite != REMOTE_NOISE_PATTERN {
            return Err(RemoteWireError::InvalidField("cipherSuite"));
        }
        if self.message.is_empty() {
            return Err(RemoteWireError::EmptyPayload);
        }
        if self.message.len() > REMOTE_HANDSHAKE_MSG1_MAX_BYTES {
            return Err(RemoteWireError::FrameTooLarge {
                kind: "handshake_msg1",
                len: self.message.len(),
                max: REMOTE_HANDSHAKE_MSG1_MAX_BYTES,
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteHandshakeResp {
    pub protocol_version: u8,
    pub message: RedactedBytes,
}

impl RemoteHandshakeResp {
    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        if self.message.is_empty() {
            return Err(RemoteWireError::EmptyPayload);
        }
        if self.message.len() > REMOTE_HANDSHAKE_MSG2_MAX_BYTES {
            return Err(RemoteWireError::FrameTooLarge {
                kind: "handshake_msg2",
                len: self.message.len(),
                max: REMOTE_HANDSHAKE_MSG2_MAX_BYTES,
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteResumptionTicketEnvelope {
    pub version: u8,
    pub ticket_id: RedactedArray<REMOTE_TICKET_ID_LEN>,
    pub host_id: String,
    pub host_key_epoch: u64,
    pub device_id: String,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub role: RemoteRole,
    pub expires_at_ms: u64,
    pub nonce: RedactedArray<REMOTE_NONCE_LEN>,
    pub ciphertext: RedactedBytes,
}

impl RemoteResumptionTicketEnvelope {
    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.version));
        }
        validate_remote_identifier(&self.host_id, "hostId")?;
        validate_remote_identifier(&self.device_id, "deviceId")?;
        if self.ciphertext.len() < REMOTE_AEAD_TAG_LEN {
            return Err(RemoteWireError::Truncated {
                expected_min: REMOTE_AEAD_TAG_LEN,
                actual: self.ciphertext.len(),
            });
        }
        if self.ciphertext.len() > REMOTE_MAX_TICKET_CIPHERTEXT_BYTES {
            return Err(RemoteWireError::FrameTooLarge {
                kind: "resumption_ticket",
                len: self.ciphertext.len(),
                max: REMOTE_MAX_TICKET_CIPHERTEXT_BYTES,
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteAuthPayload {
    pub protocol_version: u8,
    pub host_id: String,
    pub host_key_epoch: u64,
    pub device_id: String,
    pub device_key_epoch: u64,
    pub noise_handshake_hash: RedactedArray<REMOTE_HANDSHAKE_HASH_LEN>,
    pub connection_id: String,
    pub session_generation: u64,
    pub challenge: RedactedArray<REMOTE_CHALLENGE_LEN>,
    pub expires_at_ms: u64,
    pub signature: RedactedBytes,
}

impl RemoteAuthPayload {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "auth")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let payload: Self = decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "auth")?;
        payload.validate()?;
        Ok(payload)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        validate_remote_identifier(&self.host_id, "hostId")?;
        validate_remote_identifier(&self.device_id, "deviceId")?;
        validate_remote_identifier(&self.connection_id, "connectionId")?;
        if self.signature.len() != REMOTE_P256_SIG_LEN {
            return Err(RemoteWireError::InvalidField("signature"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteAuthOkPayload {
    pub protocol_version: u8,
    pub host_id: String,
    pub host_key_epoch: u64,
    pub device_id: String,
    pub device_key_epoch: u64,
    pub role: RemoteRole,
    pub allowed_project_ids: Vec<String>,
    #[serde(default)]
    pub project_scope_restricted: bool,
    pub connection_generation: u64,
    pub server_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumption_ticket: Option<RemoteResumptionTicketEnvelope>,
}

impl RemoteAuthOkPayload {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "auth_ok")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let payload: Self = decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "auth_ok")?;
        payload.validate()?;
        Ok(payload)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        validate_remote_identifier(&self.host_id, "hostId")?;
        validate_remote_identifier(&self.device_id, "deviceId")?;
        if self.allowed_project_ids.len() > REMOTE_MAX_PROJECT_IDS {
            return Err(RemoteWireError::FrameTooLarge {
                kind: "allowed_project_ids",
                len: self.allowed_project_ids.len(),
                max: REMOTE_MAX_PROJECT_IDS,
            });
        }
        for project_id in &self.allowed_project_ids {
            validate_remote_identifier(project_id, "allowedProjectIds")?;
        }
        if let Some(ticket) = &self.resumption_ticket {
            ticket.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteResumePayload {
    pub protocol_version: u8,
    pub host_id: String,
    pub host_key_epoch: u64,
    pub device_id: String,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub role: RemoteRole,
    pub ticket: RemoteResumptionTicketEnvelope,
    pub last_client_seq: u64,
    pub last_server_seq: u64,
    pub noise_handshake_hash: RedactedArray<REMOTE_HANDSHAKE_HASH_LEN>,
    pub signature: RedactedBytes,
}

impl RemoteResumePayload {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "resume")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let payload: Self = decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "resume")?;
        payload.validate()?;
        Ok(payload)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        validate_remote_identifier(&self.host_id, "hostId")?;
        validate_remote_identifier(&self.device_id, "deviceId")?;
        self.ticket.validate()?;
        if self.ticket.host_id != self.host_id
            || self.ticket.host_key_epoch != self.host_key_epoch
            || self.ticket.device_id != self.device_id
            || self.ticket.device_key_epoch != self.device_key_epoch
            || self.ticket.permission_epoch != self.permission_epoch
            || self.ticket.role != self.role
        {
            return Err(RemoteWireError::InvalidField("ticketBinding"));
        }
        if self.signature.len() != REMOTE_P256_SIG_LEN {
            return Err(RemoteWireError::InvalidField("signature"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteResumeOkPayload {
    pub protocol_version: u8,
    pub connection_generation: u64,
    pub acked_client_seq: u64,
    pub server_seq: u64,
    pub resync_required: bool,
    pub next_ticket: RemoteResumptionTicketEnvelope,
}

impl RemoteResumeOkPayload {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "resume_ok")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let payload: Self =
            decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "resume_ok")?;
        payload.validate()?;
        Ok(payload)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        self.next_ticket.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteActivatePayload {
    pub protocol_version: u8,
    pub connection_generation: u64,
    pub previous_generation: u64,
}

impl RemoteActivatePayload {
    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        if self.connection_generation <= self.previous_generation {
            return Err(RemoteWireError::InvalidField("connectionGeneration"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteActivateOkPayload {
    pub protocol_version: u8,
    pub active_generation: u64,
}

impl RemoteActivateOkPayload {
    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RemoteRelayControlMessage {
    RegisterHost {
        version: u8,
        host_id: String,
        host_key_epoch: u64,
        admission_token: RedactedBytes,
    },
    RegisterHostAck {
        version: u8,
        route_prefix: RedactedArray<REMOTE_ROUTE_ID_LEN>,
        region: String,
    },
    OpenClientRoute {
        version: u8,
        host_id: String,
        admission_token: RedactedBytes,
    },
    RouteReady {
        version: u8,
        route_id: RedactedArray<REMOTE_ROUTE_ID_LEN>,
    },
    Heartbeat {
        version: u8,
        nonce: u64,
    },
    RouteClosed {
        version: u8,
        route_id: RedactedArray<REMOTE_ROUTE_ID_LEN>,
        code: RemoteErrorCode,
    },
    Throttle {
        version: u8,
        retry_after_ms: u64,
    },
    Error {
        version: u8,
        code: RemoteErrorCode,
        message: String,
    },
}

impl fmt::Debug for RemoteRelayControlMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RegisterHost {
                version,
                host_id,
                host_key_epoch,
                admission_token,
            } => f
                .debug_struct("RegisterHost")
                .field("version", version)
                .field("host_id", host_id)
                .field("host_key_epoch", host_key_epoch)
                .field("admission_token", admission_token)
                .finish(),
            Self::RegisterHostAck {
                version,
                route_prefix,
                region,
            } => f
                .debug_struct("RegisterHostAck")
                .field("version", version)
                .field("route_prefix", route_prefix)
                .field("region", region)
                .finish(),
            Self::OpenClientRoute {
                version,
                host_id,
                admission_token,
            } => f
                .debug_struct("OpenClientRoute")
                .field("version", version)
                .field("host_id", host_id)
                .field("admission_token", admission_token)
                .finish(),
            Self::RouteReady { version, route_id } => f
                .debug_struct("RouteReady")
                .field("version", version)
                .field("route_id", route_id)
                .finish(),
            Self::Heartbeat { version, nonce } => f
                .debug_struct("Heartbeat")
                .field("version", version)
                .field("nonce", nonce)
                .finish(),
            Self::RouteClosed {
                version,
                route_id,
                code,
            } => f
                .debug_struct("RouteClosed")
                .field("version", version)
                .field("route_id", route_id)
                .field("code", code)
                .finish(),
            Self::Throttle {
                version,
                retry_after_ms,
            } => f
                .debug_struct("Throttle")
                .field("version", version)
                .field("retry_after_ms", retry_after_ms)
                .finish(),
            Self::Error {
                version,
                code,
                message: _,
            } => f
                .debug_struct("Error")
                .field("version", version)
                .field("code", code)
                .field("message", &"[REDACTED]")
                .finish(),
        }
    }
}

impl RemoteRelayControlMessage {
    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let msg: Self =
            decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "control_frame")?;
        msg.validate()?;
        Ok(msg)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        match self {
            Self::RegisterHost {
                version,
                host_id,
                admission_token,
                ..
            } => {
                if *version != REMOTE_PROTOCOL_VERSION {
                    return Err(RemoteWireError::UnsupportedVersion(*version));
                }
                validate_remote_identifier(host_id, "hostId")?;
                if admission_token.is_empty()
                    || admission_token.len() > REMOTE_CONTROL_FRAME_MAX_BYTES
                {
                    return Err(RemoteWireError::InvalidField("admissionToken"));
                }
                Ok(())
            }
            Self::RegisterHostAck {
                version, region, ..
            } => {
                if *version != REMOTE_PROTOCOL_VERSION {
                    return Err(RemoteWireError::UnsupportedVersion(*version));
                }
                validate_remote_identifier(region, "region")
            }
            Self::OpenClientRoute {
                version,
                host_id,
                admission_token,
            } => {
                if *version != REMOTE_PROTOCOL_VERSION {
                    return Err(RemoteWireError::UnsupportedVersion(*version));
                }
                validate_remote_identifier(host_id, "hostId")?;
                if admission_token.is_empty()
                    || admission_token.len() > REMOTE_CONTROL_FRAME_MAX_BYTES
                {
                    return Err(RemoteWireError::InvalidField("admissionToken"));
                }
                Ok(())
            }
            Self::RouteReady { version, .. }
            | Self::Heartbeat { version, .. }
            | Self::RouteClosed { version, .. }
            | Self::Throttle { version, .. } => {
                if *version != REMOTE_PROTOCOL_VERSION {
                    return Err(RemoteWireError::UnsupportedVersion(*version));
                }
                Ok(())
            }
            Self::Error {
                version, message, ..
            } => {
                if *version != REMOTE_PROTOCOL_VERSION {
                    return Err(RemoteWireError::UnsupportedVersion(*version));
                }
                if message.len() > REMOTE_MAX_ERROR_MESSAGE_LEN {
                    return Err(RemoteWireError::FrameTooLarge {
                        kind: "error_message",
                        len: message.len(),
                        max: REMOTE_MAX_ERROR_MESSAGE_LEN,
                    });
                }
                Ok(())
            }
        }
    }
}

fn validate_pubkey_and_noise(
    identity_pubkey: &[u8; REMOTE_P256_PUBKEY_LEN],
    noise_pubkey: &[u8; REMOTE_X25519_KEY_LEN],
    identity_field: &'static str,
    noise_field: &'static str,
) -> Result<(), RemoteWireError> {
    if identity_pubkey[0] != 0x04 {
        return Err(RemoteWireError::InvalidField(identity_field));
    }
    if noise_pubkey.iter().all(|&b| b == 0) {
        return Err(RemoteWireError::InvalidField(noise_field));
    }
    Ok(())
}

fn validate_endpoint_url(value: &str, field: &'static str) -> Result<(), RemoteWireError> {
    if value.is_empty() || value.len() > REMOTE_MAX_RELAY_ENDPOINT_LEN {
        return Err(RemoteWireError::InvalidField(field));
    }
    let rest = value
        .strip_prefix("wss://")
        .or_else(|| value.strip_prefix("https://"))
        .ok_or(RemoteWireError::InvalidField(field))?;
    if rest.is_empty()
        || rest.contains('@')
        || rest.contains('?')
        || rest.contains('#')
        || !rest.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(RemoteWireError::InvalidField(field));
    }
    Ok(())
}

fn validate_permission_scope(value: &str, field: &'static str) -> Result<(), RemoteWireError> {
    if value.is_empty() || value.len() > REMOTE_MAX_SCOPE_LEN {
        return Err(RemoteWireError::InvalidField(field));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b':' | b'-' | b'_'))
    {
        return Err(RemoteWireError::InvalidField(field));
    }
    Ok(())
}

fn validate_key_fingerprint(value: &str, field: &'static str) -> Result<(), RemoteWireError> {
    if value.len() < 16 || value.len() > REMOTE_MAX_KEY_FINGERPRINT_LEN {
        return Err(RemoteWireError::InvalidField(field));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
    {
        return Err(RemoteWireError::InvalidField(field));
    }
    Ok(())
}

fn validate_dpop_jkt(value: &str, field: &'static str) -> Result<(), RemoteWireError> {
    if value.len() != 43 {
        return Err(RemoteWireError::InvalidField(field));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(RemoteWireError::InvalidField(field));
    }
    Ok(())
}

fn default_mobile_readonly_scope() -> String {
    REMOTE_SCOPE_MOBILE_READONLY.to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QrInvitePayload {
    pub protocol_version: u8,
    pub host_id: String,
    pub host_key_epoch: u64,
    pub host_identity_pubkey: RedactedArray<REMOTE_P256_PUBKEY_LEN>,
    pub host_noise_pubkey: RedactedArray<REMOTE_X25519_KEY_LEN>,
    pub invite_id: String,
    pub invite_secret: RedactedBytes,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_hint: Option<String>,
}

impl QrInvitePayload {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "qr_invite")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let payload: Self =
            decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "qr_invite")?;
        payload.validate()?;
        Ok(payload)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        validate_remote_identifier(&self.host_id, "hostId")?;
        validate_remote_identifier(&self.invite_id, "inviteId")?;
        validate_pubkey_and_noise(
            self.host_identity_pubkey.as_bytes(),
            self.host_noise_pubkey.as_bytes(),
            "hostIdentityPubkey",
            "hostNoisePubkey",
        )?;
        if self.invite_secret.len() < REMOTE_QR_INVITE_SECRET_MIN_LEN
            || self.invite_secret.len() > REMOTE_QR_INVITE_SECRET_MAX_LEN
        {
            return Err(RemoteWireError::InvalidField("inviteSecret"));
        }
        if self.expires_at_ms <= self.issued_at_ms {
            return Err(RemoteWireError::InvalidField("expiresAtMs"));
        }
        if self.expires_at_ms - self.issued_at_ms > REMOTE_QR_INVITE_MAX_TTL_MS {
            return Err(RemoteWireError::InvalidField("inviteTtl"));
        }
        if let Some(hint) = &self.relay_hint {
            validate_endpoint_url(hint, "relayHint")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum KeyProtectionLevel {
    HardwareSecureEnclave = 1,
    HardwareStrongBoxTee = 2,
    WebNonExtractableSubtle = 3,
    UnprotectedSoftware = 4,
}

impl KeyProtectionLevel {
    pub const fn as_byte(self) -> u8 {
        self as u8
    }

    pub const fn from_byte(byte: u8) -> Result<Self, RemoteWireError> {
        match byte {
            1 => Ok(Self::HardwareSecureEnclave),
            2 => Ok(Self::HardwareStrongBoxTee),
            3 => Ok(Self::WebNonExtractableSubtle),
            4 => Ok(Self::UnprotectedSoftware),
            _ => Err(RemoteWireError::InvalidField("keyProtectionLevel")),
        }
    }

    pub const fn is_allowed(self) -> bool {
        !matches!(self, Self::UnprotectedSoftware)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DeviceEnrollmentApproval {
    #[serde(rename_all = "camelCase")]
    QrInvite {
        invite_id: String,
        invite_secret: RedactedBytes,
    },
    #[serde(rename_all = "camelCase")]
    ApprovedDevice {
        approver_device_id: String,
        approver_key_epoch: u64,
        approver_signature: RedactedBytes,
    },
}

impl DeviceEnrollmentApproval {
    pub fn validate(&self) -> Result<(), RemoteWireError> {
        match self {
            Self::QrInvite {
                invite_id,
                invite_secret,
            } => {
                validate_remote_identifier(invite_id, "inviteId")?;
                if invite_secret.len() < REMOTE_QR_INVITE_SECRET_MIN_LEN
                    || invite_secret.len() > REMOTE_QR_INVITE_SECRET_MAX_LEN
                {
                    return Err(RemoteWireError::InvalidField("inviteSecret"));
                }
                Ok(())
            }
            Self::ApprovedDevice {
                approver_device_id,
                approver_signature,
                ..
            } => {
                validate_remote_identifier(approver_device_id, "approverDeviceId")?;
                if approver_signature.len() != REMOTE_P256_SIG_LEN {
                    return Err(RemoteWireError::InvalidField("approverSignature"));
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeviceEnrollmentRequest {
    pub protocol_version: u8,
    pub host_id: String,
    pub host_key_epoch: u64,
    pub device_id: String,
    pub device_identity_pubkey: RedactedArray<REMOTE_P256_PUBKEY_LEN>,
    pub device_noise_pubkey: RedactedArray<REMOTE_X25519_KEY_LEN>,
    pub key_protection_level: KeyProtectionLevel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_scope: Option<String>,
    #[serde(default)]
    pub requested_project_ids: Vec<String>,
    pub issued_at_ms: u64,
    pub proof_signature: RedactedBytes,
    pub approval: DeviceEnrollmentApproval,
}

impl DeviceEnrollmentRequest {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "device_enrollment")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let req: Self =
            decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "device_enrollment")?;
        req.validate()?;
        Ok(req)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        validate_remote_identifier(&self.host_id, "hostId")?;
        validate_remote_identifier(&self.device_id, "deviceId")?;
        if !self.key_protection_level.is_allowed() {
            return Err(RemoteWireError::InvalidField("keyProtectionLevel"));
        }
        validate_pubkey_and_noise(
            self.device_identity_pubkey.as_bytes(),
            self.device_noise_pubkey.as_bytes(),
            "deviceIdentityPubkey",
            "deviceNoisePubkey",
        )?;
        if let Some(scope) = &self.requested_scope {
            validate_permission_scope(scope, "requestedScope")?;
        }
        if self.requested_project_ids.len() > REMOTE_MAX_PROJECT_IDS {
            return Err(RemoteWireError::FrameTooLarge {
                kind: "requested_project_ids",
                len: self.requested_project_ids.len(),
                max: REMOTE_MAX_PROJECT_IDS,
            });
        }
        for project_id in &self.requested_project_ids {
            validate_remote_identifier(project_id, "requestedProjectIds")?;
        }
        if self.proof_signature.len() != REMOTE_P256_SIG_LEN {
            return Err(RemoteWireError::InvalidField("proofSignature"));
        }
        self.approval.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApprovedDeviceRecord {
    pub device_id: String,
    pub device_key_epoch: u64,
    pub device_identity_pubkey: RedactedArray<REMOTE_P256_PUBKEY_LEN>,
    pub device_noise_pubkey: RedactedArray<REMOTE_X25519_KEY_LEN>,
    pub key_protection_level: KeyProtectionLevel,
    #[serde(default = "default_mobile_readonly_scope")]
    pub permission_scope: String,
    #[serde(default)]
    pub can_approve_enrollments: bool,
    #[serde(default)]
    pub allowed_project_ids: Vec<String>,
    #[serde(default)]
    pub project_scope_restricted: bool,
    pub approved_by: String,
    pub approved_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at_ms: Option<u64>,
}

impl ApprovedDeviceRecord {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "approved_device")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let record: Self =
            decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "approved_device")?;
        record.validate()?;
        Ok(record)
    }

    pub fn is_active(&self, now_ms: u64) -> bool {
        self.revoked_at_ms.is_none() && self.expires_at_ms.is_none_or(|exp| now_ms < exp)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        validate_remote_identifier(&self.device_id, "deviceId")?;
        validate_remote_identifier(&self.approved_by, "approvedBy")?;
        if !self.key_protection_level.is_allowed() {
            return Err(RemoteWireError::InvalidField("keyProtectionLevel"));
        }
        validate_pubkey_and_noise(
            self.device_identity_pubkey.as_bytes(),
            self.device_noise_pubkey.as_bytes(),
            "deviceIdentityPubkey",
            "deviceNoisePubkey",
        )?;
        validate_permission_scope(&self.permission_scope, "permissionScope")?;
        if self.allowed_project_ids.len() > REMOTE_MAX_PROJECT_IDS {
            return Err(RemoteWireError::FrameTooLarge {
                kind: "allowed_project_ids",
                len: self.allowed_project_ids.len(),
                max: REMOTE_MAX_PROJECT_IDS,
            });
        }
        for project_id in &self.allowed_project_ids {
            validate_remote_identifier(project_id, "allowedProjectIds")?;
        }
        if let Some(exp) = self.expires_at_ms
            && exp <= self.approved_at_ms
        {
            return Err(RemoteWireError::InvalidField("expiresAtMs"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostKeyRotationCertificate {
    pub protocol_version: u8,
    pub host_id: String,
    pub prev_host_key_epoch: u64,
    pub new_host_key_epoch: u64,
    pub new_host_identity_pubkey: RedactedArray<REMOTE_P256_PUBKEY_LEN>,
    pub new_host_noise_pubkey: RedactedArray<REMOTE_X25519_KEY_LEN>,
    pub issued_at_ms: u64,
    pub old_key_signature: RedactedBytes,
    pub new_key_signature: RedactedBytes,
}

impl HostKeyRotationCertificate {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "host_key_rotation")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let cert: Self =
            decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "host_key_rotation")?;
        cert.validate()?;
        Ok(cert)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        validate_remote_identifier(&self.host_id, "hostId")?;
        if self.prev_host_key_epoch.checked_add(1) != Some(self.new_host_key_epoch) {
            return Err(RemoteWireError::InvalidField("newHostKeyEpoch"));
        }
        validate_pubkey_and_noise(
            self.new_host_identity_pubkey.as_bytes(),
            self.new_host_noise_pubkey.as_bytes(),
            "newHostIdentityPubkey",
            "newHostNoisePubkey",
        )?;
        if self.old_key_signature.len() != REMOTE_P256_SIG_LEN {
            return Err(RemoteWireError::InvalidField("oldKeySignature"));
        }
        if self.new_key_signature.len() != REMOTE_P256_SIG_LEN {
            return Err(RemoteWireError::InvalidField("newKeySignature"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostOnlineStatus {
    Online,
    Offline,
    Degraded,
    Quarantined,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlPlaneDirectoryEntry {
    pub host_id: String,
    pub online_status: HostOnlineStatus,
    pub relay_endpoint: String,
    pub key_fingerprint: String,
    pub host_key_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at_ms: Option<u64>,
}

impl ControlPlaneDirectoryEntry {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "directory_entry")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let entry: Self =
            decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "directory_entry")?;
        entry.validate()?;
        Ok(entry)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        validate_remote_identifier(&self.host_id, "hostId")?;
        validate_endpoint_url(&self.relay_endpoint, "relayEndpoint")?;
        validate_key_fingerprint(&self.key_fingerprint, "keyFingerprint")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DpopRelayTicketRequest {
    pub protocol_version: u8,
    pub host_id: String,
    pub device_id: String,
    pub key_fingerprint: String,
    pub dpop_jkt: String,
    pub issued_at_ms: u64,
}

impl DpopRelayTicketRequest {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "dpop_ticket_request")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let req: Self =
            decode_json_bounded(bytes, REMOTE_CONTROL_FRAME_MAX_BYTES, "dpop_ticket_request")?;
        req.validate()?;
        Ok(req)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        validate_remote_identifier(&self.host_id, "hostId")?;
        validate_remote_identifier(&self.device_id, "deviceId")?;
        validate_key_fingerprint(&self.key_fingerprint, "keyFingerprint")?;
        validate_dpop_jkt(&self.dpop_jkt, "dpopJkt")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DpopRelayTicketResponse {
    pub protocol_version: u8,
    pub host_id: String,
    pub relay_endpoint: String,
    pub admission_token: RedactedBytes,
    pub dpop_jkt: String,
    pub key_fingerprint: String,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
}

impl DpopRelayTicketResponse {
    pub fn encode(&self) -> Result<Vec<u8>, RemoteWireError> {
        self.validate()?;
        encode_json_bounded(self, REMOTE_CONTROL_FRAME_MAX_BYTES, "dpop_ticket_response")
    }

    pub fn decode_and_validate(bytes: &[u8]) -> Result<Self, RemoteWireError> {
        let resp: Self = decode_json_bounded(
            bytes,
            REMOTE_CONTROL_FRAME_MAX_BYTES,
            "dpop_ticket_response",
        )?;
        resp.validate()?;
        Ok(resp)
    }

    pub fn validate(&self) -> Result<(), RemoteWireError> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(RemoteWireError::UnsupportedVersion(self.protocol_version));
        }
        validate_remote_identifier(&self.host_id, "hostId")?;
        validate_endpoint_url(&self.relay_endpoint, "relayEndpoint")?;
        if self.admission_token.len() < REMOTE_ADMISSION_TOKEN_MIN_LEN
            || self.admission_token.len() > REMOTE_MAX_ADMISSION_TOKEN_LEN
        {
            return Err(RemoteWireError::InvalidField("admissionToken"));
        }
        validate_dpop_jkt(&self.dpop_jkt, "dpopJkt")?;
        validate_key_fingerprint(&self.key_fingerprint, "keyFingerprint")?;
        if self.expires_at_ms <= self.issued_at_ms {
            return Err(RemoteWireError::InvalidField("expiresAtMs"));
        }
        if self.expires_at_ms - self.issued_at_ms > REMOTE_ADMISSION_TICKET_MAX_TTL_MS {
            return Err(RemoteWireError::InvalidField("admissionTicketTtl"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inner_frame_roundtrip_and_limits() {
        let payload = vec![0xab; REMOTE_INNER_CHUNK_MAX_BYTES];
        let frame = RemoteInnerFrame::new(RemoteFrameKind::HttpData, 3, 1, 42, payload.clone())
            .expect("valid data chunk");
        let encoded = frame.encode().expect("encode");
        assert_eq!(encoded.len(), REMOTE_INNER_HEADER_LEN + payload.len());
        let decoded = RemoteInnerFrame::decode(&encoded).expect("decode");
        assert_eq!(decoded.header, frame.header);
        assert_eq!(decoded.payload, payload);

        let oversized_data = vec![0u8; REMOTE_INNER_CHUNK_MAX_BYTES + 1];
        assert!(matches!(
            RemoteInnerFrame::new(RemoteFrameKind::HttpData, 0, 1, 0, oversized_data),
            Err(RemoteWireError::FrameTooLarge {
                kind: "inner_chunk",
                ..
            })
        ));

        let control_ok = vec![0x11; REMOTE_CONTROL_FRAME_MAX_BYTES];
        assert!(RemoteInnerFrame::new(RemoteFrameKind::Ping, 0, 0, 1, control_ok).is_ok());

        let control_too_big = vec![0x11; REMOTE_CONTROL_FRAME_MAX_BYTES + 1];
        assert!(matches!(
            RemoteInnerFrame::new(RemoteFrameKind::Ping, 0, 0, 1, control_too_big),
            Err(RemoteWireError::FrameTooLarge {
                kind: "control_frame",
                ..
            })
        ));

        assert!(matches!(
            RemoteInnerFrame::new(RemoteFrameKind::Ping, 0, 1, 0, vec![]),
            Err(RemoteWireError::InvalidStreamId { .. })
        ));
    }

    #[test]
    fn inner_frame_rejects_bad_version_unknown_kind_truncated_and_trailing() {
        let frame =
            RemoteInnerFrame::new(RemoteFrameKind::WsText, 0, 5, 9, b"hello".to_vec()).unwrap();
        let mut encoded = frame.encode().unwrap();

        assert!(matches!(
            RemoteInnerFrame::decode(&encoded[..REMOTE_INNER_HEADER_LEN - 1]),
            Err(RemoteWireError::Truncated { .. })
        ));
        assert!(matches!(
            RemoteInnerFrame::decode(&encoded[..encoded.len() - 1]),
            Err(RemoteWireError::Truncated { .. })
        ));

        let mut trailing = encoded.clone();
        trailing.push(0);
        assert!(matches!(
            RemoteInnerFrame::decode(&trailing),
            Err(RemoteWireError::TrailingBytes(1))
        ));

        encoded[0] = REMOTE_PROTOCOL_VERSION + 1;
        assert!(matches!(
            RemoteInnerFrame::decode(&encoded),
            Err(RemoteWireError::UnsupportedVersion(_))
        ));

        encoded[0] = REMOTE_PROTOCOL_VERSION;
        encoded[1] = 0xfe;
        assert!(matches!(
            RemoteInnerFrame::decode(&encoded),
            Err(RemoteWireError::InvalidFrameKind(0xfe))
        ));
    }

    #[test]
    fn outer_relay_record_and_envelope_enforce_caps() {
        let record = OuterRelayRecord {
            route_id: [0x5a; REMOTE_ROUTE_ID_LEN],
            ciphertext: vec![0x99; REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES],
        };
        let encoded = record.encode().unwrap();
        let decoded = OuterRelayRecord::decode(&encoded).unwrap();
        assert_eq!(decoded, record);
        assert!(!format!("{record:?}").contains("99"));
        assert!(!format!("{record:?}").contains("5a"));

        let oversized = OuterRelayRecord {
            route_id: [1u8; REMOTE_ROUTE_ID_LEN],
            ciphertext: vec![0u8; REMOTE_RELAY_RECORD_MAX_CIPHERTEXT_BYTES + 1],
        };
        assert!(matches!(
            oversized.encode(),
            Err(RemoteWireError::FrameTooLarge {
                kind: "relay_record",
                ..
            })
        ));

        let empty = OuterRelayRecord {
            route_id: [1u8; REMOTE_ROUTE_ID_LEN],
            ciphertext: Vec::new(),
        };
        assert!(matches!(empty.encode(), Err(RemoteWireError::EmptyPayload)));

        let env_ok = RemoteEnvelope {
            version: REMOTE_PROTOCOL_VERSION,
            connection_generation: 1,
            stream_id: 3,
            kind: RemoteFrameKind::HttpData,
            payload: RedactedBytes(vec![7u8; REMOTE_OUTER_FRAME_MAX_BYTES]),
        };
        assert!(env_ok.validate().is_ok());
        assert!(!format!("{env_ok:?}").contains('7'));

        let env_big = RemoteEnvelope {
            payload: RedactedBytes(vec![7u8; REMOTE_OUTER_FRAME_MAX_BYTES + 1]),
            ..env_ok
        };
        assert!(matches!(
            env_big.validate(),
            Err(RemoteWireError::FrameTooLarge {
                kind: "outer_frame",
                ..
            })
        ));
    }

    #[test]
    fn serde_rejects_unknown_variants_and_fields_and_redacts_secrets() {
        let bad_kind = r#"{"version":1,"connectionGeneration":1,"streamId":1,"kind":"future_kind","payload":[1]}"#;
        assert!(serde_json::from_str::<RemoteEnvelope>(bad_kind).is_err());

        let bad_role = r#""super_admin""#;
        assert!(serde_json::from_str::<RemoteRole>(bad_role).is_err());

        let bad_ctrl = r#"{"type":"exec_shell","version":1}"#;
        assert!(serde_json::from_str::<RemoteRelayControlMessage>(bad_ctrl).is_err());

        let extra_field = r#"{"type":"heartbeat","version":1,"nonce":1,"extra":true}"#;
        assert!(serde_json::from_str::<RemoteRelayControlMessage>(extra_field).is_err());

        let ctrl = RemoteRelayControlMessage::RegisterHost {
            version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-1".to_owned(),
            host_key_epoch: 1,
            admission_token: RedactedBytes(b"top-secret-admission-token".to_vec()),
        };
        let dbg = format!("{ctrl:?}");
        assert!(dbg.contains("REDACTED"));
        assert!(!dbg.contains("top-secret"));
        assert!(!dbg.contains("116"));

        let ticket = RemoteResumptionTicketEnvelope {
            version: REMOTE_PROTOCOL_VERSION,
            ticket_id: RedactedArray([0xaa; REMOTE_TICKET_ID_LEN]),
            host_id: "host-seoul-1".to_owned(),
            host_key_epoch: 3,
            device_id: "dev-iphone-1".to_owned(),
            device_key_epoch: 2,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            expires_at_ms: 60_000,
            nonce: RedactedArray([0xbb; REMOTE_NONCE_LEN]),
            ciphertext: RedactedBytes(vec![0xcc; REMOTE_AEAD_TAG_LEN + 8]),
        };
        let tdbg = format!("{ticket:?}");
        assert!(tdbg.contains("REDACTED"));
        assert!(!tdbg.contains("170"));
        assert!(!tdbg.contains("187"));
        assert!(!tdbg.contains("204"));

        let err_payload = RemoteErrorPayload {
            code: RemoteErrorCode::AuthFailed,
            message: "sensitive-token-leak".to_owned(),
        };
        assert!(!format!("{err_payload:?}").contains("sensitive-token-leak"));
        assert!(format!("{err_payload:?}").contains("REDACTED"));

        let ctrl_err = RemoteRelayControlMessage::Error {
            version: REMOTE_PROTOCOL_VERSION,
            code: RemoteErrorCode::InternalError,
            message: "secret-relay-detail".to_owned(),
        };
        assert!(!format!("{ctrl_err:?}").contains("secret-relay-detail"));
        assert!(format!("{ctrl_err:?}").contains("REDACTED"));
    }

    #[test]
    fn decode_and_validate_stream_ids_and_control_cap() {
        let oversized_json = vec![b' '; REMOTE_OUTER_FRAME_MAX_BYTES + 1];
        assert!(matches!(
            RemoteEnvelope::decode_and_validate(&oversized_json),
            Err(RemoteWireError::FrameTooLarge {
                kind: "outer_frame",
                ..
            })
        ));
        assert!(matches!(
            RemoteEnvelope::decode_and_validate(b""),
            Err(RemoteWireError::EmptyPayload)
        ));

        let zero_stream = RemoteEnvelope {
            version: REMOTE_PROTOCOL_VERSION,
            connection_generation: 1,
            stream_id: 0,
            kind: RemoteFrameKind::HttpOpen,
            payload: RedactedBytes(vec![1]),
        };
        assert!(matches!(
            zero_stream.validate(),
            Err(RemoteWireError::InvalidStreamId {
                frame_kind: RemoteFrameKind::HttpOpen,
                stream_id: 0
            })
        ));

        let ws_zero_stream = RemoteEnvelope {
            kind: RemoteFrameKind::WsOpen,
            ..zero_stream.clone()
        };
        assert!(matches!(
            ws_zero_stream.validate(),
            Err(RemoteWireError::InvalidStreamId {
                frame_kind: RemoteFrameKind::WsOpen,
                stream_id: 0
            })
        ));

        let ctrl_too_big = RemoteEnvelope {
            version: REMOTE_PROTOCOL_VERSION,
            connection_generation: 1,
            stream_id: 0,
            kind: RemoteFrameKind::Ping,
            payload: RedactedBytes(vec![1; REMOTE_CONTROL_FRAME_MAX_BYTES + 1]),
        };
        assert!(matches!(
            ctrl_too_big.validate(),
            Err(RemoteWireError::FrameTooLarge {
                kind: "control_frame",
                ..
            })
        ));

        let valid_json = serde_json::to_vec(&RemoteEnvelope {
            version: REMOTE_PROTOCOL_VERSION,
            connection_generation: 1,
            stream_id: 0,
            kind: RemoteFrameKind::Ping,
            payload: RedactedBytes(vec![1, 2, 3]),
        })
        .unwrap();
        assert!(RemoteEnvelope::decode_and_validate(&valid_json).is_ok());
    }

    #[test]
    fn resume_payload_rejects_mismatched_ticket_binding() {
        let ticket = RemoteResumptionTicketEnvelope {
            version: REMOTE_PROTOCOL_VERSION,
            ticket_id: RedactedArray([1u8; REMOTE_TICKET_ID_LEN]),
            host_id: "host-a".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-1".to_owned(),
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            expires_at_ms: 1000,
            nonce: RedactedArray([2u8; REMOTE_NONCE_LEN]),
            ciphertext: RedactedBytes(vec![3u8; REMOTE_AEAD_TAG_LEN + 16]),
        };
        let resume = RemoteResumePayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-b".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-1".to_owned(),
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            ticket: ticket.clone(),
            last_client_seq: 1,
            last_server_seq: 2,
            noise_handshake_hash: RedactedArray([4u8; REMOTE_HANDSHAKE_HASH_LEN]),
            signature: RedactedBytes(vec![5u8; REMOTE_P256_SIG_LEN]),
        };
        assert!(matches!(
            resume.validate(),
            Err(RemoteWireError::InvalidField("ticketBinding"))
        ));

        let bad_perm = RemoteResumePayload {
            host_id: "host-a".to_owned(),
            permission_epoch: 2,
            ticket,
            ..resume
        };
        assert!(matches!(
            bad_perm.validate(),
            Err(RemoteWireError::InvalidField("ticketBinding"))
        ));
    }

    fn sample_p256_pubkey() -> RedactedArray<REMOTE_P256_PUBKEY_LEN> {
        let mut bytes = [0x12u8; REMOTE_P256_PUBKEY_LEN];
        bytes[0] = 0x04;
        RedactedArray(bytes)
    }

    #[test]
    fn qr_invite_enforces_ttl_and_secret_entropy() {
        let valid = QrInvitePayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-1".to_owned(),
            host_key_epoch: 1,
            host_identity_pubkey: sample_p256_pubkey(),
            host_noise_pubkey: RedactedArray([0x22; REMOTE_X25519_KEY_LEN]),
            invite_id: "inv-001".to_owned(),
            invite_secret: RedactedBytes(vec![0xab; REMOTE_QR_INVITE_SECRET_MIN_LEN]),
            issued_at_ms: 1_000,
            expires_at_ms: 1_000 + REMOTE_QR_INVITE_MAX_TTL_MS,
            relay_hint: Some("wss://relay.example.kr/v1".to_owned()),
        };
        let encoded = valid.encode().expect("encode valid qr invite");
        let decoded = QrInvitePayload::decode_and_validate(&encoded).expect("decode qr invite");
        assert_eq!(decoded, valid);
        assert!(!format!("{valid:?}").contains("171"));
        assert!(format!("{valid:?}").contains("REDACTED"));

        let too_long = QrInvitePayload {
            expires_at_ms: 1_000 + REMOTE_QR_INVITE_MAX_TTL_MS + 1,
            ..valid.clone()
        };
        assert!(matches!(
            too_long.validate(),
            Err(RemoteWireError::InvalidField("inviteTtl"))
        ));

        let short_secret = QrInvitePayload {
            invite_secret: RedactedBytes(vec![0xab; REMOTE_QR_INVITE_SECRET_MIN_LEN - 1]),
            ..valid.clone()
        };
        assert!(matches!(
            short_secret.validate(),
            Err(RemoteWireError::InvalidField("inviteSecret"))
        ));

        let bad_relay = QrInvitePayload {
            relay_hint: Some("ws://insecure.example.kr/v1".to_owned()),
            ..valid
        };
        assert!(matches!(
            bad_relay.validate(),
            Err(RemoteWireError::InvalidField("relayHint"))
        ));
    }

    #[test]
    fn enrollment_record_and_rotation_reject_invalid_fields() {
        let req = DeviceEnrollmentRequest {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-1".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-1".to_owned(),
            device_identity_pubkey: sample_p256_pubkey(),
            device_noise_pubkey: RedactedArray([0x33; REMOTE_X25519_KEY_LEN]),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            requested_scope: None,
            requested_project_ids: vec!["proj-a".to_owned()],
            issued_at_ms: 1_000,
            proof_signature: RedactedBytes(vec![0x44; REMOTE_P256_SIG_LEN]),
            approval: DeviceEnrollmentApproval::QrInvite {
                invite_id: "inv-1".to_owned(),
                invite_secret: RedactedBytes(vec![0x55; REMOTE_QR_INVITE_SECRET_MIN_LEN]),
            },
        };
        let encoded = req.encode().expect("encode enrollment");
        let decoded = DeviceEnrollmentRequest::decode_and_validate(&encoded).unwrap();
        assert_eq!(decoded, req);

        let unprotected = DeviceEnrollmentRequest {
            key_protection_level: KeyProtectionLevel::UnprotectedSoftware,
            ..req
        };
        assert!(matches!(
            unprotected.validate(),
            Err(RemoteWireError::InvalidField("keyProtectionLevel"))
        ));

        let json_default_scope = serde_json::json!({
            "deviceId": "dev-1",
            "deviceKeyEpoch": 1,
            "deviceIdentityPubkey": sample_p256_pubkey().as_bytes().to_vec(),
            "deviceNoisePubkey": vec![0x33u8; REMOTE_X25519_KEY_LEN],
            "keyProtectionLevel": "hardware_strong_box_tee",
            "approvedBy": "qr:inv-1",
            "approvedAtMs": 1_000
        });
        let record: ApprovedDeviceRecord =
            serde_json::from_value(json_default_scope).expect("deserialize default scope");
        assert_eq!(record.permission_scope, REMOTE_SCOPE_MOBILE_READONLY);
        assert!(!record.can_approve_enrollments);
        assert!(record.validate().is_ok());

        let cert = HostKeyRotationCertificate {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-1".to_owned(),
            prev_host_key_epoch: 2,
            new_host_key_epoch: 3,
            new_host_identity_pubkey: sample_p256_pubkey(),
            new_host_noise_pubkey: RedactedArray([0x77; REMOTE_X25519_KEY_LEN]),
            issued_at_ms: 5_000,
            old_key_signature: RedactedBytes(vec![0x88; REMOTE_P256_SIG_LEN]),
            new_key_signature: RedactedBytes(vec![0x99; REMOTE_P256_SIG_LEN]),
        };
        let cert_bytes = cert.encode().expect("encode rotation cert");
        assert_eq!(
            HostKeyRotationCertificate::decode_and_validate(&cert_bytes).unwrap(),
            cert
        );

        let skip_epoch = HostKeyRotationCertificate {
            new_host_key_epoch: 4,
            ..cert
        };
        assert!(matches!(
            skip_epoch.validate(),
            Err(RemoteWireError::InvalidField("newHostKeyEpoch"))
        ));
    }

    #[test]
    fn control_plane_contracts_enforce_zero_knowledge_and_redaction() {
        let entry = ControlPlaneDirectoryEntry {
            host_id: "host-seoul-1".to_owned(),
            online_status: HostOnlineStatus::Online,
            relay_endpoint: "wss://relay.example.kr/v1".to_owned(),
            key_fingerprint: "abcdef0123456789abcdef0123456789".to_owned(),
            host_key_epoch: 2,
            last_seen_at_ms: Some(10_000),
        };
        let bytes = entry.encode().unwrap();
        assert_eq!(
            ControlPlaneDirectoryEntry::decode_and_validate(&bytes).unwrap(),
            entry
        );

        let smuggled = r#"{"hostId":"host-1","onlineStatus":"online","relayEndpoint":"wss://relay.example.kr/v1","keyFingerprint":"abcdef0123456789","hostKeyEpoch":1,"dataEncryptionKey":"secret"}"#;
        assert!(serde_json::from_str::<ControlPlaneDirectoryEntry>(smuggled).is_err());

        let jkt = "a".repeat(43);
        let req = DpopRelayTicketRequest {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-1".to_owned(),
            device_id: "dev-iphone-1".to_owned(),
            key_fingerprint: "abcdef0123456789abcdef0123456789".to_owned(),
            dpop_jkt: jkt.clone(),
            issued_at_ms: 1_000,
        };
        assert!(req.validate().is_ok());

        let resp = DpopRelayTicketResponse {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-1".to_owned(),
            relay_endpoint: "wss://relay.example.kr/v1".to_owned(),
            admission_token: RedactedBytes(b"opaque-short-lived-token".to_vec()),
            dpop_jkt: jkt,
            key_fingerprint: "abcdef0123456789abcdef0123456789".to_owned(),
            issued_at_ms: 1_000,
            expires_at_ms: 61_000,
        };
        assert!(resp.validate().is_ok());
        assert!(!format!("{resp:?}").contains("opaque-short-lived-token"));
        assert!(format!("{resp:?}").contains("REDACTED"));

        let over_ttl = DpopRelayTicketResponse {
            expires_at_ms: 1_000 + REMOTE_ADMISSION_TICKET_MAX_TTL_MS + 1,
            ..resp
        };
        assert!(matches!(
            over_ttl.validate(),
            Err(RemoteWireError::InvalidField("admissionTicketTtl"))
        ));
    }
}
