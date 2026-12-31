use super::{Capability, Row, Verb, available, route};

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::MobileBiometric,
        routes: &[
            route(Verb::Post, "/api/bots/estop/release-challenge"),
            route(Verb::Post, "/api/bots/tickets/biometric-challenge"),
        ],
        state: available,
    },
    Row {
        capability: Capability::MobilePush,
        routes: &[route(Verb::Any, "/api/mobile/push-token")],
        state: available,
    },
    Row {
        capability: Capability::NotificationsTurnCompletedCategory,
        routes: &[],
        state: available,
    },
];
