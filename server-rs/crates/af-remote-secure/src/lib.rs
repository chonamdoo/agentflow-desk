#![forbid(unsafe_code)]

pub mod dpop;
pub mod enrollment;
pub mod error;
pub mod handshake;
pub mod identity;
pub mod paired_bot;
pub mod resume;
pub mod transport;

pub use dpop::{
    DpopExpectedRequest, DpopProofClaims, DpopVerifier, MAX_CACHED_DPOP_JTIS, VerifiedDpopProof,
    base64url_decode, base64url_encode, compute_ath, compute_dpop_jkt, create_dpop_proof,
    generate_dpop_jti, generate_pkce_verifier, pkce_code_challenge_s256, verify_pkce_s256,
};
pub use enrollment::{
    DeviceApprovalRegistry, DeviceInvalidationEvent, HostEnrollmentGrant, HostKeyPinStore,
    HostKeyRotationRole, MAX_ACTIVE_QR_INVITES, MAX_ENROLLMENT_FUTURE_SKEW_MS,
    MAX_ENROLLMENT_REQUEST_AGE_MS, QrInviteStore, device_enrollment_approval_transcript,
    device_enrollment_proof_transcript, host_key_fingerprint, host_key_rotation_transcript,
};
pub use error::SecureError;
pub use handshake::{
    AuthVerifyParams, NoiseInitiator, NoiseResponder, VerifiedNoiseResponder, VerifiedPeerStatic,
    build_prologue, verify_auth_payload, verify_resume_signature,
};
pub use identity::{
    DeviceAllowlist, HostPin, IdentityKeypair, IdentityPublicKey, NoiseStaticKeypair,
    PairedDeviceRecord, auth_signing_transcript, resume_signing_transcript,
};
pub use paired_bot::{
    IssuedPairingCode, PairedBotConfig, PairedBotError, PairedBotRecordSnapshot, PairedBotRegistry,
    PairedBotRegistrySnapshot, PairedBotSecret, PairedBotTokenPair, PairedBotTransport,
    StoredPairingCodeSnapshot, StoredTokenSnapshot,
};
pub use resume::{
    CursorState, HandoverCoordinator, MAX_CONSUMED_TICKETS, ResumptionTicketIssuer,
    ResumptionTicketKey, SequenceTracker, TicketIssueRequest, TicketScope,
    VerifiedResumptionTicket,
};
pub use transport::{
    AuthExpectation, RekeyPolicy, ResumeOkExpectation, SecureTransport, TRANSPORT_AAD_DOMAIN,
    TRANSPORT_AAD_LEN, TransportAad, UnauthenticatedTransport,
};
