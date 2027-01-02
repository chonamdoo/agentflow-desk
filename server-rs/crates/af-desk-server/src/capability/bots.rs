use super::{
    Capability, ProbeCtx, Reason, Row, State, Verb, available, computer_control,
    live_browser_available, route,
};

pub(crate) fn project_improvement_enabled_for_settings(
    settings: Option<&serde_json::Value>,
) -> bool {
    settings.is_some_and(|s| af_desk_db::read_self_improvement_settings(s).enabled)
}

fn project_improvement_state(probe: &ProbeCtx<'_>) -> State {
    let persisted = match probe.settings_value() {
        Some(_) => None,
        None => probe.data_dir_path().map(af_desk_db::read_settings_json),
    };
    let settings = probe.settings_value().or(persisted.as_ref());
    if project_improvement_enabled_for_settings(settings) {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

fn project_improvement_handoff_state(probe: &ProbeCtx<'_>) -> State {
    probe
        .project_improvement_handoff_override()
        .unwrap_or(State::Unavailable(Reason::Disabled))
}

pub(crate) fn memory_restore_review_enabled_for_settings(
    settings: Option<&serde_json::Value>,
) -> bool {
    settings
        .and_then(|s| s.pointer("/bots/memoryRestoreReview"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

fn memory_restore_review_state(probe: &ProbeCtx<'_>) -> State {
    let persisted = match probe.settings_value() {
        Some(_) => None,
        None => probe.data_dir_path().map(af_desk_db::read_settings_json),
    };
    let settings = probe.settings_value().or(persisted.as_ref());
    if memory_restore_review_enabled_for_settings(settings) {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

pub const UNSHIP_TRIGGER: &str = "Remove bots.workflow_trial_repair, workflow_trial/assist.rs, the model.rs proposal branch, mod.rs TrialModel::context and assisted, workflow_trials.rs requiresHoldout and history, and the routes plan after owner approval if 50 trials show at least 90% first-pass success or less than 10 percentage points of repair lift, or four providers offer equivalent bounded repair (ADR-0002). Remove bots.workflow_bounded_repair and workflow_runtime/bounded_repair.rs with owner approval if 50 runs show less than 10% repair success or at least 95% first-pass success, or four providers enforce equivalent constraints and limits. After removal the behavior must equal AFDESK_B_OFF=1.";

fn repair_state(opt_in: &str) -> State {
    if std::env::var_os(opt_in).as_deref() == Some("1".as_ref())
        && !["AFDESK_B_OFF", "AF_B_OFF"]
            .iter()
            .any(|k| std::env::var_os(k).as_deref() == Some("1".as_ref()))
    {
        State::Available
    } else {
        State::Unavailable(Reason::Disabled)
    }
}

fn trial_repair_state(_: &ProbeCtx<'_>) -> State {
    repair_state("AFDESK_WORKFLOW_TRIAL_REPAIR")
}

fn bounded_repair_state(_: &ProbeCtx<'_>) -> State {
    repair_state("AFDESK_WORKFLOW_BOUNDED_REPAIR")
}

pub(super) const ROWS: &[Row] = &[
    Row {
        capability: Capability::BotsWorkflowBoundedRepair,
        routes: &[],
        state: bounded_repair_state,
    },
    Row {
        capability: Capability::BotsWorkflowTrialRepair,
        routes: &[],
        state: trial_repair_state,
    },
    Row {
        capability: Capability::BotsBrowser,
        routes: &[route(Verb::Any, "/api/bots/*/browser/**")],
        state: live_browser_available,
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
        state: available,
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
        state: available,
    },
    Row {
        capability: Capability::BotsActionTickets,
        routes: &[
            route(Verb::Post, "/api/bots/tickets/issue"),
            route(Verb::Post, "/api/bots/tickets/dispatch"),
            route(Verb::Any, "/api/channels/tickets"),
            route(Verb::Any, "/api/channels/tickets/**"),
        ],
        state: available,
    },
    Row {
        capability: Capability::BotsBackupRestore,
        routes: &[route(Verb::Post, "/api/bots/backups/restore")],
        state: available,
    },
    Row {
        capability: Capability::BotsLibraryIndex,
        routes: &[route(Verb::Get, "/api/bots/library")],
        state: available,
    },
    Row {
        capability: Capability::BotsOnboarding,
        routes: &[
            route(Verb::Post, "/api/bots/*/onboarding/first-chat/accept"),
            route(Verb::Post, "/api/bots/*/mcp-connectors"),
        ],
        state: available,
    },
    Row {
        capability: Capability::BotsWorkflowHandoffSteps,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::BotsWorkflowTriggersSkills,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::BotsRoutineRunOnceOnWake,
        routes: &[],
        state: available,
    },
    Row {
        capability: Capability::BotsResultChecklists,
        routes: &[route(Verb::GetPatch, "/api/bots/*/result-checklists/**")],
        state: available,
    },
    Row {
        capability: Capability::BotsMemoryRestoreReview,
        routes: &[
            route(Verb::Post, "/api/bots/backups/memory-restore/preview"),
            route(Verb::Post, "/api/bots/backups/memory-restore/unforget"),
        ],
        state: memory_restore_review_state,
    },
    Row {
        capability: Capability::BotsProjectImprovement,
        routes: &[
            route(Verb::Post, "/api/projects/*/self-improvement/reports"),
            route(Verb::Get, "/api/projects/*/self-improvement/reports/*"),
            route(
                Verb::Post,
                "/api/projects/*/self-improvement/reports/*/refute",
            ),
        ],
        state: project_improvement_state,
    },
    Row {
        capability: Capability::BotsProjectImprovementHandoff,
        routes: &[route(
            Verb::Post,
            "/api/projects/*/self-improvement/reports/*/select",
        )],
        state: project_improvement_handoff_state,
    },
    Row {
        capability: Capability::BotsWorkflowTrials,
        routes: &[
            route(Verb::Any, "/api/bots/*/workflow-trials"),
            route(Verb::Any, "/api/bots/*/workflow-trials/**"),
        ],
        state: available,
    },
];
