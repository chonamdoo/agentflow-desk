const CANCEL_GRACE_MS: u32 = 2000;
const EXIT_GRACE_MS: u32 = 2000;
const REAP_GRACE_MS: u32 = 2000;
const TOTAL_DEADLINE_MS: u32 = CANCEL_GRACE_MS + EXIT_GRACE_MS + REAP_GRACE_MS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    BeforeSession,
    PromptRunning,
    WaitingForBackgroundChild,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Approval {
    None,
    Waiting,
    WaitingAndAnotherArrivesAfterCancel,
    AllowedButNotWritten,
    AllowWriteStarted,
    Replied,
}

const APPROVALS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Child {
    None,
    FinishesBeforeReply,
    FinishesAfterReply,
    NeverReports,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Agent {
    Healthy,
    NoReplyButExitsOnEof,
    Hung,
    StdinStalled,
    AlreadyExited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shell {
    None,
    OwnGroup,
    TwoOwnGroups,
    EndsAndNumberIsReused,
}

impl Shell {
    fn groups_to_reap(self) -> u32 {
        match self {
            Self::None | Self::EndsAndNumberIsReused => 0,
            Self::OwnGroup => 1,
            Self::TwoOwnGroups => 2,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Case {
    phase: Phase,
    approvals: [Approval; APPROVALS],
    child: Child,
    agent: Agent,
    shell: Shell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    LeaveApprovalRowPending,
    AnswerApprovalBeforeCancel,
    SkipPendingApprovalReply,
    SendAllowAfterCancel,
    AnswerStartedApprovalAgain,
    AnswerOnlyFirstApproval,
    AnswerEveryApprovalWithFirstId,
    ReviveConsumedApproval,
    KillGroupBeforeEof,
    ReapOnlyAgentGroup,
    ReapGroupsOneByOne,
    KillGroupWithoutOwnerCheck,
    TrustAgentExitForShells,
    LeaveChildRowOpen,
    FinishTurnBeforeExit,
    WaitForReplyWithoutDeadline,
    WaitForReplyWithoutRunningPrompt,
    ReportCancelAsSuccess,
}

#[derive(Debug, Default)]
struct Outcome {
    rows_pending: [bool; APPROVALS],
    consumed_revived: bool,
    cancel_sent: bool,
    approval_answered_before_cancel: bool,
    replies: [u8; APPROVALS],
    late_replies: u8,
    allow_after_cancel: bool,
    child_row_open: bool,
    agent_alive: bool,
    shell_alive: bool,
    foreign_group_signaled: bool,
    finished_while_agent_alive: bool,
    reported_success: bool,
    elapsed_ms: u32,
}

fn row_is_open(approval: Approval) -> bool {
    matches!(
        approval,
        Approval::Waiting | Approval::WaitingAndAnotherArrivesAfterCancel
    )
}

fn needs_reply(approval: Approval) -> bool {
    row_is_open(approval) || approval == Approval::AllowedButNotWritten
}

fn another_arrives(case: Case) -> bool {
    case.approvals
        .contains(&Approval::WaitingAndAnotherArrivesAfterCancel)
}

fn simulate(case: Case, fault: Fault) -> Outcome {
    let mut out = Outcome {
        agent_alive: case.agent != Agent::AlreadyExited,
        shell_alive: case.shell.groups_to_reap() > 0,
        child_row_open: case.child != Child::None,
        rows_pending: case.approvals.map(row_is_open),
        replies: case.approvals.map(|approval| {
            u8::from(matches!(
                approval,
                Approval::AllowWriteStarted | Approval::Replied
            ))
        }),
        ..Outcome::default()
    };
    if fault != Fault::LeaveApprovalRowPending {
        out.rows_pending = [false; APPROVALS];
    }

    let pipe_open = !matches!(case.agent, Agent::StdinStalled | Agent::AlreadyExited);
    let has_session = case.phase != Phase::BeforeSession;
    let answer_waiting = |out: &mut Outcome| {
        if !pipe_open || fault == Fault::SkipPendingApprovalReply {
            return 0;
        }
        let mut sent = 0;
        for (slot, approval) in case.approvals.into_iter().enumerate() {
            if !needs_reply(approval) || (fault == Fault::AnswerOnlyFirstApproval && sent > 0) {
                continue;
            }
            if fault == Fault::SendAllowAfterCancel && approval == Approval::AllowedButNotWritten {
                out.allow_after_cancel = true;
            }
            let target = match fault {
                Fault::AnswerEveryApprovalWithFirstId => 0,
                _ => slot,
            };
            out.replies[target] += 1;
            sent += 1;
        }
        sent
    };
    if fault == Fault::AnswerApprovalBeforeCancel {
        out.approval_answered_before_cancel = answer_waiting(&mut out) > 0;
    }
    if has_session && pipe_open {
        out.cancel_sent = true;
    }
    if fault != Fault::AnswerApprovalBeforeCancel {
        answer_waiting(&mut out);
    }
    for (slot, approval) in case.approvals.into_iter().enumerate() {
        if fault == Fault::AnswerStartedApprovalAgain
            && pipe_open
            && approval == Approval::AllowWriteStarted
        {
            out.replies[slot] += 1;
        }
        if fault == Fault::ReviveConsumedApproval
            && !pipe_open
            && approval == Approval::AllowWriteStarted
        {
            out.consumed_revived = true;
        }
    }

    let prompt_running = case.phase == Phase::PromptRunning;
    let waits_for_reply = has_session
        && case.agent != Agent::AlreadyExited
        && (prompt_running || fault == Fault::WaitForReplyWithoutRunningPrompt);
    if waits_for_reply {
        let replies = prompt_running && case.agent == Agent::Healthy;
        out.elapsed_ms += match (replies, fault) {
            (true, _) => 300,
            (false, Fault::WaitForReplyWithoutDeadline) => TOTAL_DEADLINE_MS + 1,
            (false, _) => CANCEL_GRACE_MS,
        };
        if replies {
            if another_arrives(case) {
                out.late_replies += 1;
            }
            if case.child == Child::FinishesBeforeReply {
                out.child_row_open = false;
            }
        }
    } else if has_session && case.agent == Agent::StdinStalled {
        out.elapsed_ms += CANCEL_GRACE_MS;
    }
    if fault != Fault::LeaveChildRowOpen {
        out.child_row_open = false;
    }

    if fault == Fault::KillGroupBeforeEof {
        out.agent_alive = false;
    }
    let exits_on_eof = matches!(
        case.agent,
        Agent::Healthy | Agent::NoReplyButExitsOnEof | Agent::AlreadyExited
    );
    if fault == Fault::FinishTurnBeforeExit {
        out.finished_while_agent_alive = out.agent_alive;
    }
    let agent_needs_signal = out.agent_alive && !exits_on_eof;
    if out.agent_alive {
        out.elapsed_ms += if exits_on_eof { 500 } else { EXIT_GRACE_MS };
    }
    out.agent_alive = false;
    let shells_reaped = match fault {
        Fault::ReapOnlyAgentGroup | Fault::KillGroupBeforeEof => false,
        Fault::TrustAgentExitForShells => agent_needs_signal,
        _ => true,
    };
    let shell_groups = if shells_reaped {
        case.shell.groups_to_reap()
    } else {
        0
    };
    let reap_rounds = match fault {
        Fault::ReapGroupsOneByOne => u32::from(agent_needs_signal) + shell_groups,
        _ => u32::from(agent_needs_signal || shell_groups > 0),
    };
    out.elapsed_ms += REAP_GRACE_MS * reap_rounds;
    out.foreign_group_signaled = fault == Fault::KillGroupWithoutOwnerCheck
        && case.shell == Shell::EndsAndNumberIsReused;
    if shells_reaped {
        out.shell_alive = false;
    }
    out.reported_success = fault == Fault::ReportCancelAsSuccess;
    out
}

fn failure(case: Case, out: &Outcome) -> Option<&'static str> {
    if out.rows_pending.contains(&true) {
        return Some("approval_row_pending");
    }
    if out.consumed_revived {
        return Some("consumed_approval_revived");
    }
    if out.approval_answered_before_cancel {
        return Some("approval_answered_before_cancel");
    }
    if out.allow_after_cancel {
        return Some("allow_after_cancel");
    }
    if out.late_replies > 1 || out.replies.iter().any(|replies| *replies > 1) {
        return Some("duplicate_reply");
    }
    if out.child_row_open {
        return Some("child_row_open");
    }
    if out.finished_while_agent_alive {
        return Some("finished_while_agent_alive");
    }
    if out.agent_alive || out.shell_alive {
        return Some("process_left");
    }
    if out.foreign_group_signaled {
        return Some("foreign_group_signaled");
    }
    if out.reported_success {
        return Some("cancel_reported_as_success");
    }
    if out.elapsed_ms > TOTAL_DEADLINE_MS {
        return Some("deadline_exceeded");
    }
    if case.agent == Agent::Healthy {
        if case.phase != Phase::BeforeSession && !out.cancel_sent {
            return Some("cancel_not_sent");
        }
        let unanswered = case
            .approvals
            .into_iter()
            .zip(out.replies)
            .any(|(approval, replies)| needs_reply(approval) && replies != 1);
        if unanswered {
            return Some("waiting_approval_not_answered");
        }
        if case.phase == Phase::PromptRunning && another_arrives(case) && out.late_replies != 1 {
            return Some("late_approval_not_answered");
        }
        let reap_ms = REAP_GRACE_MS * u32::from(case.shell.groups_to_reap() > 0);
        if case.phase == Phase::WaitingForBackgroundChild && out.elapsed_ms > 500 + reap_ms {
            return Some("waited_for_finished_prompt");
        }
    }
    None
}

fn approval_pairs() -> Vec<[Approval; APPROVALS]> {
    let first = [
        Approval::None,
        Approval::Waiting,
        Approval::WaitingAndAnotherArrivesAfterCancel,
        Approval::AllowedButNotWritten,
        Approval::AllowWriteStarted,
        Approval::Replied,
    ];
    let second = [
        Approval::None,
        Approval::Waiting,
        Approval::AllowedButNotWritten,
        Approval::AllowWriteStarted,
        Approval::Replied,
    ];
    first
        .into_iter()
        .flat_map(|one| second.map(|two| [one, two]))
        .filter(|pair| *pair != [Approval::AllowWriteStarted; APPROVALS])
        .collect()
}

fn cases(mut visit: impl FnMut(Case)) {
    for phase in [
        Phase::BeforeSession,
        Phase::PromptRunning,
        Phase::WaitingForBackgroundChild,
    ] {
        for approvals in approval_pairs() {
            for child in [
                Child::None,
                Child::FinishesBeforeReply,
                Child::FinishesAfterReply,
                Child::NeverReports,
            ] {
                let before_session = phase == Phase::BeforeSession;
                if before_session
                    && (approvals != [Approval::None; APPROVALS] || child != Child::None)
                {
                    continue;
                }
                if phase == Phase::WaitingForBackgroundChild && child == Child::None {
                    continue;
                }
                for agent in [
                    Agent::Healthy,
                    Agent::NoReplyButExitsOnEof,
                    Agent::Hung,
                    Agent::StdinStalled,
                    Agent::AlreadyExited,
                ] {
                    for shell in [
                        Shell::None,
                        Shell::OwnGroup,
                        Shell::TwoOwnGroups,
                        Shell::EndsAndNumberIsReused,
                    ] {
                        if before_session && shell != Shell::None {
                            continue;
                        }
                        visit(Case {
                            phase,
                            approvals,
                            child,
                            agent,
                            shell,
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
    println!("Grok ACP 취소 #4946  경로 {count}  반례 {errors}");
    let mutations = [
        (Fault::LeaveApprovalRowPending, "approval_row_pending"),
        (
            Fault::AnswerApprovalBeforeCancel,
            "approval_answered_before_cancel",
        ),
        (
            Fault::SkipPendingApprovalReply,
            "waiting_approval_not_answered",
        ),
        (Fault::SendAllowAfterCancel, "allow_after_cancel"),
        (Fault::AnswerStartedApprovalAgain, "duplicate_reply"),
        (
            Fault::AnswerOnlyFirstApproval,
            "waiting_approval_not_answered",
        ),
        (Fault::AnswerEveryApprovalWithFirstId, "duplicate_reply"),
        (Fault::ReviveConsumedApproval, "consumed_approval_revived"),
        (Fault::KillGroupBeforeEof, "process_left"),
        (Fault::ReapOnlyAgentGroup, "process_left"),
        (Fault::ReapGroupsOneByOne, "deadline_exceeded"),
        (Fault::KillGroupWithoutOwnerCheck, "foreign_group_signaled"),
        (Fault::TrustAgentExitForShells, "process_left"),
        (Fault::LeaveChildRowOpen, "child_row_open"),
        (Fault::FinishTurnBeforeExit, "finished_while_agent_alive"),
        (Fault::WaitForReplyWithoutDeadline, "deadline_exceeded"),
        (
            Fault::WaitForReplyWithoutRunningPrompt,
            "waited_for_finished_prompt",
        ),
        (Fault::ReportCancelAsSuccess, "cancel_reported_as_success"),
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
    println!("Grok ACP 취소 변이 검출: {detected} / {}", mutations.len());
    errors == 0 && detected == mutations.len()
}
