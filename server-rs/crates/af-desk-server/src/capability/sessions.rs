use super::{Capability, ProbeCtx, Reason, Row, State, Verb, available, disabled, route};

pub(crate) fn conversation_quote_enabled_for_settings(
    settings: Option<&serde_json::Value>,
) -> bool {
    settings
        .and_then(|s| s.pointer("/sessions/conversationQuote"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

pub fn conversation_quote_state_for_data_dir(data_dir: Option<&std::path::Path>) -> State {
    let settings = data_dir.map(af_desk_db::read_settings_json);
    if conversation_quote_enabled_for_settings(settings.as_ref()) {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

pub fn conversation_quote_state(probe: &ProbeCtx<'_>) -> State {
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

pub const APPROVED_RECALL_PREREQUISITES_VERIFIED: bool = true;

fn approved_recall_state_from(settings: Option<&serde_json::Value>) -> State {
    approved_recall_state_with(settings, APPROVED_RECALL_PREREQUISITES_VERIFIED)
}

fn approved_recall_state_with(
    settings: Option<&serde_json::Value>,
    prerequisites_verified: bool,
) -> State {
    if prerequisites_verified
        && settings
            .and_then(|s| s.pointer("/sessions/approvedRecall"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

pub fn approved_recall_state_for_data_dir(data_dir: Option<&std::path::Path>) -> State {
    let settings = data_dir.map(af_desk_db::read_settings_json);
    approved_recall_state_from(settings.as_ref())
}

pub(crate) fn approved_recall_state(probe: &ProbeCtx<'_>) -> State {
    match probe.settings_value() {
        Some(settings) => approved_recall_state_from(Some(settings)),
        None => approved_recall_state_for_data_dir(probe.data_dir_path()),
    }
}

pub(crate) fn pr_feedback_state(_probe: &ProbeCtx<'_>) -> State {
    if crate::mcp_schema_compat::is_class_b_off() {
        State::Unavailable(Reason::Disabled)
    } else {
        State::Available
    }
}

pub(crate) fn completion_checks_state(probe: &ProbeCtx<'_>) -> State {
    if crate::mcp_schema_compat::is_class_b_off() {
        return State::Unavailable(Reason::Disabled);
    }
    probe
        .completion_checks_override()
        .unwrap_or(State::Unavailable(Reason::Disabled))
}

pub(crate) fn human_checks_state(probe: &ProbeCtx<'_>) -> State {
    if crate::mcp_schema_compat::is_class_b_off() {
        return State::Unavailable(Reason::Disabled);
    }
    probe
        .human_checks_override()
        .unwrap_or(State::Unavailable(Reason::Disabled))
}

pub fn inline_reports_state(probe: &ProbeCtx<'_>) -> State {
    inline_reports_state_with_class_b_off(probe, crate::mcp_schema_compat::is_class_b_off())
}

pub(crate) fn inline_reports_state_with_class_b_off(
    probe: &ProbeCtx<'_>,
    class_b_off: bool,
) -> State {
    if class_b_off {
        return State::Unavailable(Reason::Disabled);
    }
    probe
        .inline_reports_override()
        .unwrap_or(State::Unavailable(Reason::Disabled))
}

fn session_delete_state(_: &ProbeCtx<'_>) -> State {
    if std::env::var("AFDESK_SESSION_DELETE_OFF").is_ok_and(|raw| raw.trim() == "1") {
        State::Unavailable(Reason::Disabled)
    } else {
        State::Available
    }
}

pub fn pm_work_tasks_enabled(settings: Option<&serde_json::Value>) -> bool {
    let Some(root) = settings.and_then(serde_json::Value::as_object) else {
        return false;
    };
    let Some(sessions) = root.get("sessions") else {
        return true;
    };
    let Some(sessions_obj) = sessions.as_object() else {
        return false;
    };
    match sessions_obj.get("pmWorkTasks") {
        None => true,
        Some(serde_json::Value::Bool(enabled)) => *enabled,
        Some(_) => false,
    }
}

pub fn pm_work_tasks_enabled_for_data_dir(data_dir: Option<&std::path::Path>) -> bool {
    let Some(dir) = data_dir else {
        return false;
    };
    let Ok(settings) = af_desk_db::settings::try_read_persisted_settings_json(dir) else {
        return false;
    };
    pm_work_tasks_enabled(Some(&settings))
}

fn pm_work_tasks_state(probe: &ProbeCtx<'_>) -> State {
    let enabled = match probe.data_dir_path() {
        Some(dir) => pm_work_tasks_enabled_for_data_dir(Some(dir)),
        None => pm_work_tasks_enabled(probe.settings_value()),
    };
    if enabled {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

fn stored_records_state(probe: &ProbeCtx<'_>) -> State {
    if probe.db().is_some() && probe.data_dir_path().is_some() {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::SessionsLimitResumePolicy,
        routes: &[],
        state: stored_records_state,
    },
    Row {
        capability: Capability::SessionsLimitResetNotify,
        routes: &[
            route(Verb::Post, "/api/sessions/*/limit-resume/cancel"),
            route(Verb::Post, "/api/sessions/*/limit-resume/change"),
        ],
        state: stored_records_state,
    },
    Row {
        capability: Capability::SessionsSchedules,
        routes: &[
            route(Verb::Any, "/api/sessions/*/schedules"),
            route(Verb::Any, "/api/sessions/*/schedules/**"),
            route(Verb::Any, "/api/sessions/*/schedule-drafts"),
            route(Verb::Any, "/api/sessions/*/schedule-drafts/**"),
            route(Verb::Get, "/api/session-schedules"),
        ],
        state: stored_records_state,
    },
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
        routes: &[
            route(Verb::Post, "/api/sessions/*/handoff"),
            route(Verb::Post, "/api/sessions/*/context-handoff"),
        ],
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
        capability: Capability::SessionsDelete,
        routes: &[route(Verb::Delete, "/api/sessions/*")],
        state: session_delete_state,
    },
    Row {
        capability: Capability::SessionsPrFeedback,
        routes: &[],
        state: pr_feedback_state,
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
        capability: Capability::ProjectsModes,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::SessionsMaterialRefGuard,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::SessionsPmWorkTasks,
        routes: &[
            route(Verb::Get, "/api/sessions/*/work-tasks"),
            route(Verb::Any, "/api/sessions/*/work-tasks/**"),
        ],
        state: pm_work_tasks_state,
    },
    Row {
        capability: Capability::SessionsAgents,
        routes: &[route(Verb::Get, "/api/sessions/*/agents")],
        state: stored_records_state,
    },
    Row {
        capability: Capability::SessionsCompletionChecks,
        routes: &[route(Verb::GetPut, "/api/projects/*/completion-checks")],
        state: completion_checks_state,
    },
    Row {
        capability: Capability::SessionsHumanChecks,
        routes: &[route(Verb::Post, "/api/sessions/*/human-checks")],
        state: human_checks_state,
    },
    Row {
        capability: Capability::SessionsInlineReports,
        routes: &[],
        state: inline_reports_state,
    },
    Row {
        capability: Capability::SessionsResults,
        routes: &[],
        state: disabled,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pm_work_tasks_defaults_on_and_fails_closed_on_invalid_or_missing_basis() {
        for on in [
            serde_json::json!({ "sessions": { "pmWorkTasks": true } }),
            serde_json::json!({}),
            serde_json::json!({ "sessions": {} }),
            serde_json::json!({ "sessions": { "autoRetry": false } }),
        ] {
            assert!(pm_work_tasks_enabled(Some(&on)), "{on}");
        }
        assert!(!pm_work_tasks_enabled(None));
        for off in [
            serde_json::Value::Null,
            serde_json::json!([]),
            serde_json::json!("bad"),
            serde_json::json!({ "sessions": "bad" }),
            serde_json::json!({ "sessions": null }),
            serde_json::json!({ "sessions": { "pmWorkTasks": false } }),
            serde_json::json!({ "sessions": { "pmWorkTasks": "true" } }),
            serde_json::json!({ "sessions": { "pmWorkTasks": 1 } }),
            serde_json::json!({ "sessions": { "pmWorkTasks": null } }),
        ] {
            assert!(!pm_work_tasks_enabled(Some(&off)), "{off}");
        }
        let disabled = State::Unavailable(Reason::Disabled);
        assert!(!pm_work_tasks_enabled_for_data_dir(None));
        assert_eq!(pm_work_tasks_state(&ProbeCtx::default()), disabled);

        let root = std::env::temp_dir().join(format!(
            "af-pm-work-tasks-cap-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).expect("mkdir");
        let probe = ProbeCtx::default().with_data_dir(Some(&root));
        assert!(pm_work_tasks_enabled_for_data_dir(Some(&root)));
        assert_eq!(pm_work_tasks_state(&probe), State::Available);

        let settings_path = root.join("settings.json");
        for raw in [r#"{}"#, r#"{"sessions":{"pmWorkTasks":true}}"#] {
            std::fs::write(&settings_path, raw).expect("write enabled settings");
            assert!(pm_work_tasks_enabled_for_data_dir(Some(&root)), "{raw}");
            assert_eq!(pm_work_tasks_state(&probe), State::Available, "{raw}");
        }
        for raw in [
            r#"{"sessions":{"pmWorkTasks":false}}"#,
            r#"{"sessions":{"pmWorkTasks":"true"}}"#,
            r#"{"sessions":"bad"}"#,
            r#"{invalid json"#,
            r#"{"factory":{"killSwitch":"bad"}}"#,
        ] {
            std::fs::write(&settings_path, raw).expect("write disabled settings");
            assert!(!pm_work_tasks_enabled_for_data_dir(Some(&root)), "{raw}");
            let sanitized = af_desk_db::read_settings_json(&root);
            let conflicting = probe.with_settings(&sanitized);
            assert_eq!(pm_work_tasks_state(&conflicting), disabled, "{raw}");
        }

        std::fs::remove_file(&settings_path).expect("remove settings file");
        std::fs::create_dir(&settings_path).expect("make settings path unreadable dir");
        assert!(!pm_work_tasks_enabled_for_data_dir(Some(&root)));
        assert_eq!(pm_work_tasks_state(&probe), disabled);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn approved_recall_requires_explicit_boolean_opt_in() {
        let on = serde_json::json!({ "sessions": { "approvedRecall": true } });
        assert_eq!(approved_recall_state_from(Some(&on)), State::Available);
        let disabled = State::Unavailable(Reason::Disabled);
        assert_eq!(approved_recall_state_from(None), disabled);
        for settings in [serde_json::json!({}), serde_json::json!({"sessions": {}})] {
            assert_eq!(approved_recall_state_from(Some(&settings)), disabled);
        }
        for value in [
            serde_json::json!(false),
            serde_json::json!("true"),
            serde_json::json!(1),
            serde_json::Value::Null,
        ] {
            let settings = serde_json::json!({ "sessions": { "approvedRecall": value } });
            assert_eq!(approved_recall_state_from(Some(&settings)), disabled);
        }
    }

    #[test]
    fn approved_recall_stays_off_while_release_prerequisites_are_unverified() {
        let on = serde_json::json!({ "sessions": { "approvedRecall": true } });
        assert_eq!(
            approved_recall_state_with(Some(&on), false),
            State::Unavailable(Reason::Disabled)
        );
        assert_eq!(
            approved_recall_state_with(Some(&on), true),
            State::Available
        );
    }

    #[test]
    fn inline_reports_state_defaults_disabled_and_respects_class_b_off() {
        let disabled = State::Unavailable(Reason::Disabled);
        assert_eq!(
            inline_reports_state_with_class_b_off(&ProbeCtx::default(), false),
            disabled
        );
        assert_eq!(
            inline_reports_state_with_class_b_off(&ProbeCtx::default(), true),
            disabled
        );
        let enabled_probe = ProbeCtx::default().with_inline_reports_state(State::Available);
        assert_eq!(
            inline_reports_state_with_class_b_off(&enabled_probe, false),
            State::Available
        );
        assert_eq!(
            inline_reports_state_with_class_b_off(&enabled_probe, true),
            disabled
        );
    }

    #[test]
    fn project_mode_capability_is_available() {
        let caps = crate::capability::snapshot_capabilities(&ProbeCtx::default());
        assert_eq!(caps.schema, crate::capability::CAPABILITIES_SCHEMA);
        let item = caps
            .items
            .get(Capability::ProjectsModes.id())
            .expect("projects.modes registered");
        assert!(matches!(
            item,
            crate::capability::CapabilityState::Available
        ));
    }
}
