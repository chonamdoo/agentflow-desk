use super::{Capability, Row, Verb, not_built, route};

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::MobileBiometric,
        routes: &[
            route(Verb::Post, "/api/bots/estop/release-challenge"),
            route(Verb::Post, "/api/bots/tickets/biometric-challenge"),
        ],
        state: not_built,
    },
    Row {
        capability: Capability::MobilePush,
        routes: &[route(Verb::Any, "/api/mobile/push-token")],
        state: not_built,
    },
];
