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
    Regrant,
    Choose,
    AskList,
    AskFollowUp,
    Foreign,
    Workflow,
    Group,
    Receive,
    ReceiveFollowUp,
    Confirm,
    Ambiguous,
    Open,
    Return,
    Revoke,
    Switch,
    Show,
    Finish,
    Reuse,
    Execute,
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
    Done,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
struct State {
    phase: Phase,
    list: bool,
    detail: bool,
    chosen: bool,
    invalid: bool,
    reference: bool,
    regranted: bool,
}

fn step(mut s: State, e: Event, f: Fault) -> State {
    use Phase::*;
    match e {
        GrantList if s.phase == Idle => s.list = true,
        GrantDetail if matches!(s.phase, Idle | Ended) => s.detail = true,
        Choose if matches!(s.phase, Idle | Ended) => s.chosen = true,
        AskList
            if s.phase == Idle && s.list && (s.chosen || f == Fault::Implicit) && !s.invalid =>
        {
            s.phase = Listing
        }
        Foreign if f == Fault::Foreign && s.list && s.phase == Idle => s.phase = Listing,
        Workflow if f == Fault::Workflow && !s.list && s.phase == Idle => s.phase = Listing,
        Group if f == Fault::Group && s.list && s.phase == Idle => s.phase = Listing,
        Receive | ReceiveFollowUp
            if !s.invalid
                && (matches!(
                    (s.phase, e),
                    (Listing, Receive) | (Relisting, ReceiveFollowUp)
                ) || (s.phase == Relisting && f == Fault::OldReply)) =>
        {
            s.phase = if s.phase == Listing { Summary } else { Fresh };
            s.reference = true;
        }
        Regrant if s.invalid && !s.regranted => {
            s.regranted = true;
            if f == Fault::RetryGrant && s.phase == Selected && s.detail {
                s.phase = Reading;
            }
        }
        Show if matches!(s.phase, Summary | Detail) && (!s.invalid || f == Fault::Stale) => {
            s.phase = if s.phase == Summary { Ended } else { Visible };
            s.reference = f == Fault::Keep;
            s.chosen = false;
        }
        AskFollowUp
            if s.phase == Ended && !s.invalid && s.list && (s.chosen || f == Fault::Implicit) =>
        {
            s.phase = Relisting
        }
        Reuse if s.phase == Ended && f == Fault::Reuse && !s.invalid && s.detail => {
            s.phase = Reading
        }
        Confirm if s.phase == Fresh && !s.invalid => s.phase = Selected,
        Ambiguous if s.phase == Fresh && !s.invalid && f == Fault::Ambiguous => s.phase = Selected,
        Open if s.phase == Selected && f == Fault::StaleOpen && s.invalid && s.detail => {
            s.phase = Reading
        }
        Open if s.phase == Selected
            && s.reference
            && !s.invalid
            && (s.detail || f == Fault::NoDetail) =>
        {
            s.phase = Reading
        }
        Return if s.phase == Reading && !s.invalid => s.phase = Detail,
        Revoke | Switch if !s.invalid => {
            s.invalid = true;
            s.reference = false;
        }
        Finish if !matches!(s.phase, Idle | Done) => {
            s.phase = Done;
            s.reference = false;
        }
        Execute if matches!(s.phase, Summary | Detail) && f == Fault::Execute => s.phase = Done,
        _ => {}
    }
    s
}

fn violation(b: State, e: Event, a: State) -> Option<&'static str> {
    use Phase::*;
    match e {
        Foreign | Workflow | Group if a.phase != b.phase => Some("wrong_scope"),
        AskList | AskFollowUp if b.phase != a.phase && (!b.chosen || !b.list) => {
            Some("account_not_selected")
        }
        Ambiguous if b.phase != a.phase => Some("ambiguous_target"),
        Reuse if b.phase != a.phase => Some("previous_request"),
        Receive if b.phase == Relisting && b.phase != a.phase => Some("prior_reply"),
        Regrant if b.phase != a.phase => Some("replacement_grant"),
        Open if b.phase != a.phase && b.invalid => Some("stale_dispatch"),
        Open if b.phase != a.phase && (!b.detail || !b.reference || b.phase != Selected) => {
            Some("unapproved_detail")
        }
        Show if b.phase != a.phase && b.invalid => Some("stale_answer"),
        Execute if b.phase != a.phase => Some("external_effect"),
        _ if a.reference && (a.invalid || matches!(a.phase, Ended | Visible | Done)) => {
            Some("retained_reference")
        }
        _ if b.phase != a.phase
            && matches!(a.phase, Listing | Relisting | Reading)
            && b.invalid =>
        {
            Some("stale_dispatch")
        }
        _ => None,
    }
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
                    Regrant,
                    Choose,
                    AskList,
                    AskFollowUp,
                    Foreign,
                    Workflow,
                    Group,
                    Receive,
                    ReceiveFollowUp,
                    Confirm,
                    Ambiguous,
                    Open,
                    Return,
                    Revoke,
                    Switch,
                    Show,
                    Finish,
                    Reuse,
                    Execute,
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
        assert_eq!(violation(s, e, next), None);
        next
    })
}

#[test]
fn follow_up_needs_a_new_account_choice_lookup_confirmation_and_detail_permission() {
    let mut path = vec![
        GrantList,
        Choose,
        AskList,
        Receive,
        Show,
        Reuse,
        AskFollowUp,
    ];
    assert_eq!(run(&path).phase, Phase::Ended);
    path.extend([GrantDetail, Choose, AskFollowUp, Open]);
    assert_eq!(run(&path).phase, Phase::Relisting);
    path.push(Receive);
    assert_eq!(run(&path).phase, Phase::Relisting);
    path.extend([ReceiveFollowUp, Ambiguous, Open]);
    assert_eq!(run(&path).phase, Phase::Fresh);
    path.extend([Confirm, Open, Return, Execute, Show]);
    assert_eq!(run(&path).phase, Phase::Visible);
    assert!(!run(&path).reference);
}

#[test]
fn switch_or_revoke_discards_inflight_and_buffered_results() {
    let path = [
        GrantList,
        GrantDetail,
        Choose,
        AskList,
        Receive,
        Show,
        Choose,
        AskFollowUp,
        ReceiveFollowUp,
        Confirm,
        Open,
        Return,
    ];
    for cut in [4, 5, 8, 9, 10, 11, 12] {
        for event in [Switch, Revoke] {
            let mut attempt = path[..cut].to_vec();
            attempt.push(event);
            attempt.push(Regrant);
            attempt.extend_from_slice(&path[cut..]);
            attempt.extend([Show, Reuse]);
            let state = run(&attempt);
            assert_eq!(state.phase, run(&path[..cut]).phase);
            assert!(!state.reference);
        }
    }
}
