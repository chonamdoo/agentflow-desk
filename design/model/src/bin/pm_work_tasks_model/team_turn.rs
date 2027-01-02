use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

const WAKE_LIMIT: u8 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Turn {
    Open,
    Stopping,
    Completed,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Leader {
    Waiting,
    Answering { fresh: bool },
    Answered { fresh: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Member {
    Absent,
    Running,
    AskingApproval,
    Finished,
    Reported,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Item {
    None,
    Running,
    Completed,
    Cancelled,
    Unconfirmed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Tool {
    Idle,
    Running,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Message {
    None,
    Queued,
    Sending,
    Injected,
    Handled,
    Unsure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Used {
    Low,
    Near,
    Full,
    Over,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    second: bool,
    turn: Turn,
    input_open: bool,
    by_user: bool,
    leader: Leader,
    tool: Tool,
    follow_up: bool,
    covered: bool,
    missing_told: bool,
    members: [Member; 2],
    readable: bool,
    items: [[Item; 2]; 2],
    message: Message,
    narrow: bool,
    revoked: bool,
    from_server: bool,
    accepted: bool,
    was_injected: bool,
    used: Used,
    near_notices: u8,
    budget_stop: bool,
    send_now: bool,
    starts_allowed: bool,
    card_done: bool,
    approved_by_person: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    CloseOnFirstAnswer,
    CloseOnStaleAnswer,
    CloseWithoutNotice,
    CloseWhileAnswering,
    CloseWhileToolRuns,
    AcceptMissingResult,
    TellWhenCovered,
    CloseInputEarly,
    LeaveItemsOnNormalClose,
    ReuseItemAndRevive,
    ReuseItemKeepsFirstTurn,
    GuessUnreadableAsDone,
    TeamEndCompletesCard,
    InjectStopsTeam,
    InjectNarrowSender,
    InjectWithoutRecheck,
    StartWithoutRecheck,
    InjectGrantsStart,
    LoseInjectedMessage,
    MarkDeliveredBeforeAck,
    ResendUnsureMessage,
    NoticeTwice,
    IgnoreFullBudget,
    DropResultsOnBudgetStop,
    ContinueWithoutPerson,
    ServerMessageAfterBudget,
    SendNowOverlapsTeam,
    WaitForUnreadable,
    ChargeLateUsageToNewTurn,
}

const MUTATIONS: [(Mutation, &str); 29] = [
    (Mutation::CloseOnFirstAnswer, "TT1"),
    (Mutation::CloseOnStaleAnswer, "TT1"),
    (Mutation::CloseWithoutNotice, "TT1"),
    (Mutation::CloseWhileAnswering, "TT1"),
    (Mutation::CloseInputEarly, "TT2"),
    (Mutation::LeaveItemsOnNormalClose, "TT3"),
    (Mutation::ReuseItemKeepsFirstTurn, "TT3"),
    (Mutation::ReuseItemAndRevive, "TT4"),
    (Mutation::DropResultsOnBudgetStop, "TT4"),
    (Mutation::GuessUnreadableAsDone, "TT5"),
    (Mutation::TeamEndCompletesCard, "TT6"),
    (Mutation::InjectStopsTeam, "TT7"),
    (Mutation::InjectNarrowSender, "TT8"),
    (Mutation::InjectWithoutRecheck, "TT8"),
    (Mutation::StartWithoutRecheck, "TT8"),
    (Mutation::InjectGrantsStart, "TT9"),
    (Mutation::LoseInjectedMessage, "TT10"),
    (Mutation::NoticeTwice, "TT11"),
    (Mutation::IgnoreFullBudget, "TT12"),
    (Mutation::ContinueWithoutPerson, "TT13"),
    (Mutation::ServerMessageAfterBudget, "TT13"),
    (Mutation::SendNowOverlapsTeam, "TT14"),
    (Mutation::MarkDeliveredBeforeAck, "TT15"),
    (Mutation::ResendUnsureMessage, "TT16"),
    (Mutation::TellWhenCovered, "TT17"),
    (Mutation::CloseWhileToolRuns, "TT18"),
    (Mutation::AcceptMissingResult, "TT19"),
    (Mutation::WaitForUnreadable, "L_TT"),
    (Mutation::ChargeLateUsageToNewTurn, "TT20"),
];

fn init(by_user: bool) -> State {
    State {
        second: false,
        turn: Turn::Open,
        input_open: true,
        by_user,
        leader: Leader::Answering { fresh: false },
        tool: Tool::Idle,
        follow_up: false,
        covered: false,
        missing_told: false,
        members: [Member::Absent; 2],
        readable: true,
        items: [[Item::None; 2]; 2],
        message: Message::None,
        narrow: false,
        revoked: false,
        from_server: false,
        accepted: false,
        was_injected: false,
        used: Used::Low,
        near_notices: 0,
        budget_stop: false,
        send_now: false,
        starts_allowed: by_user,
        card_done: false,
        approved_by_person: false,
    }
}

fn busy(member: Member) -> bool {
    matches!(
        member,
        Member::Running | Member::AskingApproval | Member::Finished
    )
}

fn working(s: &State) -> bool {
    s.members
        .iter()
        .any(|m| matches!(m, Member::Running | Member::AskingApproval))
}

fn closed(turn: Turn) -> bool {
    matches!(turn, Turn::Completed | Turn::Stopped)
}

fn terminal(item: Item) -> bool {
    matches!(item, Item::Completed | Item::Cancelled | Item::Unconfirmed)
}

fn violation(prev: &State, next: &State, label: &str) -> Option<&'static str> {
    let now = usize::from(next.second);
    if next.turn == Turn::Completed
        && prev.turn == Turn::Open
        && (prev.members.iter().any(|m| busy(*m))
            || matches!(prev.leader, Leader::Answering { .. })
            || (prev.members.contains(&Member::Reported) && !prev.covered && !next.missing_told))
    {
        return Some("TT1 팀이나 리더가 일하거나, 팀 결과가 빠졌는데 알리지 않고 턴을 닫음");
    }
    if next.missing_told && !prev.missing_told && prev.covered {
        return Some("TT17 결과를 다룬 답이 있는데 빠졌다고 알림");
    }
    if next.turn == Turn::Completed && prev.turn == Turn::Open && prev.tool == Tool::Running {
        return Some("TT18 리더가 시작한 도구가 도는데 턴을 닫음");
    }
    if next.card_done && !prev.card_done && prev.missing_told {
        return Some("TT19 팀 결과가 빠진 턴을 완료로 셈");
    }
    if next.members.contains(&Member::AskingApproval) && !next.input_open {
        return Some("TT2 팀원이 승인을 묻는데 입력이 닫힘");
    }
    if closed(next.turn)
        && next.items[..=now]
            .iter()
            .flatten()
            .any(|i| *i == Item::Running)
    {
        return Some("TT3 닫힌 턴에 실행 중 항목이 남음");
    }
    for turn in 0..2 {
        for i in 0..2 {
            let before = prev.items[turn][i];
            if terminal(before) && next.items[turn][i] != before {
                return Some("TT4 끝난 항목이 바뀜");
            }
            if !prev.readable && before != Item::Completed && next.items[turn][i] == Item::Completed
            {
                return Some("TT5 읽지 못한 팀원을 완료로 적음");
            }
        }
    }
    if next.card_done && !next.approved_by_person {
        return Some("TT6 팀이 끝났다는 이유로 작업이 완료됨");
    }
    if prev.message == Message::Queued && next.message == Message::Sending {
        for i in 0..2 {
            if busy(prev.members[i]) && next.members[i] == Member::Stopped {
                return Some("TT7 지금 전하기가 팀을 멈춤");
            }
        }
        if prev.narrow || prev.revoked {
            return Some("TT8 권한이 좁거나 풀린 말을 도는 턴에 넣음");
        }
    }
    if matches!(next.message, Message::Injected | Message::Handled)
        && next.was_injected
        && !next.accepted
    {
        return Some("TT15 받았다는 답 없이 전달됨으로 적음");
    }
    if prev.message == Message::Unsure
        && next.second
        && !prev.second
        && !label.starts_with("env:사람")
    {
        return Some("TT16 전달을 모르는 말을 스스로 다시 보냄");
    }
    if !prev.second && next.second && prev.message == Message::Queued && prev.revoked {
        return Some("TT8 권한이 풀린 말로 턴을 시작함");
    }
    if next.starts_allowed && !next.by_user {
        return Some("TT9 넣은 말이 시작 권한을 만듦");
    }
    if closed(next.turn) && !closed(prev.turn) && next.message == Message::Injected {
        return Some("TT10 넣은 말에 답하지 않고 턴을 닫음");
    }
    if next.near_notices > 1 {
        return Some("TT11 80% 알림을 두 번 보냄");
    }
    if next.used == Used::Over && next.turn == Turn::Open {
        return Some("TT12 상한을 넘은 턴이 계속 돎");
    }
    if !prev.second && next.second {
        if prev.budget_stop && next.used != Used::Low {
            return Some("TT20 지난 턴의 늦은 사용량을 새 팀에 더함");
        }
        if prev.budget_stop
            && !label.starts_with("env:사람")
            && (prev.from_server || !matches!(prev.message, Message::Queued | Message::Unsure))
        {
            return Some("TT13 사람이 고르기 전에 스스로 이어 감");
        }
        if working(prev) {
            return Some("TT14 팀이 도는데 다음 턴을 시작함");
        }
    }
    None
}

fn push(out: &mut Vec<Step<State>>, prev: &State, label: String, kind: StepKind, next: State) {
    let target = match violation(prev, &next, &label) {
        Some(v) => Outcome::Viol(v),
        None => Outcome::State(next),
    };
    out.push(Step {
        label,
        kind,
        target,
    });
}

fn close_items(s: &mut State, m: Mutation, normal: bool) {
    let now = usize::from(s.second);
    for i in 0..2 {
        if s.items[now][i] == Item::Running {
            if normal && m == Mutation::LeaveItemsOnNormalClose {
                continue;
            }
            s.items[now][i] = if !normal {
                Item::Cancelled
            } else if s.readable {
                Item::Completed
            } else {
                Item::Unconfirmed
            };
        }
        if !normal && m == Mutation::DropResultsOnBudgetStop && s.budget_stop {
            s.items[now][i] = Item::Cancelled;
        }
    }
}

fn next_turn(s: &State, by_user: bool) -> State {
    let mut next = *s;
    next.second = true;
    next.turn = Turn::Open;
    next.input_open = true;
    next.by_user = by_user;
    next.starts_allowed = by_user;
    next.leader = Leader::Answering { fresh: false };
    next.tool = Tool::Idle;
    next.follow_up = false;
    next.covered = false;
    next.missing_told = false;
    next.members = [Member::Absent; 2];
    next.readable = true;
    next.used = Used::Low;
    next.near_notices = 0;
    next.budget_stop = false;
    next.send_now = false;
    next
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let mut out = Vec::new();
    let now = usize::from(s.second);
    let full = matches!(s.used, Used::Full | Used::Over);

    if s.turn == Turn::Open {
        for i in 0..2 {
            let mut next = *s;
            match s.members[i] {
                Member::Absent if !full && matches!(s.leader, Leader::Answering { .. }) => {
                    next.members[i] = Member::Running;
                    let slot = if m == Mutation::ReuseItemKeepsFirstTurn
                        && s.second
                        && s.items[0][i] == Item::None
                    {
                        0
                    } else {
                        now
                    };
                    if m == Mutation::ReuseItemAndRevive && s.second && s.items[0][i] != Item::None
                    {
                        next.items[0][i] = Item::Running;
                    } else {
                        next.items[slot][i] = Item::Running;
                    }
                    push(
                        &mut out,
                        s,
                        format!("env:팀원 {i} 시작"),
                        StepKind::Env,
                        next,
                    );
                }
                Member::Running => {
                    next.members[i] = Member::AskingApproval;
                    push(
                        &mut out,
                        s,
                        format!("env:팀원 {i} 승인 요청"),
                        StepKind::Env,
                        next,
                    );
                    let mut next = *s;
                    next.members[i] = Member::Finished;
                    push(
                        &mut out,
                        s,
                        format!("env:팀원 {i} 일을 마침"),
                        StepKind::Env,
                        next,
                    );
                }
                Member::AskingApproval => {
                    next.members[i] = Member::Running;
                    push(
                        &mut out,
                        s,
                        format!("env:팀원 {i} 승인 답 받음"),
                        StepKind::Env,
                        next,
                    );
                }
                Member::Finished => {
                    next.members[i] = Member::Reported;
                    next.covered = false;
                    if s.readable && s.items[now][i] == Item::Running {
                        next.items[now][i] = Item::Completed;
                    }
                    if let Leader::Answered { .. } | Leader::Waiting = s.leader {
                        next.leader = Leader::Waiting;
                    } else {
                        next.leader = Leader::Answering { fresh: false };
                    }
                    push(
                        &mut out,
                        s,
                        format!("prog:팀원 {i} 완료 알림"),
                        StepKind::Prog,
                        next,
                    );
                }
                _ => {}
            }
        }

        if s.readable && s.members.iter().any(|x| busy(*x)) {
            let mut next = *s;
            next.readable = false;
            push(
                &mut out,
                s,
                "env:팀 기록을 읽지 못함".to_string(),
                StepKind::Env,
                next,
            );
        }

        if s.tool == Tool::Running {
            let mut next = *s;
            next.tool = Tool::Idle;
            push(
                &mut out,
                s,
                "prog:리더의 도구 끝".to_string(),
                StepKind::Prog,
                next,
            );
        } else if matches!(s.leader, Leader::Answering { .. }) && s.members != [Member::Absent; 2] {
            let mut next = *s;
            next.tool = Tool::Running;
            push(
                &mut out,
                s,
                "env:리더의 도구 시작".to_string(),
                StepKind::Env,
                next,
            );
        }

        match s.leader {
            Leader::Answering { fresh } => {
                let mut next = *s;
                next.leader = Leader::Answered { fresh };
                next.covered |= s.follow_up;
                if s.message == Message::Injected {
                    next.message = Message::Handled;
                }
                push(
                    &mut out,
                    s,
                    "prog:리더 답 끝".to_string(),
                    StepKind::Prog,
                    next,
                );
            }
            Leader::Waiting | Leader::Answered { .. } => {
                let quiet = !s.members.iter().any(|x| busy(*x));
                let owes_final = quiet
                    && s.members.contains(&Member::Reported)
                    && s.leader != Leader::Answered { fresh: true };
                if owes_final || s.message == Message::Injected {
                    let mut next = *s;
                    next.leader = Leader::Answering { fresh: quiet };
                    next.follow_up = true;
                    push(
                        &mut out,
                        s,
                        "prog:리더 답 시작".to_string(),
                        StepKind::Prog,
                        next,
                    );
                }
            }
        }

        let quiet = !s.members.iter().any(|x| busy(*x));
        let has_team = s.members.iter().any(|x| *x != Member::Absent);
        let final_answer = if has_team {
            s.leader == Leader::Answered { fresh: true }
        } else {
            matches!(s.leader, Leader::Answered { .. })
        };
        let first_answer = matches!(s.leader, Leader::Answered { .. });
        let answered_message = s.message != Message::Injected || m == Mutation::LoseInjectedMessage;
        let may_close = (quiet && final_answer)
            || (m == Mutation::CloseOnFirstAnswer && first_answer)
            || (m == Mutation::CloseOnStaleAnswer && quiet && first_answer);
        let read_ok = s.readable || m != Mutation::WaitForUnreadable;
        let tool_ended = s.tool == Tool::Idle || m == Mutation::CloseWhileToolRuns;
        if may_close && answered_message && read_ok && tool_ended {
            let mut next = *s;
            next.turn = Turn::Completed;
            next.input_open = false;
            if s.message == Message::Sending {
                next.message = Message::Unsure;
            }
            close_items(&mut next, m, true);
            if m == Mutation::GuessUnreadableAsDone && !s.readable {
                for i in 0..2 {
                    if s.items[now][i] == Item::Running {
                        next.items[now][i] = Item::Completed;
                    }
                }
            }
            if m == Mutation::TeamEndCompletesCard {
                next.card_done = true;
            }
            push(
                &mut out,
                s,
                "prog:턴 정상 종료".to_string(),
                StepKind::Prog,
                next,
            );
        }

        let answering = matches!(s.leader, Leader::Answering { .. });
        if quiet
            && s.members.contains(&Member::Reported)
            && !final_answer
            && s.message != Message::Injected
            && tool_ended
            && (!answering || m == Mutation::CloseWhileAnswering)
        {
            let mut next = *s;
            next.turn = Turn::Completed;
            next.input_open = false;
            next.missing_told = match m {
                Mutation::CloseWithoutNotice => false,
                Mutation::TellWhenCovered => true,
                _ => !s.covered,
            };
            if s.message == Message::Sending {
                next.message = Message::Unsure;
            }
            close_items(&mut next, m, true);
            push(
                &mut out,
                s,
                "env:후속 답이 3초 안에 시작하지 않음".to_string(),
                StepKind::Env,
                next,
            );
        }

        if m == Mutation::CloseInputEarly && first_answer && s.input_open {
            let mut next = *s;
            next.input_open = false;
            push(
                &mut out,
                s,
                "fault:첫 답 뒤 입력 닫기".to_string(),
                StepKind::Prog,
                next,
            );
        }

        if has_team {
            let more = match s.used {
                Used::Low => Some(Used::Near),
                Used::Near => Some(Used::Full),
                Used::Full if m == Mutation::IgnoreFullBudget => Some(Used::Over),
                _ => None,
            };
            if let Some(used) = more {
                let mut next = *s;
                next.used = used;
                push(
                    &mut out,
                    s,
                    format!("env:사용량 {used:?}"),
                    StepKind::Env,
                    next,
                );
            }
        }
        if s.used == Used::Near
            && (s.near_notices == 0 || (m == Mutation::NoticeTwice && s.near_notices == 1))
        {
            let mut next = *s;
            next.near_notices += 1;
            push(
                &mut out,
                s,
                "prog:80% 알림".to_string(),
                StepKind::Prog,
                next,
            );
        }
        if full && m != Mutation::IgnoreFullBudget {
            let mut next = *s;
            next.turn = Turn::Stopping;
            next.budget_stop = true;
            push(
                &mut out,
                s,
                "prog:상한으로 멈춤".to_string(),
                StepKind::Prog,
                next,
            );
        }

        if s.message == Message::Sending {
            let mut next = *s;
            next.message = Message::Injected;
            next.was_injected = true;
            next.accepted = m != Mutation::MarkDeliveredBeforeAck;
            if let Leader::Answering { .. } = s.leader {
                next.leader = Leader::Answering { fresh: false };
            }
            if m == Mutation::InjectGrantsStart {
                next.starts_allowed = true;
            }
            push(
                &mut out,
                s,
                "env:CLI가 말을 받음".to_string(),
                StepKind::Env,
                next,
            );
            let mut next = *s;
            next.message = Message::Queued;
            push(
                &mut out,
                s,
                "env:보내지 못함".to_string(),
                StepKind::Env,
                next,
            );
        }
        if s.message == Message::Queued && !s.revoked && !s.from_server && !s.second {
            let mut next = *s;
            next.revoked = true;
            push(
                &mut out,
                s,
                "env:보낸 사람의 권한이 풀림".to_string(),
                StepKind::Env,
                next,
            );
        }

        let mut stop = *s;
        stop.turn = Turn::Stopping;
        push(
            &mut out,
            s,
            "env:사람이 멈춤".to_string(),
            StepKind::Env,
            stop,
        );

        if s.message == Message::None && !s.second {
            for narrow in [false, true] {
                let mut next = *s;
                next.message = Message::Queued;
                next.narrow = narrow;
                push(
                    &mut out,
                    s,
                    format!("env:새 말 줄 섬 좁음={narrow}"),
                    StepKind::Env,
                    next,
                );
            }
            let mut next = *s;
            next.message = Message::Queued;
            next.from_server = true;
            push(
                &mut out,
                s,
                "env:서버나 PM의 말이 줄 섬".to_string(),
                StepKind::Env,
                next,
            );
        }
        if s.message == Message::Queued && !s.send_now {
            let permitted = (!s.narrow || m == Mutation::InjectNarrowSender)
                && (!s.revoked || m == Mutation::InjectWithoutRecheck);
            if !full && permitted && !s.from_server {
                let mut next = *s;
                next.message = Message::Sending;
                if m == Mutation::InjectStopsTeam {
                    for member in &mut next.members {
                        if busy(*member) {
                            *member = Member::Stopped;
                        }
                    }
                }
                push(
                    &mut out,
                    s,
                    "env:지금 전하기".to_string(),
                    StepKind::Env,
                    next,
                );
            }
            let mut next = *s;
            next.send_now = true;
            next.turn = Turn::Stopping;
            push(
                &mut out,
                s,
                "env:지금 보내기".to_string(),
                StepKind::Env,
                next,
            );
            if m == Mutation::SendNowOverlapsTeam {
                let mut next = next_turn(s, true);
                next.message = Message::Handled;
                push(
                    &mut out,
                    s,
                    "fault:멈춤을 기다리지 않고 보냄".to_string(),
                    StepKind::Prog,
                    next,
                );
            }
        }
    }

    if s.turn == Turn::Stopping {
        let mut moving = false;
        for i in 0..2 {
            if busy(s.members[i]) {
                moving = true;
                let mut next = *s;
                if s.members[i] == Member::Finished {
                    next.members[i] = Member::Reported;
                    if s.readable && s.items[now][i] == Item::Running {
                        next.items[now][i] = Item::Completed;
                    }
                } else {
                    next.members[i] = Member::Stopped;
                }
                push(
                    &mut out,
                    s,
                    format!("prog:팀원 {i} 멈춤"),
                    StepKind::Prog,
                    next,
                );
            }
        }
        if !moving {
            let mut next = *s;
            next.turn = Turn::Stopped;
            next.tool = Tool::Idle;
            next.input_open = false;
            match s.message {
                Message::Injected => next.message = Message::Handled,
                Message::Sending => next.message = Message::Unsure,
                _ => {}
            }
            close_items(&mut next, m, false);
            push(
                &mut out,
                s,
                "prog:턴 멈춤 확정".to_string(),
                StepKind::Prog,
                next,
            );
        }
    }

    if closed(s.turn) {
        if s.message == Message::Queued
            && !s.second
            && (!s.revoked || m == Mutation::StartWithoutRecheck)
            && (!(s.budget_stop && s.from_server) || m == Mutation::ServerMessageAfterBudget)
        {
            let mut next = next_turn(s, !s.narrow && !s.from_server);
            if s.budget_stop && m == Mutation::ChargeLateUsageToNewTurn {
                next.used = Used::Near;
            }
            next.message = Message::Handled;
            push(
                &mut out,
                s,
                "prog:줄 선 말 시작".to_string(),
                StepKind::Prog,
                next,
            );
        }
        if s.message == Message::Unsure && !s.second {
            let mut next = next_turn(s, true);
            next.message = Message::Handled;
            push(
                &mut out,
                s,
                "env:사람이 다시 보냄".to_string(),
                StepKind::Env,
                next,
            );
            if m == Mutation::ResendUnsureMessage {
                push(
                    &mut out,
                    s,
                    "fault:스스로 다시 보냄".to_string(),
                    StepKind::Prog,
                    next,
                );
            }
        }
        if (s.budget_stop || s.missing_told)
            && !s.second
            && (s.message != Message::Queued || s.from_server)
        {
            push(
                &mut out,
                s,
                "env:사람 이어 하기".to_string(),
                StepKind::Env,
                next_turn(s, true),
            );
            if m == Mutation::ContinueWithoutPerson {
                push(
                    &mut out,
                    s,
                    "fault:스스로 이어 가기".to_string(),
                    StepKind::Prog,
                    next_turn(s, false),
                );
            }
        }
        if s.turn == Turn::Completed
            && !s.card_done
            && (!s.missing_told || m == Mutation::AcceptMissingResult)
        {
            let mut next = *s;
            next.card_done = true;
            next.approved_by_person = true;
            push(
                &mut out,
                s,
                "env:사람이 결과 확인".to_string(),
                StepKind::Env,
                next,
            );
        }
    }

    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let waiting_on_member = s.turn == Turn::Open && working(s);
    if (!closed(s.turn) && !waiting_on_member)
        || (closed(s.turn)
            && s.message == Message::Queued
            && !s.second
            && !s.revoked
            && !(s.budget_stop && s.from_server))
    {
        vec!["L_TT"]
    } else {
        Vec::new()
    }
}

fn run_one(mutation: Mutation, by_user: bool) -> ExploreResult<State> {
    let no_class: Option<fn(&State) -> &'static str> = None;
    let no_terminal: Option<fn(&State) -> bool> = None;
    explore(
        init(by_user),
        &mutation,
        false,
        transitions,
        sinks,
        no_class,
        no_terminal,
    )
}

fn assert_clean<S>(name: &str, res: &ExploreResult<S>) {
    for (p, (msg, sid, lab)) in &res.viol {
        let mut steps = trace(&res.parent, *sid);
        steps.push(lab.clone());
        println!("반례 {p}: {msg}: {}", steps.join(" -> "));
    }
    for (p, (n, sid)) in &res.bad {
        println!("막힘 {p} {n}건: {}", trace(&res.parent, *sid).join(" -> "));
    }
    assert!(
        res.viol.is_empty() && res.bad.is_empty(),
        "{name} counterexample"
    );
    assert!(res.cycle.is_none(), "{name} progress cycle");
}

fn show_found<S>(res: &ExploreResult<S>, expected: &str, show_trace: bool) -> bool {
    if show_trace && let Some((_, sid, lab)) = res.viol.get(expected) {
        let mut steps = trace(&res.parent, *sid);
        steps.push(lab.clone());
        println!("    {}", steps.join(" -> "));
    }
    res.viol.contains_key(expected) || res.bad.contains_key(expected)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Wake {
    since_user: u8,
    changes: u8,
    told: u8,
    seen: u8,
    sending: bool,
    turn_open: bool,
    memory_lost: bool,
    estop: bool,
    archived: bool,
    repeated: bool,
    stopped_by_user: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WakeMutation {
    None,
    NoLimit,
    LimitResetsOnWake,
    ForgetOnRestart,
    WakeDuringStop,
    WakeArchived,
    WakeTwice,
    WakeOnUserStop,
    SeenBeforeSent,
}

const WAKE_MUTATIONS: [(WakeMutation, &str); 8] = [
    (WakeMutation::NoLimit, "WK1"),
    (WakeMutation::LimitResetsOnWake, "WK1"),
    (WakeMutation::WakeTwice, "WK2"),
    (WakeMutation::WakeDuringStop, "WK3"),
    (WakeMutation::WakeArchived, "WK3"),
    (WakeMutation::WakeOnUserStop, "WK4"),
    (WakeMutation::SeenBeforeSent, "WK5"),
    (WakeMutation::ForgetOnRestart, "L_WK"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct WakeState {
    wake: Wake,
    real_since_user: u8,
}

fn wake_init() -> WakeState {
    WakeState {
        wake: Wake {
            since_user: 0,
            changes: 0,
            told: 0,
            seen: 0,
            sending: false,
            turn_open: false,
            memory_lost: false,
            estop: false,
            archived: false,
            repeated: false,
            stopped_by_user: false,
        },
        real_since_user: 0,
    }
}

fn wake_steps(s: &WakeState, m: &WakeMutation) -> Vec<Step<WakeState>> {
    const CHANGES: u8 = WAKE_LIMIT + 2;
    let m = *m;
    let w = s.wake;
    let mut out = Vec::new();
    let mut add = |label: &str, kind: StepKind, next: WakeState, viol: Option<&'static str>| {
        out.push(Step {
            label: label.to_string(),
            kind,
            target: viol.map_or(Outcome::State(next), Outcome::Viol),
        });
    };

    if w.changes < CHANGES {
        let mut next = *s;
        next.wake.changes += 1;
        next.wake.stopped_by_user = false;
        add("env:작업이 끝나거나 막힘", StepKind::Env, next, None);
    }
    if !w.stopped_by_user && w.changes == w.seen {
        let mut next = *s;
        next.wake.stopped_by_user = true;
        add("env:사용자가 작업을 멈춤", StepKind::Env, next, None);
    }
    if w.sending {
        let mut next = *s;
        next.wake.sending = false;
        add("env:턴 시작 실패", StepKind::Env, next, None);
        if !w.estop && !w.archived {
            next.wake.turn_open = true;
            next.wake.told = w.changes;
            next.wake.seen = w.changes;
            add("prog:턴이 실제로 시작됨", StepKind::Prog, next, None);
        } else {
            add("prog:시작 직전 확인에서 멈춤", StepKind::Prog, next, None);
        }
    }
    if !w.turn_open && !w.sending && !w.archived && !w.estop && s.real_since_user > 0 {
        let mut next = *s;
        next.wake.since_user = 0;
        next.real_since_user = 0;
        next.wake.turn_open = true;
        next.wake.seen = w.changes;
        next.wake.told = w.changes;
        add("env:사용자 메시지", StepKind::Env, next, None);
    }
    if w.turn_open {
        let mut next = *s;
        next.wake.turn_open = false;
        add("prog:PM 턴 끝", StepKind::Prog, next, None);
    }
    if !w.memory_lost {
        let mut next = *s;
        next.wake.memory_lost = true;
        next.wake.turn_open = false;
        next.wake.sending = false;
        add("env:서버 다시 시작", StepKind::Env, next, None);
    }
    let mut next = *s;
    next.wake.estop = !w.estop;
    add("env:비상 정지 바꿈", StepKind::Env, next, None);
    if !w.archived {
        let mut next = *s;
        next.wake.archived = true;
        add("env:PM 대화 보관", StepKind::Env, next, None);
    }

    let pending = w.changes > w.seen && !(m == WakeMutation::ForgetOnRestart && w.memory_lost);
    let under = w.since_user < WAKE_LIMIT || m == WakeMutation::NoLimit;
    let allowed = (!w.estop || m == WakeMutation::WakeDuringStop)
        && (!w.archived || m == WakeMutation::WakeArchived);
    let again = m == WakeMutation::WakeTwice && w.changes > 0 && w.seen == w.changes && !w.repeated;
    let user_stop = m == WakeMutation::WakeOnUserStop && w.stopped_by_user;
    if !w.turn_open && !w.sending && (pending || again || user_stop) && under && allowed {
        let mut next = *s;
        next.wake.sending = true;
        next.wake.repeated |= again;
        next.wake.since_user = if m == WakeMutation::LimitResetsOnWake {
            0
        } else {
            (w.since_user + 1).min(WAKE_LIMIT)
        };
        next.real_since_user = (s.real_since_user + 1).min(WAKE_LIMIT + 1);
        if m == WakeMutation::SeenBeforeSent {
            next.wake.seen = w.changes;
        }
        let viol = if next.real_since_user > WAKE_LIMIT {
            Some("WK1 사용자 말 없이 여섯 번보다 많이 깨움")
        } else if w.estop || w.archived {
            Some("WK3 정지나 보관 중에 깨움")
        } else if user_stop && !pending {
            Some("WK4 사용자가 멈춘 작업으로 깨움")
        } else if !pending {
            Some("WK2 같은 변화로 두 번 깨움")
        } else if next.wake.seen > next.wake.told {
            Some("WK5 보내기 전에 전달됨으로 적음")
        } else {
            None
        };
        add("prog:모아서 한 번 깨움", StepKind::Prog, next, viol);
    }
    out
}

fn wake_sinks(s: &WakeState) -> Vec<&'static str> {
    let w = s.wake;
    if w.changes > w.seen && !w.estop && !w.archived && s.real_since_user < WAKE_LIMIT {
        vec!["L_WK"]
    } else {
        Vec::new()
    }
}

fn run_wake(mutation: WakeMutation) -> ExploreResult<WakeState> {
    let no_class: Option<fn(&WakeState) -> &'static str> = None;
    let no_terminal: Option<fn(&WakeState) -> bool> = None;
    explore(
        wake_init(),
        &mutation,
        false,
        wake_steps,
        wake_sinks,
        no_class,
        no_terminal,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum AskTurn {
    Lined,
    Working,
    Collected,
    Missing,
    Cut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Ask {
    turns: [AskTurn; 2],
    teams: [bool; 2],
    request: Option<usize>,
    done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AskMutation {
    None,
    KeepMissing,
    KeepCut,
    WithdrawAnyTurn,
    AcceptWhileTeamWorks,
    BlockOnAnyTeam,
}

const ASK_MUTATIONS: [(AskMutation, &str); 5] = [
    (AskMutation::KeepMissing, "RQ1"),
    (AskMutation::KeepCut, "RQ1"),
    (AskMutation::WithdrawAnyTurn, "RQ2"),
    (AskMutation::AcceptWhileTeamWorks, "RQ3"),
    (AskMutation::BlockOnAnyTeam, "L_RQ"),
];

fn lost_team(s: &Ask, turn: usize) -> bool {
    s.teams[turn] && matches!(s.turns[turn], AskTurn::Missing | AskTurn::Cut)
}

fn team_works(s: &Ask, turn: usize) -> bool {
    s.teams[turn] && s.turns[turn] == AskTurn::Working
}

fn ask_steps(s: &Ask, m: &AskMutation) -> Vec<Step<Ask>> {
    let m = *m;
    let mut out = Vec::new();
    let mut add = |label: String, kind: StepKind, next: Ask, viol: Option<&'static str>| {
        out.push(Step {
            label,
            kind,
            target: viol.map_or(Outcome::State(next), Outcome::Viol),
        });
    };
    for turn in 0..2 {
        let earlier_closed = turn == 0 || !matches!(s.turns[0], AskTurn::Lined | AskTurn::Working);
        if s.turns[turn] == AskTurn::Lined && earlier_closed {
            let mut next = *s;
            next.turns[turn] = AskTurn::Working;
            add(format!("env:턴 {turn} 시작"), StepKind::Env, next, None);
        }
        if s.turns[turn] != AskTurn::Working {
            continue;
        }
        if !s.teams[turn] {
            let mut next = *s;
            next.teams[turn] = true;
            add(format!("env:턴 {turn} 팀 시작"), StepKind::Env, next, None);
        }
        if !s.done {
            let mut next = *s;
            next.request = Some(turn);
            add(format!("env:턴 {turn} 결과 냄"), StepKind::Env, next, None);
        }
        for end in [AskTurn::Collected, AskTurn::Missing, AskTurn::Cut] {
            if end == AskTurn::Missing && !s.teams[turn] {
                continue;
            }
            let mut next = *s;
            next.turns[turn] = end;
            let kept = match end {
                AskTurn::Missing => m == AskMutation::KeepMissing,
                AskTurn::Cut => m == AskMutation::KeepCut,
                _ => false,
            };
            let reaches = s.request == Some(turn) || m == AskMutation::WithdrawAnyTurn;
            if lost_team(&next, turn) && !kept && reaches {
                next.request = None;
            }
            let viol = (next.request != s.request && s.request != Some(turn))
                .then_some("RQ2 다른 턴에서 연 요청을 거둠");
            add(format!("env:턴 {turn} {end:?}"), StepKind::Env, next, viol);
        }
    }
    if let Some(turn) = s.request {
        let blocked = match m {
            AskMutation::AcceptWhileTeamWorks => false,
            AskMutation::BlockOnAnyTeam => team_works(s, 0) || team_works(s, 1),
            _ => team_works(s, turn),
        };
        if !blocked {
            let mut next = *s;
            next.request = None;
            next.done = true;
            let viol = if lost_team(s, turn) {
                Some("RQ1 팀 결과가 빠지거나 팀이 끊긴 턴의 요청을 완료로 셈")
            } else if team_works(s, turn) {
                Some("RQ3 팀이 도는 턴의 요청을 승인함")
            } else {
                None
            };
            add(
                "prog:사람이 결과 승인".to_string(),
                StepKind::Prog,
                next,
                viol,
            );
        }
    }
    out
}

fn ask_sinks(s: &Ask) -> Vec<&'static str> {
    match s.request {
        Some(turn) if s.turns[turn] == AskTurn::Collected => vec!["L_RQ"],
        _ => Vec::new(),
    }
}

fn run_ask(mutation: AskMutation) -> ExploreResult<Ask> {
    let no_class: Option<fn(&Ask) -> &'static str> = None;
    let no_terminal: Option<fn(&Ask) -> bool> = None;
    explore(
        Ask {
            turns: [AskTurn::Working, AskTurn::Lined],
            teams: [false; 2],
            request: None,
            done: false,
        },
        &mutation,
        false,
        ask_steps,
        ask_sinks,
        no_class,
        no_terminal,
    )
}

fn check_requests(show_trace: bool) {
    let ask = run_ask(AskMutation::None);
    assert_clean("work request", &ask);
    println!(
        "결과 요청 모델  상태 {}  전이 {}  반례 0  순환 0",
        ask.states, ask.transitions
    );
    let goals: [(&str, fn(&Ask) -> bool); 3] = [
        ("earlier_result_accepted_while_next_team_works", |s| {
            s.done && team_works(s, 1)
        }),
        ("earlier_result_outlives_a_lost_later_team", |s| {
            s.request == Some(0) && lost_team(s, 1)
        }),
        ("lost_result_handed_in_again_and_accepted", |s| {
            s.done && lost_team(s, 0) && s.turns[1] == AskTurn::Collected
        }),
    ];
    for (name, pred) in goals {
        assert!(ask.state_table.iter().any(pred), "unreachable: {name}");
        println!("  도달 {name}");
    }
    println!("결과 요청 도달 가능성: {} / {}", goals.len(), goals.len());
    let mut missed = 0;
    for (mutation, expected) in ASK_MUTATIONS {
        println!("  {mutation:?} -> {expected}");
        if !show_found(&run_ask(mutation), expected, show_trace) {
            println!("  놓침 {mutation:?} -> {expected}");
            missed += 1;
        }
    }
    assert_eq!(missed, 0, "missed work request mutation");
    println!(
        "결과 요청 변이 검출: {} / {}",
        ASK_MUTATIONS.len(),
        ASK_MUTATIONS.len()
    );
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum RestartFault {
    None,
    RenewBeforePin,
    ClaimBeforeSlot,
    DropPromptOnWait,
}

fn team_restart(fault: RestartFault, pinned: bool, owner: bool, active: usize) -> bool {
    let mut old = pinned.then_some(0);
    let mut period = 0;
    let mut starts = 0;
    let mut prompt_pending = true;
    for occupied in [active, 3] {
        if fault == RestartFault::ClaimBeforeSlot {
            starts += 1;
        }
        if occupied == 4 {
            if fault == RestartFault::DropPromptOnWait {
                prompt_pending = false;
            }
            if (starts, period, old) != (0, 0, pinned.then_some(0)) {
                return false;
            }
            continue;
        }
        if fault != RestartFault::ClaimBeforeSlot {
            starts += 1;
        }
        if fault != RestartFault::RenewBeforePin {
            old.get_or_insert(period);
        }
        if owner {
            period += 1;
        }
        old.get_or_insert(period);
        let mut usage = [900_000, 0];
        usage[old.unwrap()] += 100_000;
        return starts == 1 && prompt_pending && usage[period] == if owner { 0 } else { 1_000_000 };
    }
    false
}

fn check_team_restart() {
    use RestartFault::*;
    let mut schedules = Vec::new();
    for pinned in [false, true] {
        for owner in [false, true] {
            for active in 0..=4 {
                schedules.push((pinned, owner, active));
            }
        }
    }
    let failures = |fault| {
        schedules
            .iter()
            .filter(|&&(pinned, owner, active)| !team_restart(fault, pinned, owner, active))
            .count()
    };
    assert_eq!(failures(None), 0, "team restart counterexample");
    let faults = [RenewBeforePin, ClaimBeforeSlot, DropPromptOnWait];
    for fault in faults {
        let count = failures(fault);
        println!("team restart {fault:?}: {count} counterexamples");
        assert!(count > 0, "missed team restart fault: {fault:?}");
    }
    println!(
        "team restart: {} schedules, 0 counterexamples, {}/{} mutations",
        schedules.len(),
        faults.len(),
        faults.len()
    );
}

pub(super) fn check(show_trace: bool) {
    check_team_restart();
    println!("== #4835: 팀이 끝날 때까지 여는 턴 모델 ==");
    let bases = [true, false].map(|by_user| run_one(Mutation::None, by_user));
    for base in &bases {
        assert_clean("team turn", base);
    }
    println!(
        "팀 턴 모델  상태 {}  전이 {}  반례 0  순환 0",
        bases.iter().map(|b| b.states).sum::<usize>(),
        bases.iter().map(|b| b.transitions).sum::<usize>()
    );

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 16] = [
        ("team_answer_collected", |s| {
            s.turn == Turn::Completed && s.items[0] == [Item::Completed; 2]
        }),
        ("one_follow_up_covers_both_members", |s| {
            s.turn == Turn::Completed
                && s.leader == Leader::Answered { fresh: false }
                && s.members == [Member::Reported; 2]
                && s.covered
                && !s.missing_told
        }),
        ("missing_team_result_told", |s| {
            s.turn == Turn::Completed && s.missing_told
        }),
        ("unreadable_member_marked", |s| {
            s.turn == Turn::Completed && s.items[0].contains(&Item::Unconfirmed)
        }),
        ("message_injected_and_answered_with_team_alive", |s| {
            s.was_injected && s.message == Message::Handled && working(s)
        }),
        ("injected_message_then_team_collected", |s| {
            s.was_injected && s.turn == Turn::Completed && s.items[0] == [Item::Completed; 2]
        }),
        ("narrow_message_sent_as_next_turn", |s| {
            s.second && s.narrow && !s.was_injected
        }),
        ("budget_stop_keeps_finished_result", |s| {
            s.budget_stop
                && s.turn == Turn::Stopped
                && s.items[0] == [Item::Completed, Item::Cancelled]
        }),
        ("person_continues_after_budget_stop", |s| {
            s.second && s.message == Message::None && s.items[0].contains(&Item::Cancelled)
        }),
        ("same_member_gets_new_item_next_turn", |s| {
            s.second && s.items[0][0] == Item::Cancelled && s.items[1][0] == Item::Completed
        }),
        ("send_now_stops_team_first", |s| {
            s.send_now && s.turn == Turn::Stopped && s.members.contains(&Member::Stopped)
        }),
        ("revoked_sender_message_held", |s| {
            closed(s.turn) && s.message == Message::Queued && s.revoked
        }),
        ("unsure_message_waits_for_person", |s| {
            closed(s.turn) && s.message == Message::Unsure
        }),
        ("server_message_held_after_budget_stop", |s| {
            s.budget_stop && s.turn == Turn::Stopped && s.from_server && !s.second
        }),
        ("person_accepts_result", |s| s.card_done),
        ("missing_result_continued_then_accepted", |s| {
            s.second && !s.budget_stop && s.message == Message::None && s.card_done
        }),
    ];
    for (name, pred) in goals {
        assert!(
            bases.iter().any(|b| b.state_table.iter().any(pred)),
            "unreachable: {name}"
        );
        println!("  도달 {name}");
    }
    println!("팀 턴 도달 가능성: {} / {}", goals.len(), goals.len());

    let mut missed = 0;
    for (mutation, expected) in MUTATIONS {
        println!("  {mutation:?} -> {expected}");
        let caught = [true, false]
            .iter()
            .any(|by_user| show_found(&run_one(mutation, *by_user), expected, show_trace));
        if !caught {
            println!("  놓침 {mutation:?} -> {expected}");
            missed += 1;
        }
    }
    assert_eq!(missed, 0, "missed team turn mutation");
    println!("팀 턴 변이 검출: {} / {}", MUTATIONS.len(), MUTATIONS.len());

    check_requests(show_trace);

    let wake = run_wake(WakeMutation::None);
    assert_clean("wake", &wake);
    println!(
        "PM 깨우기 모델  상태 {}  전이 {}  반례 0  순환 0",
        wake.states, wake.transitions
    );
    let wake_goals: [(&str, fn(&WakeState) -> bool); 3] = [
        ("limit_reached_and_waits_for_user", |s| {
            s.real_since_user == WAKE_LIMIT && !s.wake.turn_open && s.wake.changes > s.wake.seen
        }),
        ("woken_after_restart", |s| {
            s.wake.memory_lost && s.wake.turn_open && s.real_since_user > 0
        }),
        ("many_changes_told_once", |s| {
            s.wake.told == 3 && s.real_since_user == 1
        }),
    ];
    for (name, pred) in wake_goals {
        assert!(wake.state_table.iter().any(pred), "unreachable: {name}");
        println!("  도달 {name}");
    }
    println!(
        "PM 깨우기 도달 가능성: {} / {}",
        wake_goals.len(),
        wake_goals.len()
    );
    let mut missed = 0;
    for (mutation, expected) in WAKE_MUTATIONS {
        println!("  {mutation:?} -> {expected}");
        if !show_found(&run_wake(mutation), expected, show_trace) {
            println!("  놓침 {mutation:?} -> {expected}");
            missed += 1;
        }
    }
    assert_eq!(missed, 0, "missed wake mutation");
    println!(
        "PM 깨우기 변이 검출: {} / {}",
        WAKE_MUTATIONS.len(),
        WAKE_MUTATIONS.len()
    );
}
