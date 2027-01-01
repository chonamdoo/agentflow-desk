use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

const RESUME_LIMIT: u8 = 3;
const CRASHES: u8 = RESUME_LIMIT + 2;
const BUDGET: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Turn {
    Running,
    Stopping,
    Stopped,
    Cut,
    Claimed,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Block {
    None,
    UserStop,
    Estop,
    ProjectPaused,
    Archived,
    Waiting,
    NewMessage,
    ProviderChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    turn: Turn,
    up: bool,
    enabled: bool,
    block: Block,
    stop_asked: bool,
    old_process: bool,
    crashes: u8,
    resumes: u8,
    resumed_turns: u8,
    window_passed: bool,
    claimed_for_cut: bool,
    member_done: bool,
    member_cut: bool,
    reported: bool,
    approval: bool,
    used: u8,
    real_used: u8,
    change: bool,
    change_told: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    ForgetStopIntent,
    IgnoreBlocks,
    SkipRecheckBeforeStart,
    IgnoreOldProcess,
    NoLimit,
    ClaimTwice,
    OmitTeamReport,
    ResetBudget,
    KeepApproval,
    WakeDuringResume,
    IgnoreSetting,
    NeverResume,
}

const MUTATIONS: [(Mutation, &str); 12] = [
    (Mutation::ForgetStopIntent, "RR1"),
    (Mutation::IgnoreBlocks, "RR1"),
    (Mutation::SkipRecheckBeforeStart, "RR1"),
    (Mutation::IgnoreOldProcess, "RR2"),
    (Mutation::NoLimit, "RR3"),
    (Mutation::ClaimTwice, "RR4"),
    (Mutation::OmitTeamReport, "RR5"),
    (Mutation::ResetBudget, "RR6"),
    (Mutation::KeepApproval, "RR7"),
    (Mutation::WakeDuringResume, "RR8"),
    (Mutation::IgnoreSetting, "RR9"),
    (Mutation::NeverResume, "L_RR"),
];

fn init() -> State {
    State {
        turn: Turn::Running,
        up: true,
        enabled: true,
        block: Block::None,
        stop_asked: false,
        old_process: false,
        crashes: 0,
        resumes: 0,
        resumed_turns: 0,
        window_passed: false,
        claimed_for_cut: false,
        member_done: false,
        member_cut: false,
        reported: false,
        approval: false,
        used: 0,
        real_used: 0,
        change: false,
        change_told: false,
    }
}

fn eligible(s: &State, m: Mutation) -> bool {
    s.up && s.turn == Turn::Cut
        && (s.enabled || m == Mutation::IgnoreSetting)
        && (s.block == Block::None || m == Mutation::IgnoreBlocks)
        && (!s.old_process || m == Mutation::IgnoreOldProcess)
        && (s.resumes < RESUME_LIMIT || m == Mutation::NoLimit)
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let mut out = Vec::new();
    let mut add = |label: &str, kind: StepKind, next: State, viol: Option<&'static str>| {
        out.push(Step {
            label: label.to_string(),
            kind,
            target: viol.map_or(Outcome::State(next), Outcome::Viol),
        });
    };

    if !s.up {
        let mut next = *s;
        next.up = true;
        if s.turn == Turn::Stopping {
            next.turn = Turn::Stopped;
            if m == Mutation::ForgetStopIntent {
                next.turn = Turn::Cut;
                next.block = Block::None;
            }
        }
        add("prog:서버 켜고 끊긴 턴을 적음", StepKind::Prog, next, None);
        return out;
    }

    if s.crashes < CRASHES && matches!(s.turn, Turn::Running | Turn::Stopping | Turn::Claimed) {
        for survivor in [false, true] {
            let mut next = *s;
            next.up = false;
            next.crashes += 1;
            if s.turn != Turn::Claimed {
                next.old_process = survivor;
                next.member_cut = true;
                next.reported = false;
                next.claimed_for_cut = false;
                if m != Mutation::KeepApproval {
                    next.approval = false;
                }
            }
            if s.turn == Turn::Running {
                next.turn = Turn::Cut;
            }
            if m == Mutation::ResetBudget {
                next.used = 0;
            }
            add(
                &format!("env:서버 꺼짐 남은 프로세스={survivor}"),
                StepKind::Env,
                next,
                None,
            );
        }
    }

    if s.block == Block::None && s.turn != Turn::Ended && s.turn != Turn::Stopping {
        for block in [
            Block::UserStop,
            Block::Estop,
            Block::ProjectPaused,
            Block::Archived,
            Block::NewMessage,
            Block::ProviderChanged,
            Block::Waiting,
        ] {
            let live = s.turn == Turn::Running;
            if matches!(block, Block::NewMessage | Block::ProviderChanged) && live {
                continue;
            }
            if block == Block::Waiting && !live {
                continue;
            }
            let mut next = *s;
            next.block = block;
            if live && block != Block::Waiting {
                next.turn = Turn::Stopping;
                next.stop_asked = true;
            }
            if s.turn == Turn::Claimed && m != Mutation::SkipRecheckBeforeStart {
                next.turn = Turn::Cut;
                next.claimed_for_cut = false;
            }
            add(&format!("env:{block:?}"), StepKind::Env, next, None);
        }
    }
    if s.block == Block::Waiting && s.turn == Turn::Running {
        let mut next = *s;
        next.block = Block::None;
        next.approval = true;
        add("env:사용자가 승인함", StepKind::Env, next, None);
    }

    if s.turn == Turn::Running && s.block == Block::None {
        if !s.member_done {
            let mut next = *s;
            next.member_done = true;
            add("env:팀원 하나가 끝남", StepKind::Env, next, None);
        }
        if s.real_used < BUDGET {
            let mut next = *s;
            next.used += 1;
            next.real_used += 1;
            add("env:토큰 씀", StepKind::Env, next, None);
        }
        if s.approval {
            let mut next = *s;
            next.approval = false;
            let old = s.resumed_turns > 0 && m == Mutation::KeepApproval;
            add(
                "env:받은 승인을 씀",
                StepKind::Env,
                next,
                old.then_some("RR7 끊기기 전에 받은 승인을 다시 씀"),
            );
        }
        let mut next = *s;
        next.turn = Turn::Ended;
        add("prog:턴이 정상으로 끝남", StepKind::Prog, next, None);
    }
    if s.turn == Turn::Stopping {
        let mut next = *s;
        next.turn = Turn::Stopped;
        add("prog:멈춤 확정", StepKind::Prog, next, None);
    }

    if s.old_process {
        let mut next = *s;
        next.old_process = false;
        add(
            "env:이전 프로세스가 끝난 것을 확인",
            StepKind::Env,
            next,
            None,
        );
    }
    if !s.enabled {
        let mut next = *s;
        next.enabled = true;
        add("env:설정 켬", StepKind::Env, next, None);
    } else {
        let mut next = *s;
        next.enabled = false;
        if s.turn == Turn::Claimed {
            next.turn = Turn::Cut;
            next.claimed_for_cut = false;
        }
        add("env:설정 끔", StepKind::Env, next, None);
    }
    if s.resumes > 0 && !s.window_passed {
        let mut next = *s;
        next.resumes = 0;
        next.window_passed = true;
        add("env:5분 지남", StepKind::Env, next, None);
    }
    if !s.change {
        let mut next = *s;
        next.change = true;
        add("env:다른 작업이 끝남", StepKind::Env, next, None);
    }

    if eligible(s, m) && m != Mutation::NeverResume {
        let mut next = *s;
        next.turn = Turn::Claimed;
        next.claimed_for_cut = true;
        next.resumes = (s.resumes + 1).min(RESUME_LIMIT + 1);
        let viol = if s.old_process {
            Some("RR2 이전 프로세스가 남았는데 이어 함")
        } else if next.resumes > RESUME_LIMIT {
            Some("RR3 5분 안에 네 번째로 이어 함")
        } else if !s.enabled {
            Some("RR9 설정을 껐는데 이어 함")
        } else {
            None
        };
        add("prog:이어 할 턴을 한 번만 확보", StepKind::Prog, next, viol);
    }

    if s.turn == Turn::Claimed {
        let mut next = *s;
        next.turn = Turn::Running;
        next.resumed_turns = (s.resumed_turns + 1).min(CRASHES);
        next.reported = m != Mutation::OmitTeamReport;
        next.member_cut = false;
        next.change_told |= s.change;
        let viol = if s.block != Block::None || s.stop_asked {
            Some("RR1 멈췄거나 기다리던 일을 이어 함")
        } else if !next.reported && (s.member_done || s.member_cut) {
            Some("RR5 끝난 팀원과 끊긴 팀원을 알리지 않음")
        } else if next.used < next.real_used {
            Some("RR6 쓴 토큰을 처음부터 다시 셈")
        } else {
            None
        };
        add("prog:이어서 시작", StepKind::Prog, next, viol);
        if m == Mutation::ClaimTwice && s.claimed_for_cut {
            add(
                "fault:같은 턴을 한 번 더 이어 함",
                StepKind::Prog,
                next,
                Some("RR4 끊긴 턴 하나를 두 번 이어 함"),
            );
        }
    }

    let quiet = matches!(s.turn, Turn::Ended | Turn::Stopped);
    let wake_open = !matches!(
        s.block,
        Block::Estop | Block::ProjectPaused | Block::Archived
    );
    let early = m == Mutation::WakeDuringResume && matches!(s.turn, Turn::Cut | Turn::Claimed);
    if s.change && !s.change_told && ((quiet && wake_open) || early) {
        let mut next = *s;
        next.change_told = true;
        add(
            "prog:바뀐 작업으로 PM을 깨움",
            StepKind::Prog,
            next,
            (!quiet).then_some("RR8 끊긴 PM을 이어 하기와 따로 깨움"),
        );
    }

    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    if !s.up || eligible(s, Mutation::None) || matches!(s.turn, Turn::Claimed | Turn::Stopping) {
        vec!["L_RR"]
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

fn path(res: &ExploreResult<State>, key: &str) -> Option<String> {
    if let Some((_, sid, lab)) = res.viol.get(key) {
        let mut steps = trace(&res.parent, *sid);
        steps.push(lab.clone());
        return Some(steps.join(" -> "));
    }
    res.bad
        .get(key)
        .map(|(_, sid)| trace(&res.parent, *sid).join(" -> "))
}

pub(super) fn check(show_trace: bool) {
    println!("== #4952: 서버가 꺼져 끊긴 팀과 PM을 이어 하는 모델 ==");
    let base = run_one(Mutation::None);
    for key in base.viol.keys().chain(base.bad.keys()) {
        println!("반례 {key}: {}", path(&base, key).unwrap_or_default());
    }
    assert!(
        base.viol.is_empty() && base.bad.is_empty(),
        "restart resume counterexample"
    );
    assert!(base.cycle.is_none(), "restart resume progress cycle");
    println!(
        "이어 하기 모델  상태 {}  전이 {}  반례 0  순환 0",
        base.states, base.transitions
    );

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 8] = [
        ("resumed_without_a_person_and_ended", |s| {
            s.turn == Turn::Ended && s.resumed_turns == 1
        }),
        ("resumed_with_team_report", |s| {
            s.turn == Turn::Running && s.reported && s.member_done
        }),
        ("crash_during_claim_still_one_turn", |s| {
            s.crashes == 2 && s.resumed_turns == 1 && s.turn == Turn::Running
        }),
        ("crash_loop_stops_at_limit", |s| {
            s.up && s.turn == Turn::Cut && s.resumes == RESUME_LIMIT
        }),
        ("stop_then_crash_stays_stopped", |s| {
            s.crashes == 1 && s.turn == Turn::Stopped && s.block == Block::UserStop
        }),
        ("waiting_approval_kept", |s| {
            s.up && s.turn == Turn::Cut && s.block == Block::Waiting
        }),
        ("setting_off_shows_button", |s| {
            s.up && s.turn == Turn::Cut && !s.enabled
        }),
        ("budget_carried_over", |s| {
            s.turn == Turn::Running && s.resumed_turns > 0 && s.used == BUDGET
        }),
    ];
    for (name, pred) in goals {
        assert!(base.state_table.iter().any(pred), "unreachable: {name}");
        println!("  도달 {name}");
    }
    println!("이어 하기 도달 가능성: {} / {}", goals.len(), goals.len());

    let mut missed = 0;
    for (mutation, expected) in MUTATIONS {
        match path(&run_one(mutation), expected) {
            Some(steps) => {
                println!("  {mutation:?} -> {expected}");
                if show_trace {
                    println!("    {steps}");
                }
            }
            None => {
                println!("  놓침 {mutation:?} -> {expected}");
                missed += 1;
            }
        }
    }
    assert_eq!(missed, 0, "missed restart resume mutation");
    println!(
        "이어 하기 변이 검출: {} / {}",
        MUTATIONS.len(),
        MUTATIONS.len()
    );
}
