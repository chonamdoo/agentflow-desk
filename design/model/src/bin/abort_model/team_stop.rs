use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Channel {
    Shared,
    PerMember,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Scope {
    TwoMembers,
    LeaderAndOutside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Cause {
    User,
    Budget,
    Deadline,
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Member {
    Absent,
    Running,
    Finished,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Item {
    None,
    Running,
    Completed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Verdict {
    Pending,
    Stopped,
    NotStopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Outside {
    Absent,
    Running,
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Child {
    Absent,
    Running { same_group: bool },
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Owner {
    Team,
    Stranger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Entry {
    Unlisted,
    StartUnread,
    Started(Owner),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Identity {
    Same,
    Different,
    Gone,
    Unsure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    channel: Option<Channel>,
    scope: Scope,
    cause: Option<Cause>,
    archive: bool,
    gate: bool,
    leader_running: bool,
    leader_sent: bool,
    members: [Member; 2],
    known: [bool; 2],
    sent: [bool; 2],
    late_start: bool,
    items: [Item; 2],
    grace_over: bool,
    group_ended: bool,
    outside: Outside,
    outside_late: bool,
    start_signal: bool,
    parent_gone: bool,
    readable_once: bool,
    entry: Entry,
    child: Child,
    child_late: bool,
    child_readable: bool,
    child_listed: bool,
    reread: bool,
    pid_reused: bool,
    shares_group: bool,
    signaled: Option<Owner>,
    swept: bool,
    unsure: bool,
    server_down: bool,
    restarted: bool,
    verdict: Verdict,
    archived: bool,
    queued: bool,
    new_turn: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    LeaderStopIsEnough,
    BudgetStopsLeaderOnly,
    TrustKnownMembersOnly,
    SuccessWithoutCheck,
    SkipMemberStop,
    FreezeInterruptList,
    InterruptMemberFirst,
    NoGateDuringStop,
    CancelFinishedMember,
    NewTurnBeforeVerdict,
    WaitForMemberForever,
    LeaveItemsRunning,
    ArchiveOnFailure,
    EndGroupOnly,
    SkipReadAtStart,
    SkipReadBeforeEnd,
    SkipReadAfterEnd,
    ReadFromCliOnly,
    IgnoreGroupMates,
    ListInMemory,
    ListNotCounted,
    SignalByPidOnly,
    SignalWhenUnsure,
    SignalOutsideGroup,
    CountByPidOnly,
    UnsureIsGone,
}

const MUTATIONS: [(Mutation, &str); 26] = [
    (Mutation::LeaderStopIsEnough, "TS1"),
    (Mutation::BudgetStopsLeaderOnly, "TS1"),
    (Mutation::TrustKnownMembersOnly, "TS1"),
    (Mutation::SuccessWithoutCheck, "TS1"),
    (Mutation::ArchiveOnFailure, "TS2"),
    (Mutation::NoGateDuringStop, "TS3"),
    (Mutation::NewTurnBeforeVerdict, "TS3"),
    (Mutation::SkipMemberStop, "TS4"),
    (Mutation::FreezeInterruptList, "TS4"),
    (Mutation::InterruptMemberFirst, "TS4"),
    (Mutation::CancelFinishedMember, "TS5"),
    (Mutation::EndGroupOnly, "TS6"),
    (Mutation::SkipReadAtStart, "TS6"),
    (Mutation::SkipReadBeforeEnd, "TS6"),
    (Mutation::SkipReadAfterEnd, "TS6"),
    (Mutation::ReadFromCliOnly, "TS6"),
    (Mutation::IgnoreGroupMates, "TS6"),
    (Mutation::ListInMemory, "TS6"),
    (Mutation::ListNotCounted, "TS6"),
    (Mutation::UnsureIsGone, "TS6"),
    (Mutation::SignalByPidOnly, "TS7"),
    (Mutation::SignalWhenUnsure, "TS7"),
    (Mutation::SignalOutsideGroup, "TS7"),
    (Mutation::CountByPidOnly, "TS8"),
    (Mutation::WaitForMemberForever, "L_TS"),
    (Mutation::LeaveItemsRunning, "L_TS"),
];

fn init() -> State {
    State {
        channel: None,
        scope: Scope::TwoMembers,
        cause: None,
        archive: false,
        gate: false,
        leader_running: true,
        leader_sent: false,
        members: [Member::Absent; 2],
        known: [false; 2],
        sent: [false; 2],
        late_start: false,
        items: [Item::None; 2],
        grace_over: false,
        group_ended: false,
        outside: Outside::Absent,
        outside_late: false,
        start_signal: false,
        parent_gone: false,
        readable_once: false,
        entry: Entry::Unlisted,
        child: Child::Absent,
        child_late: false,
        child_readable: false,
        child_listed: false,
        reread: false,
        pid_reused: false,
        shares_group: false,
        signaled: None,
        swept: false,
        unsure: false,
        server_down: false,
        restarted: false,
        verdict: Verdict::Pending,
        archived: false,
        queued: false,
        new_turn: false,
    }
}

fn team_running(s: &State) -> bool {
    s.leader_running || s.members.contains(&Member::Running)
}

fn pid_owner(s: &State) -> Option<Owner> {
    match s.outside {
        Outside::Running => Some(Owner::Team),
        _ => s.pid_reused.then_some(Owner::Stranger),
    }
}

fn identify(s: &State, start_read: bool, compare_start: bool) -> Identity {
    let Some(owner) = pid_owner(s) else {
        return Identity::Gone;
    };
    if !compare_start {
        return Identity::Same;
    }
    match s.entry {
        Entry::Started(saved) if start_read && saved == owner => Identity::Same,
        Entry::Started(_) if start_read => Identity::Different,
        _ => Identity::Unsure,
    }
}

fn child_runs(s: &State) -> bool {
    matches!(s.child, Child::Running { .. })
}

fn read_child(mut s: State, m: Mutation, keep: bool) -> State {
    let from_cli = !s.parent_gone && !s.group_ended;
    let parent_runs = s.outside == Outside::Running;
    if child_runs(&s) && parent_runs {
        s.child_readable |= s.readable_once;
        s.child_listed |=
            keep && s.entry != Entry::Unlisted && (from_cli || m != Mutation::ReadFromCliOnly);
    }
    s
}

fn read_processes(s: &State, m: Mutation, keep: bool) -> Vec<State> {
    let mut next = *s;
    let found = s.outside == Outside::Running && !s.parent_gone && !s.group_ended;
    next.readable_once |= found;
    let keep = keep && m != Mutation::EndGroupOnly;
    if !found || !keep || s.entry != Entry::Unlisted {
        return vec![read_child(next, m, keep)];
    }
    [Entry::Started(Owner::Team), Entry::StartUnread]
        .map(|entry| read_child(State { entry, ..next }, m, keep))
        .to_vec()
}

fn violation(prev: &State, next: &State) -> Option<&'static str> {
    if next.verdict == Verdict::Stopped && team_running(next) {
        return Some("TS1 남은 팀원이 있는데 멈췄다고 답함");
    }
    if next.archived && team_running(next) {
        return Some("TS2 팀이 도는데 보관함");
    }
    if !prev.new_turn && next.new_turn && (team_running(prev) || prev.gate || prev.archived) {
        return Some("TS3 멈추는 사이 새 턴이 시작됨");
    }
    if !next.leader_sent && next.sent != prev.sent {
        return Some("TS4 리더보다 먼저 팀원에게 멈춤을 보냄");
    }
    if next.channel == Some(Channel::PerMember)
        && !next.restarted
        && !prev.group_ended
        && next.group_ended
    {
        for i in 0..2 {
            if prev.members[i] == Member::Running && prev.known[i] && !prev.sent[i] {
                return Some("TS4 아는 팀원에게 멈춤을 보내지 않고 프로세스를 끝냄");
            }
        }
    }
    for i in 0..2 {
        if prev.items[i] == Item::Completed && next.items[i] != Item::Completed {
            return Some("TS5 끝난 팀원의 결과가 바뀜");
        }
    }
    if next.verdict == Verdict::Stopped && next.outside == Outside::Running && next.readable_once {
        return Some("TS6 적을 수 있었던 그룹 밖 프로세스가 남았는데 멈췄다고 답함");
    }
    let child_visible = next.child_readable
        || next.entry != Entry::Unlisted && next.child == Child::Running { same_group: true };
    if next.verdict == Verdict::Stopped && child_runs(next) && child_visible {
        return Some("TS6 찾을 수 있었던 프로세스의 자식이 남았는데 멈췄다고 답함");
    }
    if next.signaled == Some(Owner::Stranger) {
        return Some("TS7 남의 프로세스에 신호를 보냄");
    }
    if next.verdict == Verdict::NotStopped
        && !team_running(next)
        && next.outside != Outside::Running
        && !child_runs(next)
        && !next.unsure
    {
        return Some("TS8 남은 것이 없고 확인도 했는데 멈추지 못했다고 답함");
    }
    None
}

fn push(out: &mut Vec<Step<State>>, prev: &State, label: String, kind: StepKind, next: State) {
    let target = match violation(prev, &next) {
        Some(v) => Outcome::Viol(v),
        None => Outcome::State(next),
    };
    out.push(Step {
        label,
        kind,
        target,
    });
}

fn settle(s: &State, m: Mutation, verdict: Verdict) -> State {
    let mut next = *s;
    next.verdict = verdict;
    if verdict == Verdict::Stopped && m != Mutation::LeaveItemsRunning {
        for i in 0..2 {
            if next.items[i] == Item::Running
                || (m == Mutation::CancelFinishedMember && next.items[i] == Item::Completed)
            {
                next.items[i] = Item::Cancelled;
            }
        }
    }
    if verdict == Verdict::NotStopped || !s.archive {
        next.gate = false;
    }
    next
}

fn outside_changes(out: &mut Vec<Step<State>>, s: &State) {
    if s.outside == Outside::Absent && !s.group_ended && !s.server_down && team_running(s) {
        for shares_group in [false, true] {
            let mut next = *s;
            next.outside = Outside::Running;
            next.outside_late = s.cause.is_some();
            next.shares_group = shares_group;
            push(
                out,
                s,
                format!("env:그룹이 다른 명령 시작 남과 같은 그룹={shares_group}"),
                StepKind::Env,
                next,
            );
        }
    }
    if s.outside == Outside::Running {
        let mut next = *s;
        next.outside = Outside::Gone;
        push(
            out,
            s,
            "env:그룹이 다른 명령이 스스로 끝남".to_string(),
            StepKind::Env,
            next,
        );
        if !s.parent_gone && !s.group_ended {
            let mut next = *s;
            next.parent_gone = true;
            push(
                out,
                s,
                "env:명령의 부모가 먼저 끝남".to_string(),
                StepKind::Env,
                next,
            );
        }
    }
    if s.outside == Outside::Running && s.child == Child::Absent {
        for same_group in [true, false] {
            let mut next = *s;
            next.child = Child::Running { same_group };
            next.child_late = s.group_ended;
            push(
                out,
                s,
                format!("env:명령이 자식을 새로 띄움 같은 그룹={same_group}"),
                StepKind::Env,
                next,
            );
        }
    }
    if child_runs(s) {
        let mut next = *s;
        next.child = Child::Gone;
        push(
            out,
            s,
            "env:자식이 스스로 끝남".to_string(),
            StepKind::Env,
            next,
        );
    }
    if s.outside == Outside::Gone && s.entry != Entry::Unlisted && !s.pid_reused {
        let mut next = *s;
        next.pid_reused = true;
        push(
            out,
            s,
            "env:남의 프로세스가 같은 PID를 받음".to_string(),
            StepKind::Env,
            next,
        );
    }
}

fn sweep(out: &mut Vec<Step<State>>, s: &State, m: Mutation, start_read: bool) {
    let identity = identify(s, start_read, m != Mutation::SignalByPidOnly);
    let sends = identity == Identity::Same
        || (m == Mutation::SignalWhenUnsure && identity == Identity::Unsure);
    let mut next = *s;
    next.swept = true;
    if sends {
        next.signaled = if m == Mutation::SignalOutsideGroup && s.shares_group {
            Some(Owner::Stranger)
        } else {
            pid_owner(s)
        };
    }
    let label = format!("prog:목록의 프로세스 {identity:?} 신호={sends}");
    let ends_child = s.child_listed && child_runs(s) && start_read;
    for parent_ends in [true, false] {
        for child_ends in [true, false] {
            let mut after = next;
            if parent_ends && next.signaled == Some(Owner::Team) {
                after.outside = Outside::Gone;
            }
            if child_ends && ends_child {
                after.child = Child::Gone;
            }
            push(out, s, label.clone(), StepKind::Prog, after);
        }
    }
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let with_outside = s.scope == Scope::LeaderAndOutside;
    let mut out = Vec::new();

    if s.channel.is_none() {
        for (channel, scope) in [
            (Channel::Shared, Scope::TwoMembers),
            (Channel::PerMember, Scope::TwoMembers),
            (Channel::Shared, Scope::LeaderAndOutside),
        ] {
            let mut next = *s;
            next.channel = Some(channel);
            next.scope = scope;
            push(
                &mut out,
                s,
                format!("env:멈춤 길 {channel:?} 범위 {scope:?}"),
                StepKind::Env,
                next,
            );
        }
        return out;
    }

    if s.verdict == Verdict::Pending && with_outside {
        outside_changes(&mut out, s);
    }

    if s.server_down {
        if !s.group_ended && team_running(s) {
            let mut next = *s;
            next.leader_running = false;
            next.parent_gone = true;
            for member in &mut next.members {
                if *member == Member::Running {
                    *member = Member::Stopped;
                }
            }
            push(
                &mut out,
                s,
                "env:서버와 함께 CLI가 끝남".to_string(),
                StepKind::Env,
                next,
            );
        }
        let mut next = *s;
        next.server_down = false;
        next.restarted = true;
        next.cause = s.cause.or(Some(Cause::Restart));
        next.gate = true;
        next.grace_over = true;
        next.swept = false;
        next.reread = false;
        next.signaled = None;
        for next in read_processes(&next, m, true) {
            push(
                &mut out,
                s,
                "prog:다시 켜고 목록을 읽음".to_string(),
                StepKind::Prog,
                next,
            );
        }
        return out;
    }

    if s.verdict == Verdict::Pending && with_outside && !s.restarted {
        let mut next = *s;
        next.server_down = true;
        if m == Mutation::ListInMemory {
            next.entry = Entry::Unlisted;
            next.child_listed = false;
        }
        push(
            &mut out,
            s,
            "env:서버가 꺼짐".to_string(),
            StepKind::Env,
            next,
        );
    }

    if s.verdict == Verdict::Pending && !s.group_ended {
        for i in 0..2 {
            if s.members[i] == Member::Absent && s.leader_running && !with_outside {
                let mut next = *s;
                next.members[i] = Member::Running;
                next.late_start |= s.cause.is_some();
                push(
                    &mut out,
                    s,
                    format!("env:팀원 {i} 시작"),
                    StepKind::Env,
                    next,
                );
            }
            if s.members[i] != Member::Absent && !s.known[i] {
                let mut next = *s;
                next.known[i] = true;
                next.items[i] = match s.members[i] {
                    Member::Finished => Item::Completed,
                    _ => Item::Running,
                };
                push(
                    &mut out,
                    s,
                    format!("env:팀원 {i} 시작 신호 도착"),
                    StepKind::Env,
                    next,
                );
            }
            if s.members[i] == Member::Running {
                let mut next = *s;
                next.members[i] = Member::Finished;
                if s.known[i] {
                    next.items[i] = Item::Completed;
                }
                push(
                    &mut out,
                    s,
                    format!("env:팀원 {i} 일을 마침"),
                    StepKind::Env,
                    next,
                );
            }
        }
    }

    if s.verdict == Verdict::Pending && s.outside == Outside::Running && !s.start_signal {
        let mut next = *s;
        next.start_signal = true;
        for next in read_processes(&next, m, m != Mutation::SkipReadAtStart) {
            push(
                &mut out,
                s,
                "env:명령 시작 신호에 목록을 읽음".to_string(),
                StepKind::Env,
                next,
            );
        }
    }

    if s.cause.is_none() {
        for (cause, archive) in [
            (Cause::User, false),
            (Cause::User, true),
            (Cause::Budget, false),
            (Cause::Deadline, false),
        ] {
            if with_outside && cause != Cause::User {
                continue;
            }
            let mut next = *s;
            next.cause = Some(cause);
            next.archive = archive;
            next.gate = true;
            for next in read_processes(&next, m, true) {
                push(
                    &mut out,
                    s,
                    format!("env:멈춤 {cause:?} 보관={archive}"),
                    StepKind::Env,
                    next,
                );
            }
        }
        return out;
    }

    if !with_outside && !s.queued && !s.archived && !s.new_turn {
        let mut next = *s;
        next.queued = true;
        push(
            &mut out,
            s,
            "env:새 말 도착".to_string(),
            StepKind::Env,
            next,
        );
    }

    if s.verdict == Verdict::Pending {
        if !s.leader_sent && !s.restarted {
            let mut next = *s;
            next.leader_sent = true;
            push(
                &mut out,
                s,
                "prog:리더에게 멈춤".to_string(),
                StepKind::Prog,
                next,
            );
        }
        if s.leader_sent && s.leader_running && !s.restarted {
            let mut next = *s;
            next.leader_running = false;
            if s.channel == Some(Channel::Shared) {
                for member in &mut next.members {
                    if *member == Member::Running {
                        *member = Member::Stopped;
                    }
                }
            }
            push(
                &mut out,
                s,
                "prog:리더 멈춤 확인".to_string(),
                StepKind::Prog,
                next,
            );
        }
        let per_member = s.channel == Some(Channel::PerMember)
            && m != Mutation::SkipMemberStop
            && !(m == Mutation::FreezeInterruptList && s.leader_sent && s.late_start);
        for i in 0..2 {
            if s.members[i] != Member::Running || s.group_ended || s.restarted {
                continue;
            }
            if s.known[i]
                && !s.sent[i]
                && per_member
                && (s.leader_sent || m == Mutation::InterruptMemberFirst)
            {
                let mut next = *s;
                next.sent[i] = true;
                push(
                    &mut out,
                    s,
                    format!("prog:팀원 {i}에게 멈춤"),
                    StepKind::Prog,
                    next,
                );
            }
            if s.sent[i] {
                let mut next = *s;
                next.members[i] = Member::Stopped;
                push(
                    &mut out,
                    s,
                    format!("prog:팀원 {i} 멈춤 확인"),
                    StepKind::Prog,
                    next,
                );
            }
        }

        let all_sent = s.restarted
            || (s.leader_sent
                && (0..2).all(|i| {
                    s.members[i] != Member::Running || !s.known[i] || s.sent[i] || !per_member
                }));
        let known_gone =
            !s.leader_running && (0..2).all(|i| s.members[i] != Member::Running || !s.known[i]);
        let may_wait_end = m != Mutation::WaitForMemberForever || !team_running(s);
        if all_sent && !s.grace_over && may_wait_end {
            let mut next = *s;
            next.grace_over = true;
            push(
                &mut out,
                s,
                "prog:기다림 끝".to_string(),
                StepKind::Prog,
                next,
            );
        }
        if s.grace_over && all_sent && !s.group_ended {
            for read in read_processes(s, m, m != Mutation::SkipReadBeforeEnd) {
                let mut next = read;
                next.group_ended = true;
                next.leader_running = false;
                for member in &mut next.members {
                    if *member == Member::Running {
                        *member = Member::Stopped;
                    }
                }
                push(
                    &mut out,
                    s,
                    "prog:목록을 읽고 CLI 그룹 끝내기".to_string(),
                    StepKind::Prog,
                    next,
                );
                if team_running(s) {
                    let mut stuck = read;
                    stuck.group_ended = true;
                    push(
                        &mut out,
                        s,
                        "env:그룹을 벗어난 팀원이 남음".to_string(),
                        StepKind::Env,
                        stuck,
                    );
                }
            }
        }
        let listed = s.entry != Entry::Unlisted;
        if s.group_ended && !s.reread {
            for mut next in read_processes(s, m, m != Mutation::SkipReadAfterEnd) {
                next.reread = true;
                push(
                    &mut out,
                    s,
                    "prog:그룹을 끝낸 뒤 목록을 다시 읽음".to_string(),
                    StepKind::Prog,
                    next,
                );
            }
        }
        if s.reread && listed && !s.swept {
            for start_read in [true, false] {
                sweep(&mut out, s, m, start_read);
            }
        }
        if s.reread && (s.swept || !listed) {
            for start_read in [true, false] {
                let identity = identify(s, start_read, m != Mutation::CountByPidOnly);
                let counted = listed && m != Mutation::ListNotCounted;
                let group_mate = s.shares_group
                    || !s.child_listed && s.child == Child::Running { same_group: true };
                let mate_left = counted && group_mate && m != Mutation::IgnoreGroupMates;
                let unsure = counted && identity == Identity::Unsure || mate_left;
                let child_left = counted && s.child_listed && child_runs(s);
                let outside_left = counted && identity == Identity::Same
                    || child_left
                    || mate_left
                    || unsure && m != Mutation::UnsureIsGone;
                let clean =
                    !(team_running(s) || outside_left) || m == Mutation::SuccessWithoutCheck;
                let verdict = if clean {
                    Verdict::Stopped
                } else {
                    Verdict::NotStopped
                };
                let mut next = settle(s, m, verdict);
                next.unsure = unsure;
                push(
                    &mut out,
                    s,
                    format!("prog:남은 수 확인 {identity:?} {verdict:?}"),
                    StepKind::Prog,
                    next,
                );
            }
        }

        let leader_only = m == Mutation::LeaderStopIsEnough
            || (m == Mutation::BudgetStopsLeaderOnly && s.cause == Some(Cause::Budget));
        if (leader_only && !s.leader_running)
            || (m == Mutation::TrustKnownMembersOnly && known_gone && s.leader_sent)
        {
            push(
                &mut out,
                s,
                "fault:확인 없이 멈췄다고 답함".to_string(),
                StepKind::Prog,
                settle(s, m, Verdict::Stopped),
            );
        }
    }

    let may_archive = s.verdict == Verdict::Stopped
        || (m == Mutation::ArchiveOnFailure && s.verdict == Verdict::NotStopped);
    if s.archive && may_archive && !s.archived {
        let mut next = *s;
        next.archived = true;
        next.queued = false;
        push(&mut out, s, "prog:보관".to_string(), StepKind::Prog, next);
    }

    let verdict_ready = s.verdict == Verdict::Stopped && !s.archived && !s.gate;
    let early = (m == Mutation::NoGateDuringStop
        && s.archive
        && !s.archived
        && s.verdict == Verdict::Stopped)
        || (m == Mutation::NewTurnBeforeVerdict && !s.leader_running);
    if s.queued && !s.new_turn && (verdict_ready || early) {
        let mut next = *s;
        next.queued = false;
        next.new_turn = true;
        push(
            &mut out,
            s,
            "prog:다음 턴 시작".to_string(),
            StepKind::Prog,
            next,
        );
    }

    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let unanswered = s.cause.is_some() && s.verdict == Verdict::Pending;
    let left_running = s.verdict == Verdict::Stopped && s.items.contains(&Item::Running);
    let lost_message = s.verdict == Verdict::Stopped && s.queued && !s.archive;
    if unanswered || left_running || lost_message {
        vec!["L_TS"]
    } else {
        Vec::new()
    }
}

fn run_one(mutation: Mutation) -> ExploreResult<State> {
    let no_class: Option<fn(&State) -> &'static str> = None;
    let no_terminal: Option<fn(&State) -> bool> = None;
    explore(
        init(),
        &mutation,
        false,
        transitions,
        sinks,
        no_class,
        no_terminal,
    )
}

pub(super) fn check(show_trace: bool) -> bool {
    println!("== #4835: 팀 전체 멈춤과 남은 수 확인 모델 ==");
    let base = run_one(Mutation::None);
    for (p, (msg, sid, lab)) in &base.viol {
        let mut steps = trace(&base.parent, *sid);
        steps.push(lab.clone());
        println!("반례 {p}: {msg}: {}", steps.join(" -> "));
    }
    for (p, (n, sid)) in &base.bad {
        println!("막힘 {p} {n}건: {}", trace(&base.parent, *sid).join(" -> "));
    }
    let mut ok = base.viol.is_empty() && base.bad.is_empty() && base.cycle.is_none();
    println!(
        "팀 전체 멈춤 모델  상태 {}  전이 {}  반례 {}  순환 {}",
        base.states,
        base.transitions,
        base.viol.len() + base.bad.len(),
        usize::from(base.cycle.is_some())
    );

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 18] = [
        ("both_members_stopped", |s| {
            s.verdict == Verdict::Stopped && s.members == [Member::Stopped; 2]
        }),
        ("finished_result_kept", |s| {
            s.verdict == Verdict::Stopped && s.items == [Item::Completed, Item::Cancelled]
        }),
        ("late_member_stopped", |s| {
            s.verdict == Verdict::Stopped && s.late_start && s.members.contains(&Member::Stopped)
        }),
        ("survivor_reported_not_stopped", |s| {
            s.verdict == Verdict::NotStopped && !s.archived
        }),
        ("archived_after_stop", |s| s.archived),
        ("next_turn_after_budget_stop", |s| {
            s.new_turn && s.cause == Some(Cause::Budget)
        }),
        ("per_member_stop_used", |s| {
            s.channel == Some(Channel::PerMember)
                && s.sent == [true; 2]
                && s.verdict == Verdict::Stopped
        }),
        ("late_interrupt_after_leader", |s| {
            s.late_start
                && !s.leader_running
                && s.sent == [true; 2]
                && s.verdict == Verdict::Stopped
        }),
        ("outside_process_ended", |s| {
            s.verdict == Verdict::Stopped && s.signaled == Some(Owner::Team)
        }),
        ("late_outside_process_listed", |s| {
            s.verdict == Verdict::Stopped && s.outside_late && s.signaled == Some(Owner::Team)
        }),
        ("outside_survivor_reported", |s| {
            s.verdict == Verdict::NotStopped && !team_running(s) && s.outside == Outside::Running
        }),
        ("reused_pid_left_alone", |s| {
            s.verdict == Verdict::Stopped && s.pid_reused && s.swept && s.signaled.is_none()
        }),
        ("orphan_ended_from_list", |s| {
            s.verdict == Verdict::Stopped && s.parent_gone && s.signaled == Some(Owner::Team)
        }),
        ("listed_process_ended_after_restart", |s| {
            s.verdict == Verdict::Stopped
                && s.cause == Some(Cause::Restart)
                && s.signaled == Some(Owner::Team)
        }),
        ("unsure_reported_not_stopped", |s| {
            s.verdict == Verdict::NotStopped && s.unsure && s.signaled.is_none()
        }),
        ("unread_orphan_missed", |s| {
            s.verdict == Verdict::Stopped && s.outside == Outside::Running && !s.readable_once
        }),
        ("child_born_after_group_end_ended", |s| {
            s.verdict == Verdict::Stopped
                && s.child_late
                && s.child_listed
                && s.signaled == Some(Owner::Team)
        }),
        ("group_mate_reported_not_stopped", |s| {
            s.verdict == Verdict::NotStopped
                && !team_running(s)
                && s.outside == Outside::Gone
                && child_runs(s)
                && !s.child_listed
        }),
    ];
    let mut reached = 0;
    for (name, pred) in goals {
        if base.state_table.iter().any(pred) {
            reached += 1;
            println!("  도달 {name}");
        } else {
            println!("  도달 못 함 {name}");
        }
    }
    println!("팀 전체 멈춤 도달 가능성: {reached} / {}", goals.len());
    ok &= reached == goals.len();

    let mut caught = 0;
    for (mutation, expected) in MUTATIONS {
        let res = run_one(mutation);
        if res.viol.contains_key(expected) || res.bad.contains_key(expected) {
            caught += 1;
            println!("  {mutation:?} -> {expected}");
            if show_trace && let Some((_, sid, lab)) = res.viol.get(expected) {
                let mut steps = trace(&res.parent, *sid);
                steps.push(lab.clone());
                println!("    {}", steps.join(" -> "));
            }
        } else {
            println!("  놓침 {mutation:?} -> {expected}");
        }
    }
    println!("팀 전체 멈춤 변이 검출: {caught} / {}", MUTATIONS.len());
    ok && caught == MUTATIONS.len()
}
