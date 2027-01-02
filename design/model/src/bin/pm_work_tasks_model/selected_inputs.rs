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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    config_locked: bool,
    shown_ack: bool,
    af_cap: bool,
    plan_approved: bool,
    plan_rejected: bool,
    plan_halted: bool,
    fault_injected: bool,
    fault_after_done: bool,
    source_recovered: bool,
    paused_once: bool,
    current: Snapshot,
    dev_attempt: u8,
    dev_pin: Option<Snapshot>,
    dev_pin_attempt: u8,
    prev_attempt_launched: bool,
    prev_attempt_late_done: bool,
    dev_phase: DevPhase,
    dev_launched: bool,
    ledger_run_done: bool,
    ledger_run_attempt: u8,
    done_confirmed_valid: bool,
    done_from_paused: bool,
    dev_is_done: bool,
    dev_invalidated_before_done: bool,
    attempt1_history_recorded: bool,
    attempt2_history_recorded: bool,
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
    SkipRecheckBeforeAfStart,
    SkipPinCheckOnResume,
    StartWithoutSelectedInputCap,
    SkipShownAckOnApprove,
    SkipPinCheckInIsDone,
    HaltWholePlanOnInvalidation,
    DropValidDoneOnLaterInvalidation,
    CopyStalePinOnRetry,
    OldAttemptDoneCompletesNewAttempt,
    RejectPausedValidDone,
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

