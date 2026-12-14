use super::{Capability, Row, Verb, available, disabled, route};

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::SessionsSideChat,
        routes: &[route(Verb::Post, "/api/sessions/*/side-chat")],
        state: available,
    },
    Row {
        capability: Capability::SessionsReview,
        routes: &[route(Verb::Post, "/api/sessions/*/review")],
        state: available,
    },
    Row {
        capability: Capability::SessionsHandoff,
        routes: &[route(Verb::Post, "/api/sessions/*/handoff")],
        state: available,
    },
    Row {
        capability: Capability::SessionsPromote,
        routes: &[route(Verb::Post, "/api/sessions/*/promote")],
        state: available,
    },
    Row {
        capability: Capability::SessionsCheckpoints,
        routes: &[
            route(Verb::Get, "/api/sessions/*/checkpoints"),
            route(Verb::Post, "/api/sessions/*/restore"),
        ],
        state: available,
    },
    Row {
        capability: Capability::SessionsPrFeedback,
        routes: &[],
        state: disabled,
    },
    Row {
        capability: Capability::SessionsStarterIssues,
        routes: &[
            route(Verb::Get, "/api/projects/*/starter-issues"),
            route(Verb::Get, "/api/projects/*/starter-issues/*"),
        ],
        state: available,
    },
    Row {
        capability: Capability::ProjectsMaterials,
        routes: &[
            route(Verb::Get, "/api/projects/*/materials"),
            route(Verb::Get, "/api/projects/*/materials/**"),
        ],
        state: available,
    },
    Row {
        capability: Capability::SessionsMaterialRefGuard,
        routes: &[],
        state: available,
    },
];
