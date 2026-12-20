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
    WrongVersion,
    OldCommit,
    DoubleClaim,
    KeepRows,
    IgnoreDefinition,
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
    OldFilter,
    Edit,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Grant {
    #[default]
    Off,
    Bound,
    Removed,
    NewVersion,
    RemovedAgain,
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
    bound: Grant,
    definition_changed: bool,
    old_buffered: bool,
    restarted: bool,
    sent: u8,
    completed: u8,
    persisted: bool,
    effect: bool,
}

impl State {
    fn authorized(self) -> bool {
        matches!(self.grant, Grant::Bound | Grant::NewVersion)
    }
    fn current(self) -> bool {
        self.authorized() && self.grant == self.bound && !self.definition_changed
    }
}

fn step(mut s: State, e: Event, f: Fault) -> State {
    use Phase::*;
    match e {
        Allow if s.grant == Grant::Off => s.grant = Grant::Bound,
        Edit if matches!(s.phase, Waiting | Buffered | Interrupted) => {
            s.definition_changed = true;
            if f != Fault::IgnoreDefinition {
                s.phase = Stopped;
            }
        }
        Revoke if s.authorized() => {
            s.grant = if s.grant == Grant::Bound {
                Grant::Removed
            } else {
                Grant::RemovedAgain
            };
            if matches!(s.phase, Waiting | Buffered) && f != Fault::UseStale {
                s.phase = Stopped;
            }
        }
        Regrant if s.grant == Grant::Removed => s.grant = Grant::NewVersion,
        Begin | OtherScope
            if s.phase == Initial
                && ((matches!(e, Begin) && (s.authorized() || f == Fault::Implicit))
                    || (matches!(e, OtherScope) && s.authorized() && f == Fault::Other)) =>
        {
            s.sent += 1;
            s.bound = s.grant;
            s.phase = Waiting;
        }
        ReceiveA | ReceiveB
            if s.phase == Waiting
                && (s.restarted == matches!(e, ReceiveB)
                    || (s.restarted && f == Fault::IgnoreGeneration))
                && (s.current() || (!s.authorized() && f == Fault::UseStale)) =>
        {
            s.phase = Buffered;
            s.persisted = f == Fault::Persist;
        }
        Filter
            if s.phase == Buffered
                && (s.current() || (!s.authorized() && f == Fault::UseStale)) =>
        {
            s.completed += 1;
            s.persisted |= f == Fault::KeepRows;
            s.phase = Complete;
        }
        Cancel if matches!(s.phase, Waiting | Buffered | Interrupted) => s.phase = Stopped,
        Restart
            if !s.restarted
                && (matches!(s.phase, Waiting | Buffered)
                    || (s.phase == Complete && f == Fault::Replay)) =>
        {
            s.old_buffered = s.phase == Buffered;
            s.restarted = true;
            s.phase = Interrupted;
        }
        OldFilter
            if s.old_buffered
                && matches!(s.phase, Interrupted | Waiting | Buffered)
                && s.current()
                && f == Fault::OldCommit =>
        {
            s.completed += 1
        }
        Recover if s.phase == Waiting && s.sent == 2 && f == Fault::DoubleClaim => s.sent += 1,
        Recover
            if s.phase == Interrupted
                && (s.current()
                    || (!s.authorized() && f == Fault::Resume)
                    || (s.authorized() && s.grant != s.bound && f == Fault::WrongVersion)
                    || (s.authorized()
                        && s.grant == s.bound
                        && s.definition_changed
                        && f == Fault::IgnoreDefinition))
                && f != Fault::NoRecovery =>
        {
            s.sent += 1;
            s.phase = Waiting;
        }
        Recover if s.phase == Interrupted && !s.current() => s.phase = Stopped,
        Effect if s.phase == Buffered && f == Fault::Effect => s.effect = true,
        _ => {}
    }
    s
}

fn violation(b: State, e: Event, a: State) -> Option<&'static str> {
    use Phase::*;
    match e {
        OtherScope if a.sent > b.sent => Some("wrong_scope"),
        Begin if a.sent > b.sent && !b.authorized() => Some("unapproved_read"),
        OldFilter if a.completed > b.completed => Some("stale_commit"),
        Recover if a.sent > 2 => Some("duplicate_claim"),
        Recover if a.sent > b.sent && b.authorized() && b.bound != b.grant => {
            Some("permission_replaced")
        }
        Recover if a.sent > b.sent && b.authorized() && b.definition_changed => {
            Some("definition_replaced")
        }
        Recover if a.sent > b.sent && !b.authorized() => Some("unauthorized_retry"),
        Recover if b.phase == Interrupted && b.current() && a.phase != Waiting => {
            Some("recovery_missing")
        }
        ReceiveA | ReceiveB
            if b.phase == Waiting
                && a.phase == Buffered
                && (b.restarted != matches!(e, ReceiveB)) =>
        {
            Some("old_reply")
        }
        Filter if a.completed > b.completed && !b.current() => Some("stale_filter"),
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
        (Fault::WrongVersion, Some("permission_replaced")),
        (Fault::OldCommit, Some("stale_commit")),
        (Fault::DoubleClaim, Some("duplicate_claim")),
        (Fault::KeepRows, Some("durable_mail")),
        (Fault::IgnoreDefinition, Some("definition_replaced")),
    ] {
        let result = explore(
            State::default(),
            &fault,
            true,
            |&before, &fault| {
                [
                    Allow, Begin, OtherScope, ReceiveA, ReceiveB, Filter, Revoke, Regrant, Restart,
                    Recover, Effect, Cancel, OldFilter, Edit,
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

#[test]
fn only_a_new_run_can_bind_a_replacement_grant() {
    let mut old = State::default();
    for e in [Allow, Begin, Restart, Revoke, Regrant, Recover] {
        old = step(old, e, Fault::None);
    }
    assert_eq!(old.sent, 1);
    assert_eq!(old.phase, Phase::Stopped);
    let mut fresh = State::default();
    for e in [Allow, Revoke, Regrant, Begin, ReceiveA, Filter] {
        fresh = step(fresh, e, Fault::None);
    }
    assert_eq!(fresh.bound, Grant::NewVersion);
    assert_eq!(fresh.completed, 1);
}

#[test]
fn replacement_grant_can_be_revoked_during_read_and_recovery() {
    for steps in [
        [ReceiveA, Revoke, Filter, Restart, Recover],
        [Restart, Revoke, Recover, ReceiveB, Filter],
        [Restart, Recover, ReceiveB, Edit, Filter],
        [Restart, Edit, Recover, ReceiveB, Filter],
    ] {
        let mut state = State::default();
        for e in [Allow, Revoke, Regrant, Begin].into_iter().chain(steps) {
            state = step(state, e, Fault::None);
        }
        assert_eq!(state.completed, 0);
        assert_eq!(state.phase, Phase::Stopped);
    }
}
