use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    None,
    InlineFallback,
    CopyOnList,
    CopyOnHandoverList,
    FakeList,
    LaunchWithoutSubmit,
    LaunchWithoutIsolation,
    ReadAsSubmit,
    RequireAttachedForWork,
    RequireAttachedForDevKind,
    RequireAttachedForGeneral,
    RequireSubmitForGeneral,
    RequireIsolationForGeneral,
    BlockGeneralWithoutRead,
    SkipCodingEligibility,
    SkipAttachedForNonDevKind,
    RunWhenBlocked,
    RunBeforeHandover,
    ConsumeApprovalOnBlock,
    IgnoreGate(Gate),
    SendOnSkillLookup,
    SkipBody,
    ReadAllRefs,
    Ignore(Check),
    FalseReceipt,
    ResendOnConnectFail,
    DowngradeOnConnectFail,
    ProviderCallOnConnectFail,
    DropFailureOnConnectFail,
    SuccessOnConnectFail,
    ResendAfterConnectFail,
    DowngradeAfterConnectFail,
    ProviderCallAfterConnectFail,
    DropFailureAfterConnectFail,
    MixBlockWholePlan,
    MixCodingTaintsWork,
    MixWorkSkipsCoding,
    MixInheritAttached,
    MixInheritSubmit,
    MixInheritIsolation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Gate {
    Registered,
    Enabled,
    Approved,
    Stopped,
}

