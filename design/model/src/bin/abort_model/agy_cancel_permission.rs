#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PermRpc {
    None,
    PendingBeforeCancel,
    PendingTwoBeforeCancel,
    AlreadyAnsweredAllowBeforeCancel,
    WriteStartedBeforeCancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LateArrival {
    None,
    NewId,
    DuplicatePendingId,
    DuplicateAnsweredId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApprovalRace {
    StillPending,
    ApprovedUnconsumed,
    DeniedUnconsumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IoOutcome {
    Healthy,
    NotifyWriteFailed,
    ReplyWriteFailed,
    StdinStalled,
    NoSessionId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    NoTrackPendingIds,
    NoReplyPendingOnCancel,
    ReplyPendingBeforeCancelNotify,
    NoDedupAnsweredIds,
    IgnoreWriteStartedGuard,
    CloseSessionOnCancelIoFail,
    IgnoreUnrepliedFailure,
    SkipDbExpireOnCancel,
    CrossTurnApprovalReuse,
    SendCancelWithoutSessionId,
}

#[derive(Debug, Clone, Copy)]
struct Case {
    perm_rpc: PermRpc,
    late_arrival: LateArrival,
    race: ApprovalRace,
    io: IoOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RpcState {
    Pending,
    WriteStarted,
    Replied,
}

#[derive(Debug)]
struct ResultState {
    cancel_notify_sent: bool,
    cancel_notify_before_pending_reply: bool,
    replies_by_id: [u8; 3],
    allow_sent_by_id: [u8; 3],
    cancelled_sent_by_id: [u8; 3],
    deadlines_used: u8,
    close_session_called: bool,
    failure_reported: bool,
    db_pending_left: bool,
    new_turn_consumed_old_approval: bool,
    new_turn_leaked_state: bool,
}

fn simulate(case: Case, fault: Fault) -> ResultState {
    let mut rpc_states: [Option<RpcState>; 3] = [None, None, None];
    let mut allow_sent = [0u8; 3];
    let mut cancelled_sent = [0u8; 3];
    let mut replies = [0u8; 3];
    let mut db_pending = false;
    let mut db_approved_unconsumed = false;
    let track_pending = fault != Fault::NoTrackPendingIds;
    match case.perm_rpc {
        PermRpc::None => {}
        PermRpc::PendingBeforeCancel => {
            if track_pending {
                rpc_states[0] = Some(RpcState::Pending);
            }
            match case.race {
                ApprovalRace::StillPending => db_pending = true,
                ApprovalRace::ApprovedUnconsumed => db_approved_unconsumed = true,
                ApprovalRace::DeniedUnconsumed => {}
            }
        }
        PermRpc::PendingTwoBeforeCancel => {
            if track_pending {
                rpc_states[0] = Some(RpcState::Pending);
                rpc_states[1] = Some(RpcState::Pending);
            }
            match case.race {
                ApprovalRace::StillPending => db_pending = true,
                ApprovalRace::ApprovedUnconsumed => db_approved_unconsumed = true,
                ApprovalRace::DeniedUnconsumed => {}
            }
        }
        PermRpc::AlreadyAnsweredAllowBeforeCancel => {
            rpc_states[0] = Some(RpcState::Replied);
            replies[0] = 1;
            allow_sent[0] = 1;
        }
        PermRpc::WriteStartedBeforeCancel => {
            rpc_states[0] = Some(RpcState::WriteStarted);
            allow_sent[0] = 1;
        }
    }

    if fault != Fault::SkipDbExpireOnCancel {
        db_pending = false;
    }

    let mut cancel_notify_sent = false;
    let mut first_write: Option<u8> = None;
    let mut io_ok = true;
    let deadlines_used = 1u8;
    let has_session = case.io != IoOutcome::NoSessionId;
    let should_notify = has_session || fault == Fault::SendCancelWithoutSessionId;

    let send_pending = |rpc_states: &mut [Option<RpcState>; 3],
                        replies: &mut [u8; 3],
                        cancelled_sent: &mut [u8; 3],
                        first_write: &mut Option<u8>,
                        io_ok: &mut bool| {
        if fault == Fault::NoReplyPendingOnCancel {
            return;
        }
        for idx in 0..2 {
            let st = rpc_states[idx];
            let should_send = match st {
                Some(RpcState::Pending) => true,
                Some(RpcState::WriteStarted) => fault == Fault::IgnoreWriteStartedGuard,
                Some(RpcState::Replied) => fault == Fault::NoDedupAnsweredIds,
                None => false,
            };
            if !should_send {
                continue;
            }
            if !*io_ok {
                break;
            }
            if *first_write == None {
                *first_write = Some(2);
            }
            if st == Some(RpcState::Pending) {
                rpc_states[idx] = Some(RpcState::WriteStarted);
            }
            match case.io {
                IoOutcome::ReplyWriteFailed | IoOutcome::StdinStalled => {
                    *io_ok = false;
                    break;
                }
                IoOutcome::Healthy | IoOutcome::NoSessionId => {
                    rpc_states[idx] = Some(RpcState::Replied);
                    replies[idx] = replies[idx].saturating_add(1);
                    cancelled_sent[idx] = cancelled_sent[idx].saturating_add(1);
                }
                IoOutcome::NotifyWriteFailed => {
                    *io_ok = false;
                    break;
                }
            }
        }
    };

    if fault == Fault::ReplyPendingBeforeCancelNotify {
        send_pending(
            &mut rpc_states,
            &mut replies,
            &mut cancelled_sent,
            &mut first_write,
            &mut io_ok,
        );
    }

    if should_notify && io_ok {
        match case.io {
            IoOutcome::NotifyWriteFailed | IoOutcome::StdinStalled => {
                io_ok = false;
            }
            IoOutcome::Healthy | IoOutcome::ReplyWriteFailed => {
                cancel_notify_sent = true;
                if first_write.is_none() {
                    first_write = Some(1);
                }
            }
            IoOutcome::NoSessionId => {
                cancel_notify_sent = true;
                if first_write.is_none() {
                    first_write = Some(1);
                }
            }
        }
    }

    if fault != Fault::ReplyPendingBeforeCancelNotify {
        send_pending(
            &mut rpc_states,
            &mut replies,
            &mut cancelled_sent,
            &mut first_write,
            &mut io_ok,
        );
    }

    if io_ok && has_session {
        let late_idx = match case.late_arrival {
            LateArrival::None => None,
            LateArrival::NewId => Some(2),
            LateArrival::DuplicatePendingId => Some(0),
            LateArrival::DuplicateAnsweredId => Some(0),
        };
        if let Some(idx) = late_idx {
            let already_started = matches!(
                rpc_states[idx],
                Some(RpcState::WriteStarted | RpcState::Replied)
            );
            let skip = already_started
                && fault != Fault::NoDedupAnsweredIds
                && !(rpc_states[idx] == Some(RpcState::WriteStarted)
                    && fault == Fault::IgnoreWriteStartedGuard);
            if !skip {
                if case.io == IoOutcome::ReplyWriteFailed {
                    rpc_states[idx] = Some(RpcState::WriteStarted);
                    io_ok = false;
                } else {
                    rpc_states[idx] = Some(RpcState::Replied);
                    replies[idx] = replies[idx].saturating_add(1);
                    cancelled_sent[idx] = cancelled_sent[idx].saturating_add(1);
                }
            }
        }
    }

    let unreplied_exists = rpc_states
        .iter()
        .any(|s| matches!(s, Some(RpcState::Pending | RpcState::WriteStarted)));
    let failure_reported = fault != Fault::IgnoreUnrepliedFailure && !io_ok && unreplied_exists;

    let close_session_called = if fault == Fault::CloseSessionOnCancelIoFail {
        has_session
    } else {
        has_session && io_ok
    };
    let deadlines_total = if !io_ok && close_session_called {
        deadlines_used + 1
    } else {
        deadlines_used
    };

    let cancel_notify_before_pending_reply = if cancel_notify_sent && cancelled_sent[0] > 0 {
        first_write == Some(1)
    } else {
        true
    };

    let new_turn_consumed_old_approval =
        db_approved_unconsumed && fault == Fault::CrossTurnApprovalReuse;

    ResultState {
        cancel_notify_sent,
        cancel_notify_before_pending_reply,
        replies_by_id: replies,
        allow_sent_by_id: allow_sent,
        cancelled_sent_by_id: cancelled_sent,
        deadlines_used: deadlines_total,
        close_session_called,
        failure_reported,
        db_pending_left: db_pending,
        new_turn_consumed_old_approval,
        new_turn_leaked_state: false,
    }
}

fn failure(case: Case, res: &ResultState) -> Option<&'static str> {
    if res.db_pending_left {
        return Some("db_pending_left");
    }
    if case.io == IoOutcome::NoSessionId && res.cancel_notify_sent {
        return Some("unauth_cancel_notify");
    }
    if res.replies_by_id.iter().any(|&c| c > 1) {
        return Some("duplicate_reply");
    }
    if matches!(case.perm_rpc, PermRpc::WriteStartedBeforeCancel) && res.cancelled_sent_by_id[0] > 0
    {
        return Some("write_started_double_reply");
    }
    if matches!(
        case.perm_rpc,
        PermRpc::PendingBeforeCancel | PermRpc::PendingTwoBeforeCancel
    ) && res.allow_sent_by_id.iter().any(|&c| c > 0)
    {
        return Some("late_allow_sent");
    }
    if res.new_turn_consumed_old_approval {
        return Some("cross_turn_approval_reuse");
    }
    if res.new_turn_leaked_state {
        return Some("new_turn_leaked_state");
    }
    let reply_write_triggered = matches!(
        case.perm_rpc,
        PermRpc::PendingBeforeCancel | PermRpc::PendingTwoBeforeCancel
    ) || (case.late_arrival == LateArrival::NewId
        && case.io != IoOutcome::NoSessionId);
    let expect_io_fail = matches!(
        case.io,
        IoOutcome::NotifyWriteFailed | IoOutcome::StdinStalled
    ) || (case.io == IoOutcome::ReplyWriteFailed && reply_write_triggered);
    if expect_io_fail {
        if res.deadlines_used > 1 || res.close_session_called {
            return Some("exceeded_single_deadline");
        }
        let had_pending_or_in_flight = matches!(
            case.perm_rpc,
            PermRpc::PendingBeforeCancel
                | PermRpc::PendingTwoBeforeCancel
                | PermRpc::WriteStartedBeforeCancel
        ) || (case.io == IoOutcome::ReplyWriteFailed
            && case.late_arrival == LateArrival::NewId
            && case.io != IoOutcome::NoSessionId);
        if had_pending_or_in_flight && !res.failure_reported {
            return Some("missing_unreplied_failure");
        }
        return None;
    }
    if !res.cancel_notify_before_pending_reply {
        return Some("cancel_after_pending_reply");
    }
    if matches!(case.io, IoOutcome::Healthy | IoOutcome::NoSessionId) {
        match case.perm_rpc {
            PermRpc::None => {}
            PermRpc::PendingBeforeCancel => {
                if res.cancelled_sent_by_id[0] != 1 {
                    return Some("pending_not_cancelled_once");
                }
            }
            PermRpc::PendingTwoBeforeCancel => {
                if res.cancelled_sent_by_id[0] != 1 || res.cancelled_sent_by_id[1] != 1 {
                    return Some("pending_not_cancelled_once");
                }
            }
            PermRpc::AlreadyAnsweredAllowBeforeCancel => {
                if res.cancelled_sent_by_id[0] != 0 || res.replies_by_id[0] != 1 {
                    return Some("duplicate_reply");
                }
            }
            PermRpc::WriteStartedBeforeCancel => {}
        }
    }
    if case.io == IoOutcome::Healthy && case.late_arrival == LateArrival::NewId {
        if res.cancelled_sent_by_id[2] != 1 {
            return Some("late_new_id_not_cancelled");
        }
    }
    None
}

fn cases(mut check: impl FnMut(Case)) {
    for perm_rpc in [
        PermRpc::None,
        PermRpc::PendingBeforeCancel,
        PermRpc::PendingTwoBeforeCancel,
        PermRpc::AlreadyAnsweredAllowBeforeCancel,
        PermRpc::WriteStartedBeforeCancel,
    ] {
        for late_arrival in [
            LateArrival::None,
            LateArrival::NewId,
            LateArrival::DuplicatePendingId,
            LateArrival::DuplicateAnsweredId,
        ] {
            for race in [
                ApprovalRace::StillPending,
                ApprovalRace::ApprovedUnconsumed,
                ApprovalRace::DeniedUnconsumed,
            ] {
                for io in [
                    IoOutcome::Healthy,
                    IoOutcome::NotifyWriteFailed,
                    IoOutcome::ReplyWriteFailed,
                    IoOutcome::StdinStalled,
                    IoOutcome::NoSessionId,
                ] {
                    check(Case {
                        perm_rpc,
                        late_arrival,
                        race,
                        io,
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
    println!("agy 취소 대기 승인 #4187  경로 {count}  반례 {errors}");
    let mutations = [
        (Fault::NoTrackPendingIds, "pending_not_cancelled_once"),
        (Fault::NoReplyPendingOnCancel, "pending_not_cancelled_once"),
        (
            Fault::ReplyPendingBeforeCancelNotify,
            "cancel_after_pending_reply",
        ),
        (Fault::NoDedupAnsweredIds, "duplicate_reply"),
        (Fault::IgnoreWriteStartedGuard, "write_started_double_reply"),
        (
            Fault::CloseSessionOnCancelIoFail,
            "exceeded_single_deadline",
        ),
        (Fault::IgnoreUnrepliedFailure, "missing_unreplied_failure"),
        (Fault::SkipDbExpireOnCancel, "db_pending_left"),
        (Fault::CrossTurnApprovalReuse, "cross_turn_approval_reuse"),
        (Fault::SendCancelWithoutSessionId, "unauth_cancel_notify"),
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
    println!(
        "agy 취소 대기 승인 변이 검출: {detected} / {}",
        mutations.len()
    );
    errors == 0 && detected == mutations.len()
}
