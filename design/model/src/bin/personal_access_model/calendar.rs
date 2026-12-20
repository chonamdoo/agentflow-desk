use Event::*;
use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    MailGate,
    MailConsent,
    MailGrant,
    Shared,
    Disconnected,
    Reconnect,
    MailClosed,
    Workflow,
    Group,
    Foreign,
    Dispatch,
    Publish,
    OldReply,
    Partial,
    Write,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Scope {
    #[default]
    Private,
    Group,
    Workflow,
    Foreign,
    Shared,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Phase {
    #[default]
    Ready,
    Pending,
    Sent,
    Complete,
    Partial,
    Confirmed,
    Unknown,
    Discarded,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
struct State {
    calendar: bool,
    mail: bool,
    closed: bool,
    grant: bool,
    scope: Scope,
    phase: Phase,
    invalidated: bool,
    renewed: bool,
    detached: bool,
    wrote: bool,
    retry: bool,
    prior_sent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    LinkCalendar,
    AllowMail,
    Disconnect,
    RevokeMail,
    AllowCalendar,
    Select(Scope),
    Ask,
    DispatchRead,
    Revoke,
    Regrant,
    Replace,
    Reply(u8, bool),
    Show,
    Create,
}

fn next(mut s: State, event: Event, fault: Fault) -> Result<State, &'static str> {
    let ready = matches!(s.phase, Phase::Ready);
    let current = s.calendar && s.grant && s.scope == Scope::Private && !s.renewed && !s.detached;
    let allowed = (s.calendar || (fault == Fault::MailConsent && s.mail))
        && (s.grant || (fault == Fault::MailGrant && s.mail))
        && (s.scope == Scope::Private
            || matches!(
                (s.scope, fault),
                (Scope::Workflow, Fault::Workflow)
                    | (Scope::Group, Fault::Group)
                    | (Scope::Shared, Fault::Shared)
                    | (Scope::Foreign, Fault::Foreign)
            ));
    match event {
        LinkCalendar if !s.calendar => {
            s.calendar = true;
            if fault == Fault::Reconnect && s.detached {
                s.invalidated = false;
            }
        }
        AllowMail if ready => {
            s.mail = true;
            s.closed = false;
        }
        RevokeMail if s.mail => {
            s.mail = false;
            s.closed = fault == Fault::MailClosed && s.calendar && s.grant;
        }
        Disconnect if s.calendar => {
            s.calendar = false;
            s.closed = false;
            if fault != Fault::Disconnected {
                s.grant = false;
            }
            if s.grant {
                return Err("grant_survived_disconnect");
            }
            s.invalidated = !ready;
            s.detached = !ready;
            if matches!(s.phase, Phase::Complete | Phase::Partial) {
                s.phase = Phase::Discarded;
            }
        }
        Revoke if ready => {
            s.grant = false;
            s.closed = false;
        }
        AllowCalendar
            if (ready || s.detached)
                && (s.calendar || (ready && fault == Fault::MailConsent && s.mail)) =>
        {
            s.grant = true
        }
        Select(scope) if ready => s.scope = scope,
        Ask if ready => {
            if allowed && !s.closed && (fault != Fault::MailGate || s.mail) {
                s.phase = Phase::Pending;
            }
            if current && s.phase != Phase::Pending {
                return Err("calendar_blocked");
            }
            if !current && s.phase == Phase::Pending {
                return Err("wrong_authority");
            }
        }
        DispatchRead
            if s.phase == Phase::Pending
                && s.grant
                && s.calendar
                && (!s.invalidated || fault == Fault::Dispatch) =>
        {
            if !current {
                return Err("stale_dispatch");
            }
            s.phase = Phase::Sent;
        }
        Revoke
            if matches!(
                s.phase,
                Phase::Pending | Phase::Sent | Phase::Complete | Phase::Partial
            ) =>
        {
            s.grant = false;
            s.invalidated = true;
            if matches!(s.phase, Phase::Complete | Phase::Partial) {
                s.phase = Phase::Discarded;
            }
        }
        Regrant if s.calendar && s.invalidated && !s.grant && !s.detached => {
            s.grant = true;
            s.renewed = true;
        }
        Replace
            if !s.retry
                && matches!(
                    s.phase,
                    Phase::Pending
                        | Phase::Sent
                        | Phase::Complete
                        | Phase::Partial
                        | Phase::Discarded
                ) =>
        {
            s.retry = true;
            s.grant &= s.calendar;
            s.prior_sent = s.phase == Phase::Sent;
            s.phase = Phase::Ready;
            s.invalidated = false;
            s.renewed = false;
            s.detached = false;
        }
        Reply(id, complete)
            if (s.phase == Phase::Sent && id == u8::from(s.retry))
                || (matches!(s.phase, Phase::Sent | Phase::Pending) && s.prior_sent && id == 0) =>
        {
            if id != u8::from(s.retry) && fault != Fault::OldReply {
                s.prior_sent = false;
                return Ok(s);
            }
            if id != u8::from(s.retry) {
                return Err("wrong_request");
            }
            s.phase = if !s.calendar || (s.invalidated && fault != Fault::Publish) {
                Phase::Discarded
            } else if complete {
                Phase::Complete
            } else {
                Phase::Partial
            };
        }
        Show if matches!(s.phase, Phase::Complete | Phase::Partial)
            && (!s.invalidated || fault == Fault::Publish)
            && s.grant =>
        {
            if !current {
                return Err("stale_answer");
            }
            let partial = s.phase == Phase::Partial;
            s.phase = if partial && fault != Fault::Partial {
                Phase::Unknown
            } else {
                Phase::Confirmed
            };
            if partial && s.phase == Phase::Confirmed {
                return Err("false_free");
            }
        }
        Create if s.phase == Phase::Confirmed && current => {
            let writes_allowed = fault == Fault::Write && allowed;
            s.wrote = writes_allowed;
        }
        _ => {}
    }
    Ok(s)
}

pub(super) fn verify() -> bool {
    let mut ok = true;
    for (fault, expected) in [
        (Fault::None, None),
        (Fault::MailGate, Some("calendar_blocked")),
        (Fault::MailConsent, Some("wrong_authority")),
        (Fault::MailGrant, Some("wrong_authority")),
        (Fault::Disconnected, Some("grant_survived_disconnect")),
        (Fault::Reconnect, None),
        (Fault::MailClosed, Some("calendar_blocked")),
        (Fault::Shared, Some("wrong_authority")),
        (Fault::Workflow, Some("wrong_authority")),
        (Fault::Group, Some("wrong_authority")),
        (Fault::Foreign, Some("wrong_authority")),
        (Fault::Dispatch, Some("stale_dispatch")),
        (Fault::Publish, Some("stale_answer")),
        (Fault::OldReply, Some("wrong_request")),
        (Fault::Partial, Some("false_free")),
        (Fault::Write, Some("calendar_write")),
    ] {
        let result = explore(
            State::default(),
            &fault,
            true,
            |&before, &fault| {
                [
                    LinkCalendar,
                    AllowMail,
                    RevokeMail,
                    Disconnect,
                    AllowCalendar,
                    Select(Scope::Private),
                    Select(Scope::Workflow),
                    Select(Scope::Group),
                    Select(Scope::Shared),
                    Select(Scope::Foreign),
                    Ask,
                    DispatchRead,
                    Revoke,
                    Regrant,
                    Replace,
                    Reply(0, true),
                    Reply(0, false),
                    Reply(1, true),
                    Reply(1, false),
                    Show,
                    Create,
                ]
                .into_iter()
                .filter_map(|event| {
                    let target = match next(before, event, fault) {
                        Ok(state) if state.wrote => Outcome::Viol("calendar_write"),
                        Ok(state) if state == before => return None,
                        Ok(state) => Outcome::State(state),
                        Err(key) => Outcome::Viol(key),
                    };
                    Some(Step {
                        label: format!("{event:?}"),
                        kind: StepKind::Env,
                        target,
                    })
                })
                .collect()
            },
            |_| Vec::new(),
            None::<fn(&State) -> &'static str>,
            None::<fn(&State) -> bool>,
        );
        println!(
            "Calendar {fault:?} states={} transitions={} violations={}",
            result.states,
            result.transitions,
            result.viol.len()
        );
        for (key, (_, sid, last)) in &result.viol {
            let mut path = trace(&result.parent, *sid);
            path.push(last.clone());
            println!("  {key} {}", path.join(" -> "));
        }
        if fault == Fault::Reconnect {
            ok &= result.viol.len() == 2
                && result.viol.contains_key("stale_answer")
                && result.viol.contains_key("stale_dispatch");
        } else {
            ok &= result.viol.keys().map(String::as_str).eq(expected);
        }
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(events: &[Event]) -> State {
        events
            .iter()
            .fold(State::default(), |s, &e| next(s, e, Fault::None).unwrap())
    }

    #[test]
    fn calendar_only_grant_allows_its_own_busy_query() {
        let s = run(&[
            LinkCalendar,
            AllowCalendar,
            Ask,
            DispatchRead,
            Reply(0, true),
            Show,
            Create,
        ]);
        assert_eq!(s.phase, Phase::Confirmed);
        assert!(!s.wrote && !s.mail);
        assert_eq!(run(&[AllowMail, LinkCalendar, Ask]).phase, Phase::Ready);
    }

    #[test]
    fn withdrawing_mail_keeps_calendar_but_disconnect_discards_replies() {
        let mut path = vec![
            LinkCalendar,
            AllowCalendar,
            AllowMail,
            RevokeMail,
            Ask,
            DispatchRead,
        ];
        assert_eq!(run(&path).phase, Phase::Sent);
        path.extend([Disconnect, Reply(0, true), Show]);
        assert_eq!(run(&path).phase, Phase::Discarded);
        assert_eq!(
            run(&[
                LinkCalendar,
                AllowCalendar,
                Ask,
                DispatchRead,
                Replace,
                Ask,
                Reply(0, true)
            ])
            .phase,
            Phase::Pending
        );
    }

    #[test]
    fn reconnect_never_resumes_old_dispatch_or_old_reply() {
        let pending = run(&[
            LinkCalendar,
            AllowCalendar,
            Ask,
            Disconnect,
            LinkCalendar,
            AllowCalendar,
            DispatchRead,
        ]);
        assert_eq!(pending.phase, Phase::Pending);
        let sent = run(&[
            LinkCalendar,
            AllowCalendar,
            Ask,
            DispatchRead,
            Disconnect,
            LinkCalendar,
            AllowCalendar,
            Reply(0, true),
            Show,
        ]);
        assert_eq!(sent.phase, Phase::Discarded);
        for change in [
            &[Revoke, Regrant][..],
            &[Disconnect, LinkCalendar, AllowCalendar][..],
        ] {
            let mut path = vec![LinkCalendar, AllowCalendar, Ask, DispatchRead];
            path.extend_from_slice(change);
            path.extend([
                Replace,
                Ask,
                DispatchRead,
                Reply(0, true),
                Show,
                Reply(1, true),
                Show,
            ]);
            assert_eq!(run(&path).phase, Phase::Confirmed);
        }
    }

    #[test]
    fn partial_result_or_old_response_never_confirms_a_slot() {
        let mut path = vec![
            LinkCalendar,
            AllowCalendar,
            Ask,
            DispatchRead,
            Replace,
            Ask,
            DispatchRead,
            Reply(0, true),
            Show,
        ];
        assert_eq!(run(&path).phase, Phase::Sent);
        path.extend([Reply(1, false), Show]);
        assert_eq!(run(&path).phase, Phase::Unknown);
        assert_eq!(
            run(&[
                LinkCalendar,
                AllowCalendar,
                Ask,
                DispatchRead,
                Reply(0, true),
                Revoke,
                Regrant,
                Show
            ])
            .phase,
            Phase::Discarded
        );
    }
}
