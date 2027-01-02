use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Process {
    Ours,
    Unproven,
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Conversation {
    Running,
    Stopping,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Server {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Request {
    None,
    Saved,
    Checking,
    Answered { clean: bool, pid_shown: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    server: Server,
    request: Request,
    recorded: [bool; 2],
    conversation: [Conversation; 2],
    process: [Process; 2],
    resumed: bool,
    archived: bool,
    boots: u8,
    signaled_by_check: bool,
    signaled_unproven: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    RecordOneByOne,
    ArchiveWhileLeft,
    AnswerWithoutCheck,
    ForgetStoppingOnRestart,
    CheckOnlySignals,
    SignalUnproven,
    HidePid,
    NoCheckAgain,
}

const MUTATIONS: [(Mutation, &str); 8] = [
    (Mutation::RecordOneByOne, "SC1"),
    (Mutation::ArchiveWhileLeft, "SC2"),
    (Mutation::AnswerWithoutCheck, "SC2"),
    (Mutation::ForgetStoppingOnRestart, "SC3"),
    (Mutation::CheckOnlySignals, "SC4"),
    (Mutation::SignalUnproven, "SC5"),
    (Mutation::HidePid, "SC6"),
    (Mutation::NoCheckAgain, "L_SC"),
];

fn init() -> State {
    State {
        server: Server::Up,
        request: Request::None,
        recorded: [false; 2],
        conversation: [Conversation::Running; 2],
        process: [Process::Ours; 2],
        resumed: false,
        archived: false,
        boots: 0,
        signaled_by_check: false,
        signaled_unproven: false,
    }
}

fn left(s: &State) -> bool {
    s.process.iter().any(|process| *process != Process::Gone)
}

fn violation(next: &State) -> Option<&'static str> {
    if next.resumed && next.recorded.contains(&true) {
        return Some("SC1 여러 대화를 멈추다 꺼졌는데 일부만 멈춤");
    }
    if next.archived && left(next) {
        return Some("SC2 남은 프로세스가 있는데 보관함");
    }
    if let Request::Answered { clean: true, .. } = next.request
        && left(next)
    {
        return Some("SC2 남은 프로세스가 있는데 멈췄다고 답함");
    }
    if next.server == Server::Up
        && next.boots > 0
        && (0..2).any(|i| {
            next.conversation[i] == Conversation::Stopped && next.process[i] != Process::Gone
        })
    {
        return Some("SC3 다시 켠 뒤 남은 프로세스가 있는데 stopping이 아님");
    }
    if next.signaled_by_check {
        return Some("SC4 다시 확인하기가 신호를 보냄");
    }
    if next.signaled_unproven {
        return Some("SC5 증명하지 못한 프로세스에 신호를 보냄");
    }
    if let Request::Answered {
        clean: false,
        pid_shown: false,
    } = next.request
    {
        return Some("SC6 남은 프로세스의 PID를 보이지 않음");
    }
    None
}

fn push(out: &mut Vec<Step<State>>, label: &str, kind: StepKind, next: State) {
    let target = match violation(&next) {
        Some(v) => Outcome::Viol(v),
        None => Outcome::State(next),
    };
    out.push(Step {
        label: label.to_string(),
        kind,
        target,
    });
}

fn settle(mut s: State, signals: bool, m: Mutation) -> State {
    for i in 0..2 {
        if s.conversation[i] == Conversation::Running {
            continue;
        }
        s.process[i] = match s.process[i] {
            Process::Ours if signals => Process::Gone,
            Process::Unproven if signals && m == Mutation::SignalUnproven => {
                s.signaled_unproven = true;
                Process::Gone
            }
            process => process,
        };
        s.conversation[i] = if s.process[i] == Process::Gone {
            Conversation::Stopped
        } else {
            Conversation::Stopping
        };
    }
    s
}

fn answer(s: &State, m: Mutation) -> State {
    let clean = !left(s) || m == Mutation::AnswerWithoutCheck;
    State {
        request: Request::Answered {
            clean,
            pid_shown: m != Mutation::HidePid,
        },
        ..*s
    }
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let mut out = Vec::new();
    if s.server == Server::Down {
        let mut next = State {
            server: Server::Up,
            boots: s.boots + 1,
            request: Request::None,
            ..*s
        };
        for i in 0..2 {
            if next.conversation[i] == Conversation::Running {
                next.resumed |= !next.recorded[i];
                next.conversation[i] = Conversation::Stopping;
            }
        }
        next = settle(next, true, m);
        if m == Mutation::ForgetStoppingOnRestart {
            next.conversation = [Conversation::Stopped; 2];
        }
        push(
            &mut out,
            "prog:다시 켜고 남은 것을 확인함",
            StepKind::Prog,
            next,
        );
        return out;
    }
    if s.boots < 2 && !s.archived {
        push(
            &mut out,
            "env:서버가 꺼짐",
            StepKind::Env,
            State {
                server: Server::Down,
                request: Request::None,
                ..*s
            },
        );
    }
    for i in 0..2 {
        if s.process[i] == Process::Ours && s.conversation[i] == Conversation::Running {
            let mut next = *s;
            next.process[i] = Process::Unproven;
            push(
                &mut out,
                "env:부모가 먼저 끝나 소속을 증명할 수 없음",
                StepKind::Env,
                next,
            );
        }
        if s.process[i] != Process::Gone {
            let mut next = *s;
            next.process[i] = Process::Gone;
            push(
                &mut out,
                "env:사람이 끝냈거나 스스로 끝남",
                StepKind::Env,
                next,
            );
        }
    }
    if s.resumed {
        return out;
    }
    match s.request {
        Request::None if s.recorded == [false; 2] => {
            let mut next = *s;
            next.recorded = [true; 2];
            next.request = Request::Saved;
            if m == Mutation::RecordOneByOne {
                next.recorded[1] = false;
            }
            push(
                &mut out,
                "env:작업까지 멈추고 보관하라고 함",
                StepKind::Env,
                next,
            );
        }
        Request::None | Request::Answered { clean: false, .. } => {
            if s.recorded == [true; 2] && !s.archived {
                push(
                    &mut out,
                    "env:다시 멈추기",
                    StepKind::Env,
                    State {
                        request: Request::Saved,
                        ..*s
                    },
                );
                if m != Mutation::NoCheckAgain {
                    push(
                        &mut out,
                        "prog:다시 확인하기",
                        StepKind::Prog,
                        State {
                            request: Request::Checking,
                            ..*s
                        },
                    );
                }
            }
        }
        Request::Saved => {
            let mut next = *s;
            if next.recorded != [true; 2] {
                next.recorded = [true; 2];
            }
            for conversation in &mut next.conversation {
                if *conversation == Conversation::Running {
                    *conversation = Conversation::Stopping;
                }
            }
            push(
                &mut out,
                "prog:우리 것만 끝내고 남은 것을 셈",
                StepKind::Prog,
                answer(&settle(next, true, m), m),
            );
        }
        Request::Checking => {
            let signals = m == Mutation::CheckOnlySignals;
            let mut next = settle(*s, signals, m);
            next.signaled_by_check = signals;
            let answered = answer(&next, m);
            let kind = if answered.request == s.request {
                StepKind::Env
            } else {
                StepKind::Prog
            };
            if !left(&next) || signals {
                push(&mut out, "prog:신호 없이 남은 것을 셈", kind, answered);
            } else {
                push(
                    &mut out,
                    "env:아직 남아 있음",
                    StepKind::Env,
                    answer(&next, m),
                );
            }
        }
        Request::Answered { clean: true, .. } => {}
    }
    let may_archive = match s.request {
        Request::Answered { clean, .. } => clean || m == Mutation::ArchiveWhileLeft,
        _ => false,
    };
    if may_archive && !s.archived {
        push(
            &mut out,
            "prog:보관",
            StepKind::Prog,
            State {
                archived: true,
                ..*s
            },
        );
    }
    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let asked = s.recorded == [true; 2] && s.server == Server::Up && !s.resumed;
    if asked && !left(s) && !s.archived {
        vec!["L_SC"]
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
    println!("== #4989: 멈춤 기록, 다시 켜기, 다시 확인하기 모델 ==");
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
        "멈춤 확인 모델  상태 {}  전이 {}  반례 {}  순환 {}",
        base.states,
        base.transitions,
        base.viol.len() + base.bad.len(),
        usize::from(base.cycle.is_some())
    );
    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 5] = [
        ("archived_after_every_process_ended", |s| s.archived),
        ("unproven_reported_with_pid", |s| {
            matches!(
                s.request,
                Request::Answered {
                    clean: false,
                    pid_shown: true
                }
            )
        }),
        ("stopping_kept_after_restart", |s| {
            s.boots > 0 && s.conversation.contains(&Conversation::Stopping)
        }),
        ("checked_again_then_archived_after_restart", |s| {
            s.boots > 0 && s.archived
        }),
        ("both_stops_survive_a_crash", |s| {
            s.boots > 0 && s.recorded == [true; 2] && !s.resumed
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
    println!("멈춤 확인 도달 가능성: {reached} / {}", goals.len());
    ok &= reached == goals.len();
    let mut caught = 0;
    for (mutation, expected) in MUTATIONS {
        let res = run_one(mutation);
        let found: Vec<&str> = res
            .viol
            .keys()
            .chain(res.bad.keys())
            .map(String::as_str)
            .collect();
        let hit = found.contains(&expected);
        caught += usize::from(hit);
        println!("  {mutation:?} -> {}", found.join(","));
        if show_trace && let Some((_, sid, lab)) = res.viol.get(expected) {
            println!("    {} -> {lab}", trace(&res.parent, *sid).join(" -> "));
        }
    }
    println!("멈춤 확인 변이 검출: {caught} / {}", MUTATIONS.len());
    ok && caught == MUTATIONS.len()
}
