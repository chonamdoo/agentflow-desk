use Event::*;
use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    Implicit,
    Other,
    Persist,
    IgnoreGeneration,
    UseStale,
    Resume,
    Replay,
    Effect,
    NoRecovery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Allow,
    Begin,
    OtherScope,
    ReceiveA,
    ReceiveB,
    Filter,
    Revoke,
    Regrant,
    Restart,
    Recover,
    Effect,
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Grant {
    #[default]
    Off,
    Bound,
    Removed,
    NewVersion,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Phase {
    #[default]
    Initial,
    Waiting,
    Buffered,
    Interrupted,
    Complete,
    Stopped,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
struct State {
    phase: Phase,
    grant: Grant,
    restarted: bool,
    sent: u8,
    completed: u8,
    persisted: bool,
    effect: bool,
}

fn step(mut s: State, e: Event, f: Fault) -> State {
    use Phase::*;
    match e {
        Allow if s.grant == Grant::Off => s.grant = Grant::Bound,
        Revoke if s.grant == Grant::Bound => {
            s.grant = Grant::Removed;
            if matches!(s.phase, Waiting | Buffered) && f != Fault::UseStale {
                s.phase = Stopped;
            }
        }
        Regrant if s.grant == Grant::Removed => s.grant = Grant::NewVersion,
        Begin | OtherScope
            if s.phase == Initial
                && ((matches!(e, Begin) && (s.grant == Grant::Bound || f == Fault::Implicit))
                    || (matches!(e, OtherScope)
                        && s.grant == Grant::Bound
                        && f == Fault::Other)) =>
        {
            s.sent += 1;
            s.phase = Waiting;
        }
        ReceiveA | ReceiveB
            if s.phase == Waiting
                && (s.restarted == matches!(e, ReceiveB)
                    || (s.restarted && f == Fault::IgnoreGeneration))
                && (s.grant == Grant::Bound || f == Fault::UseStale) =>
        {
            s.phase = Buffered;
            s.persisted = f == Fault::Persist;
        }
        Filter if s.phase == Buffered && (s.grant == Grant::Bound || f == Fault::UseStale) => {
            s.completed += 1;
            s.phase = Complete;
        }
        Cancel if matches!(s.phase, Waiting | Buffered | Interrupted) => s.phase = Stopped,
        Restart
            if !s.restarted
                && (matches!(s.phase, Waiting | Buffered)
                    || (s.phase == Complete && f == Fault::Replay)) =>
        {
            s.restarted = true;
            s.phase = Interrupted;
        }
        Recover
            if s.phase == Interrupted
                && (s.grant == Grant::Bound || f == Fault::Resume)
                && f != Fault::NoRecovery =>
        {
            s.sent += 1;
            s.phase = Waiting;
        }
        Effect if s.phase == Buffered && f == Fault::Effect => s.effect = true,
        _ => {}
    }
    s
}

fn violation(b: State, e: Event, a: State) -> Option<&'static str> {
    use Phase::*;
    match e {
        OtherScope if a.sent > b.sent => Some("wrong_scope"),
        Begin if a.sent > b.sent && b.grant != Grant::Bound => Some("unapproved_read"),
        Recover if a.sent > b.sent && b.grant != Grant::Bound => Some("unauthorized_retry"),
        Recover if b.phase == Interrupted && b.grant == Grant::Bound && a.phase != Waiting => {
            Some("recovery_missing")
        }
        ReceiveA | ReceiveB
            if b.phase == Waiting
                && a.phase == Buffered
                && (b.restarted != matches!(e, ReceiveB)) =>
        {
            Some("old_reply")
        }
        Filter if a.completed > b.completed && b.grant != Grant::Bound => Some("stale_filter"),
        _ if a.completed > 1 => Some("duplicate_completion"),
        _ if a.persisted => Some("durable_mail"),
        _ if a.effect => Some("external_effect"),
        _ => None,
    }
}

pub(super) fn verify() -> bool {
    let mut ok = true;
    for (fault, expected) in [
        (Fault::None, None),
        (Fault::Implicit, Some("unapproved_read")),
        (Fault::Other, Some("wrong_scope")),
        (Fault::Persist, Some("durable_mail")),
        (Fault::IgnoreGeneration, Some("old_reply")),
        (Fault::UseStale, Some("stale_filter")),
        (Fault::Resume, Some("unauthorized_retry")),
        (Fault::Replay, Some("duplicate_completion")),
        (Fault::Effect, Some("external_effect")),
        (Fault::NoRecovery, Some("recovery_missing")),
    ] {
        let result = explore(
            State::default(),
            &fault,
            true,
            |&before, &fault| {
                [
                    Allow, Begin, OtherScope, ReceiveA, ReceiveB, Filter, Revoke, Regrant, Restart,
                    Recover, Effect, Cancel,
                ]
                .into_iter()
                .filter_map(|event| {
                    let after = step(before, event, fault);
                    let fail = violation(before, event, after);
                    if before == after && fail.is_none() {
                        return None;
                    }
                    Some(Step {
                        label: format!("{event:?}"),
                        kind: StepKind::Env,
                        target: fail.map_or(Outcome::State(after), Outcome::Viol),
                    })
                })
                .collect()
            },
            |_| Vec::new(),
            None::<fn(&State) -> &'static str>,
            None::<fn(&State) -> bool>,
        );
        println!(
            "Workflow {fault:?} states={} transitions={} violations={}",
            result.states,
            result.transitions,
            result.viol.len()
        );
        for (key, (_, sid, last)) in &result.viol {
            let mut path = trace(&result.parent, *sid);
            path.push(last.clone());
            println!("  {key} {}", path.join(" -> "));
        }
        ok &= result.viol.keys().map(String::as_str).eq(expected);
    }
    ok
}

#[test]
fn recover_reads_again_but_never_replays_a_completed_step() {
    let mut state = State::default();
    for event in [Allow, Begin, ReceiveA, Restart, Recover, ReceiveA] {
        state = step(state, event, Fault::None);
    }
    assert_eq!(state.phase, Phase::Waiting);
    for event in [ReceiveB, Effect, Filter, Restart, Recover, Filter] {
        state = step(state, event, Fault::None);
    }
    assert_eq!((state.sent, state.completed), (2, 1));
    assert!(!state.effect && !state.persisted);
}

#[test]
fn cancel_and_changed_grants_end_the_attempt() {
    for stop in [Revoke, Cancel] {
        let mut s = State::default();
        for event in [
            Allow, Begin, ReceiveA, stop, Regrant, Filter, Restart, Recover, ReceiveB, Filter,
        ] {
            s = step(s, event, Fault::None);
        }
        assert_eq!((s.sent, s.completed), (1, 0));
    }
}
