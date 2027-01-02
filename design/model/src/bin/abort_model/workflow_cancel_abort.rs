use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum WfStatus {
    Running,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DelStatus {
    Pending,
    Running,
    NeedsYou,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum AbortState {
    None,
    Pending,
    Unknown,
    Ok,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum AfState {
    Starting,
    Running,
    EndedExternally,
    AbortedByDesk,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RoutePhase {
    Idle,
    ListedNoRunId,
    ListedWithRunId,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum StartPhase {
    None,
    InFlight,
    FinishedHasRunId,
    FailedUncertain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum LookupPhase {
    Idle,
    InFlight,
    InFlightFromBoot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum StartScenario {
    NormalRunning,
    MidStart,
    NeedsYouNoRunId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    wf: WfStatus,
    del: DelStatus,
    abort: AbortState,
    has_run_id: bool,
    start_attempted: bool,
    af: AfState,
    server_up: bool,
    route_phase: RoutePhase,
    route_abort_inflight: bool,
    route_detached: bool,
    req_connected: bool,
    start_phase: StartPhase,
    lookup_phase: LookupPhase,
    abort_inflight: bool,
    abort_concurrent: u8,
    abort_sent_to_ended: bool,
    gave_up_on_disconnect: bool,
    crash_used: bool,
    disconnect_used: bool,
    ext_event_used: bool,
    lookup_unknown_used: bool,
    route_lookup_inflight: bool,
    bind_error_used: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cfg {
    atomic_cancel_tx: bool,
    detach_whole_route: bool,
    boot_only_pending_or_active: bool,
    lookup_rechecks_wf_cancel: bool,
    live_lookup_on_uncertain_fail: bool,
    live_lookup_on_needs_you_cancel: bool,
    cas_bind_run_id: bool,
    allow_rebind_from_unknown: bool,
    unknown_requires_no_run_id: bool,
    abort_on_bind_error: bool,
}

impl Cfg {
    const R1_27781751: Self = Self {
        atomic_cancel_tx: false,
        detach_whole_route: false,
        boot_only_pending_or_active: false,
        lookup_rechecks_wf_cancel: false,
        live_lookup_on_uncertain_fail: false,
        live_lookup_on_needs_you_cancel: false,
        cas_bind_run_id: true,
        allow_rebind_from_unknown: false,
        unknown_requires_no_run_id: true,
        abort_on_bind_error: true,
    };

    const FIXED: Self = Self {
        atomic_cancel_tx: true,
        detach_whole_route: true,
        boot_only_pending_or_active: true,
        lookup_rechecks_wf_cancel: true,
        live_lookup_on_uncertain_fail: true,
        live_lookup_on_needs_you_cancel: true,
        cas_bind_run_id: true,
        allow_rebind_from_unknown: true,
        unknown_requires_no_run_id: true,
        abort_on_bind_error: true,
    };
}

fn init(scenario: StartScenario) -> State {
    match scenario {
        StartScenario::NormalRunning => State {
            wf: WfStatus::Running,
            del: DelStatus::Running,
            abort: AbortState::None,
            has_run_id: true,
            start_attempted: true,
            af: AfState::Running,
            server_up: true,
            route_phase: RoutePhase::Idle,
            route_abort_inflight: false,
            route_detached: false,
            req_connected: true,
            start_phase: StartPhase::None,
            lookup_phase: LookupPhase::Idle,
            abort_inflight: false,
            abort_concurrent: 0,
            abort_sent_to_ended: false,
            gave_up_on_disconnect: false,
            crash_used: false,
            disconnect_used: false,
            ext_event_used: false,
            lookup_unknown_used: false,
            route_lookup_inflight: false,
            bind_error_used: false,
        },
        StartScenario::MidStart => State {
            wf: WfStatus::Running,
            del: DelStatus::Pending,
            abort: AbortState::None,
            has_run_id: false,
            start_attempted: true,
            af: AfState::Starting,
            server_up: true,
            route_phase: RoutePhase::Idle,
            route_abort_inflight: false,
            route_detached: false,
            req_connected: true,
            start_phase: StartPhase::InFlight,
            lookup_phase: LookupPhase::Idle,
            abort_inflight: false,
            abort_concurrent: 0,
            abort_sent_to_ended: false,
            gave_up_on_disconnect: false,
            crash_used: false,
            disconnect_used: false,
            ext_event_used: false,
            lookup_unknown_used: false,
            route_lookup_inflight: false,
            bind_error_used: false,
        },
        StartScenario::NeedsYouNoRunId => State {
            wf: WfStatus::Running,
            del: DelStatus::NeedsYou,
            abort: AbortState::None,
            has_run_id: false,
            start_attempted: true,
            af: AfState::Running,
            server_up: true,
            route_phase: RoutePhase::Idle,
            route_abort_inflight: false,
            route_detached: false,
            req_connected: true,
            start_phase: StartPhase::None,
            lookup_phase: LookupPhase::Idle,
            abort_inflight: false,
            abort_concurrent: 0,
            abort_sent_to_ended: false,
            gave_up_on_disconnect: false,
            crash_used: false,
            disconnect_used: false,
            ext_event_used: false,
            lookup_unknown_used: false,
            route_lookup_inflight: false,
            bind_error_used: false,
        },
    }
}

fn init_boot_lookup_race() -> State {
    State {
        wf: WfStatus::Running,
        del: DelStatus::Pending,
        abort: AbortState::None,
        has_run_id: false,
        start_attempted: true,
        af: AfState::Running,
        server_up: true,
        route_phase: RoutePhase::Idle,
        route_abort_inflight: false,
        route_detached: false,
        req_connected: true,
        start_phase: StartPhase::None,
        lookup_phase: LookupPhase::InFlightFromBoot,
        abort_inflight: false,
        abort_concurrent: 0,
        abort_sent_to_ended: false,
        gave_up_on_disconnect: false,
        crash_used: false,
        disconnect_used: false,
        ext_event_used: false,
        lookup_unknown_used: false,
        route_lookup_inflight: false,
        bind_error_used: false,
    }
}

fn init_boot_lookup_needs_you() -> State {
    State {
        del: DelStatus::NeedsYou,
        ..init_boot_lookup_race()
    }
}

fn init_lookup_racing_start() -> State {
    State {
        wf: WfStatus::Cancelled,
        del: DelStatus::Cancelled,
        abort: AbortState::Pending,
        has_run_id: false,
        start_attempted: true,
        af: AfState::Starting,
        server_up: true,
        route_phase: RoutePhase::Done,
        route_abort_inflight: false,
        route_detached: false,
        req_connected: true,
        start_phase: StartPhase::InFlight,
        lookup_phase: LookupPhase::InFlight,
        abort_inflight: false,
        abort_concurrent: 0,
        abort_sent_to_ended: false,
        gave_up_on_disconnect: false,
        crash_used: false,
        disconnect_used: false,
        ext_event_used: true,
        lookup_unknown_used: false,
        route_lookup_inflight: false,
        bind_error_used: false,
    }
}

fn init_external_abort() -> State {
    State {
        wf: WfStatus::Cancelled,
        del: DelStatus::Cancelled,
        abort: AbortState::None,
        has_run_id: true,
        start_attempted: true,
        af: AfState::EndedExternally,
        server_up: false,
        route_phase: RoutePhase::Done,
        route_abort_inflight: false,
        route_detached: false,
        req_connected: true,
        start_phase: StartPhase::None,
        lookup_phase: LookupPhase::Idle,
        abort_inflight: false,
        abort_concurrent: 0,
        abort_sent_to_ended: false,
        gave_up_on_disconnect: false,
        crash_used: true,
        disconnect_used: false,
        ext_event_used: true,
        lookup_unknown_used: false,
        route_lookup_inflight: false,
        bind_error_used: false,
    }
}

fn violation(next: &State) -> Option<&'static str> {
    if next.abort_concurrent > 1 && !next.bind_error_used {
        return Some("WCA1 concurrent_duplicate_abort");
    }
    if next.abort_sent_to_ended {
        return Some("WCA2 abort_on_ended_run");
    }
    if next.gave_up_on_disconnect
        && matches!(next.af, AfState::Running | AfState::Starting)
        && next.abort != AbortState::Ok
    {
        return Some("WCA3 disconnect_killed_abort");
    }
    None
}

fn push_step(out: &mut Vec<Step<State>>, label: &str, next: State, kind: StepKind) {
    let target = match violation(&next) {
        Some(p) => Outcome::Viol(p),
        None => Outcome::State(next),
    };
    out.push(Step {
        label: label.to_string(),
        kind,
        target,
    });
}

fn start_abort(mut n: State, from_route: bool, detached: bool) -> State {
    n.abort = AbortState::Pending;
    n.abort_inflight = true;
    n.abort_concurrent = n.abort_concurrent.saturating_add(1);
    if from_route {
        n.route_abort_inflight = true;
        n.route_detached = detached;
    }
    if n.af == AfState::EndedExternally {
        n.abort_sent_to_ended = true;
    }
    n
}

fn push_bind_error(out: &mut Vec<Step<State>>, label: &str, mut n: State, cfg: &Cfg) {
    if n.bind_error_used {
        return;
    }
    n.bind_error_used = true;
    if cfg.abort_on_bind_error {
        n = start_abort(n, false, false);
    }
    push_step(out, label, n, StepKind::Env);
}

fn is_settled(s: &State) -> bool {
    if s.abort_inflight
        || s.route_lookup_inflight
        || s.lookup_phase != LookupPhase::Idle
        || s.start_phase != StartPhase::None
    {
        return false;
    }
    if s.wf == WfStatus::Running {
        return true;
    }
    match s.af {
        AfState::EndedExternally => s.del == DelStatus::Cancelled && !s.abort_sent_to_ended,
        AfState::AbortedByDesk => s.del == DelStatus::Cancelled && s.abort == AbortState::Ok,
        AfState::Starting | AfState::Running => false,
    }
}

fn trans(s: &State, cfg: &Cfg) -> Vec<Step<State>> {
    let mut out = Vec::new();

    if !s.server_up {
        let mut n = *s;
        n.server_up = true;
        n.req_connected = true;
        n.gave_up_on_disconnect = false;

        if n.del == DelStatus::Cancelled && n.abort == AbortState::Pending {
            if n.has_run_id {
                n = start_abort(n, false, false);
                push_step(&mut out, "boot_retry_pending_abort", n, StepKind::Prog);
            } else if n.start_attempted {
                n.lookup_phase = LookupPhase::InFlight;
                push_step(&mut out, "boot_lookup_pending_abort", n, StepKind::Prog);
            } else {
                push_step(&mut out, "boot_noop_no_start", n, StepKind::Prog);
            }
            return out;
        }

        if n.wf == WfStatus::Cancelled
            && n.del != DelStatus::Cancelled
            && !matches!(n.abort, AbortState::Ok | AbortState::Unknown)
            && (n.has_run_id || n.start_attempted)
        {
            if n.has_run_id {
                n.del = DelStatus::Cancelled;
                n = start_abort(n, false, false);
                push_step(&mut out, "boot_recover_active_del_abort", n, StepKind::Prog);
            } else {
                n.del = DelStatus::Cancelled;
                n.abort = AbortState::Pending;
                n.lookup_phase = LookupPhase::InFlight;
                push_step(
                    &mut out,
                    "boot_recover_active_del_lookup",
                    n,
                    StepKind::Prog,
                );
            }
            return out;
        }

        if !cfg.boot_only_pending_or_active
            && n.wf == WfStatus::Cancelled
            && n.del == DelStatus::Cancelled
            && n.abort == AbortState::None
            && (n.has_run_id || n.start_attempted)
        {
            if n.has_run_id {
                n = start_abort(n, false, false);
                push_step(&mut out, "boot_r1_aborts_cancelled_none", n, StepKind::Prog);
            } else {
                n.lookup_phase = LookupPhase::InFlight;
                push_step(&mut out, "boot_r1_lookup_cancelled_none", n, StepKind::Prog);
            }
            return out;
        }

        if n.wf == WfStatus::Running && !n.has_run_id && n.start_attempted {
            n.lookup_phase = LookupPhase::InFlightFromBoot;
            push_step(&mut out, "boot_lookup_running_wf", n, StepKind::Prog);
            return out;
        }

        push_step(&mut out, "boot_leaves_untouched", n, StepKind::Prog);
        return out;
    }

    if s.wf == WfStatus::Running && s.af == AfState::Running && !s.ext_event_used {
        let mut n = *s;
        n.af = AfState::EndedExternally;
        n.del = DelStatus::Cancelled;
        n.wf = WfStatus::Cancelled;
        n.route_phase = RoutePhase::Done;
        n.ext_event_used = true;
        push_step(&mut out, "external_abort_propagates", n, StepKind::Env);
    }

    if s.wf == WfStatus::Running && s.route_phase == RoutePhase::Idle {
        if cfg.atomic_cancel_tx {
            let mut n = *s;
            n.wf = WfStatus::Cancelled;
            n.route_detached = cfg.detach_whole_route;
            let was_needs_you = n.del == DelStatus::NeedsYou;
            let active = n.del != DelStatus::Cancelled;
            if active {
                n.del = DelStatus::Cancelled;
                if n.has_run_id {
                    n = start_abort(n, true, cfg.detach_whole_route);
                    n.route_phase = RoutePhase::Done;
                    push_step(&mut out, "cancel_workflow_run_tx_abort", n, StepKind::Prog);
                } else if n.start_attempted {
                    n.abort = AbortState::Pending;
                    if was_needs_you && cfg.live_lookup_on_needs_you_cancel {
                        if n.lookup_phase == LookupPhase::InFlightFromBoot {
                            n.route_lookup_inflight = true;
                        } else {
                            n.lookup_phase = LookupPhase::InFlight;
                        }
                        n.route_phase = RoutePhase::Done;
                        push_step(
                            &mut out,
                            "cancel_workflow_run_tx_lookup_needs_you",
                            n,
                            StepKind::Prog,
                        );
                    } else {
                        n.route_phase = RoutePhase::Done;
                        push_step(
                            &mut out,
                            "cancel_workflow_run_tx_pending_no_rid",
                            n,
                            StepKind::Prog,
                        );
                    }
                } else {
                    n.route_phase = RoutePhase::Done;
                    push_step(
                        &mut out,
                        "cancel_workflow_run_tx_no_abort",
                        n,
                        StepKind::Prog,
                    );
                }
            } else {
                n.route_phase = RoutePhase::Done;
                push_step(
                    &mut out,
                    "cancel_workflow_run_tx_already_cancelled",
                    n,
                    StepKind::Prog,
                );
            }
        } else {
            let mut n = *s;
            n.wf = WfStatus::Cancelled;
            n.route_detached = false;
            push_step(&mut out, "cancel_route_commit_wf", n, StepKind::Env);
        }
    }

    if !cfg.atomic_cancel_tx && s.wf == WfStatus::Cancelled {
        if s.route_phase == RoutePhase::Idle && s.del != DelStatus::Cancelled {
            let mut n = *s;
            n.route_phase = if n.has_run_id {
                RoutePhase::ListedWithRunId
            } else {
                RoutePhase::ListedNoRunId
            };
            push_step(
                &mut out,
                if n.has_run_id {
                    "route_lists_with_run_id"
                } else {
                    "route_lists_without_run_id"
                },
                n,
                StepKind::Prog,
            );
        } else if s.route_phase == RoutePhase::ListedWithRunId {
            let mut n = *s;
            n.route_phase = RoutePhase::Done;
            if n.del != DelStatus::Cancelled && n.abort == AbortState::None {
                n.del = DelStatus::Cancelled;
                n = start_abort(n, true, false);
                push_step(
                    &mut out,
                    "route_mark_pending_and_start_abort",
                    n,
                    StepKind::Prog,
                );
            } else {
                push_step(&mut out, "route_skips_already_cancelled", n, StepKind::Prog);
            }
        } else if s.route_phase == RoutePhase::ListedNoRunId {
            let mut n = *s;
            n.route_phase = RoutePhase::Done;
            if n.del != DelStatus::Cancelled {
                n.del = DelStatus::Cancelled;
            }
            push_step(
                &mut out,
                "route_marks_cancelled_without_abort",
                n,
                StepKind::Prog,
            );
        }
    }

    if s.start_phase == StartPhase::InFlight {
        let mut ok_n = *s;
        ok_n.start_phase = StartPhase::FinishedHasRunId;
        if ok_n.af == AfState::Starting {
            ok_n.af = AfState::Running;
        }
        push_step(&mut out, "af_start_returns_run_id", ok_n, StepKind::Env);

        let mut fail_n = *s;
        fail_n.start_phase = StartPhase::FailedUncertain;
        if fail_n.af == AfState::Starting {
            fail_n.af = AfState::Running;
        }
        push_step(&mut out, "af_start_fails_uncertain", fail_n, StepKind::Env);
    }

    if s.start_phase == StartPhase::FinishedHasRunId {
        let mut n = *s;
        n.start_phase = StartPhase::None;
        if n.del != DelStatus::Cancelled {
            n.has_run_id = true;
            n.del = DelStatus::Running;
            if n.wf == WfStatus::Cancelled {
                n.del = DelStatus::Cancelled;
                n = start_abort(n, false, false);
                push_step(
                    &mut out,
                    "start_finish_wf_status_after_abort",
                    n,
                    StepKind::Prog,
                );
            } else {
                push_step(&mut out, "start_finish_bind_running", n, StepKind::Prog);
            }
        } else if n.has_run_id && cfg.cas_bind_run_id {
            push_step(&mut out, "start_finish_cas_lost", n, StepKind::Prog);
        } else {
            let can_bind = match n.abort {
                AbortState::Pending => true,
                AbortState::Unknown => cfg.allow_rebind_from_unknown,
                AbortState::None => !cfg.atomic_cancel_tx,
                AbortState::Ok => false,
            };
            if can_bind || !cfg.cas_bind_run_id {
                push_bind_error(&mut out, "start_finish_bind_db_error", n, cfg);
                n.has_run_id = true;
                n = start_abort(n, false, false);
                push_step(&mut out, "start_finish_cas_bind_abort", n, StepKind::Prog);
            } else {
                push_step(&mut out, "start_finish_cannot_bind", n, StepKind::Prog);
            }
        }
    }

    if s.start_phase == StartPhase::FailedUncertain {
        let mut n = *s;
        n.start_phase = StartPhase::None;
        if n.del != DelStatus::Cancelled {
            n.del = DelStatus::NeedsYou;
            push_step(&mut out, "start_fail_marks_needs_you", n, StepKind::Prog);
        } else if cfg.live_lookup_on_uncertain_fail
            && !n.has_run_id
            && (n.abort == AbortState::Pending
                || (n.abort == AbortState::Unknown && cfg.allow_rebind_from_unknown))
            && n.lookup_phase == LookupPhase::Idle
        {
            n.lookup_phase = LookupPhase::InFlight;
            push_step(&mut out, "start_fail_triggers_lookup", n, StepKind::Prog);
        } else {
            push_step(&mut out, "start_fail_dropped_cancelled", n, StepKind::Prog);
        }
    }

    if s.lookup_phase == LookupPhase::InFlight {
        let mut n = *s;
        n.lookup_phase = LookupPhase::Idle;
        if !n.has_run_id || !cfg.cas_bind_run_id {
            let can_bind = match n.abort {
                AbortState::Pending => true,
                AbortState::Unknown => cfg.allow_rebind_from_unknown,
                AbortState::None => !cfg.atomic_cancel_tx,
                AbortState::Ok => false,
            };
            if can_bind || !cfg.cas_bind_run_id {
                push_bind_error(&mut out, "lookup_bind_db_error", n, cfg);
                n.has_run_id = true;
                n = start_abort(n, false, false);
                push_step(&mut out, "lookup_found_cas_bind_abort", n, StepKind::Prog);
            } else {
                push_step(&mut out, "lookup_found_skipped", n, StepKind::Prog);
            }
        } else {
            push_step(&mut out, "lookup_found_cas_lost", n, StepKind::Prog);
        }

        if !s.has_run_id && !s.lookup_unknown_used && s.start_phase == StartPhase::InFlight {
            let mut u = *s;
            u.lookup_phase = LookupPhase::Idle;
            u.lookup_unknown_used = true;
            if u.abort == AbortState::Pending {
                u.abort = AbortState::Unknown;
            }
            push_step(&mut out, "lookup_not_found_marks_unknown", u, StepKind::Env);
        }
    }

    if s.lookup_phase == LookupPhase::InFlightFromBoot {
        let mut n = *s;
        n.lookup_phase = LookupPhase::Idle;
        if n.del != DelStatus::Cancelled {
            n.has_run_id = true;
            n.del = DelStatus::Running;
            if cfg.lookup_rechecks_wf_cancel && n.wf == WfStatus::Cancelled {
                n.del = DelStatus::Cancelled;
                n = start_abort(n, false, false);
                push_step(
                    &mut out,
                    "boot_lookup_rechecks_wf_cancel_abort",
                    n,
                    StepKind::Prog,
                );
            } else {
                push_step(&mut out, "boot_lookup_bind_running", n, StepKind::Prog);
            }
        } else if !n.has_run_id && matches!(n.abort, AbortState::Pending | AbortState::Unknown) {
            push_bind_error(&mut out, "boot_lookup_bind_db_error", n, cfg);
            n.has_run_id = true;
            n = start_abort(n, false, false);
            push_step(
                &mut out,
                "boot_lookup_sees_cancelled_cas_abort",
                n,
                StepKind::Prog,
            );
        } else if !cfg.atomic_cancel_tx && !n.has_run_id && n.abort == AbortState::None {
            n.has_run_id = true;
            n = start_abort(n, false, false);
            push_step(
                &mut out,
                "boot_lookup_sees_cancelled_r1_abort",
                n,
                StepKind::Prog,
            );
        } else {
            push_step(&mut out, "boot_lookup_ignores_cancelled", n, StepKind::Prog);
        }
    }

    if s.route_lookup_inflight {
        let mut n = *s;
        n.route_lookup_inflight = false;
        if !n.has_run_id && matches!(n.abort, AbortState::Pending | AbortState::Unknown) {
            push_bind_error(&mut out, "route_lookup_bind_db_error", n, cfg);
            n.has_run_id = true;
            n = start_abort(n, false, false);
            push_step(
                &mut out,
                "route_lookup_found_cas_bind_abort",
                n,
                StepKind::Prog,
            );
        } else {
            push_step(&mut out, "route_lookup_found_cas_lost", n, StepKind::Prog);
        }

        if !s.lookup_unknown_used && (s.has_run_id || s.lookup_phase != LookupPhase::Idle) {
            let mut u = *s;
            u.route_lookup_inflight = false;
            u.lookup_unknown_used = true;
            if u.abort == AbortState::Pending && (!u.has_run_id || !cfg.unknown_requires_no_run_id)
            {
                u.abort = AbortState::Unknown;
            }
            push_step(
                &mut out,
                "route_lookup_not_found_marks_unknown",
                u,
                StepKind::Env,
            );
        }
    }

    if (s.route_abort_inflight
        || (s.route_phase == RoutePhase::Idle && s.wf == WfStatus::Cancelled))
        && s.req_connected
        && !s.disconnect_used
        && (s.route_abort_inflight || !cfg.detach_whole_route)
    {
        let mut n = *s;
        n.req_connected = false;
        n.disconnect_used = true;
        if !n.route_detached {
            if n.route_abort_inflight {
                n.route_abort_inflight = false;
                n.abort_inflight = false;
                n.abort_concurrent = n.abort_concurrent.saturating_sub(1);
                n.gave_up_on_disconnect = true;
            } else if n.wf == WfStatus::Cancelled && n.del != DelStatus::Cancelled {
                n.route_phase = RoutePhase::Done;
                n.gave_up_on_disconnect = true;
            }
        }
        push_step(&mut out, "client_disconnect", n, StepKind::Env);
    }

    if s.abort_inflight {
        let mut n = *s;
        n.abort_inflight = false;
        n.route_abort_inflight = false;
        n.route_detached = false;
        n.abort_concurrent = n.abort_concurrent.saturating_sub(1);
        n.af = AfState::AbortedByDesk;
        n.abort = AbortState::Ok;
        push_step(&mut out, "abort_finish_ok", n, StepKind::Prog);
    }

    if !s.crash_used && s.wf == WfStatus::Cancelled && (!s.lookup_unknown_used || s.has_run_id) {
        let mut n = *s;
        n.server_up = false;
        n.crash_used = true;
        n.route_phase = RoutePhase::Done;
        n.route_abort_inflight = false;
        n.route_detached = false;
        n.start_phase = StartPhase::None;
        n.lookup_phase = LookupPhase::Idle;
        n.route_lookup_inflight = false;
        n.abort_inflight = false;
        n.abort_concurrent = 0;
        if n.af == AfState::Starting {
            n.af = AfState::Running;
        }
        push_step(&mut out, "server_crash", n, StepKind::Env);
    }

    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    if is_settled(s) {
        return Vec::new();
    }
    if s.server_up
        && s.wf == WfStatus::Cancelled
        && matches!(s.af, AfState::Running | AfState::Starting)
        && !s.abort_inflight
        && !s.route_lookup_inflight
        && s.lookup_phase == LookupPhase::Idle
        && s.start_phase == StartPhase::None
    {
        return vec!["L_WCA_abort_stuck"];
    }
    Vec::new()
}

fn run_case(init_state: State, cfg: &Cfg) -> ExploreResult<State> {
    explore(
        init_state,
        cfg,
        false,
        trans,
        sinks,
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    )
}

fn summarize(name: &str, res: &ExploreResult<State>, expect_clean: bool, show_trace: bool) -> bool {
    let total_issues = res.viol.len() + res.bad.len();
    let ok = if expect_clean {
        total_issues == 0 && res.cycle.is_none()
    } else {
        total_issues > 0
    };
    println!(
        "워크플로 취소 중단 모델 [{name}]  상태 {}  전이 {}  반례 {}  기대일치 {}",
        res.states,
        res.transitions,
        total_issues,
        if ok { "예" } else { "아니오" }
    );
    if show_trace || !ok {
        for (p, (_, sid, lab)) in &res.viol {
            let mut steps = trace(&res.parent, *sid);
            steps.push(lab.clone());
            println!("  위반 {p}: {}", steps.join(" -> "));
        }
        for (p, (n, sid)) in &res.bad {
            println!(
                "  막힘 {p} {n}건: {}",
                trace(&res.parent, *sid).join(" -> ")
            );
        }
    }
    ok
}

pub fn check(show_trace: bool) -> bool {
    let mut ok = true;

    let r1_boot_race = run_case(init_boot_lookup_race(), &Cfg::R1_27781751);
    ok &= summarize(
        "27781751(Opus1 부팅조회경쟁)",
        &r1_boot_race,
        false,
        show_trace,
    );
    let r1_ext = run_case(init_external_abort(), &Cfg::R1_27781751);
    ok &= summarize("27781751(Opus2 외부중단)", &r1_ext, false, show_trace);
    let r1_mid = run_case(init(StartScenario::MidStart), &Cfg::R1_27781751);
    ok &= summarize("27781751(Opus3 시작실패)", &r1_mid, false, show_trace);

    let mutations: [(&str, Cfg, State, &str); 9] = [
        (
            "원자적 취소 끔 + 조회 재확인 끔",
            Cfg {
                atomic_cancel_tx: false,
                lookup_rechecks_wf_cancel: false,
                ..Cfg::FIXED
            },
            init_boot_lookup_race(),
            "L_WCA_abort_stuck",
        ),
        (
            "부팅 회수 범위 확대(Opus2)",
            Cfg {
                boot_only_pending_or_active: false,
                ..Cfg::FIXED
            },
            init_external_abort(),
            "WCA2",
        ),
        (
            "시작 불확정 실패 조회 끔(Opus3a)",
            Cfg {
                live_lookup_on_uncertain_fail: false,
                ..Cfg::FIXED
            },
            init(StartScenario::MidStart),
            "L_WCA_abort_stuck",
        ),
        (
            "NEEDS_YOU 취소 조회 끔(Opus3b)",
            Cfg {
                live_lookup_on_needs_you_cancel: false,
                ..Cfg::FIXED
            },
            init(StartScenario::NeedsYouNoRunId),
            "L_WCA_abort_stuck",
        ),
        (
            "라우트 분리 끔",
            Cfg {
                detach_whole_route: false,
                ..Cfg::FIXED
            },
            init(StartScenario::NormalRunning),
            "WCA3",
        ),
        (
            "실행ID CAS 끔(중복중단)",
            Cfg {
                cas_bind_run_id: false,
                ..Cfg::FIXED
            },
            init_lookup_racing_start(),
            "WCA1",
        ),
        (
            "unknown 재바인딩 끔",
            Cfg {
                allow_rebind_from_unknown: false,
                ..Cfg::FIXED
            },
            init_lookup_racing_start(),
            "L_WCA_abort_stuck",
        ),
        (
            "실행ID 있어도 unknown 덮음",
            Cfg {
                unknown_requires_no_run_id: false,
                ..Cfg::FIXED
            },
            init_boot_lookup_needs_you(),
            "L_WCA_abort_stuck",
        ),
        (
            "실행ID 저장 오류 때 중단 안 함",
            Cfg {
                abort_on_bind_error: false,
                ..Cfg::FIXED
            },
            init(StartScenario::MidStart),
            "L_WCA_abort_stuck",
        ),
    ];
    let mut caught = 0;
    for (name, cfg, start, expected) in mutations {
        let res = run_case(start, &cfg);
        let hit = res.viol.contains_key(expected) || res.bad.contains_key(expected);
        if hit {
            caught += 1;
        }
        println!(
            "  변이 [{name}] -> {} (기대 {expected})",
            if hit { "검출" } else { "놓침" }
        );
    }
    ok &= caught == mutations.len();

    let fixed_cases = [
        ("수정(일반실행)", init(StartScenario::NormalRunning)),
        ("수정(시작중)", init(StartScenario::MidStart)),
        ("수정(NEEDS_YOU)", init(StartScenario::NeedsYouNoRunId)),
        ("수정(부팅조회경쟁)", init_boot_lookup_race()),
        ("수정(부팅·취소 조회경쟁)", init_boot_lookup_needs_you()),
        ("수정(조회·시작경쟁)", init_lookup_racing_start()),
        ("수정(외부중단)", init_external_abort()),
    ];
    for (name, start) in fixed_cases {
        let res = run_case(start, &Cfg::FIXED);
        ok &= summarize(name, &res, true, show_trace);
    }
    ok
}
