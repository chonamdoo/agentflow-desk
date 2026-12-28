#![forbid(unsafe_code)]

pub mod error;
pub mod handshake;
pub mod identity;
pub mod resume;
pub mod transport;

pub use error::SecureError;
pub use handshake::{
    AuthVerifyParams, NoiseInitiator, NoiseResponder, VerifiedNoiseResponder, VerifiedPeerStatic,
    build_prologue, verify_auth_payload, verify_resume_signature,
};
pub use identity::{
    DeviceAllowlist, HostPin, IdentityKeypair, IdentityPublicKey, NoiseStaticKeypair,
    PairedDeviceRecord, auth_signing_transcript, resume_signing_transcript,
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
