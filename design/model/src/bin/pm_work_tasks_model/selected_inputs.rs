use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Snapshot {
    project_ok: bool,
    plan_sha: u8,
    source_slice_ok: bool,
    source_attempt: u8,
    choice_result_ok: bool,
    content_sha: u8,
    content_valid: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DevPhase {
    Waiting,
    Claimed,
    Running,
    Paused,
    Held,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DepPhase {
    Waiting,
    Started,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum IndepPhase {
    Waiting,
    Running,
    Done,
    StoppedByInvalidation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    config_locked: bool,
    shown_ack: bool,
    af_cap: bool,
    plan_approved: bool,
    plan_rejected: bool,
    fault_injected: bool,
    paused_once: bool,
    current: Snapshot,
    pin: Option<Snapshot>,
    dev_phase: DevPhase,
    dev_launched: bool,
    dev_is_done: bool,
    dev_done_while_valid: bool,
    dev_invalidated_before_done: bool,
    dev_history_recorded: bool,
    dev_late_done_seen: bool,
    dev_started_with_mismatch: bool,
    dev_started_without_cap: bool,
    dev_started_without_shown: bool,
    dep_phase: DepPhase,
    indep_phase: IndepPhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    SkipFingerprintCheckOnStart,
    SkipSourceOrAttemptCheckOnStart,
    SkipPinCheckOnResume,
    StartWithoutSelectedInputCap,
    SkipShownAckOnApprove,
    SkipPinCheckInIsDone,
    HaltWholePlanOnInvalidation,
}

const EXPECTED: Snapshot = Snapshot {
    project_ok: true,
    plan_sha: 1,
    source_slice_ok: true,
    source_attempt: 1,
    choice_result_ok: true,
    content_sha: 1,
    content_valid: true,
};

const MUTATIONS: [(Mutation, &str); 7] = [
    (
        Mutation::SkipFingerprintCheckOnStart,
        "SI1_block_start_on_mismatch",
    ),
    (
        Mutation::SkipSourceOrAttemptCheckOnStart,
        "SI1_block_start_on_mismatch",
    ),
    (
        Mutation::SkipPinCheckOnResume,
        "SI1_block_start_on_mismatch",
    ),
    (
        Mutation::StartWithoutSelectedInputCap,
        "SI1_block_start_on_mismatch",
    ),
    (
        Mutation::SkipShownAckOnApprove,
        "SI1_block_start_on_mismatch",
    ),
    (
        Mutation::SkipPinCheckInIsDone,
        "SI2_late_done_does_not_open_dependent",
    ),
    (
        Mutation::HaltWholePlanOnInvalidation,
        "SI3_invalidation_keeps_independent_running",
    ),
];

const GOALS: [(&str, fn(&State) -> bool); 6] = [
    ("valid_dev_a_and_after_a_complete", |s| {
        s.dev_done_while_valid && s.dep_phase == DepPhase::Done
    }),
    ("mismatch_blocks_start_holds_dev_a", |s| {
        s.dev_phase == DevPhase::Held && !s.dev_launched && s.fault_injected
    }),
    ("missing_cap_holds_dev_a", |s| {
        s.config_locked && !s.af_cap && s.dev_phase == DevPhase::Held && !s.dev_launched
    }),
    ("invalidated_late_done_recorded_but_after_a_blocked", |s| {
        s.dev_late_done_seen
            && s.dev_history_recorded
            && !s.dev_is_done
            && s.dep_phase == DepPhase::Waiting
    }),
    ("dev_a_held_while_indep_b_completes", |s| {
        s.dev_phase == DevPhase::Held && s.indep_phase == IndepPhase::Done
    }),
    ("done_before_invalidation_preserved", |s| {
        s.dev_done_while_valid && s.dev_is_done && s.fault_injected
    }),
];

fn init() -> State {
    State {
        config_locked: false,
        shown_ack: true,
        af_cap: true,
        plan_approved: false,
        plan_rejected: false,
        fault_injected: false,
        paused_once: false,
        current: EXPECTED,
        pin: None,
        dev_phase: DevPhase::Waiting,
        dev_launched: false,
        dev_is_done: false,
        dev_done_while_valid: false,
        dev_invalidated_before_done: false,
        dev_history_recorded: false,
        dev_late_done_seen: false,
        dev_started_with_mismatch: false,
        dev_started_without_cap: false,
        dev_started_without_shown: false,
        dep_phase: DepPhase::Waiting,
        indep_phase: IndepPhase::Waiting,
    }
}

fn fingerprint_ok(a: Snapshot, b: Snapshot) -> bool {
    a.content_sha == b.content_sha && a.content_valid && b.content_valid
}

fn source_and_attempt_ok(a: Snapshot, b: Snapshot) -> bool {
    a.project_ok
        && b.project_ok
        && a.plan_sha == b.plan_sha
        && a.source_slice_ok
        && b.source_slice_ok
        && a.source_attempt == b.source_attempt
        && a.choice_result_ok
        && b.choice_result_ok
}

fn pin_matches(a: Snapshot, b: Snapshot) -> bool {
    source_and_attempt_ok(a, b) && fingerprint_ok(a, b)
}

fn check_state(s: &State) -> Option<&'static str> {
    if s.dev_started_with_mismatch || s.dev_started_without_cap || s.dev_started_without_shown {
        return Some("SI1_block_start_on_mismatch");
    }
    if (s.dev_is_done && s.dev_invalidated_before_done)
        || (s.dep_phase != DepPhase::Waiting && s.dev_invalidated_before_done)
    {
        return Some("SI2_late_done_does_not_open_dependent");
    }
    if s.indep_phase == IndepPhase::StoppedByInvalidation {
        return Some("SI3_invalidation_keeps_independent_running");
    }
    if s.dev_done_while_valid && !s.dev_is_done {
        return Some("SI4_valid_completion_preserved");
    }
    None
}

fn push(out: &mut Vec<Step<State>>, kind: StepKind, label: &'static str, next: State) {
    let target = match check_state(&next) {
        Some(prop) => Outcome::Viol(prop),
        None => Outcome::State(next),
    };
    out.push(Step {
        label: label.to_string(),
        kind,
        target,
    });
}

fn hold_dev(s: &mut State, m: Mutation) {
    s.dev_phase = DevPhase::Held;
    if !s.dev_done_while_valid && (s.fault_injected || !pin_matches(s.current, EXPECTED)) {
        s.dev_invalidated_before_done = true;
    }
    if m == Mutation::HaltWholePlanOnInvalidation && s.indep_phase != IndepPhase::Done {
        s.indep_phase = IndepPhase::StoppedByInvalidation;
    }
}

fn can_enter_start(s: &State, target: Snapshot, m: Mutation) -> bool {
    let fp_ok = fingerprint_ok(s.current, target) || m == Mutation::SkipFingerprintCheckOnStart;
    let src_ok =
        source_and_attempt_ok(s.current, target) || m == Mutation::SkipSourceOrAttemptCheckOnStart;
    let cap_ok = s.af_cap || m == Mutation::StartWithoutSelectedInputCap;
    fp_ok && src_ok && cap_ok
}

fn can_resume(s: &State, target: Snapshot, m: Mutation) -> bool {
    let cap_ok = s.af_cap || m == Mutation::StartWithoutSelectedInputCap;
    let pin_ok = pin_matches(s.current, target) || m == Mutation::SkipPinCheckOnResume;
    cap_ok && pin_ok
}

fn environment(s: &State, out: &mut Vec<Step<State>>) {
    if !s.config_locked {
        for shown_ack in [true, false] {
            for af_cap in [true, false] {
                let mut next = *s;
                next.config_locked = true;
                next.shown_ack = shown_ack;
                next.af_cap = af_cap;
                push(out, StepKind::Env, "configure_plan_and_af", next);
            }
        }
        return;
    }
    if !s.fault_injected && s.plan_approved && s.dev_phase != DevPhase::Held {
        let mut digest = *s;
        digest.fault_injected = true;
        digest.current.content_sha = 2;
        if !digest.dev_done_while_valid && digest.pin.is_some() {
            digest.dev_invalidated_before_done = true;
        }
        push(out, StepKind::Env, "fault_content_sha_changed", digest);

        let mut attempt = *s;
        attempt.fault_injected = true;
        attempt.current.source_attempt = 2;
        if !attempt.dev_done_while_valid && attempt.pin.is_some() {
            attempt.dev_invalidated_before_done = true;
        }
        push(out, StepKind::Env, "fault_source_attempt_changed", attempt);

        let mut slice_plan = *s;
        slice_plan.fault_injected = true;
        slice_plan.current.source_slice_ok = false;
        slice_plan.current.plan_sha = 2;
        if !slice_plan.dev_done_while_valid && slice_plan.pin.is_some() {
            slice_plan.dev_invalidated_before_done = true;
        }
        push(
            out,
            StepKind::Env,
            "fault_slice_or_plan_changed",
            slice_plan,
        );

        let mut choice_bad = *s;
        choice_bad.fault_injected = true;
        choice_bad.current.choice_result_ok = false;
        choice_bad.current.content_valid = false;
        if !choice_bad.dev_done_while_valid && choice_bad.pin.is_some() {
            choice_bad.dev_invalidated_before_done = true;
        }
        push(
            out,
            StepKind::Env,
            "fault_choice_or_secret_invalid",
            choice_bad,
        );
    }
    if s.dev_phase == DevPhase::Running && !s.paused_once {
        let mut next = *s;
        next.dev_phase = DevPhase::Paused;
        next.paused_once = true;
        push(out, StepKind::Env, "pause_dev_a", next);
    }
    if s.dev_launched
        && !s.dev_done_while_valid
        && !s.dev_late_done_seen
        && matches!(
            s.dev_phase,
            DevPhase::Running | DevPhase::Paused | DevPhase::Held
        )
    {
        let mut next = *s;
        let matches_pin = next.pin.is_some_and(|p| pin_matches(next.current, p));
        if matches_pin && !next.dev_invalidated_before_done && next.dev_phase == DevPhase::Running {
            next.dev_phase = DevPhase::Done;
            next.dev_is_done = true;
            next.dev_done_while_valid = true;
            push(out, StepKind::Env, "run_done_valid", next);
        } else {
            next.dev_late_done_seen = true;
            next.dev_history_recorded = true;
            if next.dev_phase != DevPhase::Held {
                next.dev_phase = DevPhase::Held;
            }
            push(out, StepKind::Env, "late_run_done_invalidated", next);
        }
    }
}

fn program(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    if !s.config_locked {
        return;
    }
    if !s.plan_approved && !s.plan_rejected {
        let mut next = *s;
        if s.shown_ack || m == Mutation::SkipShownAckOnApprove {
            next.plan_approved = true;
            push(out, StepKind::Prog, "approve_plan", next);
        } else {
            next.plan_rejected = true;
            push(
                out,
                StepKind::Prog,
                "reject_selected_inputs_not_shown",
                next,
            );
        }
        return;
    }
    if s.plan_rejected {
        return;
    }

    if s.dev_phase == DevPhase::Waiting {
        let mut next = *s;
        if can_enter_start(s, EXPECTED, m) {
            next.pin = Some(s.current);
            next.dev_phase = DevPhase::Claimed;
            if !pin_matches(s.current, EXPECTED) {
                next.dev_started_with_mismatch = true;
            }
            if !s.af_cap {
                next.dev_started_without_cap = true;
            }
            if !s.shown_ack {
                next.dev_started_without_shown = true;
            }
            push(out, StepKind::Prog, "claim_pm_work_run", next);
        } else {
            hold_dev(&mut next, m);
            push(out, StepKind::Prog, "hold_dev_a_on_claim", next);
        }
    } else if s.dev_phase == DevPhase::Claimed {
        let mut next = *s;
        let pinned = s.pin.unwrap_or(EXPECTED);
        if can_enter_start(s, pinned, m) {
            next.dev_phase = DevPhase::Running;
            next.dev_launched = true;
            if !pin_matches(s.current, pinned) || !pin_matches(s.current, EXPECTED) {
                next.dev_started_with_mismatch = true;
            }
            if !s.af_cap {
                next.dev_started_without_cap = true;
            }
            push(out, StepKind::Prog, "af_start_dev_a", next);
        } else {
            hold_dev(&mut next, m);
            push(out, StepKind::Prog, "hold_dev_a_before_start", next);
        }
    } else if s.dev_phase == DevPhase::Paused {
        let mut next = *s;
        let pinned = s.pin.unwrap_or(EXPECTED);
        if can_resume(s, pinned, m) {
            next.dev_phase = DevPhase::Running;
            if !pin_matches(s.current, pinned) || !pin_matches(s.current, EXPECTED) {
                next.dev_started_with_mismatch = true;
            }
            push(out, StepKind::Prog, "af_resume_dev_a", next);
        } else {
            hold_dev(&mut next, m);
            push(out, StepKind::Prog, "hold_dev_a_on_resume", next);
        }
    } else if s.dev_phase == DevPhase::Running && s.dev_invalidated_before_done {
        let mut next = *s;
        hold_dev(&mut next, m);
        push(out, StepKind::Prog, "hold_dev_a_on_invalidation", next);
    }

    if s.dev_late_done_seen && !s.dev_is_done && m == Mutation::SkipPinCheckInIsDone {
        let mut next = *s;
        next.dev_is_done = true;
        push(out, StepKind::Prog, "is_done_accepts_late_done", next);
    }

    if s.dep_phase == DepPhase::Waiting && s.dev_is_done {
        let mut next = *s;
        next.dep_phase = DepPhase::Started;
        push(out, StepKind::Prog, "start_after_a", next);
    } else if s.dep_phase == DepPhase::Started {
        let mut next = *s;
        next.dep_phase = DepPhase::Done;
        push(out, StepKind::Prog, "finish_after_a", next);
    }

    if s.indep_phase == IndepPhase::Waiting {
        let mut next = *s;
        next.indep_phase = IndepPhase::Running;
        push(out, StepKind::Prog, "start_indep_b", next);
    } else if s.indep_phase == IndepPhase::Running {
        let mut next = *s;
        next.indep_phase = IndepPhase::Done;
        push(out, StepKind::Prog, "finish_indep_b", next);
    }
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let mut out = Vec::new();
    environment(s, &mut out);
    program(s, *m, &mut out);
    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let mut out = Vec::new();
    if s.plan_approved && matches!(s.indep_phase, IndepPhase::Waiting | IndepPhase::Running) {
        out.push("SI3_invalidation_keeps_independent_running");
    }
    out
}

fn run(mutation: Mutation) -> ExploreResult<State> {
    let no_class: Option<fn(&State) -> &'static str> = None;
    let no_terminal: Option<fn(&State) -> bool> = None;
    explore(
        init(),
        &mutation,
        false,
        transitions,
        sinks,
        no_class,
        no_terminal,
    )
}

fn failures(res: &ExploreResult<State>) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = res
        .viol
        .iter()
        .map(|(property, (_, state, label))| {
            let mut steps = trace(&res.parent, *state);
            steps.push(label.clone());
            (property.clone(), steps)
        })
        .chain(
            res.bad
                .iter()
                .map(|(property, (_, state))| (property.clone(), trace(&res.parent, *state))),
        )
        .collect();
    out.sort();
    out
}

pub fn check(show_trace: bool) {
    println!("== #4833: 같은 계획의 선택 결과 전달 모델 ==");
    let base = run(Mutation::None);
    for (property, steps) in failures(&base) {
        println!("반례 {property}: {}", steps.join(" -> "));
    }
    assert!(
        base.viol.is_empty() && base.bad.is_empty(),
        "selected_inputs counterexample"
    );
    assert!(base.cycle.is_none(), "selected_inputs progress cycle");
    println!(
        "선택 결과 전달 모델  상태 {}  전이 {}  반례 0  순환 0",
        base.states, base.transitions
    );
    for (name, matches_goal) in &GOALS {
        assert!(
            base.state_table.iter().any(matches_goal),
            "selected_inputs unreachable: {name}"
        );
        println!("  도달 {name}");
    }
    println!(
        "선택 결과 전달 도달 가능성: {} / {}",
        GOALS.len(),
        GOALS.len()
    );
    let mut missed = 0;
    for (mutation, expected) in MUTATIONS {
        let found = failures(&run(mutation));
        let Some((_, steps)) = found.iter().find(|(property, _)| property == expected) else {
            println!("  놓침 {mutation:?} -> {expected}");
            missed += 1;
            continue;
        };
        println!("  {mutation:?} -> {expected}");
        if show_trace {
            println!("    {}", steps.join(" -> "));
        }
    }
    assert_eq!(missed, 0, "selected_inputs missed mutation");
    println!(
        "선택 결과 전달 변이 검출: {} / {}",
        MUTATIONS.len(),
        MUTATIONS.len()
    );
}
