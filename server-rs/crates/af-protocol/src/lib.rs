#![forbid(unsafe_code)]

pub mod bots;
pub mod capabilities;
pub mod delegation;
pub mod factory;
pub mod host_mode;
pub mod policy;
pub mod provider_cli_update;
pub mod review_policy;
pub mod review_verdict;
pub use af_policy::{policy_scalars, swarm_scalars};
pub mod settings;
pub mod usage;

pub use bots::{BotDirectWriteScope, BotEffectiveWriteScope, BotWriteScopeReason};
pub use capabilities::{
    CAPABILITIES_SCHEMA, CAPABILITY_UNAVAILABLE_CODE, Capabilities, CapabilityId, CapabilityState,
    CapabilityUnavailableError, CapabilityUnavailableErrorBody, CapabilityUnavailableReason,
};
pub use delegation::{AF_DELEGATION_REQUEST_ID_NAMESPACE, af_delegation_request_id};
pub use factory::{FactoryStartThrottle, FactoryThrottleReason};
pub use host_mode::{
    HostMode, HostModeChangedPayload, HostResumeResponse, HostStatusResponse, ParseHostModeError,
};
pub use policy::{
    AccountCandidate, AllowlistEntry, ApprovalAskPolicy, AutonomyInput, AutonomyLevel,
    ElevationGrant, ModelResolutionInput, PolicyDecision, PolicyDenyReason, PolicyInput,
    PolicyModelTarget, ProtectedPathInput, ResolvedModel, StopInput, StopSweepDecision,
    effective_autonomy, effective_policy, has_protected_write_target, is_protected_write_target,
    normalize_provider_key, provider_decision, resolve_model, stop_decision, stop_sweep,
};
pub use provider_cli_update::{
    ProviderCliUpdateOutcome, ProviderCliUpdateRecord, ProviderCliUpdateState,
    ProviderCliUpdateStatus,
};
pub use settings::{
    AF_ATTACH_DEFAULT_BACKOFF_MS, AF_ATTACH_DEFAULT_FAST_EXIT_THRESHOLD_MS,
    AF_ATTACH_DEFAULT_MAX_FAST_EXITS, AF_ATTACH_DEFAULT_MAX_STALLED_TURNS,
    AF_ATTACH_MAX_STALLED_TURNS_LIMIT, AF_ATTACH_SAFE_INTEGER_MAX, AfAttachBackoffSettings,
    AfProgressSettings, ImageEngineSetting, MAX_ATTACHMENTS_PER_MESSAGE, MAX_FACTORY_FIX_ATTEMPTS,
    MAX_REVIEW_ROUNDS, READ_ALOUD_FULL_MAX_CHARS, READ_ALOUD_SUMMARY_MAX_CHARS,
    RESPONSE_STYLE_DEFAULT_PRESET, RESPONSE_STYLE_MAX_CUSTOM_CHARS, RESPONSE_STYLE_PRESETS,
    ReadAloudContent, ResponseStylePreset, UiLanguage,
};
pub use usage::{AfRunUsageBreakdown, AfRunUsageRow, AfRunUsageSummary, AfTaskUsageRow};
