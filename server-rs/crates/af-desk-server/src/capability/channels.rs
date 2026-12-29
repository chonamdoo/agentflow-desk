use super::{
    Capability, ProbeCtx, Row, State, Verb, available, disabled, live_browser_available, route,
};

fn personal_web_read_state(ctx: &ProbeCtx<'_>) -> State {
    let has_site = ctx
        .db()
        .and_then(|db| db.has_verified_public_web_read_site().ok())
        .unwrap_or(false);
    if !has_site {
        return disabled(ctx);
    }
    live_browser_available(ctx)
}

fn personal_web_handoff_state(ctx: &ProbeCtx<'_>) -> State {
    let web_read = personal_web_read_state(ctx);
    if web_read != State::Available {
        return web_read;
    }
    let has_handoff = ctx
        .db()
        .and_then(|db| db.has_verified_web_handoff_site().ok())
        .unwrap_or(false);
    if !has_handoff {
        return disabled(ctx);
    }
    State::Available
}

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::ChannelsDelivery,
        routes: &[
            route(Verb::Any, "/api/webhooks*/**"),
            route(Verb::Any, "/api/channels/inbound"),
            route(Verb::Any, "/api/channels/inbound/**"),
            route(Verb::Get, "/api/channels/ingress"),
            route(Verb::Get, "/api/channels/status"),
            route(Verb::Any, "/api/channels/connectors/*/send"),
            route(Verb::Any, "/api/channels/connectors/*/test"),
            route(Verb::Any, "/api/channels/connectors/*/webhook"),
        ],
        state: available,
    },
    Row {
        capability: Capability::PersonalConnectorRead,
        routes: &[route(Verb::Post, "/api/personal-connections/read")],
        state: |ctx| {
            if ctx.personal_connector_read.is_some_and(|(db, server)| {
                db.personal_connector_available(server).unwrap_or(false)
            }) {
                available(ctx)
            } else {
                disabled(ctx)
            }
        },
    },
    Row {
        capability: Capability::PersonalWebRead,
        routes: &[route(Verb::Post, "/api/personal-connections/web")],
        state: personal_web_read_state,
    },
    Row {
        capability: Capability::PersonalWebHandoff,
        routes: &[
            route(Verb::Post, "/api/personal-connections/handoff/start"),
            route(Verb::Post, "/api/personal-connections/handoff/claim"),
            route(Verb::Post, "/api/personal-connections/handoff/input"),
            route(Verb::Post, "/api/personal-connections/handoff/complete"),
            route(Verb::Post, "/api/personal-connections/handoff/cancel"),
            route(Verb::Post, "/api/personal-connections/handoff/read"),
            route(Verb::Post, "/api/personal-connections/handoff/end-task"),
            route(Verb::Post, "/api/personal-connections/handoff/logout"),
        ],
        state: personal_web_handoff_state,
    },
    Row {
        capability: Capability::PersonalDeviceQuery,
        routes: &[
            route(Verb::Post, "/api/personal-connections/device/query"),
            route(Verb::Get, "/api/personal-connections/device/pending"),
            route(Verb::Post, "/api/personal-connections/device/respond"),
            route(Verb::Post, "/api/personal-connections/device/insert"),
            route(Verb::Post, "/api/personal-connections/device/discovery"),
        ],
        state: |ctx| ctx.personal_device_query_state(),
    },
    Row {
        capability: Capability::PersonalAssistAction,
        routes: &[
            route(Verb::Get, "/api/personal-connections/actions"),
            route(Verb::Post, "/api/personal-connections/actions/propose"),
            route(Verb::GetPut, "/api/personal-connections/actions/*"),
            route(Verb::Get, "/api/personal-connections/actions/*/audit"),
            route(
                Verb::Post,
                "/api/personal-connections/actions/*/request-approval",
            ),
            route(Verb::Post, "/api/personal-connections/actions/*/approve"),
            route(Verb::Post, "/api/personal-connections/actions/*/reject"),
            route(Verb::Post, "/api/personal-connections/actions/*/execute"),
            route(Verb::Post, "/api/personal-connections/actions/*/reconcile"),
        ],
        state: |ctx| {
            if ctx
                .personal_connector_read
                .is_some_and(|(db, server)| db.personal_action_available(server).unwrap_or(false))
            {
                available(ctx)
            } else {
                disabled(ctx)
            }
        },
    },
    Row {
        capability: Capability::ConnectorsRuntime,
        routes: &[
            route(Verb::Post, "/api/connectors/*/test"),
            route(Verb::Post, "/api/connectors/*/oauth/**"),
            route(Verb::Post, "/api/connectors/*/sync"),
            route(Verb::Post, "/api/connectors/*/send-request"),
            route(Verb::Post, "/api/connectors/*/send-execute"),
        ],
        state: available,
    },
    Row {
        capability: Capability::ChannelsWebhookBotWake,
        routes: &[],
        state: available,
    },
];
