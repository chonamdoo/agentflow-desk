#![forbid(unsafe_code)]

pub mod error;
pub mod handshake;
pub mod identity;
pub mod resume;
pub mod transport;

pub use error::SecureError;
pub use handshake::{
    NoiseInitiator, NoiseResponder, VerifiedPeerStatic, build_prologue, verify_auth_payload,
    verify_resume_signature,
};
pub use identity::{
    DeviceAllowlist, HostPin, IdentityKeypair, IdentityPublicKey, NoiseStaticKeypair,
    PairedDeviceRecord, auth_signing_transcript, resume_signing_transcript,
};
pub use resume::{
    CursorState, HandoverCoordinator, ResumptionTicketIssuer, ResumptionTicketKey, SequenceTracker,
    VerifiedResumptionTicket,
};
pub use transport::{RekeyPolicy, SecureTransport, TRANSPORT_AAD_LEN, TransportAad};
