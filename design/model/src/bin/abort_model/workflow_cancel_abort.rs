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
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum AbortState {
    None,
    Pending,
    Ok,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    wf: WfStatus,
    del: DelStatus,
    abort: AbortState,
    has_run_id: bool,
    start_attempted: bool,
    af_running: bool,
    server_up: bool,
    route_abort_inflight: bool,
    route_abort_detached: bool,
    req_connected: bool,
    boot_lookup_inflight: bool,
    abort_inflight: bool,
    abort_concurrent: u8,
    gave_up_on_disconnect: bool,
    route_died: bool,
    crash_used: bool,
    disconnect_used: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cfg {
    boot_recovers_cancelled_wf: bool,
    detach_route_abort: bool,
    lookup_missing_run_id_on_boot: bool,
    lookup_checks_cancelled_after_bind: bool,
}

impl Cfg {
    const CURRENT: Self = Self {
        boot_recovers_cancelled_wf: false,
        detach_route_abort: false,
        lookup_missing_run_id_on_boot: false,
        lookup_checks_cancelled_after_bind: false,
    };

    const FIXED: Self = Self {
        boot_recovers_cancelled_wf: true,
        detach_route_abort: true,
        lookup_missing_run_id_on_boot: true,
        lookup_checks_cancelled_after_bind: true,
    };
}

fn init() -> State {
    State {
        wf: WfStatus::Running,
        del: DelStatus::Running,
        abort: AbortState::None,
        has_run_id: true,
        start_attempted: true,
        af_running: true,
        server_up: true,
        route_abort_inflight: false,
        route_abort_detached: false,
        req_connected: true,
        boot_lookup_inflight: false,
        abort_inflight: false,
        abort_concurrent: 0,
        gave_up_on_disconnect: false,
        route_died: false,
        crash_used: false,
        disconnect_used: false,
    }
}

fn init_before_run_id() -> State {
    State {
        wf: WfStatus::Running,
        del: DelStatus::Pending,
        abort: AbortState::None,
        has_run_id: false,
        start_attempted: true,
        af_running: true,
        server_up: true,
        route_abort_inflight: false,
        route_abort_detached: false,
        req_connected: true,
        boot_lookup_inflight: false,
        abort_inflight: false,
        abort_concurrent: 0,
        gave_up_on_disconnect: false,
        route_died: false,
        crash_used: false,
        disconnect_used: false,
    }
}

fn violation(next: &State) -> Option<&'static str> {
    if next.abort_concurrent > 1 {
        return Some("WCA1 concurrent_duplicate_abort");
    }
    if next.wf == WfStatus::Running && next.abort != AbortState::None {
        return Some("WCA2 abort_without_cancel");
    }
    if next.gave_up_on_disconnect && next.af_running && next.abort == AbortState::Pending {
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

fn is_settled(s: &State) -> bool {
    if s.wf == WfStatus::Running {
        return !s.boot_lookup_inflight && !s.abort_inflight;
    }
    !s.af_running
        && s.del == DelStatus::Cancelled
        && s.abort == AbortState::Ok
        && !s.abort_inflight
        && !s.boot_lookup_inflight
}

fn trans(s: &State, cfg: &Cfg) -> Vec<Step<State>> {
    let mut out = Vec::new();

    if s.server_up {
        if s.wf == WfStatus::Running {
            let mut n = *s;
            n.wf = WfStatus::Cancelled;
            push_step(&mut out, "cancel_route_commit_wf", n, StepKind::Env);
        }

        if s.wf == WfStatus::Cancelled
            && !s.route_died
            && s.del != DelStatus::Cancelled
            && !s.abort_inflight
            && !s.route_abort_inflight
            && !s.boot_lookup_inflight
        {
            if s.has_run_id && s.abort == AbortState::None {
                let mut n = *s;
                n.del = DelStatus::Cancelled;
                n.abort = AbortState::Pending;
                n.route_abort_inflight = true;
                n.route_abort_detached = cfg.detach_route_abort;
                n.abort_inflight = true;
                n.abort_concurrent = n.abort_concurrent.saturating_add(1);
                push_step(
                    &mut out,
                    "route_mark_pending_and_start_abort",
                    n,
                    StepKind::Prog,
                );
            } else if !s.has_run_id && s.abort == AbortState::None {
                let mut n = *s;
                n.del = DelStatus::Cancelled;
                push_step(&mut out, "route_cancel_without_run_id", n, StepKind::Prog);
            }
        }

        if s.route_abort_inflight && s.req_connected && !s.disconnect_used {
            let mut n = *s;
            n.req_connected = false;
            n.disconnect_used = true;
            if !n.route_abort_detached {
                n.route_abort_inflight = false;
                n.abort_inflight = false;
                n.abort_concurrent = n.abort_concurrent.saturating_sub(1);
                n.gave_up_on_disconnect = true;
            }
            push_step(&mut out, "client_disconnect", n, StepKind::Env);
        }

        if s.abort_inflight {
            let mut n = *s;
            n.abort_inflight = false;
            n.route_abort_inflight = false;
            n.route_abort_detached = false;
            n.abort_concurrent = n.abort_concurrent.saturating_sub(1);
            n.af_running = false;
            n.abort = AbortState::Ok;
            push_step(&mut out, "abort_finish_ok", n, StepKind::Prog);
        }

        if !s.has_run_id
            && s.start_attempted
            && s.del == DelStatus::Pending
            && !s.boot_lookup_inflight
            && !s.abort_inflight
        {
            let mut n = *s;
            n.boot_lookup_inflight = true;
            push_step(&mut out, "boot_lookup_start_board", n, StepKind::Prog);
        }

        if s.boot_lookup_inflight {
            let mut n = *s;
            n.boot_lookup_inflight = false;
            n.has_run_id = true;
            if n.wf != WfStatus::Cancelled && n.del != DelStatus::Cancelled {
                n.del = DelStatus::Running;
                push_step(&mut out, "boot_lookup_bind_running", n, StepKind::Prog);
            } else if n.wf == WfStatus::Cancelled
                && n.del != DelStatus::Cancelled
                && cfg.boot_recovers_cancelled_wf
                && n.abort == AbortState::None
                && !n.abort_inflight
            {
                n.del = DelStatus::Cancelled;
                n.abort = AbortState::Pending;
                n.abort_inflight = true;
                n.abort_concurrent = n.abort_concurrent.saturating_add(1);
                push_step(
                    &mut out,
                    "boot_lookup_cancelled_wf_aborts",
                    n,
                    StepKind::Prog,
                );
            } else if cfg.lookup_checks_cancelled_after_bind
                && n.abort == AbortState::None
                && !n.abort_inflight
            {
                n.abort = AbortState::Pending;
                n.abort_inflight = true;
                n.abort_concurrent = n.abort_concurrent.saturating_add(1);
                push_step(
                    &mut out,
                    "boot_lookup_sees_cancelled_and_aborts",
                    n,
                    StepKind::Prog,
                );
            } else {
                push_step(
                    &mut out,
                    "boot_lookup_ignores_transition_false",
                    n,
                    StepKind::Prog,
                );
            }
        }

        if s.wf == WfStatus::Cancelled
            && !s.crash_used
            && !s.abort_inflight
            && !s.boot_lookup_inflight
        {
            let mut n = *s;
            n.server_up = false;
            n.crash_used = true;
            n.route_died = true;
            n.route_abort_inflight = false;
            n.route_abort_detached = false;
            push_step(&mut out, "server_crash", n, StepKind::Env);
        }
        if s.abort_inflight && !s.crash_used {
            let mut n = *s;
            n.server_up = false;
            n.crash_used = true;
            n.route_died = true;
            n.route_abort_inflight = false;
            n.route_abort_detached = false;
            n.abort_inflight = false;
            n.abort_concurrent = n.abort_concurrent.saturating_sub(1);
            push_step(&mut out, "server_crash_mid_abort", n, StepKind::Env);
        }
    } else {
        let mut n = *s;
        n.server_up = true;
        n.req_connected = true;
        n.gave_up_on_disconnect = false;

        if n.del == DelStatus::Cancelled && n.abort == AbortState::Pending && n.has_run_id {
            n.abort_inflight = true;
            n.abort_concurrent = n.abort_concurrent.saturating_add(1);
            push_step(&mut out, "boot_retry_pending_abort", n, StepKind::Prog);
        } else if cfg.boot_recovers_cancelled_wf
            && n.wf == WfStatus::Cancelled
            && n.abort == AbortState::None
            && n.has_run_id
        {
            n.del = DelStatus::Cancelled;
            n.abort = AbortState::Pending;
            n.abort_inflight = true;
            n.abort_concurrent = n.abort_concurrent.saturating_add(1);
            push_step(
                &mut out,
                "boot_recover_cancelled_wf_abort",
                n,
                StepKind::Prog,
            );
        } else if cfg.boot_recovers_cancelled_wf
            && cfg.lookup_missing_run_id_on_boot
            && n.wf == WfStatus::Cancelled
            && n.abort == AbortState::None
            && !n.has_run_id
            && n.start_attempted
        {
            n.boot_lookup_inflight = true;
            push_step(
                &mut out,
                "boot_recover_cancelled_wf_lookup",
                n,
                StepKind::Prog,
            );
        } else if n.wf == WfStatus::Running && !n.has_run_id && n.start_attempted {
            n.boot_lookup_inflight = true;
            push_step(
                &mut out,
                "boot_recover_running_wf_lookup",
                n,
                StepKind::Prog,
            );
        } else {
            push_step(&mut out, "boot_misses_cancelled_wf", n, StepKind::Prog);
        }
    }

    if s.wf == WfStatus::Cancelled
        && s.server_up
        && !s.abort_inflight
        && !s.boot_lookup_inflight
        && s.del == DelStatus::Cancelled
        && s.abort == AbortState::None
        && !s.has_run_id
        && s.start_attempted
        && cfg.lookup_missing_run_id_on_boot
    {
        let mut n = *s;
        n.boot_lookup_inflight = true;
        push_step(&mut out, "lookup_after_cancel", n, StepKind::Prog);
    }

    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    if is_settled(s) {
        return Vec::new();
    }
    if s.server_up
        && s.wf == WfStatus::Cancelled
        && s.af_running
        && !s.abort_inflight
        && !s.boot_lookup_inflight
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
    let cur_with_id = run_case(init(), &Cfg::CURRENT);
    ok &= summarize("현재(실행ID 있음)", &cur_with_id, false, show_trace);
    let cur_no_id = run_case(init_before_run_id(), &Cfg::CURRENT);
    ok &= summarize("현재(실행ID 없음)", &cur_no_id, false, show_trace);

    let mut caught_mutations = 0;
    let mutations = [
        (
            "부팅 취소 회수 끔",
            Cfg {
                boot_recovers_cancelled_wf: false,
                ..Cfg::FIXED
            },
            init(),
        ),
        (
            "취소 라우트 분리 끔",
            Cfg {
                detach_route_abort: false,
                ..Cfg::FIXED
            },
            init(),
        ),
        (
            "부팅 실행ID 조회 끔",
            Cfg {
                lookup_missing_run_id_on_boot: false,
                ..Cfg::FIXED
            },
            init_before_run_id(),
        ),
        (
            "조회 후 취소 확인 끔",
            Cfg {
                lookup_checks_cancelled_after_bind: false,
                ..Cfg::FIXED
            },
            init_before_run_id(),
        ),
    ];
    for (name, cfg, start) in mutations {
        let res = run_case(start, &cfg);
        let caught = !res.viol.is_empty() || !res.bad.is_empty();
        if caught {
            caught_mutations += 1;
        }
        println!(
            "  변이 [{name}] -> {}",
            if caught { "검출" } else { "놓침" }
        );
    }
    ok &= caught_mutations == mutations.len();

    let fixed_with_id = run_case(init(), &Cfg::FIXED);
    ok &= summarize("수정(실행ID 있음)", &fixed_with_id, true, show_trace);
    let fixed_no_id = run_case(init_before_run_id(), &Cfg::FIXED);
    ok &= summarize("수정(실행ID 없음)", &fixed_no_id, true, show_trace);
    ok
}
