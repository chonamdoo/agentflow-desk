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

const APPROVED_RECALL_OPEN_PREREQUISITES: &[&str] = &["#817"];

fn approved_recall_enabled_for_settings(
    settings: Option<&serde_json::Value>,
    open_prerequisites: &[&str],
) -> bool {
    open_prerequisites.is_empty()
        && settings
            .and_then(|s| s.pointer("/sessions/approvedRecall"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
}

fn approved_recall_state_from(settings: Option<&serde_json::Value>) -> State {
    if approved_recall_enabled_for_settings(settings, APPROVED_RECALL_OPEN_PREREQUISITES) {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

pub(crate) fn approved_recall_state_for_data_dir(data_dir: Option<&std::path::Path>) -> State {
    let settings = data_dir.map(af_desk_db::read_settings_json);
    approved_recall_state_from(settings.as_ref())
}

pub(crate) fn approved_recall_state(probe: &ProbeCtx<'_>) -> State {
    match probe.settings_value() {
        Some(settings) => approved_recall_state_from(Some(settings)),
        None => approved_recall_state_for_data_dir(probe.data_dir_path()),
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
        state: approved_recall_state,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prerequisite_blockers_keep_approved_recall_closed_even_when_setting_is_on() {
        let on = serde_json::json!({ "sessions": { "approvedRecall": true } });
        let off = serde_json::json!({ "sessions": { "approvedRecall": false } });
        assert!(APPROVED_RECALL_OPEN_PREREQUISITES.contains(&"#817"));
        assert!(!approved_recall_enabled_for_settings(
            Some(&on),
            APPROVED_RECALL_OPEN_PREREQUISITES
        ));
        assert_eq!(
            approved_recall_state_from(Some(&on)),
            State::Unavailable(Reason::Disabled)
        );
        assert!(approved_recall_enabled_for_settings(Some(&on), &[]));
        assert!(!approved_recall_enabled_for_settings(Some(&off), &[]));
        assert!(!approved_recall_enabled_for_settings(None, &[]));
    }
}
