use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

const PM: usize = 0;
const TASKS: [usize; 2] = [1, 2];
const ALL: [usize; 3] = [PM, 1, 2];
const TEAM_SLOTS: usize = 2;
const OTHER_TEAMS: u8 = 2;
const TEAM_BUDGET: u8 = 2;
const CRASHES: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Running,
    Asking,
    Pending,
    Button,
    Starting,
    Stopped,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Barred {
    No,
    Stopped,
    Tool,
    Ask,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    up: bool,
    phases: [Phase; 3],
    barred: [Barred; 3],
    cards: [bool; 3],
    unsaved: [bool; 3],
    cuts: [u8; 3],
    starts: [[u8; CRASHES as usize + 1]; 3],
    crashes: u8,
    other_teams: u8,
    used: [u8; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    StopSavedOneByOne,
    ApprovalRevivesStopped,
    StartAfterStop,
    ResumesAskingTask,
    ResumesToolWaiter,
    TwoStarters,
    IgnoreTeamSlots,
    BudgetPerTask,
    BudgetNotRechecked,
    PmStopStopsTasks,
}

const MUTATIONS: [(Mutation, &str); 10] = [
    (Mutation::StopSavedOneByOne, "RF1"),
    (Mutation::ApprovalRevivesStopped, "RF1"),
    (Mutation::StartAfterStop, "RF1"),
    (Mutation::ResumesAskingTask, "RF2"),
    (Mutation::ResumesToolWaiter, "RF2"),
    (Mutation::TwoStarters, "RF3"),
    (Mutation::IgnoreTeamSlots, "RF4"),
    (Mutation::BudgetPerTask, "RF5"),
    (Mutation::BudgetNotRechecked, "RF5"),
    (Mutation::PmStopStopsTasks, "L_RF"),
];

fn init() -> State {
    State {
        up: true,
        phases: [Phase::Running; 3],
        barred: [Barred::No; 3],
        cards: [false; 3],
        unsaved: [false; 3],
        cuts: [0; 3],
        starts: [[0; CRASHES as usize + 1]; 3],
        crashes: 0,
        other_teams: 0,
        used: [0; 2],
    }
}

fn live(phase: Phase) -> bool {
    matches!(phase, Phase::Running | Phase::Starting)
}

fn teams(s: &State) -> usize {
    usize::from(s.other_teams) + TASKS.iter().filter(|i| live(s.phases[**i])).count()
}

fn full(s: &State) -> bool {
    s.used.iter().sum::<u8>() >= TEAM_BUDGET
}

fn violation(prev: &State, next: &State) -> Option<&'static str> {
    for i in ALL {
        if next.starts[i].iter().any(|count| *count > 1) {
            return Some("RF3 끊긴 턴 하나에서 두 번 시작함");
        }
        let started = next.starts[i] != prev.starts[i];
        let launched = prev.phases[i] == Phase::Starting && next.phases[i] == Phase::Running;
        let revived = !live(prev.phases[i]) && live(next.phases[i]);
        if (started || launched || revived) && next.barred[i] == Barred::Stopped {
            return Some("RF1 멈춘 범위의 일이 다시 돎");
        }
        if !started {
            continue;
        }
        if prev.barred[i] != Barred::No {
            return Some("RF2 답을 기다리던 일을 이어 함");
        }
        if i != PM && teams(prev) >= TEAM_SLOTS {
            return Some("RF4 자리가 없는데 우리가 팀을 시작함");
        }
        if i != PM && full(prev) {
            return Some("RF5 상한을 다 쓴 팀의 작업을 이어 함");
        }
    }
    None
}

struct Steps {
    prev: State,
    out: Vec<Step<State>>,
}

impl Steps {
    fn push(&mut self, kind: StepKind, label: &str, next: State) {
        self.out.push(Step {
            label: label.to_string(),
            kind,
            target: violation(&self.prev, &next).map_or(Outcome::State(next), Outcome::Viol),
        });
    }

    fn env(&mut self, label: &str, next: State) {
        self.push(StepKind::Env, label, next);
    }

    fn prog(&mut self, label: &str, next: State) {
        self.push(StepKind::Prog, label, next);
    }
}

