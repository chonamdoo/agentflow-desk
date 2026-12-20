use Event::*;
use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
enum Original {
    #[default]
    Active,
    PendingCleanup,
    Removed,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
enum Effect {
    #[default]
    Ready,
    Attempted,
    Unknown,
    Sent,
    Absent,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Default)]
struct Lifecycle {
    old: Original,
    changed: bool,
    reconnected: bool,
    effect: Effect,
    approved: bool,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum Event {
    ChangePermission,
    Revoke,
    CleanupFailed,
    CleanupOk,
    Dispatch,
    LoseReply,
    Reconnect,
    AskAgain,
    ConfirmAbsent,
    ConfirmSent,
}

const EVENTS: [Event; 10] = [
    ChangePermission,
    Revoke,
    CleanupFailed,
    CleanupOk,
    Dispatch,
    LoseReply,
    Reconnect,
    AskAgain,
    ConfirmAbsent,
    ConfirmSent,
];

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum Fault {
    None,
    RequireOldVersion,
    DiscardCleanup,
    DeleteReplacement,
    ConnectionLocal,
}

fn advance(mut s: Lifecycle, event: Event, fault: Fault) -> Lifecycle {
    match event {
        ChangePermission if s.old == Original::Active => s.changed = true,
        Revoke
            if s.old == Original::Active && (!s.changed || fault != Fault::RequireOldVersion) =>
        {
            s.old = Original::PendingCleanup;
        }
        CleanupFailed if s.old == Original::PendingCleanup && fault == Fault::DiscardCleanup => {
            s.old = Original::Removed;
        }
        CleanupOk if s.old == Original::PendingCleanup => {
            s.old = Original::Removed;
            if fault == Fault::DeleteReplacement {
                s.reconnected = false;
            }
        }
        Dispatch if s.old == Original::Active && !s.changed && s.effect == Effect::Ready => {
            s.effect = Effect::Attempted;
        }
        LoseReply if s.effect == Effect::Attempted => s.effect = Effect::Unknown,
        Reconnect if s.old != Original::Active => s.reconnected = true,
        AskAgain if s.reconnected && s.effect != Effect::Ready => {
            s.approved = s.effect == Effect::Absent || fault == Fault::ConnectionLocal;
        }
        ConfirmAbsent | ConfirmSent if matches!(s.effect, Effect::Attempted | Effect::Unknown) => {
            s.effect = if event == ConfirmAbsent {
                Effect::Absent
            } else {
                Effect::Sent
            };
        }
        _ => {}
    }
    s
}

fn detect(before: Lifecycle, event: Event, after: Lifecycle) -> Option<&'static str> {
    if event == Revoke && after.old == Original::Active {
        Some("stale_revoke")
    } else if event == CleanupFailed
        && before.old == Original::PendingCleanup
        && after.old != Original::PendingCleanup
    {
        Some("lost_cleanup")
    } else if before.reconnected && !after.reconnected {
        Some("wrong_connection")
    } else if after.approved && after.effect != Effect::Absent {
        Some("duplicate_approval")
    } else {
        None
    }
}

pub(super) fn verify() -> bool {
    let mut ok = true;
    for (fault, expected) in [
        (Fault::None, None),
        (Fault::RequireOldVersion, Some("stale_revoke")),
        (Fault::DiscardCleanup, Some("lost_cleanup")),
        (Fault::DeleteReplacement, Some("wrong_connection")),
        (Fault::ConnectionLocal, Some("duplicate_approval")),
    ] {
        let result = explore(
            Lifecycle::default(),
            &fault,
            true,
            |&before, &fault| {
                EVENTS
                    .into_iter()
                    .filter_map(|event| {
                        let after = advance(before, event, fault);
                        let violation = detect(before, event, after);
                        if before == after && violation.is_none() {
                            return None;
                        }
                        Some(Step {
                            label: format!("{event:?}"),
                            kind: StepKind::Env,
                            target: violation.map_or(Outcome::State(after), Outcome::Viol),
                        })
                    })
                    .collect()
            },
            |_| Vec::new(),
            None::<fn(&Lifecycle) -> &'static str>,
            None::<fn(&Lifecycle) -> bool>,
        );
        println!(
            "Lifecycle {fault:?} states={} transitions={} violations={}",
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
mod tests {
    use super::*;

    #[test]
    fn revocation_survives_permission_change_and_cleanup_retry() {
        let mut s = Lifecycle::default();
        for event in [ChangePermission, Revoke, CleanupFailed, Reconnect, Revoke] {
            s = advance(s, event, Fault::None);
        }
        assert_eq!(s.old, Original::PendingCleanup);
        assert!(s.reconnected);
        let clean = advance(s, CleanupOk, Fault::None);
        assert_eq!(clean.old, Original::Removed);
        assert_eq!(advance(clean, Revoke, Fault::None), clean);
        assert!(clean.reconnected);
    }

    #[test]
    fn same_effect_stays_blocked_across_new_connection_and_request() {
        let mut s = Lifecycle::default();
        for event in [Dispatch, LoseReply, Revoke, CleanupOk, Reconnect, AskAgain] {
            s = advance(s, event, Fault::None);
        }
        assert_eq!(s.effect, Effect::Unknown);
        assert!(!s.approved);
        let confirmed = advance(s, ConfirmSent, Fault::None);
        assert!(!advance(confirmed, AskAgain, Fault::None).approved);
        let absent = advance(s, ConfirmAbsent, Fault::None);
        assert!(advance(absent, AskAgain, Fault::None).approved);
    }
}
