use super::{
    Capability, Row, Verb, available, computer_control, disabled, live_browser_available, route,
};

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::BotsBrowser,
        routes: &[route(Verb::Any, "/api/bots/*/browser/**")],
        state: live_browser_available,
    },
    Row {
        capability: Capability::BotsComputerControl,
        routes: &[
            route(Verb::Post, "/api/bots/*/computer/action"),
            route(Verb::Post, "/api/computer/permissions/open"),
            route(Verb::Post, "/api/computer/permissions/reset"),
        ],
        state: computer_control,
    },
    Row {
        capability: Capability::BotsWorkflowDefinitions,
        routes: &[
            route(Verb::Any, "/api/bots/*/workflows/*"),
            route(Verb::Any, "/api/bots/*/workflows/*/**"),
        ],
        state: available,
    },
    Row {
        capability: Capability::BotsTemplates,
        routes: &[
            route(Verb::Get, "/api/bots/templates"),
            route(Verb::Get, "/api/bots/role-packs"),
            route(Verb::Any, "/api/bots/packs"),
            route(Verb::Any, "/api/bots/packs/**"),
            route(Verb::Post, "/api/bots/templates/*/preview"),
            route(Verb::Post, "/api/bots/import/*/preview"),
            route(Verb::Post, "/api/bots/draft"),
        ],
        state: available,
    },
    Row {
        capability: Capability::BotsActionTickets,
        routes: &[
            route(Verb::Post, "/api/bots/tickets/issue"),
            route(Verb::Post, "/api/bots/tickets/dispatch"),
            route(Verb::Any, "/api/channels/tickets"),
            route(Verb::Any, "/api/channels/tickets/**"),
        ],
        state: available,
    },
    Row {
        capability: Capability::BotsBackupRestore,
        routes: &[route(Verb::Post, "/api/bots/backups/restore")],
        state: available,
    },
    Row {
        capability: Capability::BotsLibraryIndex,
        routes: &[route(Verb::Get, "/api/bots/library")],
        state: available,
    },
    Row {
        capability: Capability::BotsOnboarding,
        routes: &[
            route(Verb::Post, "/api/bots/*/onboarding/first-chat/accept"),
            route(Verb::Post, "/api/bots/*/mcp-connectors"),
        ],
        state: available,
    },
    Row {
        capability: Capability::BotsWorkflowHandoffSteps,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::BotsWorkflowTriggersSkills,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::BotsRoutineRunOnceOnWake,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::BotsResultChecklists,
        routes: &[route(Verb::GetPatch, "/api/bots/*/result-checklists/**")],
        state: available,
    },
];