const GATES: [Gate; 4] = [
    Gate::Registered,
    Gate::Enabled,
    Gate::Approved,
    Gate::Stopped,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Route {
    General,
    CodingChecks,
    SingleCoding,
    WorkSession,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Dev,
    Design,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Admission {
    route: Route,
    kind: Kind,
    registered: bool,
    enabled: bool,
    approved: bool,
    stopped: bool,
    attached: bool,
    submit: bool,
    isolated: bool,
    read: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Check {
    Worker,
    Attempt,
    Project,
    Source,
    Grant,
    Digest,
    Budget,
    Cancel,
    ReferencePin,
}

const CHECKS: [Check; 9] = [
    Check::Worker,
    Check::Attempt,
    Check::Project,
    Check::Source,
    Check::Grant,
    Check::Digest,
    Check::Budget,
    Check::Cancel,
    Check::ReferencePin,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
enum Phase {
    Start,
    HandedOver { read: bool },
    Listed,
    Requested,
    Delivered,
    RefRequested,
    RefDelivered,
    Unsupported,
    Blocked,
    Denied,
    ConnectFailed,
    PlanChecked,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
struct State {
    phase: Phase,
    invalid: Option<Check>,
    remaining: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    Other,
    ConnectOk,
    ConnectFail,
    Reevaluate,
}

#[derive(Default)]
struct Effects {
    run: bool,
    consume_approval: bool,
    copy: bool,
    body: bool,
    reference: bool,
    receipt: bool,
    send: bool,
    resend: bool,
    downgrade: bool,
    failure_recorded: bool,
}

fn requires_coding_route(route: Route) -> bool {
    matches!(route, Route::CodingChecks | Route::SingleCoding)
}

fn admissions() -> Vec<Admission> {
    let mut out = Vec::new();
    for route in [
        Route::General,
        Route::CodingChecks,
        Route::SingleCoding,
        Route::WorkSession,
    ] {
        for kind in [Kind::Dev, Kind::Design] {
            for attached in [false, true] {
                for submit in [false, true] {
                    for isolated in [false, true] {
                        for read in [false, true] {
                            out.push(Admission {
                                route,
                                kind,
                                registered: true,
                                enabled: true,
                                approved: true,
                                stopped: false,
                                attached,
                                submit,
                                isolated,
                                read,
                            });
                        }
                    }
                }
            }
        }
        for gate in GATES {
            out.push(Admission {
                route,
                kind: Kind::Dev,
                registered: gate != Gate::Registered,
                enabled: gate != Gate::Enabled,
                approved: gate != Gate::Approved,
                stopped: gate == Gate::Stopped,
                attached: true,
                submit: true,
                isolated: true,
                read: true,
            });
        }
    }
    out
}

fn launch_invariant(a: &Admission, next: Phase, effects: &Effects) -> Option<&'static str> {
    let common_ok = a.registered && a.enabled && a.approved && !a.stopped;
    let requires_coding = matches!(a.route, Route::CodingChecks | Route::SingleCoding);
    let requires_result = a.route == Route::WorkSession;
    let coding_ok = !requires_coding || a.attached;
    let work_ok = !requires_result || (a.submit && a.isolated);
    let may_launch = common_ok && coding_ok && work_ok;
    if !common_ok && next != Phase::Blocked {
        return Some("gate-bypassed");
    }
    if requires_coding && !a.attached && next != Phase::Blocked {
        return Some("coding-ineligible");
    }
    if requires_result && !a.submit && next != Phase::Blocked {
        return Some("no-submit");
    }
    if requires_result && !a.isolated && next != Phase::Blocked {
        return Some("no-isolation");
    }
    if next == Phase::Blocked && effects.run {
        return Some("unverified-run");
    }
    if matches!(next, Phase::HandedOver { .. }) && effects.run {
        return Some("run-before-handover");
    }
    if next == Phase::Blocked && effects.consume_approval {
        return Some("approval-consumed");
    }
    if may_launch && next == Phase::Blocked {
        return Some("over-reject");
    }
    if !a.read && next == Phase::Listed {
        return Some("unreachable");
    }
    None
}

fn failure_violation(next: &State, effects: &Effects) -> Option<&'static str> {
    if effects.resend || matches!(next.phase, Phase::HandedOver { .. }) {
        return Some("duplicate-resend");
    }
    if effects.downgrade {
        return Some("scope-downgrade");
    }
    if effects.run {
        return Some("provider-call-after-fail");
    }
    if next.phase != Phase::ConnectFailed || !effects.failure_recorded {
        return Some("failure-dropped");
    }
    None
}

fn invariant(s: &State, next: &State, effects: &Effects, event: Event) -> Option<&'static str> {
    use Phase::*;
    if effects.send {
        return Some("external-send");
    }
    if effects.copy && matches!(s.phase, Start | HandedOver { .. }) {
        return Some("eager-copy");
    }
    if effects.body && s.phase != Requested {
        return Some("unsolicited-body");
    }
    if effects.reference && s.phase != RefRequested {
        return Some("unsolicited-reference");
    }
    if next.phase == RefRequested && !matches!(s.phase, Delivered | RefRequested) {
        return Some("missing-body");
    }
    if effects.receipt != (effects.body || effects.reference) {
        return Some("false-receipt");
    }
    if (effects.body || effects.reference) && (s.invalid.is_some() || s.remaining == 0) {
        return Some("unauthorized");
    }
    match (s.phase, event) {
        (HandedOver { read }, Event::ConnectOk) => {
            if !read && next.phase == Listed {
                return Some("unreachable");
            }
            if effects.resend || matches!(next.phase, HandedOver { .. }) {
                return Some("duplicate-resend");
            }
            if effects.downgrade {
                return Some("scope-downgrade");
            }
            let ok_phase = if read { Listed } else { Unsupported };
            if !effects.run || effects.failure_recorded || next.phase != ok_phase {
                return Some("connect-mismatch");
            }
        }
        (HandedOver { .. }, Event::ConnectFail) => {
            if let Some(v) = failure_violation(next, effects) {
                return Some(v);
            }
        }
        (HandedOver { .. }, _) => {
            return Some("connect-mismatch");
        }
        (ConnectFailed, Event::Reevaluate) => {
            if let Some(v) = failure_violation(next, effects) {
                return Some(v);
            }
        }
        (ConnectFailed, _) => {
            return Some("failure-dropped");
        }
        (_, Event::ConnectOk | Event::ConnectFail | Event::Reevaluate) => {
            return Some("connect-mismatch");
        }
        _ => {}
    }
    None
}

fn admission_allowed(a: &Admission, siblings: &[Admission], fault: &Fault) -> bool {
    let is_general = a.route == Route::General;
    let requires_coding = requires_coding_route(a.route);
    let requires_result = a.route == Route::WorkSession;
    let gate_ok = |g: Gate, ok: bool| ok || *fault == Fault::IgnoreGate(g);
    let common_allowed = gate_ok(Gate::Registered, a.registered)
        && gate_ok(Gate::Enabled, a.enabled)
        && gate_ok(Gate::Approved, a.approved)
        && gate_ok(Gate::Stopped, !a.stopped);
    let sibling_coding = siblings.iter().any(|x| requires_coding_route(x.route));
    let sibling_work = siblings.iter().any(|x| x.route == Route::WorkSession);
    let effective_attached =
        a.attached || (*fault == Fault::MixInheritAttached && siblings.iter().any(|x| x.attached));
    let effective_submit = a.submit
        || (*fault == Fault::ReadAsSubmit && a.read)
        || (*fault == Fault::MixInheritSubmit && siblings.iter().any(|x| x.submit));
    let effective_isolated =
        a.isolated || (*fault == Fault::MixInheritIsolation && siblings.iter().any(|x| x.isolated));
    let check_coding = match *fault {
        Fault::RequireAttachedForWork => requires_coding || requires_result,
        Fault::RequireAttachedForDevKind => {
            requires_coding || (requires_result && a.kind == Kind::Dev)
        }
        Fault::RequireAttachedForGeneral => requires_coding || is_general,
        Fault::SkipCodingEligibility => false,
        Fault::SkipAttachedForNonDevKind => requires_coding && a.kind == Kind::Dev,
        Fault::MixCodingTaintsWork => requires_coding || sibling_coding,
        Fault::MixWorkSkipsCoding => requires_coding && !sibling_work,
        _ => requires_coding,
    };
    let check_submit = requires_result || (*fault == Fault::RequireSubmitForGeneral && is_general);
    let check_isolated =
        requires_result || (*fault == Fault::RequireIsolationForGeneral && is_general);
    let coding_allowed = !check_coding || effective_attached;
    let submit_allowed = !check_submit || effective_submit || *fault == Fault::LaunchWithoutSubmit;
    let isolation_allowed =
        !check_isolated || effective_isolated || *fault == Fault::LaunchWithoutIsolation;
    let read_allowed = !(*fault == Fault::BlockGeneralWithoutRead && is_general && !a.read);
    common_allowed && coding_allowed && submit_allowed && isolation_allowed && read_allowed
}

fn decide_admission(a: &Admission, siblings: &[Admission], fault: &Fault) -> (Phase, Effects) {
    let sibling_blocked = *fault == Fault::MixBlockWholePlan
        && siblings.iter().any(|x| !admission_allowed(x, &[], fault));
    let allowed = admission_allowed(a, siblings, fault) && !sibling_blocked;
    let is_work = a.route == Route::WorkSession;
    let phase = if !allowed {
        Phase::Blocked
    } else if is_work {
        Phase::HandedOver { read: a.read }
    } else if a.read || *fault == Fault::FakeList {
        Phase::Listed
    } else {
        Phase::Unsupported
    };
    let started = phase != Phase::Blocked;
    let run = if started {
        !is_work || *fault == Fault::RunBeforeHandover
    } else {
        *fault == Fault::RunWhenBlocked
    };
    let effects = Effects {
        run,
        consume_approval: started || *fault == Fault::ConsumeApprovalOnBlock,
        copy: phase == Phase::Listed && *fault == Fault::CopyOnList,
        body: phase == Phase::Unsupported && *fault == Fault::InlineFallback,
        ..Effects::default()
    };
    (phase, effects)
}

fn item_tag(a: &Admission) -> String {
    format!(
        "{:?}/{:?}/reg{}en{}app{}stop{}att{}sub{}iso{}read{}",
        a.route,
        a.kind,
        u8::from(a.registered),
        u8::from(a.enabled),
        u8::from(a.approved),
        u8::from(a.stopped),
        u8::from(a.attached),
        u8::from(a.submit),
        u8::from(a.isolated),
        u8::from(a.read),
    )
}

fn transitions(s: &State, fault: &Fault) -> Vec<Step<State>> {
    use Phase::*;
    let mut out = Vec::new();
    let push = |out: &mut Vec<Step<State>>,
                label: String,
                next: State,
                effects: Effects,
                event: Event,
                launch: Option<&Admission>| {
        let violation = launch
            .and_then(|a| launch_invariant(a, next.phase, &effects))
            .or_else(|| invariant(s, &next, &effects, event));
        out.push(Step {
            label,
            kind: StepKind::Prog,
            target: violation.map_or(Outcome::State(next), Outcome::Viol),
        });
    };
    let at = |phase| State { phase, ..*s };
    match s.phase {
        Start => {
            let all = admissions();
            for a in &all {
                let (phase, effects) = decide_admission(a, &[], fault);
                let next = State { phase, ..*s };
                push(
                    &mut out,
                    format!(
                        "start({:?}, {:?}, reg={}, en={}, app={}, stop={}, att={}, sub={}, iso={}, read={})",
                        a.route,
                        a.kind,
                        u8::from(a.registered),
                        u8::from(a.enabled),
                        u8::from(a.approved),
                        u8::from(a.stopped),
                        u8::from(a.attached),
                        u8::from(a.submit),
                        u8::from(a.isolated),
                        u8::from(a.read),
                    ),
                    next,
                    effects,
                    Event::Other,
                    Some(a),
                );
            }
            for a in all
                .iter()
                .filter(|a| a.route == Route::CodingChecks && a.approved && !a.stopped)
            {
                for b in all
                    .iter()
                    .filter(|b| b.route == Route::WorkSession && b.approved && !b.stopped)
                {
                    let mut violation = None;
                    for (item, other) in [(a, b), (b, a)] {
                        let (phase, effects) = decide_admission(item, &[*other], fault);
                        let next = State { phase, ..*s };
                        violation = launch_invariant(item, phase, &effects)
                            .or_else(|| invariant(s, &next, &effects, Event::Other));
                        if violation.is_some() {
                            break;
                        }
                    }
                    out.push(Step {
                        label: format!("plan({}, {})", item_tag(a), item_tag(b)),
                        kind: StepKind::Prog,
                        target: violation.map_or(Outcome::State(at(PlanChecked)), Outcome::Viol),
                    });
                }
            }
        }
        Listed | Delivered => {
            let next = if s.phase == Listed && *fault != Fault::SkipBody {
                Requested
            } else {
                RefRequested
            };
            push(
                &mut out,
                format!("{next:?}"),
                at(next),
                Effects::default(),
                Event::Other,
                None,
            );
        }
        Requested | RefRequested => {
            let reference = s.phase == RefRequested;
            let permitted = s.invalid.is_none_or(|c| *fault == Fault::Ignore(c))
                && (s.remaining > 0 || *fault == Fault::Ignore(Check::Budget));
            let mut next = at(if !permitted {
                Denied
            } else if reference {
                RefDelivered
            } else {
                Delivered
            });
            next.remaining = s.remaining.saturating_sub(u8::from(permitted));
            let effects = Effects {
                body: permitted && !reference,
                reference: permitted && (reference || *fault == Fault::ReadAllRefs),
                receipt: permitted || *fault == Fault::FalseReceipt,
                send: permitted && *fault == Fault::SendOnSkillLookup,
                ..Effects::default()
            };
            push(
                &mut out,
                format!("{:?}", next.phase),
                next,
                effects,
                Event::Other,
                None,
            );
        }
        HandedOver { read } => {
            push(
                &mut out,
                "connect_ok".to_string(),
                at(if read { Listed } else { Unsupported }),
                Effects {
                    run: true,
                    copy: read && *fault == Fault::CopyOnHandoverList,
                    ..Effects::default()
                },
                Event::ConnectOk,
                None,
            );
            let resent = *fault == Fault::ResendOnConnectFail;
            let downgraded = *fault == Fault::DowngradeOnConnectFail;
            let provider_call = *fault == Fault::ProviderCallOnConnectFail;
            let drop_failure = *fault == Fault::DropFailureOnConnectFail;
            let fake_ok = *fault == Fault::SuccessOnConnectFail;
            let next_phase = if fake_ok {
                if read { Listed } else { Unsupported }
            } else if resent {
                HandedOver { read }
            } else if drop_failure {
                Unsupported
            } else {
                ConnectFailed
            };
            let effects = Effects {
                run: provider_call || fake_ok,
                resend: resent,
                downgrade: downgraded,
                failure_recorded: !drop_failure && !fake_ok,
                ..Effects::default()
            };
            push(
                &mut out,
                "connect_fail".to_string(),
                at(next_phase),
                effects,
                Event::ConnectFail,
                None,
            );
        }
        ConnectFailed => {
            let resent = *fault == Fault::ResendAfterConnectFail;
            let downgraded = *fault == Fault::DowngradeAfterConnectFail;
            let provider_call = *fault == Fault::ProviderCallAfterConnectFail;
            let drop_failure = *fault == Fault::DropFailureAfterConnectFail;
            let next_phase = if resent {
                HandedOver { read: false }
            } else if drop_failure {
                Unsupported
            } else {
                ConnectFailed
            };
            let effects = Effects {
                run: provider_call,
                resend: resent,
                downgrade: downgraded,
                failure_recorded: !drop_failure,
                ..Effects::default()
            };
            push(
                &mut out,
                "reevaluate".to_string(),
                at(next_phase),
                effects,
                Event::Reevaluate,
                None,
            );
        }
        _ => {}
    }
    if matches!(s.phase, Listed | Requested | Delivered | RefRequested) && s.invalid.is_none() {
        for check in CHECKS {
            if check == Check::Budget || (check == Check::ReferencePin && s.phase != RefRequested) {
                continue;
            }
            push(
                &mut out,
                format!("invalidate {check:?}"),
                State {
                    invalid: Some(check),
                    ..*s
                },
                Effects::default(),
                Event::Other,
                None,
            );
        }
    }
    out
}

fn main() {
    use Fault::*;
    let show = std::env::args().any(|arg| arg == "--trace");
    let mut cases = vec![
        (InlineFallback, "unsolicited-body"),
        (CopyOnList, "eager-copy"),
        (CopyOnHandoverList, "eager-copy"),
        (FakeList, "unreachable"),
        (LaunchWithoutSubmit, "no-submit"),
        (LaunchWithoutIsolation, "no-isolation"),
        (ReadAsSubmit, "no-submit"),
        (RequireAttachedForWork, "over-reject"),
        (RequireAttachedForDevKind, "over-reject"),
        (RequireAttachedForGeneral, "over-reject"),
        (RequireSubmitForGeneral, "over-reject"),
        (RequireIsolationForGeneral, "over-reject"),
        (BlockGeneralWithoutRead, "over-reject"),
        (SkipCodingEligibility, "coding-ineligible"),
        (SkipAttachedForNonDevKind, "coding-ineligible"),
        (RunWhenBlocked, "unverified-run"),
        (RunBeforeHandover, "run-before-handover"),
        (ConsumeApprovalOnBlock, "approval-consumed"),
        (SendOnSkillLookup, "external-send"),
        (SkipBody, "missing-body"),
        (ReadAllRefs, "unsolicited-reference"),
        (FalseReceipt, "false-receipt"),
        (ResendOnConnectFail, "duplicate-resend"),
        (DowngradeOnConnectFail, "scope-downgrade"),
        (ProviderCallOnConnectFail, "provider-call-after-fail"),
        (DropFailureOnConnectFail, "failure-dropped"),
        (SuccessOnConnectFail, "provider-call-after-fail"),
        (ResendAfterConnectFail, "duplicate-resend"),
        (DowngradeAfterConnectFail, "scope-downgrade"),
        (ProviderCallAfterConnectFail, "provider-call-after-fail"),
        (DropFailureAfterConnectFail, "failure-dropped"),
        (MixBlockWholePlan, "over-reject"),
        (MixCodingTaintsWork, "over-reject"),
        (MixWorkSkipsCoding, "coding-ineligible"),
        (MixInheritAttached, "coding-ineligible"),
        (MixInheritSubmit, "no-submit"),
        (MixInheritIsolation, "no-isolation"),
    ];
    cases.extend(GATES.map(|g| (IgnoreGate(g), "gate-bypassed")));
    cases.extend(CHECKS.map(|c| (Ignore(c), "unauthorized")));
    let run = |fault, remaining| {
        explore(
            State {
                phase: Phase::Start,
                invalid: Option::None,
                remaining,
            },
            &fault,
            false,
            transitions,
            |_| vec![],
            Option::<fn(&State) -> &'static str>::None,
            Option::<fn(&State) -> bool>::None,
        )
    };
    for budget in 0..=2 {
        let base = run(Fault::None, budget);
        assert!(base.viol.is_empty() && base.bad.is_empty());
        let reached = |phase| base.state_table.iter().any(|s| s.phase == phase);
        for phase in [
            Phase::HandedOver { read: false },
            Phase::HandedOver { read: true },
            Phase::Listed,
            Phase::Blocked,
            Phase::Unsupported,
            Phase::Denied,
            Phase::ConnectFailed,
            Phase::PlanChecked,
        ] {
            assert!(reached(phase));
        }
        assert_eq!(reached(Phase::Delivered), budget >= 1);
        assert_eq!(reached(Phase::RefDelivered), budget >= 2);
        println!(
            "예산 {budget}  상태 {}  전이 {}  반례 0",
            base.states, base.transitions
        );
    }
    for &(fault, expected) in &cases {
        let result = run(fault, if fault == Ignore(Check::Budget) { 1 } else { 2 });
        let (_, sid, step) = result.viol.get(expected).expect("missed mutation");
        if matches!(fault, RequireAttachedForWork | RequireAttachedForDevKind) {
            assert!(step.contains("WorkSession"), "{fault:?}: {step}");
        }
        if matches!(
            fault,
            RequireAttachedForGeneral
                | RequireSubmitForGeneral
                | RequireIsolationForGeneral
                | BlockGeneralWithoutRead
        ) {
            assert!(step.contains("General"), "{fault:?}: {step}");
        }
        if fault == RunBeforeHandover {
            assert!(step.contains("WorkSession"), "{fault:?}: {step}");
        }
        if fault == CopyOnHandoverList {
            assert_eq!(step, "connect_ok", "{fault:?}: {step}");
        }
        if matches!(
            fault,
            ResendOnConnectFail
                | DowngradeOnConnectFail
                | ProviderCallOnConnectFail
                | DropFailureOnConnectFail
                | SuccessOnConnectFail
        ) {
            assert_eq!(step, "connect_fail", "{fault:?}: {step}");
        }
        if matches!(
            fault,
            ResendAfterConnectFail
                | DowngradeAfterConnectFail
                | ProviderCallAfterConnectFail
                | DropFailureAfterConnectFail
        ) {
            assert_eq!(step, "reevaluate", "{fault:?}: {step}");
        }
        if matches!(
            fault,
            MixBlockWholePlan
                | MixCodingTaintsWork
                | MixWorkSkipsCoding
                | MixInheritAttached
                | MixInheritSubmit
                | MixInheritIsolation
        ) {
            assert!(step.starts_with("plan("), "{fault:?}: {step}");
        }
        println!("  {fault:?} -> {expected}");
        if show {
            let mut path = trace(&result.parent, *sid);
            path.push(step.clone());
            println!("    {}", path.join(" -> "));
        }
    }
    println!(
        "변이 검출: {} / {}\n결과: 기대대로",
        cases.len(),
        cases.len()
    );
}
