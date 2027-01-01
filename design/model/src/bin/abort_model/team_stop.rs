use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Channel {
    Shared,
    PerMember,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Cause {
    User,
    Budget,
    Deadline,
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
struct State {
    channel: Option<Channel>,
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
    listed: bool,
    swept: bool,
    pid_reused: bool,
    stranger_hit: bool,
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
    NoGateDuringStop,
    CancelFinishedMember,
    NewTurnBeforeVerdict,
    WaitForMemberForever,
    LeaveItemsRunning,
    ArchiveOnFailure,
    EndGroupOnly,
    ListOnce,
    ListNotCounted,
    SignalByPidOnly,
    CountByPidOnly,
}

const MUTATIONS: [(Mutation, &str); 16] = [
    (Mutation::LeaderStopIsEnough, "TS1"),
    (Mutation::BudgetStopsLeaderOnly, "TS1"),
    (Mutation::TrustKnownMembersOnly, "TS1"),
    (Mutation::SuccessWithoutCheck, "TS1"),
    (Mutation::ArchiveOnFailure, "TS2"),
    (Mutation::NoGateDuringStop, "TS3"),
    (Mutation::NewTurnBeforeVerdict, "TS3"),
    (Mutation::SkipMemberStop, "TS4"),
    (Mutation::CancelFinishedMember, "TS5"),
    (Mutation::EndGroupOnly, "TS6"),
    (Mutation::ListOnce, "TS6"),
    (Mutation::ListNotCounted, "TS6"),
    (Mutation::SignalByPidOnly, "TS7"),
    (Mutation::CountByPidOnly, "TS8"),
    (Mutation::WaitForMemberForever, "L_TS"),
    (Mutation::LeaveItemsRunning, "L_TS"),
];

fn init() -> State {
    State {
        channel: None,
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
        listed: false,
        swept: false,
        pid_reused: false,
        stranger_hit: false,
        verdict: Verdict::Pending,
        archived: false,
        queued: false,
        new_turn: false,
    }
}

fn team_running(s: &State) -> bool {
    s.leader_running || s.members.contains(&Member::Running)
}

fn list_outside(next: &mut State, allowed: bool) {
    next.listed |= allowed && next.outside == Outside::Running;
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
    if next.channel == Some(Channel::PerMember) && !prev.group_ended && next.group_ended {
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
    if next.verdict == Verdict::Stopped && next.outside == Outside::Running {
        return Some("TS6 그룹 밖 프로세스가 남았는데 멈췄다고 답함");
    }
    if next.stranger_hit {
        return Some("TS7 PID를 물려받은 남의 프로세스에 신호를 보냄");
    }
    if next.verdict == Verdict::NotStopped
        && !team_running(next)
        && next.outside != Outside::Running
    {
        return Some("TS8 남은 것이 없는데 멈추지 못했다고 답함");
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

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let keeps_list = !matches!(m, Mutation::EndGroupOnly | Mutation::ListOnce);
    let mut out = Vec::new();

    if s.channel.is_none() {
        for channel in [Channel::Shared, Channel::PerMember] {
            let mut next = *s;
            next.channel = Some(channel);
            push(
                &mut out,
                s,
                format!("env:멈춤 길 {channel:?}"),
                StepKind::Env,
                next,
            );
        }
        return out;
    }

    if s.verdict == Verdict::Pending && !s.group_ended {
        for i in 0..2 {
            if s.members[i] == Member::Absent && s.leader_running {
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

    if s.verdict == Verdict::Pending {
        if s.outside == Outside::Absent && !s.group_ended && team_running(s) {
            let mut next = *s;
            next.outside = Outside::Running;
            next.outside_late = s.cause.is_some();
            push(
                &mut out,
                s,
                "env:그룹이 다른 명령 시작".to_string(),
                StepKind::Env,
                next,
            );
        }
        if s.outside == Outside::Running {
            let mut next = *s;
            next.outside = Outside::Gone;
            push(
                &mut out,
                s,
                "env:그룹이 다른 명령이 스스로 끝남".to_string(),
                StepKind::Env,
                next,
            );
        }
        if s.outside == Outside::Gone && s.listed && !s.pid_reused {
            let mut next = *s;
            next.pid_reused = true;
            push(
                &mut out,
                s,
                "env:남의 프로세스가 같은 PID를 받음".to_string(),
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
            let mut next = *s;
            next.cause = Some(cause);
            next.archive = archive;
            next.gate = true;
            list_outside(&mut next, m != Mutation::EndGroupOnly);
            push(
                &mut out,
                s,
                format!("env:멈춤 {cause:?} 보관={archive}"),
                StepKind::Env,
                next,
            );
        }
        return out;
    }

    if !s.queued && !s.archived && !s.new_turn {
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
        if !s.leader_sent {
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
        if s.leader_sent && s.leader_running {
            let mut next = *s;
            next.leader_running = false;
            list_outside(&mut next, keeps_list);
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
        let per_member = s.channel == Some(Channel::PerMember) && m != Mutation::SkipMemberStop;
        for i in 0..2 {
            if s.members[i] != Member::Running || s.group_ended {
                continue;
            }
            if s.known[i] && !s.sent[i] && per_member {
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

        let all_sent = s.leader_sent
            && (0..2).all(|i| {
                s.members[i] != Member::Running || !s.known[i] || s.sent[i] || !per_member
            });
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
            let mut next = *s;
            next.group_ended = true;
            next.leader_running = false;
            list_outside(&mut next, keeps_list);
            for member in &mut next.members {
                if *member == Member::Running {
                    *member = Member::Stopped;
                }
            }
            push(
                &mut out,
                s,
                "prog:프로세스 그룹 끝내기".to_string(),
                StepKind::Prog,
                next,
            );
            if team_running(s) {
                let mut stuck = *s;
                stuck.group_ended = true;
                list_outside(&mut stuck, keeps_list);
                push(
                    &mut out,
                    s,
                    "env:그룹을 벗어난 팀원이 남음".to_string(),
                    StepKind::Env,
                    stuck,
                );
            }
        }
        if s.group_ended && s.listed && !s.swept {
            let mut next = *s;
            next.swept = true;
            next.stranger_hit = s.pid_reused && m == Mutation::SignalByPidOnly;
            if s.outside == Outside::Running {
                push(
                    &mut out,
                    s,
                    "env:목록의 명령이 끝나지 않음".to_string(),
                    StepKind::Env,
                    next,
                );
                next.outside = Outside::Gone;
            }
            push(
                &mut out,
                s,
                "prog:목록의 프로세스 끝내기".to_string(),
                StepKind::Prog,
                next,
            );
        }
        if s.group_ended && (s.swept || !s.listed) {
            let counted = s.listed && m != Mutation::ListNotCounted;
            let stranger_counted = s.pid_reused && m == Mutation::CountByPidOnly;
            let outside_left = counted && (s.outside == Outside::Running || stranger_counted);
            let clean = !(team_running(s) || outside_left) || m == Mutation::SuccessWithoutCheck;
            let verdict = if clean {
                Verdict::Stopped
            } else {
                Verdict::NotStopped
            };
            push(
                &mut out,
                s,
                format!("prog:남은 수 확인 {verdict:?}"),
                StepKind::Prog,
                settle(s, m, verdict),
            );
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
    let goals: [Goal; 11] = [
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
        ("outside_process_ended", |s| {
            s.verdict == Verdict::Stopped && s.swept && !s.pid_reused
        }),
        ("late_outside_process_listed", |s| {
            s.verdict == Verdict::Stopped && s.outside_late && s.swept
        }),
        ("outside_survivor_reported", |s| {
            s.verdict == Verdict::NotStopped && !team_running(s) && s.outside == Outside::Running
        }),
        ("reused_pid_left_alone", |s| {
            s.verdict == Verdict::Stopped && s.pid_reused && s.swept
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
