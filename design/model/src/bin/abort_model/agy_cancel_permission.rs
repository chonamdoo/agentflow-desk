const TURN_1_ID: u8 = 1;
const TURN_2_ID: u8 = 2;
const CANCEL_GRACE_MS: u32 = 250;
const CLOSE_GRACE_MS: u32 = 2000;
const SINGLE_DEADLINE_MS: u32 = CANCEL_GRACE_MS;

const SLOT_PENDING_1: usize = 0;
const SLOT_PENDING_2: usize = 1;
const SLOT_ANSWERED_OR_IN_FLIGHT: usize = 2;
const SLOT_LATE_NEW: usize = 3;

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
    ConsumedUnsent,
    QueuedUnrecorded,
    HoldingPublishLock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IoOutcome {
    Healthy,
    NotifyWriteFailed,
    ReplyWriteFailed,
    ReadError,
    EarlyEof,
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
    AddSecondCloseGrace,
    IgnoreUnrepliedFailure,
    SkipDbExpireOnCancel,
    SkipTurnIdCheck,
    SendAllowOnCancelRace,
    SendConsumedAllowOnCancel,
    SendCancelWithoutSessionId,
    SkipWaiterDrain,
    ExpireBlocksWaiterDrain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeadlockKind {
    PublishLock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CleanupSchedule {
    Concurrent,
    ExpireFirst,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApprovalStatus {
    Pending,
    Approved,
    Denied,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ApprovalRow {
    turn_id: u8,
    status: ApprovalStatus,
    consumed: bool,
}

#[derive(Debug)]
struct ResultState {
    cancel_notify_sent: bool,
    cancel_notify_before_pending_reply: bool,
    replies_by_id: [u8; 4],
    allow_sent_by_id: [u8; 4],
    cancelled_sent_by_id: [u8; 4],
    io_ok: bool,
    elapsed_ms: u32,
    close_session_called: bool,
    failure_reported: bool,
    db_pending_left: bool,
    deadlock: Option<DeadlockKind>,
    new_turn_consumed_old_approval: bool,
}

fn simulate(case: Case, fault: Fault) -> ResultState {
    let mut rpc_states: [Option<RpcState>; 4] = [None, None, None, None];
    let mut allow_sent = [0u8; 4];
    let mut cancelled_sent = [0u8; 4];
    let mut replies = [0u8; 4];
    let mut approval_row: Option<ApprovalRow> = None;
    let track_pending = fault != Fault::NoTrackPendingIds;

    match case.perm_rpc {
        PermRpc::None => {}
        PermRpc::PendingBeforeCancel | PermRpc::PendingTwoBeforeCancel => {
            if track_pending {
                rpc_states[SLOT_PENDING_1] = Some(RpcState::Pending);
                if case.perm_rpc == PermRpc::PendingTwoBeforeCancel {
                    rpc_states[SLOT_PENDING_2] = Some(RpcState::Pending);
                }
            }
            let status = match case.race {
                ApprovalRace::StillPending | ApprovalRace::HoldingPublishLock => {
                    Some(ApprovalStatus::Pending)
                }
                ApprovalRace::ApprovedUnconsumed | ApprovalRace::ConsumedUnsent => {
                    Some(ApprovalStatus::Approved)
                }
                ApprovalRace::DeniedUnconsumed => Some(ApprovalStatus::Denied),
                ApprovalRace::QueuedUnrecorded => None,
            };
            approval_row = status.map(|status| ApprovalRow {
                turn_id: TURN_1_ID,
                status,
                consumed: case.race == ApprovalRace::ConsumedUnsent,
            });
        }
        PermRpc::AlreadyAnsweredAllowBeforeCancel => {
            rpc_states[SLOT_ANSWERED_OR_IN_FLIGHT] = Some(RpcState::Replied);
            replies[SLOT_ANSWERED_OR_IN_FLIGHT] = 1;
            allow_sent[SLOT_ANSWERED_OR_IN_FLIGHT] = 1;
            approval_row = Some(ApprovalRow {
                turn_id: TURN_1_ID,
                status: ApprovalStatus::Approved,
                consumed: true,
            });
        }
        PermRpc::WriteStartedBeforeCancel => {
            rpc_states[SLOT_ANSWERED_OR_IN_FLIGHT] = Some(RpcState::WriteStarted);
            allow_sent[SLOT_ANSWERED_OR_IN_FLIGHT] = 1;
            approval_row = Some(ApprovalRow {
                turn_id: TURN_1_ID,
                status: ApprovalStatus::Approved,
                consumed: true,
            });
        }
    }

    let has_pending_waiter = matches!(
        case.perm_rpc,
        PermRpc::PendingBeforeCancel | PermRpc::PendingTwoBeforeCancel
    );
    let schedule = if fault == Fault::ExpireBlocksWaiterDrain {
        CleanupSchedule::ExpireFirst
    } else {
        CleanupSchedule::Concurrent
    };
    let mut waiter_done = !has_pending_waiter;
    let mut publish_lock_held_by_waiter =
        has_pending_waiter && case.race == ApprovalRace::HoldingPublishLock;
    let mut expire_done = false;
    let expire_needs_publish_lock = fault != Fault::SkipDbExpireOnCancel
        && approval_row
            .is_some_and(|row| row.turn_id == TURN_1_ID && row.status == ApprovalStatus::Pending);

    loop {
        let mut progressed = false;
        if !waiter_done && (schedule == CleanupSchedule::Concurrent || expire_done) {
            publish_lock_held_by_waiter = false;
            waiter_done = true;
            progressed = true;
        }
        if !expire_done && (!expire_needs_publish_lock || !publish_lock_held_by_waiter) {
            if fault != Fault::SkipDbExpireOnCancel
                && let Some(row) = approval_row.as_mut()
                && row.turn_id == TURN_1_ID
                && row.status == ApprovalStatus::Pending
            {
                row.status = ApprovalStatus::Expired;
            }
            expire_done = true;
            progressed = true;
        }
        if waiter_done && expire_done {
            break;
        }
        if !progressed {
            let db_pending_left = approval_row.is_some_and(|row| {
                row.turn_id == TURN_1_ID && row.status == ApprovalStatus::Pending
            });
            let deadlock =
                if !expire_done && expire_needs_publish_lock && publish_lock_held_by_waiter {
                    Some(DeadlockKind::PublishLock)
                } else {
                    unreachable!("unexpected non-progress in approval cleanup")
                };
            return ResultState {
                cancel_notify_sent: false,
                cancel_notify_before_pending_reply: false,
                replies_by_id: replies,
                allow_sent_by_id: allow_sent,
                cancelled_sent_by_id: cancelled_sent,
                io_ok: false,
                elapsed_ms: 0,
                close_session_called: false,
                failure_reported: false,
                db_pending_left,
                deadlock,
                new_turn_consumed_old_approval: false,
            };
        }
    }

    if case.race == ApprovalRace::QueuedUnrecorded
        && matches!(
            case.perm_rpc,
            PermRpc::PendingBeforeCancel | PermRpc::PendingTwoBeforeCancel
        )
    {
        approval_row = Some(ApprovalRow {
            turn_id: TURN_1_ID,
            status: ApprovalStatus::Pending,
            consumed: false,
        });
    }

    if fault != Fault::SkipWaiterDrain
        && case.race == ApprovalRace::QueuedUnrecorded
        && let Some(row) = &mut approval_row
    {
        row.status = ApprovalStatus::Expired;
    }

    let mut cancel_notify_sent = false;
    let mut first_write: Option<u8> = None;
    let mut io_ok = true;
    let mut elapsed_ms = 0u32;
    let has_session = case.io != IoOutcome::NoSessionId;
    let should_notify = has_session || fault == Fault::SendCancelWithoutSessionId;

    if fault == Fault::SendAllowOnCancelRace
        && has_session
        && rpc_states[SLOT_PENDING_1] == Some(RpcState::Pending)
        && let Some(row) = approval_row.as_mut()
        && row.turn_id == TURN_1_ID
        && row.status == ApprovalStatus::Approved
        && !row.consumed
    {
        rpc_states[SLOT_PENDING_1] = Some(RpcState::Replied);
        replies[SLOT_PENDING_1] = replies[SLOT_PENDING_1].saturating_add(1);
        allow_sent[SLOT_PENDING_1] = allow_sent[SLOT_PENDING_1].saturating_add(1);
        row.consumed = true;
    }

    if fault == Fault::SendConsumedAllowOnCancel
        && has_session
        && case.race == ApprovalRace::ConsumedUnsent
        && rpc_states[SLOT_PENDING_1] == Some(RpcState::Pending)
    {
        rpc_states[SLOT_PENDING_1] = Some(RpcState::Replied);
        replies[SLOT_PENDING_1] = replies[SLOT_PENDING_1].saturating_add(1);
        allow_sent[SLOT_PENDING_1] = allow_sent[SLOT_PENDING_1].saturating_add(1);
    }

    let send_pending = |rpc_states: &mut [Option<RpcState>; 4],
                        replies: &mut [u8; 4],
                        cancelled_sent: &mut [u8; 4],
                        first_write: &mut Option<u8>,
                        io_ok: &mut bool,
                        elapsed_ms: &mut u32| {
        if fault == Fault::NoReplyPendingOnCancel {
            return;
        }
        for idx in 0..=SLOT_ANSWERED_OR_IN_FLIGHT {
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
            if first_write.is_none() {
                *first_write = Some(2);
            }
            if st == Some(RpcState::Pending) {
                rpc_states[idx] = Some(RpcState::WriteStarted);
            }
            match case.io {
                IoOutcome::ReplyWriteFailed | IoOutcome::NotifyWriteFailed => {
                    *io_ok = false;
                    break;
                }
                IoOutcome::StdinStalled => {
                    *elapsed_ms = (*elapsed_ms).max(CANCEL_GRACE_MS);
                    *io_ok = false;
                    break;
                }
                IoOutcome::Healthy
                | IoOutcome::ReadError
                | IoOutcome::EarlyEof
                | IoOutcome::NoSessionId => {
                    rpc_states[idx] = Some(RpcState::Replied);
                    replies[idx] = replies[idx].saturating_add(1);
                    cancelled_sent[idx] = cancelled_sent[idx].saturating_add(1);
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
            &mut elapsed_ms,
        );
    }

    if should_notify && io_ok {
        match case.io {
            IoOutcome::NotifyWriteFailed => {
                io_ok = false;
            }
            IoOutcome::StdinStalled => {
                elapsed_ms = elapsed_ms.max(CANCEL_GRACE_MS);
                io_ok = false;
            }
            IoOutcome::Healthy
            | IoOutcome::ReplyWriteFailed
            | IoOutcome::ReadError
            | IoOutcome::EarlyEof
            | IoOutcome::NoSessionId => {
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
            &mut elapsed_ms,
        );
    }

    if io_ok && has_session {
        match case.io {
            IoOutcome::ReadError | IoOutcome::EarlyEof => {
                io_ok = false;
            }
            IoOutcome::StdinStalled => {
                elapsed_ms = elapsed_ms.max(CANCEL_GRACE_MS);
                io_ok = false;
            }
            IoOutcome::Healthy | IoOutcome::ReplyWriteFailed => {
                let late_idx = match case.late_arrival {
                    LateArrival::None => None,
                    LateArrival::NewId => Some(SLOT_LATE_NEW),
                    LateArrival::DuplicatePendingId => Some(SLOT_PENDING_1),
                    LateArrival::DuplicateAnsweredId => Some(SLOT_ANSWERED_OR_IN_FLIGHT),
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
            IoOutcome::NotifyWriteFailed | IoOutcome::NoSessionId => {}
        }
    }

    let unreplied_exists = rpc_states
        .iter()
        .any(|s| matches!(s, Some(RpcState::Pending | RpcState::WriteStarted)));
    if unreplied_exists {
        io_ok = false;
    }
    let failure_reported = fault != Fault::IgnoreUnrepliedFailure && unreplied_exists;

    let close_session_called = if fault == Fault::AddSecondCloseGrace {
        has_session
    } else {
        has_session && io_ok
    };
    if !io_ok && close_session_called {
        elapsed_ms = elapsed_ms.saturating_add(CLOSE_GRACE_MS);
    }

    let cancel_notify_before_pending_reply = if cancel_notify_sent
        && (cancelled_sent[SLOT_PENDING_1] > 0 || cancelled_sent[SLOT_PENDING_2] > 0)
    {
        first_write == Some(1)
    } else {
        true
    };

    let mut new_turn_consumed_old_approval = false;
    if let Some(row) = approval_row.as_mut() {
        let turn_matches = fault == Fault::SkipTurnIdCheck || row.turn_id == TURN_2_ID;
        if turn_matches && row.status == ApprovalStatus::Approved && !row.consumed {
            if row.turn_id != TURN_2_ID {
                new_turn_consumed_old_approval = true;
            }
            row.consumed = true;
        }
    }

    let db_pending_left = approval_row
        .is_some_and(|row| row.turn_id == TURN_1_ID && row.status == ApprovalStatus::Pending);

    ResultState {
        cancel_notify_sent,
        cancel_notify_before_pending_reply,
        replies_by_id: replies,
        allow_sent_by_id: allow_sent,
        cancelled_sent_by_id: cancelled_sent,
        io_ok,
        elapsed_ms,
        close_session_called,
        failure_reported,
        db_pending_left,
        deadlock: None,
        new_turn_consumed_old_approval,
    }
}

fn failure(case: Case, res: &ResultState) -> Option<&'static str> {
    if res.deadlock == Some(DeadlockKind::PublishLock) {
        return Some("publish_lock_deadlock");
    }
    if res.db_pending_left {
        return Some("db_pending_left");
    }
    if case.io == IoOutcome::NoSessionId && res.cancel_notify_sent {
        return Some("unauth_cancel_notify");
    }
    if res.replies_by_id.iter().any(|&c| c > 1) {
        return Some("duplicate_reply");
    }
    if matches!(case.perm_rpc, PermRpc::WriteStartedBeforeCancel)
        && res.cancelled_sent_by_id[SLOT_ANSWERED_OR_IN_FLIGHT] > 0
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
    if matches!(case.perm_rpc, PermRpc::WriteStartedBeforeCancel) {
        if res.io_ok || res.close_session_called || res.elapsed_ms > SINGLE_DEADLINE_MS {
            return Some("exceeded_single_deadline");
        }
        if !res.failure_reported {
            return Some("missing_unreplied_failure");
        }
        return None;
    }
    let reply_write_triggered = matches!(
        case.perm_rpc,
        PermRpc::PendingBeforeCancel | PermRpc::PendingTwoBeforeCancel
    ) || (case.late_arrival == LateArrival::NewId
        && case.io != IoOutcome::NoSessionId);
    let expect_io_fail = matches!(
        case.io,
        IoOutcome::NotifyWriteFailed
            | IoOutcome::ReadError
            | IoOutcome::EarlyEof
            | IoOutcome::StdinStalled
    ) || (case.io == IoOutcome::ReplyWriteFailed && reply_write_triggered);
    if expect_io_fail {
        if res.io_ok || res.elapsed_ms > SINGLE_DEADLINE_MS || res.close_session_called {
            return Some("exceeded_single_deadline");
        }
        let had_pending_before_reply_fail =
            matches!(
                case.perm_rpc,
                PermRpc::PendingBeforeCancel | PermRpc::PendingTwoBeforeCancel
            ) && !matches!(case.io, IoOutcome::ReadError | IoOutcome::EarlyEof);
        let late_new_reply_fail = case.io == IoOutcome::ReplyWriteFailed
            && case.late_arrival == LateArrival::NewId
            && case.io != IoOutcome::NoSessionId;
        if (had_pending_before_reply_fail || late_new_reply_fail) && !res.failure_reported {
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
                if res.cancelled_sent_by_id[SLOT_PENDING_1] != 1 {
                    return Some("pending_not_cancelled_once");
                }
            }
            PermRpc::PendingTwoBeforeCancel => {
                if res.cancelled_sent_by_id[SLOT_PENDING_1] != 1
                    || res.cancelled_sent_by_id[SLOT_PENDING_2] != 1
                {
                    return Some("pending_not_cancelled_once");
                }
            }
            PermRpc::AlreadyAnsweredAllowBeforeCancel => {
                if res.cancelled_sent_by_id[SLOT_ANSWERED_OR_IN_FLIGHT] != 0
                    || res.replies_by_id[SLOT_ANSWERED_OR_IN_FLIGHT] != 1
                {
                    return Some("duplicate_reply");
                }
            }
            PermRpc::WriteStartedBeforeCancel => {}
        }
    }
    if case.io == IoOutcome::Healthy && case.late_arrival == LateArrival::NewId {
        if res.cancelled_sent_by_id[SLOT_LATE_NEW] != 1 {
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
            if late_arrival == LateArrival::DuplicatePendingId
                && !matches!(
                    perm_rpc,
                    PermRpc::PendingBeforeCancel | PermRpc::PendingTwoBeforeCancel
                )
            {
                continue;
            }
            if late_arrival == LateArrival::DuplicateAnsweredId
                && !matches!(
                    perm_rpc,
                    PermRpc::AlreadyAnsweredAllowBeforeCancel | PermRpc::WriteStartedBeforeCancel
                )
            {
                continue;
            }
            for race in [
                ApprovalRace::StillPending,
                ApprovalRace::ApprovedUnconsumed,
                ApprovalRace::DeniedUnconsumed,
                ApprovalRace::ConsumedUnsent,
                ApprovalRace::QueuedUnrecorded,
                ApprovalRace::HoldingPublishLock,
            ] {
                for io in [
                    IoOutcome::Healthy,
                    IoOutcome::NotifyWriteFailed,
                    IoOutcome::ReplyWriteFailed,
                    IoOutcome::ReadError,
                    IoOutcome::EarlyEof,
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
        (Fault::AddSecondCloseGrace, "exceeded_single_deadline"),
        (Fault::IgnoreUnrepliedFailure, "missing_unreplied_failure"),
        (Fault::SkipDbExpireOnCancel, "db_pending_left"),
        (Fault::SkipTurnIdCheck, "cross_turn_approval_reuse"),
        (Fault::SendAllowOnCancelRace, "late_allow_sent"),
        (Fault::SendConsumedAllowOnCancel, "late_allow_sent"),
        (Fault::SendCancelWithoutSessionId, "unauth_cancel_notify"),
        (Fault::SkipWaiterDrain, "db_pending_left"),
        (Fault::ExpireBlocksWaiterDrain, "publish_lock_deadlock"),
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
    check_attempts(trace) && errors == 0 && detected == mutations.len()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SweepFault {
    None,
    SkipNoAttemptSettlement,
    SkipFinalTurnEndSweep,
    SkipMarkClosed,
    SkipBusyRecovery,
    ReplySettledBeforeRecovery,
    AllowOldRecoveryToExpireRetry,
    TreatFailureAsSettled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sweep {
    NoAttempt,
    Closing,
    Inline,
    Busy,
    Recovering,
    Committed,
    Failed,
}

#[derive(Clone, Copy, Debug)]
struct Attempt {
    sweep: Sweep,
    closed: bool,
    queued: bool,
    db_pending_left: bool,
    retry_row: Option<ApprovalStatus>,
    settled_replied: Option<bool>,
}

impl Attempt {
    fn expire(&mut self, fault: SweepFault) {
        self.db_pending_left = false;
        if fault == SweepFault::AllowOldRecoveryToExpireRetry
            && let Some(row) = &mut self.retry_row
        {
            *row = ApprovalStatus::Expired;
        }
        self.sweep = Sweep::Committed;
    }

    fn next(self, fault: SweepFault) -> Vec<Self> {
        let mut steps = Vec::new();
        if self.queued {
            steps.push(Self {
                queued: false,
                db_pending_left: self.db_pending_left || !self.closed,
                ..self
            });
        }
        if self.retry_row.is_none()
            && matches!(
                self.sweep,
                Sweep::Busy | Sweep::Recovering | Sweep::Committed | Sweep::Failed
            )
        {
            steps.push(Self {
                retry_row: Some(ApprovalStatus::Pending),
                ..self
            });
        }
        if self.settled_replied.is_none() {
            let reply = match self.sweep {
                Sweep::NoAttempt if fault != SweepFault::SkipNoAttemptSettlement => Some(true),
                Sweep::Committed => Some(true),
                Sweep::Failed => Some(fault == SweepFault::TreatFailureAsSettled),
                Sweep::Recovering if fault == SweepFault::ReplySettledBeforeRecovery => Some(true),
                _ => None,
            };
            if reply.is_some() {
                steps.push(Self {
                    settled_replied: reply,
                    ..self
                });
            }
        }
        let mut next = self;
        match self.sweep {
            Sweep::Closing => {
                next.closed = fault != SweepFault::SkipMarkClosed;
                steps.push(Self {
                    sweep: Sweep::Failed,
                    ..next
                });
                next.sweep = Sweep::Inline;
            }
            Sweep::Inline => {
                steps.push(Self {
                    sweep: Sweep::Failed,
                    ..self
                });
                steps.push(Self {
                    sweep: Sweep::Busy,
                    ..self
                });
                if fault == SweepFault::SkipFinalTurnEndSweep {
                    next.sweep = Sweep::Committed;
                } else {
                    next.expire(fault);
                }
            }
            Sweep::Busy if fault != SweepFault::SkipBusyRecovery => next.sweep = Sweep::Recovering,
            Sweep::Recovering => {
                steps.push(Self {
                    sweep: Sweep::Failed,
                    ..self
                });
                next.expire(fault);
            }
            _ => return steps,
        }
        steps.push(next);
        steps
    }

    fn failure(self, terminal: bool) -> Option<&'static str> {
        let retry_row_intact = self.retry_row != Some(ApprovalStatus::Expired);
        if !retry_row_intact {
            return Some("cross_attempt_approval_expire");
        }
        if self.settled_replied == Some(true) {
            if !matches!(self.sweep, Sweep::NoAttempt | Sweep::Committed) {
                return Some("settled_without_commit");
            }
            if self.db_pending_left {
                return Some("db_pending_left");
            }
        }
        if terminal && self.settled_replied.is_none() {
            return Some("missing_settlement");
        }
        None
    }
}

fn explore_attempts(fault: SweepFault, trace: bool) -> (usize, usize) {
    let no_attempt = Attempt {
        sweep: Sweep::NoAttempt,
        closed: false,
        queued: false,
        db_pending_left: false,
        retry_row: None,
        settled_replied: None,
    };
    let mut pending = vec![
        no_attempt,
        Attempt {
            sweep: Sweep::Closing,
            queued: true,
            ..no_attempt
        },
    ];
    let mut states = 0;
    let mut errors = 0;
    while let Some(state) = pending.pop() {
        states += 1;
        let next = state.next(fault);
        if let Some(property) = state.failure(next.is_empty()) {
            if errors == 0 {
                println!("  {fault:?} -> {property}");
                if trace {
                    println!("    {state:?}");
                }
            }
            errors += 1;
        }
        pending.extend(next);
    }
    (states, errors)
}

fn check_attempts(trace: bool) -> bool {
    let (states, errors) = explore_attempts(SweepFault::None, trace);
    println!("정지 후 승인 복구 #5060  상태 {states}  반례 {errors}");
    let faults = [
        SweepFault::SkipNoAttemptSettlement,
        SweepFault::SkipFinalTurnEndSweep,
        SweepFault::SkipMarkClosed,
        SweepFault::SkipBusyRecovery,
        SweepFault::ReplySettledBeforeRecovery,
        SweepFault::AllowOldRecoveryToExpireRetry,
        SweepFault::TreatFailureAsSettled,
    ];
    let detected = faults
        .iter()
        .filter(|&&fault| explore_attempts(fault, trace).1 > 0)
        .count();
    println!("정지 후 승인 복구 변이 검출: {detected} / {}", faults.len());
    errors == 0 && detected == faults.len()
}
