pub mod admission;
pub mod config;
pub mod metrics;
pub mod quota;
pub mod relay_protocol;
pub mod relay_routing;
pub mod relay_server;

pub use admission::{AdmissionError, AdmissionVerifier, HostKeyFingerprint};
pub use config::{
    ConfigError, DEFAULT_MAX_FRAME_BYTES, ED25519_PUBLIC_KEY_BYTES, HostAuthMode, RelayConfig,
    SecretBytes,
};
pub use metrics::{MetricsSnapshot, RelayMetrics};
pub use relay_protocol::{
    ClientAttachedPayload, ClientAuthOk, ClientDetachedPayload, ClientHello, ClientTicket,
    EnvelopeError, EnvelopeKind, HostAuthOk, HostHello, RELAY_ENVELOPE_HEADER_LEN,
    RELAY_PROTOCOL_VERSION, RELAY_SUBPROTOCOL, ROUTE_ID_LEN, RelayChallenge, RelayEnvelope,
    RelayErrorFrame, RouteId, client_ticket_message, host_proof_message, is_valid_id,
};
pub use relay_server::{RelayError, RelayServer};
