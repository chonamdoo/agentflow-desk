use super::{Capability, ProbeCtx, Reason, Row, State, Verb, available, disabled, route};

pub(crate) fn conversation_quote_enabled_for_settings(
    settings: Option<&serde_json::Value>,
) -> bool {
    settings
        .and_then(|s| s.pointer("/sessions/conversationQuote"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

pub(crate) fn conversation_quote_state_for_data_dir(data_dir: Option<&std::path::Path>) -> State {
    let settings = data_dir.map(af_desk_db::read_settings_json);
    if conversation_quote_enabled_for_settings(settings.as_ref()) {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

pub(crate) fn conversation_quote_state(probe: &ProbeCtx<'_>) -> State {
    match probe.settings_value() {
        Some(settings) => {
            if conversation_quote_enabled_for_settings(Some(settings)) {
                State::Available
            } else {
                State::Unavailable(Reason::Disabled)
            }
        }
        None => conversation_quote_state_for_data_dir(probe.data_dir_path()),
    }
}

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
        capability: Capability::SessionsConversationQuote,
        routes: &[
            route(Verb::Get, "/api/sessions/*/items/*/source"),
            route(Verb::Get, "/api/recall/audit"),
        ],
        state: conversation_quote_state,
    },
    Row {
        capability: Capability::SessionsApprovedRecall,
        routes: &[
            route(Verb::Any, "/api/recall/memories"),
            route(Verb::Any, "/api/recall/memories/**"),
        ],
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
