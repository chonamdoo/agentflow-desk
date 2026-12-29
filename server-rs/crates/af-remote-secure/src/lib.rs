#![forbid(unsafe_code)]

pub mod continuity;
pub mod dpop;
pub mod enrollment;
pub mod error;
pub mod handshake;
pub mod identity;
pub mod paired_bot;
pub mod relay_auth;
pub mod resume;
pub mod transport;

pub use continuity::{
    AgUiCursor, BusinessWriteKind, CONTINUITY_REKEY_AFTER_BYTES, CONTINUITY_REKEY_AFTER_MS,
    CandidateStageRequest, ClientContinuityEngine, ComputerCursor, ContinuityError,
    ContinuityPolicy, CursorScope, DEFAULT_LAN_STABILITY_DWELL_MS, DEFAULT_RESUME_TICKET_TTL_MS,
    DeviceTrustState, DisconnectCause, DisconnectOutcome, EventCursorStore, EventStreamCursor,
    GenerationCutover, LogicalSessionState, MAX_CONSUMED_HANDSHAKE_HASHES,
    MAX_IDEMPOTENCY_RETRY_KEYS, PathCandidate, PhysicalTransport, RekeyReason, RekeyState,
    ReplayPlan, ResyncReason, RetentionWindow, RetryIdempotencyGuard, SessionChannelState,
    check_host_mode_allows_remote, is_class_b_disabled, is_class_b_disabled_values,
};

pub use dpop::{
    DpopExpectedRequest, DpopProofClaims, DpopVerifier, MAX_CACHED_DPOP_JTIS, VerifiedDpopProof,
    base64url_decode, base64url_encode, compute_ath, compute_dpop_jkt, create_dpop_proof,
    generate_dpop_jti, generate_pkce_verifier, pkce_code_challenge_s256, verify_pkce_s256,
};
pub use enrollment::{
    DeviceApprovalRegistry, DeviceInvalidationEvent, DualSignatureError, EvidenceIntegrityError,
    HostEnrollmentGrant, HostKeyPinStore, HostKeyRotationRole, MAX_ACTIVE_QR_INVITES,
    MAX_ENROLLMENT_FUTURE_SKEW_MS, MAX_ENROLLMENT_REQUEST_AGE_MS, ProjectAccessScope,
    QaWorkerIdentityPosture, QaWorkerPostureError, QrInviteStore,
    device_enrollment_approval_transcript, device_enrollment_proof_transcript,
    enforce_qa_worker_isolation, host_key_fingerprint, host_key_rotation_transcript,
    verify_dual_signed_cloud_plan_and_lease, verify_dual_signed_plan_and_lease,
    verify_evidence_chunk_integrity,
};
pub use error::SecureError;
pub use handshake::{
    AuthVerifyParams, NoiseInitiator, NoiseResponder, VerifiedNoiseHandshakeProof,
    VerifiedNoiseResponder, VerifiedPeerStatic, build_prologue, verify_auth_payload,
    verify_resume_signature,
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
pub use relay_auth::{
    HostRelaySigningKey, RELAY_ED25519_PUBLIC_KEY_LEN, RELAY_ED25519_SEED_LEN,
    RELAY_HOST_PROOF_DOMAIN, RELAY_MIN_SHARED_SECRET_BYTES, build_relay_host_proof_message,
};
pub use resume::{
    CursorState, HandoverCoordinator, MAX_CONSUMED_TICKETS, ResumptionTicketIssuer,
    ResumptionTicketKey, SequenceTracker, TicketIssueRequest, TicketScope,
    VerifiedResumptionTicket,
};
pub use transport::{
    AuthExpectation, RekeyPolicy, ResumeOkExpectation, SecureTransport, TRANSPORT_AAD_DOMAIN,
    TRANSPORT_AAD_LEN, TransportAad, UnauthenticatedTransport, VerifiedAuthOk, VerifiedResumeOk,
};
