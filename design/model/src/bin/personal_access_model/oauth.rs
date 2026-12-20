use Event::*;
use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    NoReceiver,
    WrongState,
    CloseOnForgery,
    RevokeDuringRotation,
    WaitToBlock,
    Replay,
    WrongSession,
    NoExpiry,
    LateRefresh,
    LocalCallsRemote,
    NoPreview,
    StaleImpact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Return,
    Forged,
    FakeError,
    Cancel,
    Complete,
    Stranger,
    Expire,
    Refresh,
    Reply,
    Local,
    Preview,
    AddSibling,
    Confirm,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Login {
    #[default]
    Listening,
    Received,
    Active,
    Closed,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
struct State {
    login: Login,
    refresh: bool,
    sibling: bool,
    preview: Option<bool>,
    calls: u8,
    receipts: u8,
}

fn step(mut s: State, e: Event, f: Fault) -> State {
    use Login::*;
    match e {
        Return | Forged
            if (s.login == Listening || (s.login == Received && f == Fault::Replay))
                && (e == Return || f == Fault::WrongState)
                && f != Fault::NoReceiver =>
        {
            s.login = Received;
            s.receipts += 1;
        }
        Cancel | FakeError
            if s.login == Listening && (e == Cancel || f == Fault::CloseOnForgery) =>
        {
            s.login = Closed
        }
        Complete | Stranger
            if s.login == Received && (e == Complete || f == Fault::WrongSession) =>
        {
            s.login = Active
        }
        Expire if matches!(s.login, Listening | Received) && f != Fault::NoExpiry => {
            s.login = Closed
        }
        Refresh if s.login == Active => s.refresh = true,
        Reply if s.refresh => {
            s.refresh = false;
            if s.login == Active || f == Fault::LateRefresh {
                s.login = Active;
            }
        }
        Local if s.login == Active => {
            s.login = Closed;
            if f == Fault::LocalCallsRemote {
                s.calls += 1;
            }
        }
        Preview if s.login == Active => s.preview = Some(s.sibling),
        AddSibling if s.login == Active => s.sibling = true,
        Confirm
            if s.login == Active
                && (s.preview == Some(s.sibling)
                    || (s.preview.is_none() && f == Fault::NoPreview)
                    || (s.preview.is_some() && f == Fault::StaleImpact)) =>
        {
            s.login = Closed;
            if s.refresh && f == Fault::WaitToBlock {
                s.login = Active;
            }
            if !s.refresh || f == Fault::RevokeDuringRotation {
                s.calls += 1;
            }
        }
        _ => {}
    }
    s
}

fn violation(b: State, e: Event, a: State) -> Option<&'static str> {
    use Login::*;
    match e {
        Return if b.login == Listening && a.login != Received => Some("lost_callback"),
        FakeError if b.login != a.login => Some("forged_error"),
        Confirm if b.refresh && a.calls > b.calls && b.preview == Some(b.sibling) => {
            Some("stale_token")
        }
        Confirm
            if b.login == Login::Active && b.preview == Some(b.sibling) && a.login != Closed =>
        {
            Some("access_still_open")
        }
        Forged if a.receipts > b.receipts => Some("wrong_state"),
        Return if a.receipts > 1 => Some("consumed_twice"),
        Stranger if a.login != b.login => Some("wrong_session"),
        Expire if matches!(a.login, Listening | Received) => Some("expired"),
        Reply if b.login == Closed && a.login == Active => Some("revived"),
        Local if a.calls != b.calls => Some("local_only"),
        Confirm if a.calls > b.calls && b.preview != Some(b.sibling) => Some("unconfirmed_impact"),
        _ => None,
    }
}

pub(super) fn verify() -> bool {
    let mut ok = true;
    for (fault, expected) in [
        (Fault::None, None),
        (Fault::NoReceiver, Some("lost_callback")),
        (Fault::WaitToBlock, Some("access_still_open")),
        (Fault::CloseOnForgery, Some("forged_error")),
        (Fault::RevokeDuringRotation, Some("stale_token")),
        (Fault::WrongState, Some("wrong_state")),
        (Fault::Replay, Some("consumed_twice")),
        (Fault::WrongSession, Some("wrong_session")),
        (Fault::NoExpiry, Some("expired")),
        (Fault::LateRefresh, Some("revived")),
        (Fault::LocalCallsRemote, Some("local_only")),
        (Fault::NoPreview, Some("unconfirmed_impact")),
        (Fault::StaleImpact, Some("unconfirmed_impact")),
    ] {
        let result = explore(
            State::default(),
            &fault,
            true,
            |&before, &fault| {
                [
                    Return, Forged, FakeError, Cancel, Complete, Stranger, Expire, Refresh, Reply,
                    Local, Preview, AddSibling, Confirm,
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
            "OAuth {fault:?} states={} transitions={} violations={}",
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
fn authorized_login_and_confirmed_cancellation_are_reachable() {
    let mut s = State::default();
    let cancelled = step(s, Cancel, Fault::None);
    assert_eq!(step(cancelled, Complete, Fault::None).login, Login::Closed);
    for e in [Return, Complete, Refresh, Preview, AddSibling, Confirm] {
        s = step(s, e, Fault::None);
    }
    assert_eq!(s.login, Login::Active);
    assert_eq!(s.calls, 0);
    let blocked = step(step(s, Preview, Fault::None), Confirm, Fault::None);
    assert_eq!(blocked.login, Login::Closed);
    assert_eq!(blocked.calls, 0);
    for e in [Reply, Preview, Confirm, Confirm] {
        s = step(s, e, Fault::None);
    }
    assert_eq!(s.login, Login::Closed);
    assert_eq!(s.calls, 1);
}