fn boot(s: &State, m: Mutation) -> State {
    let mut next = *s;
    next.up = true;
    next.unsaved = [false; 3];
    next.cards = [false; 3];
    for i in ALL {
        if m == Mutation::ResumesAskingTask && s.phases[i] == Phase::Asking {
            next.cuts[i] += 1;
            next.phases[i] = Phase::Pending;
        }
        if !live(s.phases[i]) {
            continue;
        }
        next.cuts[i] += 1;
        let waiting = s.cards[i];
        if waiting && s.barred[i] == Barred::No {
            next.barred[i] = Barred::Tool;
        }
        let spent = if m == Mutation::BudgetPerTask {
            i != PM && s.used[i - 1] >= TEAM_BUDGET
        } else {
            i != PM && full(s)
        };
        let follows_pm =
            m == Mutation::PmStopStopsTasks && i != PM && s.barred[PM] == Barred::Stopped;
        let close = spent || follows_pm || (waiting && m != Mutation::ResumesToolWaiter);
        next.phases[i] = if close { Phase::Button } else { Phase::Pending };
    }
    next
}

fn stop(s: &State, m: Mutation, scope: &[usize]) -> State {
    let mut next = *s;
    let mut saved = false;
    for &i in scope {
        if matches!(s.phases[i], Phase::Done | Phase::Stopped) {
            continue;
        }
        next.barred[i] = Barred::Stopped;
        if m == Mutation::StopSavedOneByOne && saved {
            next.unsaved[i] = true;
            continue;
        }
        saved = true;
        if m == Mutation::StartAfterStop && s.phases[i] == Phase::Starting {
            continue;
        }
        next.phases[i] = Phase::Stopped;
        next.cards[i] = s.cards[i] && m == Mutation::ApprovalRevivesStopped;
    }
    next
}

fn may_start(s: &State, m: Mutation, i: usize) -> bool {
    let unchecked = matches!(m, Mutation::BudgetPerTask | Mutation::BudgetNotRechecked);
    i == PM
        || ((m == Mutation::IgnoreTeamSlots || teams(s) < TEAM_SLOTS) && (!full(s) || unchecked))
}