const MUTATIONS: [(Mutation, &str); 12] = [
    (
        Mutation::SkipFingerprintCheckOnStart,
        "SI1_block_start_on_mismatch",
    ),
    (
        Mutation::SkipSourceOrAttemptCheckOnStart,
        "SI1_block_start_on_mismatch",
    ),
    (
        Mutation::SkipRecheckBeforeAfStart,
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
    (
        Mutation::DropValidDoneOnLaterInvalidation,
        "SI4_valid_completion_preserved",
    ),
    (Mutation::CopyStalePinOnRetry, "SI5_retry_isolates_attempts"),
    (
        Mutation::OldAttemptDoneCompletesNewAttempt,
        "SI5_retry_isolates_attempts",
    ),
    (
        Mutation::RejectPausedValidDone,
        "SI_liveness_valid_dev_progress",
    ),
];

const GOALS: [(&str, fn(&State) -> bool); 10] = [
    ("valid_dev_a_and_after_a_complete", |s| {
        s.done_confirmed_valid && s.dev_is_done && s.dep_phase == DepPhase::Done
    }),
    ("paused_valid_done_completes", |s| {
        s.done_from_paused && s.done_confirmed_valid && s.dev_is_done
    }),
    ("mismatch_blocks_start_holds_dev_a", |s| {
        s.dev_phase == DevPhase::Held && !s.dev_launched && s.fault_injected
    }),
    ("missing_cap_holds_dev_a", |s| {
        s.config_locked && !s.af_cap && s.dev_phase == DevPhase::Held && !s.dev_launched
    }),
    ("invalidated_late_done_recorded_but_after_a_blocked", |s| {
        s.dev_invalidated_before_done
            && s.ledger_run_done
            && s.attempt1_history_recorded
            && !s.dev_is_done
            && s.dep_phase == DepPhase::Waiting
    }),
    ("dev_a_held_while_indep_b_completes", |s| {
        s.dev_phase == DevPhase::Held && s.indep_phase == IndepPhase::Done
    }),
    ("done_before_invalidation_preserved", |s| {
        s.done_confirmed_valid && s.dev_is_done && s.fault_after_done
    }),
    ("retry_attempt_two_isolates_stale_done", |s| {
        s.dev_attempt == 2
            && s.prev_attempt_late_done
            && s.attempt1_history_recorded
            && !s.dev_is_done
    }),
    ("retry_before_prev_done_isolates_late_done", |s| {
        s.dev_attempt == 2
            && s.dev_phase == DevPhase::Waiting
            && s.prev_attempt_late_done
            && s.attempt1_history_recorded
            && !s.dev_is_done
    }),
    ("retry_attempt_2_completes", |s| {
        s.dev_attempt == 2 && s.done_confirmed_valid && s.dev_is_done
    }),
];

fn init() -> State {
    State {
        config_locked: false,
        shown_ack: true,
        af_cap: true,
        plan_approved: false,
        plan_rejected: false,
        plan_halted: false,
        fault_injected: false,
        fault_after_done: false,
        source_recovered: false,
        paused_once: false,
        current: EXPECTED,
        dev_attempt: 1,
        dev_pin: None,
        dev_pin_attempt: 0,
        prev_attempt_launched: false,
        prev_attempt_late_done: false,
        dev_phase: DevPhase::Waiting,
        dev_launched: false,
        ledger_run_done: false,
        ledger_run_attempt: 0,
        done_confirmed_valid: false,
        done_from_paused: false,
        dev_is_done: false,
        dev_invalidated_before_done: false,
        attempt1_history_recorded: false,
        attempt2_history_recorded: false,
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

fn snapshot_equals_expected_independent(s: Snapshot) -> bool {
    s.project_ok
        && s.plan_sha == 1
        && s.source_slice_ok
        && s.source_attempt == 1
        && s.choice_result_ok
        && s.content_sha == 1
        && s.content_valid
}

fn view_is_done(s: &State, m: Mutation) -> bool {
    if m == Mutation::DropValidDoneOnLaterInvalidation
        && s.fault_after_done
        && s.done_confirmed_valid
    {
        return false;
    }
    if s.done_confirmed_valid {
        return true;
    }
    if m == Mutation::SkipPinCheckInIsDone
        && s.ledger_run_done
        && s.ledger_run_attempt == s.dev_attempt
    {
        return true;
    }
    if m == Mutation::OldAttemptDoneCompletesNewAttempt
        && s.dev_attempt == 2
        && s.prev_attempt_late_done
    {
        return true;
    }
    false
}

fn check_state(s: &State) -> Option<&'static str> {
    let pin_violates_expected = s
        .dev_pin
        .is_some_and(|p| !snapshot_equals_expected_independent(p));
    if (s.plan_approved && !s.shown_ack)
        || s.dev_started_with_mismatch
        || s.dev_started_without_cap
        || s.dev_started_without_shown
        || pin_violates_expected
        || (s.dev_launched && (!s.shown_ack || !s.af_cap || s.dev_pin.is_none()))
    {
        return Some("SI1_block_start_on_mismatch");
    }
    if (s.dev_is_done && s.dev_invalidated_before_done)
        || (s.dep_phase != DepPhase::Waiting && !s.done_confirmed_valid)
        || (s.done_confirmed_valid
            && s.dev_pin
                .is_none_or(|p| !snapshot_equals_expected_independent(p)))
    {
        return Some("SI2_late_done_does_not_open_dependent");
    }
    if s.done_confirmed_valid && !s.dev_is_done {
        return Some("SI4_valid_completion_preserved");
    }
    if (s.dev_phase == DevPhase::Waiting && s.dev_pin.is_some())
        || (s.dev_pin.is_some() && s.dev_pin_attempt != s.dev_attempt)
        || (s.dev_attempt == 2
            && s.prev_attempt_late_done
            && !s.done_confirmed_valid
            && (s.dev_is_done || s.dep_phase != DepPhase::Waiting))
    {
        return Some("SI5_retry_isolates_attempts");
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

fn inject_fault(s: &State, out: &mut Vec<Step<State>>, label: &'static str, mut next: State) {
    next.fault_injected = true;
    if next.done_confirmed_valid {
        next.fault_after_done = true;
    } else if next.dev_pin.is_some() {
        next.dev_invalidated_before_done = true;
    }
    if next != *s {
        push(out, StepKind::Env, label, next);
    }
}

fn hold_dev(s: &mut State, m: Mutation) {
    s.dev_phase = DevPhase::Held;
    if !s.done_confirmed_valid && (s.fault_injected || !pin_matches(s.current, EXPECTED)) {
        s.dev_invalidated_before_done = true;
    }
    if m == Mutation::HaltWholePlanOnInvalidation {
        s.plan_halted = true;
    }
}

fn current_attempt_history_recorded(s: &State) -> bool {
    if s.dev_attempt == 1 {
        s.attempt1_history_recorded
    } else {
        s.attempt2_history_recorded
    }
}

fn mark_attempt_history(s: &mut State, attempt: u8) {
    if attempt == 1 {
        s.attempt1_history_recorded = true;
    } else {
        s.attempt2_history_recorded = true;
    }
}

fn can_enter_claim(s: &State, target: Snapshot, m: Mutation) -> bool {
    let fp_ok = fingerprint_ok(s.current, target) || m == Mutation::SkipFingerprintCheckOnStart;
    let src_ok =
        source_and_attempt_ok(s.current, target) || m == Mutation::SkipSourceOrAttemptCheckOnStart;
    let cap_ok = s.af_cap || m == Mutation::StartWithoutSelectedInputCap;
    fp_ok && src_ok && cap_ok
}

fn can_enter_af_start(s: &State, target: Snapshot, m: Mutation) -> bool {
    if m == Mutation::SkipRecheckBeforeAfStart {
        return s.af_cap;
    }
    can_enter_claim(s, target, m)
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
        let mut proj = *s;
        proj.current.project_ok = false;
        inject_fault(s, out, "fault_project_mismatch", proj);

        let mut plan = *s;
        plan.current.plan_sha = 2;
        inject_fault(s, out, "fault_plan_sha_changed", plan);

        let mut slice = *s;
        slice.current.source_slice_ok = false;
        inject_fault(s, out, "fault_source_slice_mismatch", slice);

        let mut attempt = *s;
        attempt.current.source_attempt = 2;
        inject_fault(s, out, "fault_source_attempt_changed", attempt);

        let mut choice = *s;
        choice.current.choice_result_ok = false;
        inject_fault(s, out, "fault_choice_result_mismatch", choice);

        let mut digest = *s;
        digest.current.content_sha = 2;
        inject_fault(s, out, "fault_content_sha_changed", digest);

        let mut content = *s;
        content.current.content_valid = false;
        inject_fault(s, out, "fault_content_invalid_or_secret", content);
    }
    if s.dev_attempt == 2
        && s.fault_injected
        && !s.source_recovered
        && s.dev_phase == DevPhase::Waiting
        && !s.done_confirmed_valid
    {
        let mut next = *s;
        next.current = EXPECTED;
        next.source_recovered = true;
        push(out, StepKind::Env, "recover_source_for_attempt_2", next);
    }
    if s.dev_phase == DevPhase::Running && !s.paused_once && !s.ledger_run_done {
        let mut next = *s;
        next.dev_phase = DevPhase::Paused;
        next.paused_once = true;
        push(out, StepKind::Env, "pause_dev_a", next);
    }
    if s.dev_launched
        && !s.ledger_run_done
        && matches!(
            s.dev_phase,
            DevPhase::Running | DevPhase::Paused | DevPhase::Held
        )
    {
        let mut next = *s;
        next.ledger_run_done = true;
        next.ledger_run_attempt = s.dev_attempt;
        push(out, StepKind::Env, "ledger_run_done", next);
    }
    if s.dev_attempt == 2 && s.prev_attempt_launched && !s.prev_attempt_late_done {
        let mut next = *s;
        next.prev_attempt_late_done = true;
        push(out, StepKind::Env, "prev_attempt_late_run_done", next);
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

    let next_is_done = view_is_done(s, m);
    if next_is_done != s.dev_is_done {
        let mut next = *s;
        next.dev_is_done = next_is_done;
        push(out, StepKind::Prog, "evaluate_is_done_view", next);
    }

    if s.ledger_run_done
        && s.ledger_run_attempt == s.dev_attempt
        && !s.done_confirmed_valid
        && !current_attempt_history_recorded(s)
    {
        let mut next = *s;
        let matches_pin = next.dev_pin.is_some_and(|p| pin_matches(next.current, p));
        let phase_allows_done = if m == Mutation::RejectPausedValidDone {
            next.dev_phase == DevPhase::Running
        } else {
            matches!(next.dev_phase, DevPhase::Running | DevPhase::Paused)
        };
        if matches_pin && !next.dev_invalidated_before_done && phase_allows_done {
            if next.dev_phase == DevPhase::Paused {
                next.done_from_paused = true;
            }
            next.dev_phase = DevPhase::Done;
            next.done_confirmed_valid = true;
            next.dev_is_done = view_is_done(&next, m);
            push(out, StepKind::Prog, "confirm_valid_run_done", next);
        } else {
            mark_attempt_history(&mut next, s.dev_attempt);
            if next.dev_phase != DevPhase::Held {
                hold_dev(&mut next, m);
            }
            next.dev_is_done = view_is_done(&next, m);
            push(out, StepKind::Prog, "record_invalidated_run_done", next);
        }
    }

    if s.dev_attempt == 2 && s.prev_attempt_late_done && !s.attempt1_history_recorded {
        let mut next = *s;
        mark_attempt_history(&mut next, 1);
        next.dev_is_done = view_is_done(&next, m);
        push(out, StepKind::Prog, "record_prev_attempt_late_done", next);
    }

    if s.dev_phase == DevPhase::Waiting {
        let mut next = *s;
        if can_enter_claim(s, EXPECTED, m) {
            next.dev_pin = Some(s.current);
            next.dev_pin_attempt = s.dev_attempt;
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
        let pinned = s.dev_pin.unwrap_or(EXPECTED);
        if can_enter_af_start(s, pinned, m) {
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
    } else if s.dev_phase == DevPhase::Paused && !s.ledger_run_done {
        let mut next = *s;
        let pinned = s.dev_pin.unwrap_or(EXPECTED);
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
    } else if s.dev_phase == DevPhase::Running
        && s.dev_invalidated_before_done
        && !s.ledger_run_done
    {
        let mut next = *s;
        hold_dev(&mut next, m);
        push(out, StepKind::Prog, "hold_dev_a_on_invalidation", next);
    } else if s.dev_phase == DevPhase::Held
        && s.dev_attempt == 1
        && !s.done_confirmed_valid
        && s.dev_launched
    {
        let mut next = *s;
        next.prev_attempt_launched = s.dev_launched;
        if s.ledger_run_done {
            next.prev_attempt_late_done = true;
        }
        next.dev_attempt = 2;
        next.dev_phase = DevPhase::Waiting;
        next.dev_launched = false;
        next.ledger_run_done = false;
        next.ledger_run_attempt = 0;
        next.dev_invalidated_before_done = false;
        next.dev_is_done = false;
        next.paused_once = false;
        if m == Mutation::CopyStalePinOnRetry {
            next.dev_pin = s.dev_pin;
            next.dev_pin_attempt = s.dev_pin_attempt;
        } else {
            next.dev_pin = None;
            next.dev_pin_attempt = 0;
        }
        push(out, StepKind::Prog, "retry_dev_a_attempt_2", next);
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

    if !s.plan_halted {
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
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let mut out = Vec::new();
    environment(s, &mut out);
    program(s, *m, &mut out);
    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let mut out = Vec::new();
    if s.plan_approved
        && !s.plan_rejected
        && matches!(s.indep_phase, IndepPhase::Waiting | IndepPhase::Running)
    {
        out.push("SI3_invalidation_keeps_independent_running");
    }
    if s.plan_approved
        && !s.plan_rejected
        && s.shown_ack
        && s.af_cap
        && !s.fault_injected
        && matches!(
            s.dev_phase,
            DevPhase::Waiting | DevPhase::Claimed | DevPhase::Paused | DevPhase::Held
        )
    {
        out.push("SI_liveness_valid_dev_progress");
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
