use super::{Capability, Row, Verb, computer_control, not_built, route};

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::BotsBrowser,
        routes: &[route(Verb::Any, "/api/bots/*/browser/**")],
        state: not_built,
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
        state: not_built,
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
        state: not_built,
    },
    Row {
        capability: Capability::BotsActionTickets,
        routes: &[
            route(Verb::Post, "/api/bots/tickets/issue"),
            route(Verb::Post, "/api/bots/tickets/dispatch"),
            route(Verb::Any, "/api/channels/tickets"),
            route(Verb::Any, "/api/channels/tickets/**"),
        ],
        state: not_built,
    },
    Row {
        capability: Capability::BotsBackupRestore,
        routes: &[route(Verb::Post, "/api/bots/backups/restore")],
        state: not_built,
    },
    Row {
        capability: Capability::BotsLibraryIndex,
        routes: &[route(Verb::Get, "/api/bots/library")],
        state: not_built,
    },
    Row {
        capability: Capability::BotsOnboarding,
        routes: &[
            route(Verb::Post, "/api/bots/*/onboarding/first-chat/accept"),
            route(Verb::Post, "/api/bots/*/mcp-connectors"),
        ],
        state: not_built,
    },
    Row {
        capability: Capability::BotsWorkspaceScan,
        routes: &[route(Verb::Post, "/api/bots/workspace/scan")],
        state: not_built,
    },
    Row {
        capability: Capability::BotsMediaSlots,
        routes: &[route(Verb::Any, "/api/bots/media-slots")],
        state: not_built,
    },
];
