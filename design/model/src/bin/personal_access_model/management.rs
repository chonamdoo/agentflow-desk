use Event::*;
use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    ReadGate,
    Remote,
    Scope,
    Secret,
    Read,
    Selection,
    Version,
    Clear,
    Alias,
    Superseded,
    Restore,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Access {
    #[default]
    Connected,
    Allowed,
    Removed,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct Snapshot {
    access: Access,
    readable: bool,
    fields: u8,
}

const DISPLAY: u8 = 1;
const GRANTS: u8 = 2;
const SUBJECT: u8 = 4;
const CREDENTIALS: u8 = 8;

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
struct State {
    access: Access,
    pending: Option<Snapshot>,
    superseded: bool,
    prior_grant: bool,
    visible: Option<Access>,
    switched: bool,
    changed: bool,
    editing: bool,
    edit_expired: bool,
    renamed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    List,
    RemoteList,
    ForeignList,
    Reply,
    EarlierReply,
    Reconnect,
    Allow,
    Withdraw,
    Disconnect,
    Switch,
    BeginEdit,
    Save,
}

fn next(mut s: State, event: Event, fault: Fault) -> Result<State, &'static str> {
    match event {
        List | RemoteList | ForeignList => {
            let local = event != RemoteList || fault == Fault::Remote;
            let owned = event != ForeignList || fault == Fault::Scope;
            let enabled = fault != Fault::ReadGate || s.access == Access::Allowed;
            if local && owned && enabled {
                if event != List {
                    return Err("wrong_owner");
                }
                let fields = if s.access == Access::Removed {
                    0
                } else {
                    DISPLAY | GRANTS | SUBJECT | CREDENTIALS
                };
                let reply = Snapshot {
                    access: s.access,
                    readable: s.access == Access::Allowed
                        || (fault == Fault::Read && s.access == Access::Connected),
                    fields: if fault == Fault::Secret {
                        fields
                    } else {
                        fields & (DISPLAY | GRANTS)
                    },
                };
                if reply.fields & (SUBJECT | CREDENTIALS) != 0 {
                    return Err("private_fields");
                }
                s.superseded |= s.pending.is_some();
                s.pending = Some(reply);
                s.visible = None;
                s.switched = false;
                s.changed = false;
            } else if event == List {
                return Err("management_blocked");
            }
        }
        EarlierReply if s.superseded => {
            if fault == Fault::Superseded {
                return Err("superseded_reply");
            }
            s.superseded = false;
        }
        Reply => {
            let Some(reply) = s.pending.take() else {
                return Ok(s);
            };
            if (!s.switched || fault == Fault::Selection) && (!s.changed || fault == Fault::Version)
            {
                if s.switched || s.changed {
                    return Err("old_reply");
                }
                if reply.readable != (s.access == Access::Allowed) {
                    return Err("false_permission");
                }
                s.visible = Some(reply.access);
            }
        }
        Allow | Withdraw | Disconnect | Switch | Reconnect => {
            let access = match (s.access, event) {
                (Access::Connected, Allow) => Access::Allowed,
                (Access::Allowed, Withdraw) => Access::Connected,
                (Access::Removed, Reconnect) => {
                    if s.prior_grant && fault == Fault::Restore {
                        return Err("grant_restored");
                    }
                    s.prior_grant = false;
                    Access::Connected
                }
                (Access::Connected | Access::Allowed, Disconnect) => {
                    s.prior_grant = s.access == Access::Allowed;
                    s.renamed = false;
                    Access::Removed
                }
                (_, Switch) => s.access,
                _ => return Ok(s),
            };
            if access == s.access && event != Switch {
                return Ok(s);
            }
            if s.pending.is_some() {
                s.switched |= event == Switch;
                s.changed |= event != Switch;
            }
            s.access = access;
            s.edit_expired |= s.editing;
            if fault != Fault::Clear {
                s.visible = None;
            }
            if s.visible.is_some() {
                return Err("stale_view");
            }
        }
        BeginEdit if matches!(s.visible, Some(Access::Connected | Access::Allowed)) => {
            s.editing = true;
            s.edit_expired = false;
        }
        Save if s.editing => {
            s.editing = false;
            if !s.edit_expired || fault == Fault::Alias {
                if s.edit_expired {
                    return Err("stale_alias");
                }
                s.renamed = true;
                s.visible = None;
                s.changed |= s.pending.is_some();
            }
            s.edit_expired = false;
        }
        _ => {}
    }
    Ok(s)
}

pub(super) fn verify() -> bool {
    let mut ok = true;
    for (fault, expected) in [
        (Fault::None, None),
        (Fault::ReadGate, Some("management_blocked")),
        (Fault::Remote, Some("wrong_owner")),
        (Fault::Scope, Some("wrong_owner")),
        (Fault::Secret, Some("private_fields")),
        (Fault::Read, Some("false_permission")),
        (Fault::Selection, Some("old_reply")),
        (Fault::Version, Some("old_reply")),
        (Fault::Clear, Some("stale_view")),
        (Fault::Alias, Some("stale_alias")),
        (Fault::Restore, Some("grant_restored")),
        (Fault::Superseded, Some("superseded_reply")),
    ] {
        let result = explore(
            State::default(),
            &fault,
            true,
            |&before, &fault| {
                [
                    List,
                    RemoteList,
                    ForeignList,
                    Reply,
                    EarlierReply,
                    Reconnect,
                    Allow,
                    Withdraw,
                    Disconnect,
                    Switch,
                    BeginEdit,
                    Save,
                ]
                .into_iter()
                .filter_map(|event| {
                    let target = match next(before, event, fault) {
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
            "Management {fault:?} states={} transitions={} violations={}",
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
    fn run(events: &[Event]) -> State {
        events
            .iter()
            .fold(State::default(), |s, &e| next(s, e, Fault::None).unwrap())
    }

    #[test]
    fn reconnect_does_not_inherit_permission_or_accept_old_replies() {
        let mut path = vec![
            List,
            Reply,
            BeginEdit,
            Save,
            Allow,
            List,
            Disconnect,
            Reconnect,
            List,
            EarlierReply,
        ];
        let s = run(&path);
        assert!(s.visible.is_none() && !s.renamed);
        path.extend([Reply, EarlierReply]);
        assert_eq!(run(&path).visible, Some(Access::Connected));
    }

    #[test]
    fn no_grant_is_needed_to_manage() {
        let mut path = vec![List, Reply, BeginEdit, Save, List, Reply];
        let s = run(&path);
        assert!(s.renamed);
        assert_eq!(s.visible, Some(Access::Connected));
        path.extend([Allow, List, Reply]);
        assert_eq!(run(&path).visible, Some(Access::Allowed));
        path.extend([Withdraw, List, Reply]);
        assert_eq!(run(&path).visible, Some(Access::Connected));
        path.extend([Disconnect, List, Reply]);
        assert_eq!(run(&path).visible, Some(Access::Removed));
    }

    #[test]
    fn late_reply_and_edit_cannot_cross_selection_or_permission_changes() {
        for change in [
            &[Withdraw, Allow][..],
            &[Switch, Switch][..],
            &[Disconnect][..],
        ] {
            let mut path = vec![Allow, List, Reply, BeginEdit, List];
            path.extend_from_slice(change);
            path.extend([Reply, Save]);
            let s = run(&path);
            assert!(!s.renamed);
            assert_eq!(s.visible, None);
        }
    }
}
