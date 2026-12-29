#![forbid(unsafe_code)]

use std::ops::Deref;

use af_desk_db_core::DbHandle;

pub struct AccessDb<'a>(pub &'a DbHandle);

impl Deref for AccessDb<'_> {
    type Target = DbHandle;

    fn deref(&self) -> &DbHandle {
        self.0
    }
}

pub mod channel_pairings;
pub mod channel_tickets;
pub mod connectors;
pub mod outbound_send_outcomes;
pub mod personal_access;
pub mod personal_assist;
pub mod personal_connections;
pub mod personal_drafts;
pub mod personal_host;
pub mod personal_oauth;
pub mod personal_safety;
pub mod personal_web_sessions;
pub mod personal_workflow;
pub mod remote_trust;
pub mod telegram_receive;

pub use channel_pairings::{
    CHANNEL_ALLOWED_SCOPES, CHANNEL_PROVIDERS, ChannelPairingsList, ConfirmChannelPairingInput,
    CreateChannelPairingRequestInput, DEFAULT_PAIRING_TOKEN_TTL_MS, DEFAULT_PENDING_PAIRING_TTL_MS,
    MAX_CONFIRM_ATTEMPTS, MAX_PAIRING_TOKEN_TTL_MS, MAX_PENDING_PAIRING_TTL_MS,
    MIN_PAIRING_TOKEN_TTL_MS, MIN_PENDING_PAIRING_TTL_MS, PairedChannelRecord,
    PendingChannelPairingRecord, ct_eq_hex_64,
};
pub use channel_tickets::{
    AnswerNeedsYouRunInput, BotActionTicketRecord, ChannelActionTicketRecord,
    CreateChannelTicketInput, DEFAULT_BOT_TICKET_TTL_MS, DEFAULT_CHANNEL_TICKET_TTL_MS,
    IssueBotActionTicketInput,
};
pub use connectors::{
    CONNECTOR_PLAIN_FIELDS, CONNECTOR_STATES, CONNECTOR_TRANSPORT_MODES, ClaimOutboundSendInput,
    ConnectorRuntimePatch, ConnectorRuntimeRecord, CreateOutboundSendApprovalInput,
    EXTERNAL_CONNECTOR_KINDS, OUTBOUND_APPROVAL_TTL_MS, OutboundSendApprovalRecord,
    OutboundSendPreviewData, compute_outbound_send_payload_sha256, default_transport_mode_for_kind,
    is_secret_key_name, is_valid_connector_id, is_valid_connector_kind, millis_to_iso_utc,
    normalize_connector_allowlist, scrub_secret_keys_from_value,
};
