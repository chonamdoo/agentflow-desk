use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Fault {
    None,
    InlineFallback,
    CopyOnList,
    FakeList,
    LaunchWithoutSubmit,
    SkipBody,
    ReadAllRefs,
    Ignore(Check),
    FalseReceipt,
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
    copy: bool,
    body: bool,
    reference: bool,
    receipt: bool,
}

fn invariant(s: &State, next: Phase, effects: &Effects) -> Option<&'static str> {
    use Phase::*;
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
    let mut push =
        |label: String, next: State, effects: Effects, launch: Option<(bool, bool, bool)>| {
            let violation = match launch {
                Some((true, false, _)) if next.phase != Blocked => Some("no-submit"),
                Some((_, _, false)) if next.phase == Listed => Some("unreachable"),
                _ => invariant(s, next.phase, &effects),
            };
            out.push(Step {
                label,
                kind: StepKind::Prog,
                target: violation.map_or(Outcome::State(next), Outcome::Viol),
            });
        };
    let at = |phase| State { phase, ..*s };
    match s.phase {
        Start => {
            for requires_result in [false, true] {
                for submit in [false, true] {
                    for read in [false, true] {
                        let phase =
                            if requires_result && !submit && *fault != Fault::LaunchWithoutSubmit {
                                Blocked
                            } else if read || *fault == Fault::FakeList {
                                Listed
                            } else {
                                Unsupported
                            };
                        let effects = Effects {
                            copy: phase == Listed && *fault == Fault::CopyOnList,
                            body: phase == Unsupported && *fault == Fault::InlineFallback,
                            ..Effects::default()
                        };
                        push(
                            format!(
                                "start(result={requires_result}, submit={submit}, read={read})"
                            ),
                            at(phase),
                            effects,
                            Some((requires_result, submit, read)),
                        );
                    }
                }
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
                copy: false,
                body: permitted && !reference,
                reference: permitted && (reference || *fault == Fault::ReadAllRefs),
                receipt: permitted || *fault == Fault::FalseReceipt,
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
        (SkipBody, "missing-body"),
        (ReadAllRefs, "unsolicited-reference"),
        (FalseReceipt, "false-receipt"),
    ];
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
