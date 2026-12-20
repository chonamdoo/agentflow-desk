#[path = "personal_access_model/calendar.rs"]
mod calendar;
#[path = "personal_access_model/chat.rs"]
mod chat;
#[path = "personal_access_model/lifecycle.rs"]
mod lifecycle;
#[path = "personal_access_model/management.rs"]
mod management;
#[path = "personal_access_model/oauth.rs"]
mod oauth;
#[path = "personal_access_model/workflow.rs"]
mod workflow;

use Event::*;
use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Guard {
    All,
    Save,
    Show,
    Claim,
    Send,
    Retry,
    Origin,
    ResumeOwner,
    Lock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    BeginRead,
    Reply,
    Publish,
    Revoke,
    Regrant,
    ClaimA,
    ClaimB,
    Dispatch,
    LostResponse,
    Retry,
    Handoff,
    SwitchAccount,
    Redirect,
    Resume,
    Observe,
}

const EVENTS: [Event; 15] = [
    BeginRead,
    Reply,
    Publish,
    Revoke,
    Regrant,
    ClaimA,
    ClaimB,
    Dispatch,
    LostResponse,
    Retry,
    Handoff,
    SwitchAccount,
    Redirect,
    Resume,
    Observe,
];

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Grant {
    #[default]
    Original,
    Revoked,
    Renewed,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Control {
    #[default]
    Bot,
    Owner,
    Locked,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
struct State {
    grant: Grant,
    pending: bool,
    buffered: bool,
    cached: bool,
    visible: bool,
    claims: u8,
    sends: u8,
    unknown: bool,
    control: Control,
    other_account: bool,
    redirected: bool,
    observed: bool,
}

fn transition(mut s: State, event: Event, omit: Guard) -> State {
    let current = s.grant == Grant::Original && !s.other_account;
    let enabled = s.grant != Grant::Revoked;
    match event {
        BeginRead if current && !s.buffered => s.pending = true,
        Reply if s.pending => {
            s.pending = false;
            if enabled && !s.other_account && (current || omit == Guard::Save) {
                s.buffered = true;
                s.cached = true;
            }
        }
        Publish
            if s.buffered && enabled && !s.other_account && (current || omit == Guard::Show) =>
        {
            s.visible = true
        }
        Revoke | SwitchAccount => {
            if event == Revoke {
                s.grant = Grant::Revoked;
            } else {
                s.other_account = true;
            }
            s.visible = false;
            s.cached = false;
            s.control = Control::Locked;
            s.observed = false;
        }
        Regrant if !enabled => s.grant = Grant::Renewed,
        ClaimA | ClaimB if current && (s.claims == 0 || omit == Guard::Claim) => {
            s.claims |= if event == ClaimA { 1 } else { 2 };
        }
        Dispatch | Retry
            if s.claims != 0
                && (current || omit == Guard::Send)
                && (event == Dispatch || s.unknown)
                && (s.sends == 0 || omit == Guard::Retry) =>
        {
            s.sends += 1;
        }
        LostResponse if s.sends == 1 => s.unknown = true,
        Handoff if current && s.control == Control::Bot => {
            s.control = Control::Owner;
            s.observed = false;
        }
        Redirect if s.control == Control::Owner => s.redirected = true,
        Resume
            if s.control != Control::Bot
                && enabled
                && ((current && s.control == Control::Owner) || omit == Guard::ResumeOwner)
                && (!s.redirected || omit == Guard::Origin) =>
        {
            s.control = Control::Bot
        }
        Observe if s.control == Control::Bot || omit == Guard::Lock => s.observed = true,
        _ => {}
    }
    s
}

fn violation(old: State, new: State) -> Option<&'static str> {
    let stale = new.grant != Grant::Original || new.other_account;
    if stale && new.cached {
        Some("stale_save")
    } else if stale && new.visible {
        Some("stale_display")
    } else if new.claims.count_ones() > 1 {
        Some("double_claim")
    } else if new.sends > 1 {
        Some("duplicate_effect")
    } else if stale && new.sends > old.sends {
        Some("stale_dispatch")
    } else if new.control == Control::Bot && (stale || new.redirected) {
        Some("wrong_session")
    } else if new.observed && new.control != Control::Bot {
        Some("private_frame")
    } else {
        None
    }
}

fn check(guard: Guard, expected: Option<&str>) -> bool {
    let result = explore(
        State::default(),
        &guard,
        true,
        |state, &omit| {
            EVENTS
                .iter()
                .filter_map(|&event| {
                    let next = transition(*state, event, omit);
                    if next == *state {
                        return None;
                    }
                    Some(Step {
                        label: format!("{event:?}"),
                        kind: StepKind::Env,
                        target: violation(*state, next).map_or(Outcome::State(next), Outcome::Viol),
                    })
                })
                .collect()
        },
        |_| Vec::new(),
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    );
    println!(
        "{guard:?} states={} transitions={} violations={}",
        result.states,
        result.transitions,
        result.viol.len()
    );
    for (key, (_, sid, last)) in &result.viol {
        let mut path = trace(&result.parent, *sid);
        path.push(last.clone());
        println!("  {key} {}", path.join(" -> "));
    }
    result.viol.keys().map(String::as_str).eq(expected)
}

fn verify() -> bool {
    let mut ok = lifecycle::verify();
    ok &= oauth::verify();
    ok &= workflow::verify();
    ok &= chat::verify();
    ok &= calendar::verify();
    ok &= management::verify();
    ok &= check(Guard::All, None);
    for (guard, expected) in [
        (Guard::Save, "stale_save"),
        (Guard::Show, "stale_display"),
        (Guard::Claim, "double_claim"),
        (Guard::Send, "stale_dispatch"),
        (Guard::Retry, "duplicate_effect"),
        (Guard::Origin, "wrong_session"),
        (Guard::ResumeOwner, "wrong_session"),
        (Guard::Lock, "private_frame"),
    ] {
        ok &= check(guard, Some(expected));
    }
    ok
}

fn main() -> std::process::ExitCode {
    if verify() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_guard_has_a_counterexample() {
        assert!(verify());
    }

    #[test]
    fn lock_ends_observation_and_blocks_new_observation() {
        for event in [Revoke, SwitchAccount] {
            let watching = transition(State::default(), Observe, Guard::All);
            assert!(watching.observed);
            let locked = transition(watching, event, Guard::All);
            assert_eq!(locked.control, Control::Locked);
            assert!(!locked.observed);
            assert!(!transition(locked, Observe, Guard::All).observed);
        }
    }

    #[test]
    fn owner_is_exclusive_until_verified_resume() {
        let mut s = transition(State::default(), Handoff, Guard::All);
        assert_eq!(s.control, Control::Owner);
        s = transition(s, Observe, Guard::All);
        assert!(!s.observed);
        let redirected = transition(s, Redirect, Guard::All);
        assert_ne!(
            transition(redirected, Resume, Guard::All).control,
            Control::Bot
        );
        let switched = transition(s, SwitchAccount, Guard::All);
        assert_eq!(
            transition(switched, Resume, Guard::All).control,
            Control::Locked
        );
    }

    #[test]
    fn stale_reply_after_regrant_is_neither_saved_nor_shown() {
        let mut s = State::default();
        for event in [BeginRead, Revoke, Regrant, Reply, Publish] {
            s = transition(s, event, Guard::All);
        }
        assert_eq!(s.grant, Grant::Renewed);
        assert!(!s.pending && !s.cached && !s.visible);
    }

    #[test]
    fn response_loss_never_permits_retry() {
        let mut s = State::default();
        for event in [ClaimB, Dispatch, LostResponse, Retry, Dispatch] {
            s = transition(s, event, Guard::All);
        }
        assert!(s.unknown);
        assert_eq!(s.sends, 1);
        assert_eq!(transition(s, Retry, Guard::Retry).sends, 2);
    }

    #[test]
    fn current_owner_can_read_act_and_resume() {
        let mut s = State::default();
        for event in [
            BeginRead, Reply, Publish, ClaimA, ClaimB, Dispatch, Handoff, Resume,
        ] {
            s = transition(s, event, Guard::All);
        }
        assert!(s.visible && s.cached);
        assert_eq!(s.claims, 1);
        assert_eq!(s.sends, 1);
        assert_eq!(s.control, Control::Bot);
    }
}
