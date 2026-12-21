use crate::providers::agy_sandbox_profile::{AgyPmSandboxSupport, AgyPmSandboxUnsupportedReason};

use super::{
    Capability, ProbeCtx, Reason, Row, State, Verb, automations_power_gate, available, disabled,
    missing_dependency, oncall_repro, qa_headless_browser, qa_ios_simulator_input,
    qa_mobile_tooling, route,
};

pub fn agy_pm_sandbox_capability_state_for(support: AgyPmSandboxSupport) -> State {
    match support {
        AgyPmSandboxSupport::Supported => State::Available,
        AgyPmSandboxSupport::Unsupported(
            AgyPmSandboxUnsupportedReason::OptInDisabled
            | AgyPmSandboxUnsupportedReason::ClassBDisabled,
        ) => State::Unavailable(Reason::Disabled),
        AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::UnsupportedPlatform) => {
            State::Unavailable(Reason::UnsupportedPlatform)
        }
        AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::SandboxExecMissing) => {
            State::Unavailable(Reason::MissingDependency)
        }
    }
}

#[cfg(test)]
pub fn agy_pm_sandbox_capability_state() -> State {
    agy_pm_sandbox_capability_state_for(
        crate::providers::agy_sandbox_profile::agy_pm_sandbox_effective_support(),
    )
}

fn providers_agy_read_only(probe: &ProbeCtx<'_>) -> State {
    use crate::providers::agy_sandbox_profile::{
        agy_pm_sandbox_support_for_desk, agy_pm_sandbox_support_for_settings,
    };
    agy_pm_sandbox_capability_state_for(match probe.settings {
        Some(settings) => agy_pm_sandbox_support_for_settings(Some(settings)),
        None => agy_pm_sandbox_support_for_desk(probe.data_dir),
    })
}

pub(crate) const LSP_ENABLED_ENV: &str = "AFDESK_LSP_ENABLED";
pub const UNSHIP_TRIGGER: &str = "Remove lsp.manager and lsp.bridge capability gates when server-rs/crates/af-desk-server/src/lsp_manager/ is unshipped under ADR-0002 §2.3.";

fn parse_env_off_flag(raw: Option<&str>) -> bool {
    raw.map(str::trim) == Some("1")
}

fn is_lsp_env_disabled() -> bool {
    parse_env_off_flag(std::env::var("AFDESK_B_OFF").ok().as_deref())
        || parse_env_off_flag(std::env::var("AFDESK_LSP_OFF").ok().as_deref())
}

pub(crate) fn lsp_capability_state_for(
    opt_in: bool,
    disabled: bool,
    policy_disabled: bool,
) -> State {
    if !opt_in || disabled || policy_disabled {
        return State::Unavailable(Reason::Disabled);
    }
    State::Available
}

pub(crate) fn lsp_opt_in_enabled(
    data_dir: Option<&std::path::Path>,
    settings: Option<&serde_json::Value>,
) -> bool {
    if std::env::var(LSP_ENABLED_ENV)
        .ok()
        .as_deref()
        .map(str::trim)
        == Some("1")
    {
        return true;
    }
    if let Some(s) = settings {
        return s
            .pointer("/lsp/enabled")
            .and_then(serde_json::Value::as_bool)
            == Some(true);
    }
    data_dir.map(af_desk_db::read_settings_json).and_then(|s| {
        s.pointer("/lsp/enabled")
            .and_then(serde_json::Value::as_bool)
    }) == Some(true)
}

pub(crate) fn lsp_bridge_state_for_turn(
    data_dir: Option<&std::path::Path>,
    settings: Option<&serde_json::Value>,
    runtime_disabled: bool,
) -> State {
    let opt_in = lsp_opt_in_enabled(data_dir, settings);
    lsp_capability_state_for(opt_in, runtime_disabled, false)
}

fn lsp_manager_state(probe: &ProbeCtx<'_>) -> State {
    let opt_in = lsp_opt_in_enabled(probe.data_dir, probe.settings);
    let runtime_disabled = probe
        .lsp_runtime_disabled
        .unwrap_or_else(is_lsp_env_disabled);
    lsp_capability_state_for(opt_in, runtime_disabled, false)
}

fn lsp_bridge_state(probe: &ProbeCtx<'_>) -> State {
    lsp_manager_state(probe)
}

pub(crate) const AF_INCIDENT_PUBLISH_STATE: State = State::Unavailable(Reason::Disabled);

