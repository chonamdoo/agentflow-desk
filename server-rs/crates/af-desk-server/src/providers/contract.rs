use std::path::Path;

use serde_json::{Value, json};

use af_protocol::policy::ProviderContractInput;

pub use crate::provider_kinds::AccountProviderKind;

use super::{
    BotRouting, Capabilities, ReadOnlySupport, SkillTransport, StructuredProgressSupport,
    SupportedProvider, UsageMode, read_only_supported,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderClass {
    OfficialCli,
    LocalHttp,
    ExternalHttp,
    ExternalBridge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderAuthContract {
    pub allows_cli_login: bool,
    pub allows_api_key: bool,
    pub allows_unauthenticated_local: bool,
    pub allows_credential_forwarding: bool,
    pub requires_tls_for_remote_credentials: bool,
    pub forbids_tcp_only_probe: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelEffortContract {
    pub supports_reasoning_effort: bool,
    pub forbids_implicit_substitution: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextContract {
    pub supports_compaction_reporting: bool,
    pub supports_response_style_presets: bool,
    pub unknown_usage_distinct_from_zero: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventContract {
    pub supports_turn_stream: bool,
    pub forbids_completion_spoofing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChecklistContract {
    pub live_todo_stream: StructuredProgressSupport,
    pub checklist_is_completion_truth: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DelegationContract {
    pub af_coding_delegation: bool,
    pub live_subagent_stream: StructuredProgressSupport,
    pub parent_ownership_enforced: bool,
    pub child_cannot_escalate_parent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CancelRecoveryContract {
    pub supports_turn_cancel: bool,
    pub supports_isolated_resume: bool,
    pub disabled_provider_forbids_resume: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageContract {
    pub usage_mode: Option<UsageMode>,
    pub unknown_distinct_from_zero: bool,
    pub deduplicates_replayed_events: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillDeliveryContract {
    pub transport: SkillTransport,
    pub host_body_and_event_verified: bool,
}

pub const fn skill_transport_name(transport: SkillTransport) -> &'static str {
    match transport {
        SkillTransport::Host => "host",
        SkillTransport::Stdio => "stdio",
        SkillTransport::StdioConfig => "stdio_config",
        SkillTransport::SandboxedStdio => "sandboxed_stdio",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderContractSpec {
    pub id: &'static str,
    pub aliases: &'static [&'static str],
    pub class: ProviderClass,
    pub supports_chat_turns: bool,
    pub read_only_support: Option<ReadOnlySupport>,
    pub bot_routing: Option<BotRouting>,
    pub auth: ProviderAuthContract,
    pub model_effort: ModelEffortContract,
    pub context: ContextContract,
    pub events: EventContract,
    pub checklist: ChecklistContract,
    pub delegation: DelegationContract,
    pub cancel_recovery: CancelRecoveryContract,
    pub usage: UsageContract,
    pub skill_delivery: SkillDeliveryContract,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractFeature {
    ChatTurn,
    ResumeTurn,
    ReadOnlyPermission,
    ReasoningEffort,
    AfCodingDelegation,
    LiveTodoStream,
    LiveSubagentStream,
    IsolatedBotResume,
    SkillDelivery,
    TextOnlyOneShot,
    DisplayText,
}

impl ContractFeature {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ChatTurn => "chat_turn",
            Self::ResumeTurn => "resume_turn",
            Self::ReadOnlyPermission => "read_only_permission",
            Self::ReasoningEffort => "reasoning_effort",
            Self::AfCodingDelegation => "af_coding_delegation",
            Self::LiveTodoStream => "live_todo_stream",
            Self::LiveSubagentStream => "live_subagent_stream",
            Self::IsolatedBotResume => "isolated_bot_resume",
            Self::SkillDelivery => "skill_delivery",
            Self::TextOnlyOneShot => "text_only_one_shot",
            Self::DisplayText => "display_text",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderContractRejection {
    #[error("Unknown provider '{provider}'.")]
    UnknownProvider { provider: String },
    #[error("Provider '{provider}' is disabled.")]
    ProviderDisabled { provider: String },
    #[error("Provider '{provider}' lacks the required capability '{feature}'.")]
    UnsupportedFeature {
        provider: String,
        feature: &'static str,
    },
    #[error("Provider '{provider}' was refused: {reason}.")]
    PermissionEscalation {
        provider: String,
        reason: &'static str,
    },
    #[error("Provider '{provider}' was refused: {reason}.")]
    CredentialForwardingForbidden {
        provider: String,
        reason: &'static str,
    },
    #[error("Provider '{provider}' was refused: {reason}.")]
    CompletionSpoofingForbidden {
        provider: String,
        reason: &'static str,
    },
}

impl ProviderContractRejection {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnknownProvider { .. } => "unknown_provider",
            Self::ProviderDisabled { .. } => "provider_disabled",
            Self::UnsupportedFeature { .. } => "capability_unavailable",
            Self::PermissionEscalation { .. } => "permission_escalation_denied",
            Self::CredentialForwardingForbidden { .. } => "credential_forwarding_forbidden",
            Self::CompletionSpoofingForbidden { .. } => "completion_spoofing_forbidden",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderContractAction<'a> {
    pub provider_id: &'a str,
    pub feature: ContractFeature,
    pub requested_owner_id: Option<&'a str>,
    pub actual_parent_owner_id: Option<&'a str>,
    pub forwards_credentials: bool,
    pub claims_coding_done_from_provider_signal: bool,
}

const EXTERNAL_LOCAL_PROVIDER_CONTRACTS: &[ProviderContractSpec] = &[
    ProviderContractSpec {
        id: "ollama",
        aliases: &[],
        class: ProviderClass::LocalHttp,
        supports_chat_turns: false,
        read_only_support: None,
        bot_routing: None,
        auth: ProviderAuthContract {
            allows_cli_login: false,
            allows_api_key: true,
            allows_unauthenticated_local: true,
            allows_credential_forwarding: false,
            requires_tls_for_remote_credentials: true,
            forbids_tcp_only_probe: true,
        },
        model_effort: ModelEffortContract {
            supports_reasoning_effort: false,
            forbids_implicit_substitution: true,
        },
        context: ContextContract {
            supports_compaction_reporting: false,
            supports_response_style_presets: false,
            unknown_usage_distinct_from_zero: true,
        },
        events: EventContract {
            supports_turn_stream: false,
            forbids_completion_spoofing: true,
        },
        checklist: ChecklistContract {
            live_todo_stream: StructuredProgressSupport::Unsupported,
            checklist_is_completion_truth: false,
        },
        delegation: DelegationContract {
            af_coding_delegation: false,
            live_subagent_stream: StructuredProgressSupport::Unsupported,
            parent_ownership_enforced: true,
            child_cannot_escalate_parent: true,
        },
        cancel_recovery: CancelRecoveryContract {
            supports_turn_cancel: false,
            supports_isolated_resume: false,
            disabled_provider_forbids_resume: true,
        },
        usage: UsageContract {
            usage_mode: None,
            unknown_distinct_from_zero: true,
            deduplicates_replayed_events: true,
        },
        skill_delivery: SkillDeliveryContract {
            transport: SkillTransport::Host,
            host_body_and_event_verified: false,
        },
    },
    ProviderContractSpec {
        id: "lmstudio",
        aliases: &[],
        class: ProviderClass::LocalHttp,
        supports_chat_turns: false,
        read_only_support: None,
        bot_routing: None,
        auth: ProviderAuthContract {
            allows_cli_login: false,
            allows_api_key: true,
            allows_unauthenticated_local: true,
            allows_credential_forwarding: false,
            requires_tls_for_remote_credentials: true,
            forbids_tcp_only_probe: true,
        },
        model_effort: ModelEffortContract {
            supports_reasoning_effort: false,
            forbids_implicit_substitution: true,
        },
        context: ContextContract {
            supports_compaction_reporting: false,
            supports_response_style_presets: false,
            unknown_usage_distinct_from_zero: true,
        },
        events: EventContract {
            supports_turn_stream: false,
            forbids_completion_spoofing: true,
        },
        checklist: ChecklistContract {
            live_todo_stream: StructuredProgressSupport::Unsupported,
            checklist_is_completion_truth: false,
        },
        delegation: DelegationContract {
            af_coding_delegation: false,
            live_subagent_stream: StructuredProgressSupport::Unsupported,
            parent_ownership_enforced: true,
            child_cannot_escalate_parent: true,
        },
        cancel_recovery: CancelRecoveryContract {
            supports_turn_cancel: false,
            supports_isolated_resume: false,
            disabled_provider_forbids_resume: true,
        },
        usage: UsageContract {
            usage_mode: None,
            unknown_distinct_from_zero: true,
            deduplicates_replayed_events: true,
        },
        skill_delivery: SkillDeliveryContract {
            transport: SkillTransport::Host,
            host_body_and_event_verified: false,
        },
    },
    ProviderContractSpec {
        id: "openai-compat",
        aliases: &["openai_compat"],
        class: ProviderClass::ExternalHttp,
        supports_chat_turns: false,
        read_only_support: None,
        bot_routing: None,
        auth: ProviderAuthContract {
            allows_cli_login: false,
            allows_api_key: true,
            allows_unauthenticated_local: false,
            allows_credential_forwarding: false,
            requires_tls_for_remote_credentials: true,
            forbids_tcp_only_probe: true,
        },
        model_effort: ModelEffortContract {
            supports_reasoning_effort: false,
            forbids_implicit_substitution: true,
        },
        context: ContextContract {
            supports_compaction_reporting: false,
            supports_response_style_presets: false,
            unknown_usage_distinct_from_zero: true,
        },
        events: EventContract {
            supports_turn_stream: false,
            forbids_completion_spoofing: true,
        },
        checklist: ChecklistContract {
            live_todo_stream: StructuredProgressSupport::Unsupported,
            checklist_is_completion_truth: false,
        },
        delegation: DelegationContract {
            af_coding_delegation: false,
            live_subagent_stream: StructuredProgressSupport::Unsupported,
            parent_ownership_enforced: true,
            child_cannot_escalate_parent: true,
        },
        cancel_recovery: CancelRecoveryContract {
            supports_turn_cancel: false,
            supports_isolated_resume: false,
            disabled_provider_forbids_resume: true,
        },
        usage: UsageContract {
            usage_mode: None,
            unknown_distinct_from_zero: true,
            deduplicates_replayed_events: true,
        },
        skill_delivery: SkillDeliveryContract {
            transport: SkillTransport::Host,
            host_body_and_event_verified: false,
        },
    },
    ProviderContractSpec {
        id: "http-media",
        aliases: &["http_media"],
        class: ProviderClass::ExternalHttp,
        supports_chat_turns: false,
        read_only_support: None,
        bot_routing: None,
        auth: ProviderAuthContract {
            allows_cli_login: false,
            allows_api_key: true,
            allows_unauthenticated_local: false,
            allows_credential_forwarding: false,
            requires_tls_for_remote_credentials: true,
            forbids_tcp_only_probe: true,
        },
        model_effort: ModelEffortContract {
            supports_reasoning_effort: false,
            forbids_implicit_substitution: true,
        },
        context: ContextContract {
            supports_compaction_reporting: false,
            supports_response_style_presets: false,
            unknown_usage_distinct_from_zero: true,
        },
        events: EventContract {
            supports_turn_stream: false,
            forbids_completion_spoofing: true,
        },
        checklist: ChecklistContract {
            live_todo_stream: StructuredProgressSupport::Unsupported,
            checklist_is_completion_truth: false,
        },
        delegation: DelegationContract {
            af_coding_delegation: false,
            live_subagent_stream: StructuredProgressSupport::Unsupported,
            parent_ownership_enforced: true,
            child_cannot_escalate_parent: true,
        },
        cancel_recovery: CancelRecoveryContract {
            supports_turn_cancel: false,
            supports_isolated_resume: false,
            disabled_provider_forbids_resume: true,
        },
        usage: UsageContract {
            usage_mode: None,
            unknown_distinct_from_zero: true,
            deduplicates_replayed_events: true,
        },
        skill_delivery: SkillDeliveryContract {
            transport: SkillTransport::Host,
            host_body_and_event_verified: false,
        },
    },
    ProviderContractSpec {
        id: "acp",
        aliases: &[],
        class: ProviderClass::ExternalBridge,
        supports_chat_turns: false,
        read_only_support: None,
        bot_routing: None,
        auth: ProviderAuthContract {
            allows_cli_login: false,
            allows_api_key: true,
            allows_unauthenticated_local: true,
            allows_credential_forwarding: false,
            requires_tls_for_remote_credentials: true,
            forbids_tcp_only_probe: true,
        },
        model_effort: ModelEffortContract {
            supports_reasoning_effort: false,
            forbids_implicit_substitution: true,
        },
        context: ContextContract {
            supports_compaction_reporting: false,
            supports_response_style_presets: false,
            unknown_usage_distinct_from_zero: true,
        },
        events: EventContract {
            supports_turn_stream: false,
            forbids_completion_spoofing: true,
        },
        checklist: ChecklistContract {
            live_todo_stream: StructuredProgressSupport::Unsupported,
            checklist_is_completion_truth: false,
        },
        delegation: DelegationContract {
            af_coding_delegation: false,
            live_subagent_stream: StructuredProgressSupport::Unsupported,
            parent_ownership_enforced: true,
            child_cannot_escalate_parent: true,
        },
        cancel_recovery: CancelRecoveryContract {
            supports_turn_cancel: false,
            supports_isolated_resume: false,
            disabled_provider_forbids_resume: true,
        },
        usage: UsageContract {
            usage_mode: None,
            unknown_distinct_from_zero: true,
            deduplicates_replayed_events: true,
        },
        skill_delivery: SkillDeliveryContract {
            transport: SkillTransport::Host,
            host_body_and_event_verified: false,
        },
    },
];

pub fn contract_for_official_provider(provider: SupportedProvider) -> ProviderContractSpec {
    let desc = provider.descriptor();
    let Capabilities {
        bot_routing,
        af_coding_delegation,
        supports_isolated_bot_resume,
        read_only,
        usage_mode,
        live_todo_stream,
        live_subagent_stream,
        ..
    } = desc.capabilities;
    ProviderContractSpec {
        id: desc.id,
        aliases: desc.aliases,
        class: ProviderClass::OfficialCli,
        supports_chat_turns: true,
        read_only_support: Some(read_only),
        bot_routing: Some(bot_routing),
        auth: ProviderAuthContract {
            allows_cli_login: desc.setup.sign_in_command().is_some(),
            allows_api_key: !desc.account_env.api_key.api_key_var.is_empty(),
            allows_unauthenticated_local: desc.setup.sign_in_command().is_none(),
            allows_credential_forwarding: false,
            requires_tls_for_remote_credentials: true,
            forbids_tcp_only_probe: true,
        },
        model_effort: ModelEffortContract {
            supports_reasoning_effort: desc.models.reasoning_effort,
            forbids_implicit_substitution: true,
        },
        context: ContextContract {
            supports_compaction_reporting: desc.instructions.reports_compaction
                == super::CompactionReporting::Native,
            supports_response_style_presets: true,
            unknown_usage_distinct_from_zero: true,
        },
        events: EventContract {
            supports_turn_stream: true,
            forbids_completion_spoofing: true,
        },
        checklist: ChecklistContract {
            live_todo_stream,
            checklist_is_completion_truth: false,
        },
        delegation: DelegationContract {
            af_coding_delegation,
            live_subagent_stream,
            parent_ownership_enforced: true,
            child_cannot_escalate_parent: true,
        },
        cancel_recovery: CancelRecoveryContract {
            supports_turn_cancel: true,
            supports_isolated_resume: supports_isolated_bot_resume,
            disabled_provider_forbids_resume: true,
        },
        usage: UsageContract {
            usage_mode: Some(usage_mode),
            unknown_distinct_from_zero: true,
            deduplicates_replayed_events: true,
        },
        skill_delivery: SkillDeliveryContract {
            transport: provider.skill_transport(),
            host_body_and_event_verified: true,
        },
    }
}

pub fn all_registered_provider_contracts() -> Vec<ProviderContractSpec> {
    let mut out: Vec<ProviderContractSpec> = SupportedProvider::ALL
        .into_iter()
        .map(contract_for_official_provider)
        .collect();
    out.extend_from_slice(EXTERNAL_LOCAL_PROVIDER_CONTRACTS);
    out
}

pub fn lookup_provider_contract(raw_id: &str) -> Option<ProviderContractSpec> {
    let key = raw_id.trim();
    if key.is_empty() {
        return None;
    }
    if let Ok(official) = SupportedProvider::from_id(key) {
        return Some(contract_for_official_provider(official));
    }
    EXTERNAL_LOCAL_PROVIDER_CONTRACTS
        .iter()
        .copied()
        .find(|spec| {
            spec.id.eq_ignore_ascii_case(key)
                || spec
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(key))
        })
}

pub fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim().trim_matches(['[', ']']);
    if trimmed.eq_ignore_ascii_case("localhost") {
        return true;
    }
    trimmed
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

pub fn validate_http_endpoint_credential_policy(
    provider_id: &str,
    scheme: &str,
    host: &str,
    has_credentials: bool,
) -> Result<(), ProviderContractRejection> {
    if has_credentials && scheme.eq_ignore_ascii_case("http") && !is_loopback_host(host) {
        return Err(ProviderContractRejection::CredentialForwardingForbidden {
            provider: provider_id.to_string(),
            reason: "plaintext_remote_http_credentials_forbidden",
        });
    }
    Ok(())
}

pub fn evaluate_provider_contract_action(
    data_dir: Option<&Path>,
    disabled_providers: &[String],
    action: &ProviderContractAction<'_>,
) -> Result<ProviderContractSpec, ProviderContractRejection> {
    let Some(spec) = lookup_provider_contract(action.provider_id) else {
        return Err(ProviderContractRejection::UnknownProvider {
            provider: action.provider_id.trim().to_string(),
        });
    };

    if af_desk_db::is_provider_disabled(spec.id, disabled_providers) {
        return Err(ProviderContractRejection::ProviderDisabled {
            provider: spec.id.to_string(),
        });
    }

    if action.forwards_credentials && !spec.auth.allows_credential_forwarding {
        return Err(ProviderContractRejection::CredentialForwardingForbidden {
            provider: spec.id.to_string(),
            reason: "cross_provider_credential_forwarding_denied",
        });
    }

    if action.claims_coding_done_from_provider_signal && spec.events.forbids_completion_spoofing {
        return Err(ProviderContractRejection::CompletionSpoofingForbidden {
            provider: spec.id.to_string(),
            reason: "provider_signal_cannot_promote_to_af_run_done",
        });
    }

    if let (Some(req_owner), Some(parent_owner)) =
        (action.requested_owner_id, action.actual_parent_owner_id)
        && spec.delegation.parent_ownership_enforced
        && req_owner != parent_owner
    {
        return Err(ProviderContractRejection::PermissionEscalation {
            provider: spec.id.to_string(),
            reason: "cross_parent_child_control_denied",
        });
    }

    let supported = match action.feature {
        ContractFeature::ChatTurn => spec.supports_chat_turns,
        ContractFeature::ResumeTurn => {
            spec.supports_chat_turns && spec.cancel_recovery.supports_turn_cancel
        }
        ContractFeature::ReadOnlyPermission => match SupportedProvider::from_id(spec.id) {
            Ok(official) => read_only_supported(data_dir, official),
            Err(_) => false,
        },
        ContractFeature::ReasoningEffort => spec.model_effort.supports_reasoning_effort,
        ContractFeature::AfCodingDelegation => spec.delegation.af_coding_delegation,
        ContractFeature::LiveTodoStream => spec.checklist.live_todo_stream.is_supported(),
        ContractFeature::LiveSubagentStream => spec.delegation.live_subagent_stream.is_supported(),
        ContractFeature::IsolatedBotResume => spec.cancel_recovery.supports_isolated_resume,
        ContractFeature::SkillDelivery => {
            spec.supports_chat_turns && spec.skill_delivery.host_body_and_event_verified
        }
        ContractFeature::TextOnlyOneShot => SupportedProvider::from_id(spec.id)
            .is_ok_and(|official| official.descriptor().capabilities.text_only_one_shot),
        ContractFeature::DisplayText => SupportedProvider::from_id(spec.id).is_ok_and(|official| {
            official
                .descriptor()
                .capabilities
                .supports_display_text(true)
        }),
    };

    if !supported {
        return Err(ProviderContractRejection::UnsupportedFeature {
            provider: spec.id.to_string(),
            feature: action.feature.as_str(),
        });
    }

    Ok(spec)
}

pub fn provider_contract_policy_input(
    provider_id: &str,
    accounts: &[AccountProviderKind<'_>],
    cross_parent_control: bool,
) -> ProviderContractInput {
    let Some(spec) = lookup_provider_contract(provider_id) else {
        return ProviderContractInput {
            cross_parent_control,
            ..ProviderContractInput::default()
        };
    };
    let account_owner_differs = accounts.iter().any(|account| match account {
        AccountProviderKind::Absent => false,
        AccountProviderKind::Unreadable => true,
        AccountProviderKind::Known(kind) => {
            let kind = kind.trim();
            kind.is_empty()
                || lookup_provider_contract(kind).is_none_or(|owner| owner.id != spec.id)
        }
    });
    ProviderContractInput {
        forwards_credentials: spec.auth.allows_credential_forwarding || account_owner_differs,
        completion_spoofing: !spec.events.forbids_completion_spoofing,
        cross_parent_control,
        unsupported: !spec.supports_chat_turns || !contract_invariants_valid(&spec),
    }
}

pub fn normalize_usage_metric(value: Option<f64>) -> Value {
    match value.filter(|v| v.is_finite()) {
        Some(v) => json!({
            "value": v,
            "state": "known",
            "isZero": v == 0.0,
        }),
        None => json!({
            "value": Value::Null,
            "state": "unknown",
            "isZero": false,
        }),
    }
}

pub fn contract_invariants_valid(spec: &ProviderContractSpec) -> bool {
    !spec.auth.allows_credential_forwarding
        && spec.auth.requires_tls_for_remote_credentials
        && spec.auth.forbids_tcp_only_probe
        && spec.model_effort.forbids_implicit_substitution
        && spec.context.unknown_usage_distinct_from_zero
        && spec.events.forbids_completion_spoofing
        && !spec.checklist.checklist_is_completion_truth
        && spec.delegation.parent_ownership_enforced
        && spec.delegation.child_cannot_escalate_parent
        && spec.cancel_recovery.disabled_provider_forbids_resume
        && spec.usage.unknown_distinct_from_zero
        && spec.usage.deduplicates_replayed_events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_transport_contracts_align_with_provider_adapter_defaults() {
        for provider in SupportedProvider::ALL {
            let spec = contract_for_official_provider(provider);
            assert_eq!(spec.skill_delivery.transport, provider.skill_transport());
            assert!(spec.skill_delivery.host_body_and_event_verified);
        }
        for spec in EXTERNAL_LOCAL_PROVIDER_CONTRACTS {
            assert_eq!(spec.skill_delivery.transport, SkillTransport::Host);
            assert!(!spec.skill_delivery.host_body_and_event_verified);
        }
    }

    #[test]
    fn contract_policy_input_checks_every_candidate_account_and_fails_closed_on_unreadable() {
        let own = AccountProviderKind::Known("claude");
        let other = AccountProviderKind::Known("codex");
        assert_eq!(
            provider_contract_policy_input("claude", &[own, AccountProviderKind::Absent], false),
            ProviderContractInput::default()
        );
        assert!(
            provider_contract_policy_input("claude", &[own, other], false).forwards_credentials
        );
        assert!(
            provider_contract_policy_input("claude", &[AccountProviderKind::Absent, other], false)
                .forwards_credentials
        );
        assert!(
            provider_contract_policy_input("claude", &[AccountProviderKind::Unreadable], false)
                .forwards_credentials
        );
        assert!(provider_contract_policy_input("claude", &[own], true).cross_parent_control);
        assert!(
            provider_contract_policy_input("claude", &[AccountProviderKind::Known(" ")], false)
                .forwards_credentials
        );
        assert_eq!(
            provider_contract_policy_input("cursor", &[other], false),
            ProviderContractInput::default()
        );
        assert!(provider_contract_policy_input("cursor", &[], true).cross_parent_control);
    }
}