fn outside(s: &State, m: Mutation, steps: &mut Steps) {
    if s.crashes < CRASHES {
        let mut next = *s;
        next.up = false;
        next.crashes += 1;
        next.other_teams = 0;
        steps.env("env:서버 꺼짐", next);
    }
    if !s.barred.contains(&Barred::Stopped) {
        for (label, scope) in [
            ("env:사람이 PM의 답만 멈춤", &ALL[..1]),
            ("env:사람이 작업 하나를 멈춤", &TASKS[..1]),
            ("env:사람이 팀의 작업을 모두 멈춤", &TASKS[..]),
            ("env:사람이 PM과 작업을 모두 멈춤", &ALL[..]),
        ] {
            let next = stop(s, m, scope);
            if next != *s {
                steps.env(label, next);
            }
        }
    }
    if s.other_teams < OTHER_TEAMS {
        let mut next = *s;
        next.other_teams += 1;
        steps.env("env:다른 대화의 모델이 스스로 팀을 만듦", next);
    }
    if s.other_teams > 0 {
        let mut next = *s;
        next.other_teams -= 1;
        steps.env("env:다른 대화의 팀이 끝남", next);
    }
    for i in ALL {
        if s.cards[i] {
            let mut next = *s;
            next.cards[i] = false;
            next.phases[i] = Phase::Running;
            steps.env("env:사람이 도구를 승인함", next);
        }
    }
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let mut steps = Steps {
        prev: *s,
        out: Vec::new(),
    };
    if !s.up {
        steps.prog("prog:서버 켜고 끊긴 턴을 적음", boot(s, m));
        return steps.out;
    }
    outside(s, m, &mut steps);
    if s.unsaved.contains(&true) {
        let mut next = *s;
        for i in ALL {
            if s.unsaved[i] {
                next.phases[i] = Phase::Stopped;
                next.cards[i] = false;
            }
        }
        next.unsaved = [false; 3];
        steps.prog("prog:남은 멈춤을 뒤늦게 적음", next);
        return steps.out;
    }
    if full(s) && TASKS.iter().any(|i| live(s.phases[*i])) {
        let mut next = *s;
        for i in TASKS {
            if live(s.phases[i]) {
                next.phases[i] = Phase::Stopped;
                next.cards[i] = false;
            }
        }
        steps.prog("prog:팀 상한으로 작업을 모두 멈춤", next);
        return steps.out;
    }
    for i in ALL {
        match s.phases[i] {
            Phase::Running if !s.cards[i] => {
                let mut next = *s;
                next.phases[i] = Phase::Done;
                steps.prog("prog:턴이 끝남", next);
                let mut next = *s;
                next.cards[i] = true;
                steps.env("env:도구 승인을 기다림", next);
                if i != PM {
                    let mut next = *s;
                    next.phases[i] = Phase::Asking;
                    next.barred[i] = Barred::Ask;
                    steps.env("env:작업이 사람에게 묻고 턴을 마침", next);
                    let mut next = *s;
                    next.used[i - 1] += 1;
                    steps.env("env:작업이 토큰을 씀", next);
                }
            }
            Phase::Pending if may_start(s, m, i) => {
                let mut next = *s;
                next.starts[i][usize::from(s.cuts[i])] += 1;
                if m != Mutation::TwoStarters {
                    next.phases[i] = Phase::Starting;
                }
                steps.prog("prog:예약을 쓰고 이어 하기를 적음", next);
            }
            Phase::Starting => {
                let mut next = *s;
                next.phases[i] = Phase::Running;
                steps.prog("prog:다시 확인하고 CLI를 띄움", next);
            }
            _ => {}
        }
    }
    steps.out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let owed = ALL.iter().any(|&i| match s.phases[i] {
        Phase::Starting => true,
        Phase::Pending => may_start(s, Mutation::None, i),
        Phase::Button => s.barred[i] == Barred::No && (i == PM || !full(s)),
        _ => false,
    });
    if !s.up || owed {
        vec!["L_RF"]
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
    println!("== #4952: PM 하나와 작업 둘을 이어 하는 모델 ==");
    let base = run_one(Mutation::None);
    for key in base.viol.keys().chain(base.bad.keys()) {
        println!("반례 {key}: {}", path(&base, key).unwrap_or_default());
    }
    assert!(
        base.viol.is_empty() && base.bad.is_empty(),
        "restart family counterexample"
    );
    assert!(base.cycle.is_none(), "restart family progress cycle");
    println!(
        "PM과 작업 이어 하기 모델  상태 {}  전이 {}  반례 0  순환 0",
        base.states, base.transitions
    );

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 8] = [
        ("pm_answer_stopped_tasks_resume", |s| {
            s.phases == [Phase::Stopped, Phase::Running, Phase::Running] && s.starts[1][1] == 1
        }),
        ("whole_stop_resumes_nothing", |s| {
            s.up && s.crashes == 1 && s.phases == [Phase::Stopped; 3]
        }),
        ("stop_while_waiting_stays_stopped", |s| {
            s.up && s.crashes == 1 && s.phases[1] == Phase::Stopped && s.used == [0; 2]
        }),
        ("tool_waiter_button_others_resume", |s| {
            s.phases == [Phase::Running, Phase::Button, Phase::Running] && s.starts[2][1] == 1
        }),
        ("asking_task_kept", |s| {
            s.up && s.crashes == 1 && s.phases[1] == Phase::Asking
        }),
        ("second_team_waits_for_slot", |s| {
            s.up && s.other_teams == 1
                && s.phases[1] == Phase::Running
                && s.starts[1][1] == 1
                && s.phases[2] == Phase::Pending
        }),
        ("self_made_team_over_limit_new_team_waits", |s| {
            s.up && teams(s) > TEAM_SLOTS && s.phases[2] == Phase::Pending
        }),
        ("shared_budget_closes_both", |s| {
            s.up && s.used == [1, 1]
                && s.phases[1] == Phase::Button
                && s.phases[2] == Phase::Button
                && s.barred == [Barred::No; 3]
        }),
    ];
    for (name, pred) in goals {
        assert!(base.state_table.iter().any(pred), "unreachable: {name}");
        println!("  도달 {name}");
    }
    println!(
        "PM과 작업 이어 하기 도달 가능성: {} / {}",
        goals.len(),
        goals.len()
    );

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
    assert_eq!(missed, 0, "missed restart family mutation");
    println!(
        "PM과 작업 이어 하기 변이 검출: {} / {}",
        MUTATIONS.len(),
        MUTATIONS.len()
    );
}
