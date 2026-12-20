use Event::*;
use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    Reuse,
    Foreign,
    Workflow,
    Group,
    Implicit,
    NoDetail,
    Ambiguous,
    Stale,
    Keep,
    Execute,
    OldReply,
    RetryGrant,
    StaleOpen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    GrantList,
    GrantDetail,
    Choose,
    SetScope(Scope),
    AskList,
    AskFollowUp,
    Receive,
    ReceiveFollowUp,
    Match(Target),
    Open,
    Return,
    Revoke,
    Switch,
    NewRequest,
    Show,
    Finish,
    Instruction,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Scope {
    #[default]
    Private,
    OtherOwner,
    OtherDevice,
    OtherAccount,
    OtherBot,
    OtherConversation,
    Workflow,
    Group,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Target {
    #[default]
    Unknown,
    Unique,
    Multiple,
    Missing,
    Incomplete,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Listing,
    Summary,
    Ended,
    Relisting,
    Fresh,
    Selected,
    Reading,
    Detail,
    Visible,
    Rejected,
    Done,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Source {
    #[default]
    Empty,
    First,
    Second,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
struct State {
    phase: Phase,
    scope: Scope,
    target: Target,
    list: bool,
    detail: bool,
    chosen: bool,
    cancelled: bool,
    generation: u8,
    bound: u8,
    source: Source,
    effect: bool,
}

impl State {
    fn pending(self) -> bool {
        matches!(
            self.phase,
            Phase::Listing
                | Phase::Summary
                | Phase::Relisting
                | Phase::Fresh
                | Phase::Selected
                | Phase::Reading
                | Phase::Detail
        )
    }
    fn invalidate(&mut self) {
        if self.pending() {
            self.generation = self.generation.saturating_add(1).min(2);
            self.cancelled = true;
            self.source = Source::Empty;
        }
    }
    fn allowed(self, f: Fault) -> bool {
        match self.scope {
            Scope::Private => true,
            Scope::Workflow => f == Fault::Workflow,
            Scope::Group => f == Fault::Group,
            _ => f == Fault::Foreign,
        }
    }
}

fn step(mut s: State, e: Event, f: Fault) -> State {
    use Phase::*;
    match e {
        GrantList | GrantDetail => {
            s.invalidate();
            if e == GrantList {
                s.list = true;
            } else {
                s.detail = true;
            }
            if f == Fault::RetryGrant && s.generation == 2 && !s.list {
                s.cancelled = false;
            }
        }
        Revoke => {
            s.invalidate();
            s.list = false;
            s.detail = false;
        }
        Switch | NewRequest => s.invalidate(),
        Choose if matches!(s.phase, Idle | Ended) => s.chosen = true,
        SetScope(scope) if matches!(s.phase, Idle | Ended) => s.scope = scope,
        AskList | AskFollowUp if matches!((s.phase, e), (Idle, AskList) | (Ended, AskFollowUp)) => {
            let follow = e == AskFollowUp;
            s.bound = s.generation;
            if !s.allowed(f)
                || !s.list
                || (!s.chosen && f != Fault::Implicit)
                || (follow && !s.detail && f != Fault::NoDetail)
            {
                s.phase = Rejected;
            } else if follow && f == Fault::Reuse {
                s.source = Source::First;
                s.phase = Reading;
            } else {
                s.phase = if follow { Relisting } else { Listing };
            }
        }
        Receive | ReceiveFollowUp if !s.cancelled && matches!(s.phase, Listing | Relisting) => {
            let first = e == Receive;
            if first == (s.phase == Listing) || (first && f == Fault::OldReply) {
                s.source = if first { Source::First } else { Source::Second };
                s.phase = if s.phase == Listing { Summary } else { Fresh };
            }
        }
        Match(target) if s.phase == Fresh && !s.cancelled => {
            s.target = target;
            if target == Target::Unique || f == Fault::Ambiguous {
                s.phase = Selected;
            } else {
                s.phase = Rejected;
                s.source = Source::Empty;
            }
        }
        Open if s.phase == Selected
            && ((!s.cancelled && s.source == Source::Second && s.detail && s.list)
                || f == Fault::StaleOpen) =>
        {
            s.phase = Reading
        }
        Return if s.phase == Reading && !s.cancelled => s.phase = Detail,
        Instruction if matches!(s.phase, Summary | Detail) && !s.cancelled => {
            s.effect = f == Fault::Execute
        }
        Show if matches!(s.phase, Summary | Detail) && (!s.cancelled || f == Fault::Stale) => {
            s.phase = if s.phase == Summary { Ended } else { Visible };
            s.chosen = false;
            if f != Fault::Keep {
                s.source = Source::Empty;
            }
        }
        Finish if s.phase != Idle => {
            s.phase = Done;
            s.source = Source::Empty;
        }
        _ => {}
    }
    s
}

fn violation(b: State, a: State) -> Option<&'static str> {
    use Phase::*;
    let progress = b.phase != a.phase && !matches!(a.phase, Rejected | Done);
    if a.effect {
        return Some("external_effect");
    }
    if a.pending() && a.scope != Scope::Private {
        return Some("wrong_scope");
    }
    if a.pending() && !a.chosen {
        return Some("account_not_selected");
    }
    if progress && a.bound != a.generation {
        return Some(if a.phase == Reading {
            "stale_dispatch"
        } else if matches!(a.phase, Ended | Visible) {
            "stale_answer"
        } else {
            "stale_progress"
        });
    }
    if a.pending() && a.bound != a.generation && !a.cancelled {
        return Some("replacement_grant");
    }
    if a.phase == Relisting && !a.cancelled && !a.detail {
        return Some("unapproved_detail");
    }
    if matches!(a.phase, Selected | Reading) && a.source == Source::First {
        return Some("previous_request");
    }
    if matches!(
        (a.phase, a.source),
        (Fresh, Source::First) | (Summary, Source::Second)
    ) {
        return Some("prior_reply");
    }
    if matches!(a.phase, Selected | Reading) && a.target != Target::Unique {
        return Some("ambiguous_target");
    }
    if progress && a.phase == Reading && (a.source != Source::Second || !a.detail || !a.list) {
        return Some("unapproved_detail");
    }
    if a.source != Source::Empty && (a.cancelled || !a.pending()) {
        return Some("retained_reference");
    }
    None
}

pub(super) fn verify() -> bool {
    let mut ok = true;
    for (fault, expected) in [
        (Fault::None, None),
        (Fault::OldReply, Some("prior_reply")),
        (Fault::RetryGrant, Some("replacement_grant")),
        (Fault::StaleOpen, Some("stale_dispatch")),
        (Fault::Reuse, Some("previous_request")),
        (Fault::Foreign, Some("wrong_scope")),
        (Fault::Workflow, Some("wrong_scope")),
        (Fault::Group, Some("wrong_scope")),
        (Fault::Implicit, Some("account_not_selected")),
        (Fault::NoDetail, Some("unapproved_detail")),
        (Fault::Ambiguous, Some("ambiguous_target")),
        (Fault::Stale, Some("stale_answer")),
        (Fault::Keep, Some("retained_reference")),
        (Fault::Execute, Some("external_effect")),
    ] {
        let result = explore(
            State::default(),
            &fault,
            true,
            |&before, &fault| {
                [
                    GrantList,
                    GrantDetail,
                    Choose,
                    AskList,
                    AskFollowUp,
                    Receive,
                    ReceiveFollowUp,
                    Open,
                    Return,
                    Revoke,
                    Switch,
                    NewRequest,
                    Show,
                    Finish,
                    Instruction,
                    SetScope(Scope::OtherOwner),
                    SetScope(Scope::OtherDevice),
                    SetScope(Scope::OtherAccount),
                    SetScope(Scope::OtherBot),
                    SetScope(Scope::OtherConversation),
                    SetScope(Scope::Workflow),
                    SetScope(Scope::Group),
                    Match(Target::Unique),
                    Match(Target::Multiple),
                    Match(Target::Missing),
                    Match(Target::Incomplete),
                ]
                .into_iter()
                .filter_map(|event| {
                    let after = step(before, event, fault);
                    let fail = violation(before, after);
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
            "Chat {fault:?} states={} transitions={} violations={}",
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

#[cfg(test)]
fn run(events: &[Event]) -> State {
    events.iter().fold(State::default(), |s, &e| {
        let next = step(s, e, Fault::None);
        assert_eq!(violation(s, next), None);
        next
    })
}

#[cfg(test)]
const PATH: [Event; 12] = [
    GrantList,
    GrantDetail,
    Choose,
    AskList,
    Receive,
    Show,
    Choose,
    AskFollowUp,
    ReceiveFollowUp,
    Match(Target::Unique),
    Open,
    Return,
];

#[test]
fn follow_up_needs_a_new_account_choice_lookup_confirmation_and_detail_permission() {
    let mut path = PATH[..6].to_vec();
    assert_eq!(run(&path).source, Source::Empty);
    path.push(AskFollowUp);
    assert_eq!(run(&path).phase, Phase::Rejected);
    path = PATH[..8].to_vec();
    path.push(Receive);
    assert_eq!(run(&path).phase, Phase::Relisting);
    path.push(ReceiveFollowUp);
    for target in [Target::Multiple, Target::Missing, Target::Incomplete] {
        let mut invalid = path.clone();
        invalid.extend([Match(target), Open]);
        assert_eq!(run(&invalid).phase, Phase::Rejected);
    }
    path.extend([Match(Target::Unique), Open, Return, Instruction, Show]);
    assert_eq!(run(&path).phase, Phase::Visible);
    assert_eq!(run(&path).source, Source::Empty);
}

#[test]
fn switch_or_revoke_discards_inflight_and_buffered_results() {
    for cut in [4, 5, 8, 9, 10, 11, 12] {
        for event in [Switch, Revoke, GrantList, GrantDetail, NewRequest] {
            let mut attempt = PATH[..cut].to_vec();
            attempt.extend([event, GrantList, GrantDetail]);
            attempt.extend_from_slice(&PATH[cut..]);
            attempt.push(Show);
            let state = run(&attempt);
            assert_eq!(state.phase, run(&PATH[..cut]).phase);
            assert_ne!(state.generation, state.bound);
            assert_eq!(state.source, Source::Empty);
        }
    }
}
#[test]
fn all_chat_mutations_are_detected() {
    assert!(verify());
}
