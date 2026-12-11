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
        routes: &[
            route(Verb::Get, "/api/providers/*/update"),
            route(Verb::Post, "/api/providers/*/update"),
        ],
        state: available,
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
        capability: Capability::OncallRepro,
        routes: &[route(Verb::Any, "/api/oncall/**")],
        state: oncall_repro,
    },
    Row {
        capability: Capability::AfGcRun,
        routes: &[route(Verb::Post, "/api/af/gc")],
        state: missing_dependency,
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
        state: disabled,
    },
    Row {
        capability: Capability::AfParallelReview,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::AfEffortMax,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::SettingsUtilityModel,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::AfUnverifiedStartModels,
        routes: &[],
        state: disabled,
    },
];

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
}
