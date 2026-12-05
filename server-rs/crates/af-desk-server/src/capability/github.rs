use super::{Capability, Row, Verb, not_built, route};

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::GithubSync,
        routes: &[
            route(Verb::Get, "/api/github/connection"),
            route(Verb::Post, "/api/projects/**/github/sync"),
            route(Verb::Get, "/api/prs/**"),
            route(Verb::Get, "/api/sessions/**/github"),
            route(Verb::Get, "/api/projects/**/github/issues/*"),
        ],
        state: not_built,
    },
    Row {
        capability: Capability::GithubPrMerge,
        routes: &[route(Verb::Post, "/api/prs/**/merge")],
        state: not_built,
    },
];
