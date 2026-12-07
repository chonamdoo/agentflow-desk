use super::{Capability, Row, Verb, available, not_built, route};

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::SessionsSideChat,
        routes: &[route(Verb::Post, "/api/sessions/*/side-chat")],
        state: available,
    },
    Row {
        capability: Capability::SessionsReview,
        routes: &[route(Verb::Post, "/api/sessions/*/review")],
        state: not_built,
    },
    Row {
        capability: Capability::SessionsHandoff,
        routes: &[route(Verb::Post, "/api/sessions/*/handoff")],
        state: not_built,
    },
    Row {
        capability: Capability::SessionsPromote,
        routes: &[route(Verb::Post, "/api/sessions/*/promote")],
        state: not_built,
    },
    Row {
        capability: Capability::SessionsCheckpoints,
        routes: &[
            route(Verb::Get, "/api/sessions/*/checkpoints"),
            route(Verb::Post, "/api/sessions/*/restore"),
        ],
        state: not_built,
    },
];