fn af_incident_publish_state(_probe: &ProbeCtx<'_>) -> State {
    AF_INCIDENT_PUBLISH_STATE
}

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::FactorySetType,
        routes: &[route(Verb::Post, "/api/projects/*/factory/set-type")],
        state: available,
    },
    Row {
        capability: Capability::FactoryFollowUps,
        routes: &[
            route(Verb::Post, "/api/projects/*/factory/items/*/follow-ups/**"),
            route(
                Verb::Post,
                "/api/projects/*/factory/items/*/spot-check/file-issue",
            ),
        ],
        state: available,
    },
    Row {
        capability: Capability::ImagesRemoteFetch,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::ImagesConnectionTest,
        routes: &[route(Verb::Post, "/api/images/test")],
        state: available,
    },
    Row {
        capability: Capability::AppSelfUpdate,
        routes: &[
            route(Verb::Post, "/api/updates/install"),
            route(Verb::Post, "/api/updates/restart"),
            route(Verb::Post, "/api/updates/rollback"),
        ],
        state: disabled,
    },
    Row {
        capability: Capability::QaSummaryModel,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::AutomationsImport,
        routes: &[
            route(Verb::Post, "/api/automations/import"),
            route(Verb::Post, "/api/automations/import/preview"),
            route(Verb::Post, "/api/automations/import/link"),
            route(Verb::Post, "/api/automations/reload"),
        ],
        state: available,
    },
    Row {
        capability: Capability::AutomationsStarter,
        routes: &[route(Verb::Post, "/api/projects/*/automations/starter")],
        state: available,
    },
    Row {
        capability: Capability::AutomationsTemplates,
        routes: &[route(Verb::Get, "/api/automations/templates")],
        state: available,
    },
    Row {
        capability: Capability::AutomationsUpcoming,
        routes: &[route(Verb::Get, "/api/automations/upcoming")],
        state: available,
    },
    Row {
        capability: Capability::AutomationsPowerGate,
        routes: &[route(Verb::Get, "/api/automations/power-gate")],
        state: automations_power_gate,
    },
    Row {
        capability: Capability::AgentConfigDiff,
        routes: &[route(Verb::Get, "/api/agent-config/diff")],
        state: available,
    },
    Row {
        capability: Capability::AgentConfigHooksSkillsWrite,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::McpMarketplacePreview,
        routes: &[
            route(Verb::Post, "/api/mcp-marketplace/preview"),
            route(Verb::Post, "/api/mcp-marketplace/preview-test"),
        ],
        state: available,
    },
    Row {
        capability: Capability::McpMarketplaceInstallTest,
        routes: &[route(Verb::Post, "/api/mcp-marketplace/installs/**/test")],
        state: available,
    },
    Row {
        capability: Capability::SetupClaudeSdk,
        routes: &[
            route(Verb::Get, "/api/setup/claude-sdk"),
            route(Verb::Post, "/api/setup/claude-sdk/install"),
        ],
        state: available,
    },
    Row {
        capability: Capability::ProvidersHistory,
        routes: &[
            route(Verb::Get, "/api/providers/*/history"),
            route(Verb::Post, "/api/providers/*/history/hide"),
        ],
        state: available,
    },
    Row {
        capability: Capability::ProvidersCliUpdate,
        routes: &[route(Verb::GetPost, "/api/providers/*/update")],
        state: available,
    },
    Row {
        capability: Capability::ProvidersCliAutoUpdate,
        routes: &[],
        state: providers_cli_auto_update_state,
    },
    Row {
        capability: Capability::QaHeadlessBrowser,
        routes: &[],
        state: qa_headless_browser,
    },
    Row {
        capability: Capability::QaMobileTooling,
        routes: &[],
        state: qa_mobile_tooling,
    },
    Row {
        capability: Capability::QaIosSimulatorInput,
        routes: &[],
        state: qa_ios_simulator_input,
    },
    Row {
        capability: Capability::QaIosSimulatorAdvanced,
        routes: &[],
        state: |_| State::Unavailable(Reason::UnsupportedPlatform),
    },
    Row {
        capability: Capability::OncallRepro,
        routes: &[route(Verb::Any, "/api/oncall/**")],
        state: oncall_repro,
    },
    Row {
        capability: Capability::OncallReproMobileLease,
        routes: &[],
        state: oncall_repro,
    },
    Row {
        capability: Capability::AfGcRun,
        routes: &[route(Verb::Post, "/api/af/gc")],
        state: missing_dependency,
    },
    Row {
        capability: Capability::AfIncidentPublish,
        routes: &[],
        state: af_incident_publish_state,
    },
    Row {
        capability: Capability::ProvidersAgyReadOnly,
        routes: &[],
        state: providers_agy_read_only,
    },
    Row {
        capability: Capability::AutomationsExtendedGuards,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::AfStageModels,
        routes: &[],
        state: af_stage_models_state,
    },
    Row {
        capability: Capability::AfParallelReview,
        routes: &[],
        state: af_parallel_review_state,
    },
    Row {
        capability: Capability::AfEffortMax,
        routes: &[],
        state: af_effort_max_state,
    },
    Row {
        capability: Capability::SettingsUtilityModel,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::AfUnverifiedStartModels,
        routes: &[],
        state: af_unverified_start_models_state,
    },
    Row {
        capability: Capability::LspManager,
        routes: &[
            route(Verb::Post, "/api/lsp/query"),
            route(Verb::Post, "/api/lsp/document/verify"),
            route(Verb::Post, "/api/lsp/swarm-advisory"),
            route(Verb::Post, "/api/lsp/rediscover"),
            route(Verb::Post, "/api/lsp/install/preview"),
            route(Verb::Post, "/api/lsp/install/action"),
            route(Verb::Post, "/api/lsp/install/approve"),
            route(Verb::Post, "/api/lsp/install/cancel"),
        ],
        state: lsp_manager_state,
    },
    Row {
        capability: Capability::LspBridge,
        routes: &[],
        state: lsp_bridge_state,
    },
    Row {
        capability: Capability::ProvidersAnthropicMessages,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::ProvidersOpenaiResponses,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::ProvidersGoogleGenerateContent,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::PersonalAssistReplyStyle,
        routes: &[route(Verb::Any, "/api/personal-assist/**")],
        state: personal_reply_style_state,
    },
    Row {
        capability: Capability::ProvidersMultiAccountLogin,
        routes: &[],
        state: providers_multi_account_login_state,
    },
    Row {
        capability: Capability::SkillsSync,
        routes: &[],
        #[cfg(feature = "skills-sync")]
        state: available,
        #[cfg(not(feature = "skills-sync"))]
        state: disabled,
    },
];

