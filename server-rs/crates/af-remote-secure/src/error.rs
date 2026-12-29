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
    #[error("protocol violation: {0}")]
    ProtocolViolation(&'static str),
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
    #[error("unexpected decrypted frame type")]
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
    #[error("qr invite is invalid")]
    InviteInvalid,
    #[error("qr invite has expired")]
    InviteExpired,
    #[error("qr invite was already consumed")]
    InviteReplayed,
    #[error("qr invite store is full")]
    InviteCacheFull,
    #[error("unprotected software device key rejected")]
    UnprotectedKeyRejected,
    #[error("device enrollment authorization failed")]
    EnrollmentUnauthorized,
    #[error("device id is already registered")]
    DeviceAlreadyRegistered,
    #[error("device not found")]
    DeviceNotFound,
    #[error("device approval has expired")]
    DeviceExpired,
    #[error("device noise key does not match enrollment binding")]
    NoiseKeyMismatch,
    #[error("host key rotation certificate invalid: {0}")]
    HostKeyRotationInvalid(&'static str),
    #[error("dpop proof invalid: {0}")]
    DpopInvalid(&'static str),
    #[error("dpop proof expired or outside skew window")]
    DpopExpired,
    #[error("dpop jti replay detected")]
    DpopReplayed,
    #[error("dpop replay cache is full")]
    DpopCacheFull,
    #[error("pkce verification failed")]
    PkceInvalid,
}
