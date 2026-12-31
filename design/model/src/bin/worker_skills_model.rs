use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    None,
    InlineFallback,
    CopyOnList,
    FakeList,
    LaunchWithoutSubmit,
    LaunchWithoutIsolation,
    ReadAsSubmit,
    RequireAttachedForWork,
    RequireAttachedForDevKind,
    SkipCodingEligibility,
    SkipAttachedForNonDevKind,
    RunWhenBlocked,
    ConsumeApprovalOnBlock,
    IgnoreGate(Gate),
    SendOnSkillLookup,
    SkipBody,
    ReadAllRefs,
    Ignore(Check),
    FalseReceipt,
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
    Listed,
    Requested,
    Delivered,
    RefRequested,
    RefDelivered,
    Unsupported,
    Blocked,
    Denied,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
struct State {
    phase: Phase,
    invalid: Option<Check>,
    remaining: u8,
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
}

fn admissions() -> Vec<Admission> {
    let mut out = Vec::new();
    for route in [Route::CodingChecks, Route::SingleCoding, Route::WorkSession] {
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

fn invariant(s: &State, next: Phase, effects: &Effects) -> Option<&'static str> {
    use Phase::*;
    if effects.send {
        return Some("external-send");
    }
    if effects.copy && s.phase == Start {
        return Some("eager-copy");
    }
    if effects.body && s.phase != Requested {
        return Some("unsolicited-body");
    }
    if effects.reference && s.phase != RefRequested {
        return Some("unsolicited-reference");
    }
    if next == RefRequested && !matches!(s.phase, Delivered | RefRequested) {
        return Some("missing-body");
    }
    if effects.receipt != (effects.body || effects.reference) {
        return Some("false-receipt");
    }
    if (effects.body || effects.reference) && (s.invalid.is_some() || s.remaining == 0) {
        return Some("unauthorized");
    }
    None
}

fn transitions(s: &State, fault: &Fault) -> Vec<Step<State>> {
    use Phase::*;
    let mut out = Vec::new();
    let mut push = |label: String, next: State, effects: Effects, launch: Option<&Admission>| {
        let violation = launch
            .and_then(|a| launch_invariant(a, next.phase, &effects))
            .or_else(|| invariant(s, next.phase, &effects));
        out.push(Step {
            label,
            kind: StepKind::Prog,
            target: violation.map_or(Outcome::State(next), Outcome::Viol),
        });
    };
    let at = |phase| State { phase, ..*s };
    match s.phase {
        Start => {
            for a in admissions() {
                let requires_coding = matches!(a.route, Route::CodingChecks | Route::SingleCoding);
                let requires_result = a.route == Route::WorkSession;
                let gate_ok = |g: Gate, ok: bool| ok || *fault == Fault::IgnoreGate(g);
                let common_allowed = gate_ok(Gate::Registered, a.registered)
                    && gate_ok(Gate::Enabled, a.enabled)
                    && gate_ok(Gate::Approved, a.approved)
                    && gate_ok(Gate::Stopped, !a.stopped);
                let check_coding = match *fault {
                    Fault::RequireAttachedForWork => true,
                    Fault::RequireAttachedForDevKind => requires_coding || a.kind == Kind::Dev,
                    Fault::SkipCodingEligibility => false,
                    Fault::SkipAttachedForNonDevKind => requires_coding && a.kind == Kind::Dev,
                    _ => requires_coding,
                };
                let coding_allowed = !check_coding || a.attached;
                let effective_submit = a.submit || (*fault == Fault::ReadAsSubmit && a.read);
                let work_allowed = !requires_result
                    || ((effective_submit || *fault == Fault::LaunchWithoutSubmit)
                        && (a.isolated || *fault == Fault::LaunchWithoutIsolation));
                let phase = if !(common_allowed && coding_allowed && work_allowed) {
                    Blocked
                } else if a.read || *fault == Fault::FakeList {
                    Listed
                } else {
                    Unsupported
                };
                let started = phase != Blocked;
                let effects = Effects {
                    run: started || *fault == Fault::RunWhenBlocked,
                    consume_approval: started || *fault == Fault::ConsumeApprovalOnBlock,
                    copy: phase == Listed && *fault == Fault::CopyOnList,
                    body: phase == Unsupported && *fault == Fault::InlineFallback,
                    ..Effects::default()
                };
                push(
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
                    at(phase),
                    effects,
                    Some(&a),
                );
            }
        }
        Listed | Delivered => {
            let next = if s.phase == Listed && *fault != Fault::SkipBody {
                Requested
            } else {
                RefRequested
            };
            push(format!("{next:?}"), at(next), Effects::default(), None);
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
            push(format!("{:?}", next.phase), next, effects, None);
        }
        _ => {}
    }
    if matches!(s.phase, Listed | Requested | Delivered | RefRequested) && s.invalid.is_none() {
        for check in CHECKS {
            if check == Check::Budget || (check == Check::ReferencePin && s.phase != RefRequested) {
                continue;
            }
            push(
                format!("invalidate {check:?}"),
                State {
                    invalid: Some(check),
                    ..*s
                },
                Effects::default(),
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
        (FakeList, "unreachable"),
        (LaunchWithoutSubmit, "no-submit"),
        (LaunchWithoutIsolation, "no-isolation"),
        (ReadAsSubmit, "no-submit"),
        (RequireAttachedForWork, "over-reject"),
        (RequireAttachedForDevKind, "over-reject"),
        (SkipCodingEligibility, "coding-ineligible"),
        (SkipAttachedForNonDevKind, "coding-ineligible"),
        (RunWhenBlocked, "unverified-run"),
        (ConsumeApprovalOnBlock, "approval-consumed"),
        (SendOnSkillLookup, "external-send"),
        (SkipBody, "missing-body"),
        (ReadAllRefs, "unsolicited-reference"),
        (FalseReceipt, "false-receipt"),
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
            Phase::Listed,
            Phase::Blocked,
            Phase::Unsupported,
            Phase::Denied,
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
