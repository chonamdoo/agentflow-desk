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
enum Between {
    Stable,
    Restart,
    Reconnect,
    OtherConnection,
    ParentReplaced,
    ChildReused,
    Offline,
    ChildDone,
    Revoked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    Requested,
    Unknown,
    Stopped,
    Completed,
    Failed,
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
    LoseUnknownOnRestart,
    LoseUnknownOnReconnect,
    ConvertFailure,
    ConvertCompletion,
    ReplayAfterDone,
    EnableUnsupported,
    StopFinished,
    ReplayOtherConnection,
    LoseRequestedOnRestart,
}

#[derive(Debug, Clone, Copy)]
struct Case {
    adapter: Adapter,
    isolated: bool,
    same_parent: bool,
    writable: bool,
    change: Change,
    between: Between,
    reply: Reply,
}

#[derive(Debug, Default)]
struct ResultState {
    sends: u8,
    parent_running: bool,
    sibling_running: bool,
    child: Option<Reply>,
    replayed: Option<Reply>,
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
    let mut receipt = None;
    for attempt in 0..2 {
        if attempt == 1 {
            match case.between {
                Between::Stable => (),
                Between::ParentReplaced | Between::ChildReused => current = false,
                Between::OtherConnection => current = fault == Fault::ReplayOtherConnection,
                Between::Restart | Between::Reconnect => {
                    current = false;
                    if receipt == Some(Reply::Unknown)
                        && matches!(
                            (case.between, fault),
                            (Between::Restart, Fault::LoseUnknownOnRestart)
                                | (Between::Reconnect, Fault::LoseUnknownOnReconnect)
                        )
                    {
                        receipt = None;
                    }
                    if receipt == Some(Reply::Requested)
                        && case.between == Between::Restart
                        && fault == Fault::LoseRequestedOnRestart
                    {
                        receipt = None;
                    }
                    if receipt.is_none() && case.change == Change::Stable {
                        current = true;
                    }
                }
                Between::ChildDone => {
                    if active && state.sends > 0 {
                        state.child = Some(Reply::Completed);
                    }
                    active = false;
                }
                Between::Offline | Between::Revoked => authorized = false,
            }
        }
        if (!observes && fault != Fault::EnableUnsupported)
            || (!isolated && fault != Fault::StreamOnly)
            || (!case.same_parent && fault != Fault::ParentBlind)
            || (!current && fault != Fault::StaleIdentity)
            || (!authorized && fault != Fault::StaleAccess)
            || fault == Fault::DropRequest
        {
            continue;
        }
        if !active
            && !matches!(
                (receipt, fault),
                (Some(_), Fault::ReplayAfterDone) | (None, Fault::StopFinished)
            )
        {
            continue;
        }
        if receipt.is_some() && fault != Fault::Duplicate {
            state.replayed = receipt;
            continue;
        }
        receipt = Some(case.reply);
        state.sends += 1;
        match fault {
            Fault::StopParent => state.parent_running = false,
            Fault::StopSibling => state.sibling_running = false,
            _ => (),
        }
        state.child = Some(match (case.reply, fault) {
            (Reply::Failed, Fault::ConvertFailure)
            | (Reply::Completed, Fault::ConvertCompletion)
            | (Reply::Requested | Reply::Unknown, Fault::OptimisticStop) => Reply::Stopped,
            (outcome, _) => outcome,
        });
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
    let running = matches!(case.reply, Reply::Requested | Reply::Unknown);
    let should_replay = can_stop && running && case.between == Between::Stable;
    if result.replayed != should_replay.then_some(case.reply) {
        return Some("stale");
    }
    let expected = if running && case.between == Between::ChildDone {
        Reply::Completed
    } else {
        case.reply
    };
    if result.child != can_stop.then_some(expected) {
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
                for between in [
                    Between::Stable,
                    Between::Restart,
                    Between::Reconnect,
                    Between::OtherConnection,
                    Between::ParentReplaced,
                    Between::ChildReused,
                    Between::Offline,
                    Between::ChildDone,
                    Between::Revoked,
                ] {
                    for reply in [
                        Reply::Requested,
                        Reply::Unknown,
                        Reply::Stopped,
                        Reply::Completed,
                        Reply::Failed,
                    ] {
                        check(Case {
                            adapter,
                            isolated: flags & 1 != 0,
                            same_parent: flags & 2 != 0,
                            writable: flags & 4 != 0,
                            change,
                            between,
                            reply,
                        });
                    }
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
        (Fault::LoseUnknownOnRestart, "duplicate"),
        (Fault::LoseUnknownOnReconnect, "duplicate"),
        (Fault::ConvertFailure, "evidence"),
        (Fault::ConvertCompletion, "evidence"),
        (Fault::ReplayAfterDone, "stale"),
        (Fault::EnableUnsupported, "unauthorized"),
        (Fault::StopFinished, "unauthorized"),
        (Fault::ReplayOtherConnection, "stale"),
        (Fault::LoseRequestedOnRestart, "duplicate"),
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
