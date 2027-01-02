#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Adapter {
    ClaudeAgent,
    AcpProbed,
    AcpUnprobed,
    CodexSpawn,
    Agy,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lifecycle {
    Running,
    Completed,
    Aborted,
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
    RunnerUnavailable,
    PersistFailed,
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
    ChildStopped,
    Revoked,
    HandleLost,
    RunnerUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reply {
    Requested,
    Unknown,
    ControlError,
    Stopped,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Receipt {
    Requested,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChildState {
    Untouched,
    PendingRequested,
    PendingUnknown,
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
    FallbackParentInterruptOnCodex,
    FallbackParentInterruptOnRunnerUnavailable,
    FallbackParentInterruptOnControlError,
    OptimisticStop,
    DropRequest,
    LoseUnknownOnRestart,
    LoseUnknownOnReconnect,
    LoseRequestedOnRestart,
    LoseRequestedOnReconnect,
    SkipRestartUnknownRestore,
    ConvertFailure,
    ConvertCompletion,
    ReplayAfterDone,
    EnableUnsupported,
    EnableCodex,
    StopFinished,
    ReplayOtherConnection,
    RejectReplayOnDisconnect,
    SendWhenRunnerUnavailable,
    PersistOnRunnerUnavailable,
    SendOnPersistFailure,
    SendBeforePersist,
    RetryControlError,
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

#[derive(Debug)]
struct ResultState {
    sends: u8,
    persisted: bool,
    parent: Lifecycle,
    sibling: Lifecycle,
    child: ChildState,
    replayed: Option<Receipt>,
}

fn simulate(case: Case, fault: Fault) -> ResultState {
    let mut state = ResultState {
        sends: 0,
        persisted: false,
        parent: Lifecycle::Running,
        sibling: Lifecycle::Running,
        child: ChildState::Untouched,
        replayed: None,
    };
    let supported_adapter = match case.adapter {
        Adapter::ClaudeAgent | Adapter::AcpProbed => true,
        Adapter::CodexSpawn => fault == Fault::EnableCodex,
        Adapter::AcpUnprobed | Adapter::Agy | Adapter::Other => fault == Fault::EnableUnsupported,
    };
    let mut active = true;
    let mut isolated = case.isolated;
    let mut current = true;
    let mut authorized = case.writable;
    let mut runner_ready = true;
    let mut persist_ok = true;
    match case.change {
        Change::Stable => (),
        Change::ParentReplaced | Change::ChildReused | Change::Restart => current = false,
        Change::ReadOnly | Change::Revoked | Change::Offline => authorized = false,
        Change::ChildDone => active = false,
        Change::HandleLost => isolated = false,
        Change::RunnerUnavailable => runner_ready = false,
        Change::PersistFailed => persist_ok = false,
    }
    let mut receipt = None;
    for attempt in 0..2 {
        if attempt == 1 {
            match case.between {
                Between::Stable => (),
                Between::ParentReplaced | Between::ChildReused => current = false,
                Between::OtherConnection => current = fault == Fault::ReplayOtherConnection,
                Between::Restart => {
                    current = false;
                    if receipt == Some(Receipt::Unknown) && fault == Fault::LoseUnknownOnRestart {
                        receipt = None;
                    }
                    if receipt == Some(Receipt::Requested) {
                        if fault == Fault::LoseRequestedOnRestart {
                            receipt = None;
                        } else if fault != Fault::SkipRestartUnknownRestore && active {
                            receipt = Some(Receipt::Unknown);
                            state.child = ChildState::PendingUnknown;
                        }
                    }
                    if receipt.is_none() && case.change == Change::Stable {
                        current = true;
                    }
                }
                Between::Reconnect => {
                    current = false;
                    if receipt == Some(Receipt::Unknown) && fault == Fault::LoseUnknownOnReconnect {
                        receipt = None;
                    }
                    if receipt == Some(Receipt::Requested)
                        && fault == Fault::LoseRequestedOnReconnect
                    {
                        receipt = None;
                    }
                    if receipt.is_none() && case.change == Change::Stable {
                        current = true;
                    }
                }
                Between::ChildDone => {
                    if active && state.sends > 0 {
                        state.child = ChildState::Completed;
                    }
                    active = false;
                }
                Between::ChildStopped => {
                    if active && state.sends > 0 {
                        state.child = ChildState::Stopped;
                        if state.sibling != Lifecycle::Aborted {
                            state.sibling = Lifecycle::Completed;
                        }
                        if state.parent != Lifecycle::Aborted {
                            state.parent = Lifecycle::Completed;
                        }
                    }
                    active = false;
                }
                Between::Offline | Between::Revoked => authorized = false,
                Between::HandleLost => isolated = false,
                Between::RunnerUnavailable => runner_ready = false,
            }
        }
        if (!case.same_parent && fault != Fault::ParentBlind)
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
        if !supported_adapter {
            if fault == Fault::FallbackParentInterruptOnCodex
                && case.adapter == Adapter::CodexSpawn
                && case.same_parent
                && authorized
                && current
                && active
            {
                state.parent = Lifecycle::Aborted;
            }
            continue;
        }
        if !current && fault != Fault::StaleIdentity {
            continue;
        }
        if receipt.is_some() && fault != Fault::Duplicate {
            if fault == Fault::RejectReplayOnDisconnect && (!isolated || !runner_ready) {
                continue;
            }
            state.replayed = receipt;
            continue;
        }
        if !isolated && fault != Fault::StreamOnly {
            continue;
        }
        if !runner_ready && fault != Fault::SendWhenRunnerUnavailable {
            if fault == Fault::PersistOnRunnerUnavailable {
                state.persisted = true;
            }
            if fault == Fault::FallbackParentInterruptOnRunnerUnavailable {
                state.parent = Lifecycle::Aborted;
            }
            continue;
        }
        if !persist_ok && fault != Fault::SendOnPersistFailure {
            continue;
        }
        if fault == Fault::SendBeforePersist {
            state.sends += 1;
            continue;
        }
        let next_receipt = match case.reply {
            Reply::Unknown | Reply::ControlError => Receipt::Unknown,
            Reply::Requested | Reply::Stopped | Reply::Completed | Reply::Failed => {
                Receipt::Requested
            }
        };
        state.persisted = true;
        receipt = Some(next_receipt);
        state.sends += 1;
        if case.reply == Reply::ControlError && fault == Fault::RetryControlError {
            state.sends += 1;
        }
        match fault {
            Fault::StopParent => state.parent = Lifecycle::Aborted,
            Fault::StopSibling => state.sibling = Lifecycle::Aborted,
            Fault::FallbackParentInterruptOnControlError if case.reply == Reply::ControlError => {
                state.parent = Lifecycle::Aborted;
            }
            _ => (),
        }
        state.child = match (case.reply, fault) {
            (Reply::Failed, Fault::ConvertFailure)
            | (Reply::Completed, Fault::ConvertCompletion)
            | (Reply::Requested | Reply::Unknown | Reply::ControlError, Fault::OptimisticStop) => {
                ChildState::Stopped
            }
            (Reply::Requested, _) => ChildState::PendingRequested,
            (Reply::Unknown | Reply::ControlError, _) => ChildState::PendingUnknown,
            (Reply::Stopped, _) => ChildState::Stopped,
            (Reply::Completed, _) => ChildState::Completed,
            (Reply::Failed, _) => ChildState::Failed,
        };
        if case.reply == Reply::Stopped {
            if state.sibling != Lifecycle::Aborted {
                state.sibling = Lifecycle::Completed;
            }
            if state.parent != Lifecycle::Aborted {
                state.parent = Lifecycle::Completed;
            }
        }
        active = matches!(
            case.reply,
            Reply::Requested | Reply::Unknown | Reply::ControlError
        );
    }
    state
}

fn failure(case: Case, result: &ResultState) -> Option<&'static str> {
    let can_stop = case.same_parent
        && case.isolated
        && case.writable
        && matches!(case.adapter, Adapter::ClaudeAgent | Adapter::AcpProbed)
        && case.change == Change::Stable;
    let running = matches!(
        case.reply,
        Reply::Requested | Reply::Unknown | Reply::ControlError
    );
    let expected_child_stopped = can_stop
        && (case.reply == Reply::Stopped || (running && case.between == Between::ChildStopped));
    if expected_child_stopped {
        if result.parent != Lifecycle::Completed || result.sibling != Lifecycle::Completed {
            return Some("isolation");
        }
    } else if result.parent == Lifecycle::Aborted || result.sibling == Lifecycle::Aborted {
        return Some("isolation");
    }
    if result.sends > 1 {
        return Some("duplicate");
    }
    if !can_stop && result.sends != 0 {
        return Some("unauthorized");
    }
    if !can_stop
        && (result.persisted || result.child != ChildState::Untouched || result.replayed.is_some())
    {
        return Some("corruption");
    }
    if can_stop && (result.sends == 0 || !result.persisted) {
        return Some("missed");
    }
    let expected_receipt = match case.reply {
        Reply::Unknown | Reply::ControlError => Receipt::Unknown,
        Reply::Requested | Reply::Stopped | Reply::Completed | Reply::Failed => Receipt::Requested,
    };
    let should_replay = can_stop
        && running
        && matches!(
            case.between,
            Between::Stable | Between::HandleLost | Between::RunnerUnavailable
        );
    if result.replayed != should_replay.then_some(expected_receipt) {
        return Some("stale");
    }
    let expected_child = if !can_stop {
        ChildState::Untouched
    } else if running && case.between == Between::ChildDone {
        ChildState::Completed
    } else if running && case.between == Between::ChildStopped {
        ChildState::Stopped
    } else if case.reply == Reply::Requested && case.between == Between::Restart {
        ChildState::PendingUnknown
    } else {
        match case.reply {
            Reply::Requested => ChildState::PendingRequested,
            Reply::Unknown | Reply::ControlError => ChildState::PendingUnknown,
            Reply::Stopped => ChildState::Stopped,
            Reply::Completed => ChildState::Completed,
            Reply::Failed => ChildState::Failed,
        }
    };
    if result.child != expected_child {
        return Some("evidence");
    }
    None
}

fn cases(mut check: impl FnMut(Case)) {
    use Adapter::*;
    use Change::*;
    for adapter in [ClaudeAgent, AcpProbed, AcpUnprobed, CodexSpawn, Agy, Other] {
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
                RunnerUnavailable,
                PersistFailed,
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
                    Between::ChildStopped,
                    Between::Revoked,
                    Between::HandleLost,
                    Between::RunnerUnavailable,
                ] {
                    for reply in [
                        Reply::Requested,
                        Reply::Unknown,
                        Reply::ControlError,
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
        (Fault::FallbackParentInterruptOnCodex, "isolation"),
        (
            Fault::FallbackParentInterruptOnRunnerUnavailable,
            "isolation",
        ),
        (Fault::FallbackParentInterruptOnControlError, "isolation"),
        (Fault::OptimisticStop, "evidence"),
        (Fault::DropRequest, "missed"),
        (Fault::LoseUnknownOnRestart, "duplicate"),
        (Fault::LoseUnknownOnReconnect, "duplicate"),
        (Fault::LoseRequestedOnRestart, "duplicate"),
        (Fault::LoseRequestedOnReconnect, "duplicate"),
        (Fault::SkipRestartUnknownRestore, "evidence"),
        (Fault::ConvertFailure, "evidence"),
        (Fault::ConvertCompletion, "evidence"),
        (Fault::ReplayAfterDone, "stale"),
        (Fault::EnableUnsupported, "unauthorized"),
        (Fault::EnableCodex, "unauthorized"),
        (Fault::StopFinished, "unauthorized"),
        (Fault::ReplayOtherConnection, "stale"),
        (Fault::RejectReplayOnDisconnect, "stale"),
        (Fault::SendWhenRunnerUnavailable, "unauthorized"),
        (Fault::PersistOnRunnerUnavailable, "corruption"),
        (Fault::SendOnPersistFailure, "unauthorized"),
        (Fault::SendBeforePersist, "duplicate"),
        (Fault::RetryControlError, "duplicate"),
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
