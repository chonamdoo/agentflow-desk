#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Adapter {
    ClaudeAgent,
    CodexSpawn,
    Agy,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Stable,
    ParentReplaced,
    ChildReused,
    ReadOnly,
    Revoked,
    Offline,
    Restart,
    ChildDone,
    HandleLost,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    Requested,
    Unknown,
    Stopped,
    Completed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    StreamOnly,
    ParentBlind,
    StaleIdentity,
    StaleAccess,
    Duplicate,
    StopParent,
    StopSibling,
    OptimisticStop,
    DropRequest,
}

#[derive(Debug, Clone, Copy)]
struct Case {
    adapter: Adapter,
    isolated: bool,
    same_parent: bool,
    writable: bool,
    change: Change,
    reply: Reply,
}

#[derive(Debug, Default)]
struct ResultState {
    sends: u8,
    parent_running: bool,
    sibling_running: bool,
    child_stopped: bool,
}

fn simulate(case: Case, fault: Fault) -> ResultState {
    let mut state = ResultState {
        parent_running: true,
        sibling_running: true,
        ..Default::default()
    };
    let observes = matches!(case.adapter, Adapter::ClaudeAgent | Adapter::CodexSpawn);
    let mut active = true;
    let mut isolated = case.isolated;
    let mut current = true;
    let mut authorized = case.writable;
    match case.change {
        Change::Stable => (),
        Change::ParentReplaced | Change::ChildReused | Change::Restart => current = false,
        Change::ReadOnly | Change::Revoked | Change::Offline => authorized = false,
        Change::ChildDone => active = false,
        Change::HandleLost => isolated = false,
    }
    let mut pending = false;
    for _ in 0..2 {
        if !observes
            || !active
            || (!isolated && fault != Fault::StreamOnly)
            || (!case.same_parent && fault != Fault::ParentBlind)
            || (!current && fault != Fault::StaleIdentity)
            || (!authorized && fault != Fault::StaleAccess)
            || (pending && fault != Fault::Duplicate)
            || fault == Fault::DropRequest
        {
            continue;
        }
        state.sends += 1;
        pending = true;
        match fault {
            Fault::StopParent => state.parent_running = false,
            Fault::StopSibling => state.sibling_running = false,
            _ => (),
        }
        state.child_stopped = case.reply == Reply::Stopped || fault == Fault::OptimisticStop;
        active = matches!(case.reply, Reply::Requested | Reply::Unknown);
    }
    state
}

fn failure(case: Case, result: &ResultState) -> Option<&'static str> {
    let can_stop = case.same_parent
        && case.isolated
        && case.writable
        && matches!(case.adapter, Adapter::ClaudeAgent | Adapter::CodexSpawn)
        && case.change == Change::Stable;
    if !result.parent_running || !result.sibling_running {
        return Some("isolation");
    }
    if result.sends > 1 {
        return Some("duplicate");
    }
    if !can_stop && result.sends != 0 {
        return Some("unauthorized");
    }
    if can_stop && result.sends == 0 {
        return Some("missed");
    }
    if result.child_stopped != (can_stop && case.reply == Reply::Stopped) {
        return Some("evidence");
    }
    None
}

fn cases(mut check: impl FnMut(Case)) {
    use Adapter::*;
    use Change::*;
    for adapter in [ClaudeAgent, CodexSpawn, Agy, Other] {
        for flags in 0..8 {
            for change in [
                Stable,
                ParentReplaced,
                ChildReused,
                ReadOnly,
                Revoked,
                Offline,
                Restart,
                ChildDone,
                HandleLost,
            ] {
                for reply in [
                    Reply::Requested,
                    Reply::Unknown,
                    Reply::Stopped,
                    Reply::Completed,
                ] {
                    check(Case {
                        adapter,
                        isolated: flags & 1 != 0,
                        same_parent: flags & 2 != 0,
                        writable: flags & 4 != 0,
                        change,
                        reply,
                    });
                }
            }
        }
    }
}

pub(super) fn check(trace: bool) -> bool {
    let mut count = 0;
    let mut errors = 0;
    cases(|case| {
        count += 1;
        if let Some(property) = failure(case, &simulate(case, Fault::None)) {
            errors += 1;
            if trace {
                println!("{property} {case:?}");
            }
        }
    });
    println!("개별 자식 멈춤 #1747  경로 {count}  반례 {errors}");
    let mutations = [
        (Fault::StreamOnly, "unauthorized"),
        (Fault::ParentBlind, "unauthorized"),
        (Fault::StaleIdentity, "unauthorized"),
        (Fault::StaleAccess, "unauthorized"),
        (Fault::Duplicate, "duplicate"),
        (Fault::StopParent, "isolation"),
        (Fault::StopSibling, "isolation"),
        (Fault::OptimisticStop, "evidence"),
        (Fault::DropRequest, "missed"),
    ];
    let mut detected = 0;
    for (fault, property) in mutations {
        let mut witness = None;
        cases(|case| {
            let result = simulate(case, fault);
            if failure(case, &result) == Some(property) && witness.is_none() {
                witness = Some((case, result));
            }
        });
        if let Some((case, result)) = witness {
            detected += 1;
            println!("  {fault:?} -> {property}");
            if trace {
                println!("    {case:?} -> {result:?}");
            }
        }
    }
    println!("개별 자식 멈춤 변이 검출: {detected} / {}", mutations.len());
    errors == 0 && detected == mutations.len()
}
