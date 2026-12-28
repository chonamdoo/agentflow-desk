use af_protocol::RemoteWireError;
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SecureError {
    #[error("wire protocol error: {0}")]
    Wire(#[from] RemoteWireError),
    #[error("random source failure")]
    RngFailed,
    #[error("invalid key material: {0}")]
    InvalidKey(&'static str),
    #[error("noise handshake failed")]
    HandshakeFailed,
    #[error("unexpected non-empty handshake payload")]
    HandshakePayloadForbidden,
    #[error("peer static key is not authorized")]
    UnauthorizedPeerKey,
    #[error("host static key does not match pinned key")]
    HostKeyMismatch,
    #[error("host key epoch downgrade rejected")]
    HostEpochDowngrade,
    #[error("device has been revoked")]
    DeviceRevoked,
    #[error("device key epoch mismatch")]
    DeviceEpochMismatch,
    #[error("permission epoch mismatch")]
    PermissionEpochMismatch,
    #[error("frame not permitted before authentication")]
    UnauthenticatedFrame,
    #[error("identity signature verification failed")]
    SignatureInvalid,
    #[error("auth binding mismatch: {0}")]
    AuthBindingMismatch(&'static str),
    #[error("auth challenge expired")]
    AuthExpired,
    #[error("transport decryption or authentication failed")]
    DecryptFailed,
    #[error("transport encryption failed")]
    EncryptFailed,
    #[error("frame type does not match authenticated AAD")]
    FrameTypeMismatch,
    #[error("replayed or duplicate sequence number")]
    ReplayDetected,
    #[error("sequence number outside replay window")]
    SequenceOutOfWindow,
    #[error("transport session is closed")]
    SessionClosed,
    #[error("rekey required before continuing")]
    RekeyRequired,
    #[error("sequence or epoch counter exhausted")]
    CounterExhausted,
    #[error("resumption ticket is invalid")]
    TicketInvalid,
    #[error("resumption ticket has expired")]
    TicketExpired,
    #[error("resumption ticket was already consumed")]
    TicketReplayed,
    #[error("resumption ticket replay cache is full")]
    TicketCacheFull,
    #[error("resumption ticket scope mismatch: {0}")]
    TicketMismatch(&'static str),
    #[error("stale connection generation")]
    StaleGeneration,
}