fn personal_reply_style_state(probe: &ProbeCtx<'_>) -> State {
    probe.personal_reply_style_state()
}

pub(crate) fn is_multi_account_login_available() -> bool {
    std::env::var("AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE")
        .ok()
        .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE"))
}

fn providers_multi_account_login_state(_probe: &ProbeCtx<'_>) -> State {
    if is_multi_account_login_available() {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

fn providers_cli_auto_update_state(probe: &ProbeCtx<'_>) -> State {
    probe.cli_auto_update_state()
}

fn af_stage_models_state(probe: &ProbeCtx<'_>) -> State {
    probe
        .af_cli_capabilities()
        .map_or(State::Unavailable(Reason::Disabled), |caps| {
            caps.stage_models.to_capability_state()
        })
}

fn af_parallel_review_state(probe: &ProbeCtx<'_>) -> State {
    probe
        .af_cli_capabilities()
        .map_or(State::Unavailable(Reason::Disabled), |caps| {
            caps.parallel_review.to_capability_state()
        })
}

fn af_effort_max_state(probe: &ProbeCtx<'_>) -> State {
    probe
        .af_cli_capabilities()
        .map_or(State::Unavailable(Reason::Disabled), |caps| {
            caps.effort_max.to_capability_state()
        })
}

fn af_unverified_start_models_state(probe: &ProbeCtx<'_>) -> State {
    probe
        .af_cli_capabilities()
        .map_or(State::Unavailable(Reason::Disabled), |caps| {
            caps.managed_cost_observation.to_capability_state()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_pm_sandbox_capability_state_maps_all_support_variants() {
        assert_eq!(
            agy_pm_sandbox_capability_state_for(AgyPmSandboxSupport::Supported),
            State::Available
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(AgyPmSandboxSupport::Unsupported(
                AgyPmSandboxUnsupportedReason::OptInDisabled
            )),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(AgyPmSandboxSupport::Unsupported(
                AgyPmSandboxUnsupportedReason::ClassBDisabled
            )),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(AgyPmSandboxSupport::Unsupported(
                AgyPmSandboxUnsupportedReason::UnsupportedPlatform
            )),
            State::Unavailable(Reason::UnsupportedPlatform)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(AgyPmSandboxSupport::Unsupported(
                AgyPmSandboxUnsupportedReason::SandboxExecMissing
            )),
            State::Unavailable(Reason::MissingDependency)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state(),
            agy_pm_sandbox_capability_state_for(
                crate::providers::agy_sandbox_profile::agy_pm_sandbox_effective_support()
            )
        );
    }

    #[test]
    fn providers_agy_read_only_stays_fail_closed_without_opt_in_and_under_class_b_off() {
        use crate::providers::agy_sandbox_profile::agy_pm_sandbox_effective_support_with;

        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                None,
                AgyPmSandboxSupport::Supported
            )),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                Some("0"),
                AgyPmSandboxSupport::Supported
            )),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                Some("1"),
                AgyPmSandboxSupport::Supported
            )),
            State::Available
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                Some("1"),
                AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::ClassBDisabled)
            )),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                Some("1"),
                AgyPmSandboxSupport::Unsupported(
                    AgyPmSandboxUnsupportedReason::UnsupportedPlatform
                )
            )),
            State::Unavailable(Reason::UnsupportedPlatform)
        );
        assert_eq!(
            agy_pm_sandbox_capability_state_for(agy_pm_sandbox_effective_support_with(
                Some("1"),
                AgyPmSandboxSupport::Unsupported(AgyPmSandboxUnsupportedReason::SandboxExecMissing)
            )),
            State::Unavailable(Reason::MissingDependency)
        );
    }

    #[test]
    fn lsp_capabilities_default_disabled_and_respect_class_b_off_and_opt_in() {
        assert!(!UNSHIP_TRIGGER.is_empty());
        assert_eq!(
            lsp_capability_state_for(false, false, false),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            lsp_capability_state_for(true, true, false),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            lsp_capability_state_for(true, false, true),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            lsp_capability_state_for(true, false, false),
            State::Available
        );
    }
}
