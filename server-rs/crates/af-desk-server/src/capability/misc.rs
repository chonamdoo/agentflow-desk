use super::{
    Capability, Row, Verb, automations_power_gate, available, disabled, missing_dependency,
    not_built, oncall_repro, qa_headless_browser, qa_ios_simulator_input, qa_mobile_tooling, route,
};

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::FactorySetType,
        routes: &[route(Verb::Post, "/api/projects/*/factory/set-type")],
        state: not_built,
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
        state: not_built,
    },
    Row {
        capability: Capability::ImagesRemoteFetch,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::ImagesConnectionTest,
        routes: &[route(Verb::Post, "/api/images/test")],
        state: not_built,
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
        state: not_built,
    },
    Row {
        capability: Capability::AutomationsStarter,
        routes: &[route(Verb::Post, "/api/projects/**/automations/starter")],
        state: not_built,
    },
    Row {
        capability: Capability::AutomationsTemplates,
        routes: &[route(Verb::Get, "/api/automations/templates")],
        state: not_built,
    },
    Row {
        capability: Capability::AutomationsUpcoming,
        routes: &[route(Verb::Get, "/api/automations/upcoming")],
        state: not_built,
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
        state: not_built,
    },
    Row {
        capability: Capability::ProvidersHistory,
        routes: &[
            route(Verb::Get, "/api/providers/*/history"),
            route(Verb::Post, "/api/providers/*/history/hide"),
        ],
        state: not_built,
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
        state: disabled,
    },
];
