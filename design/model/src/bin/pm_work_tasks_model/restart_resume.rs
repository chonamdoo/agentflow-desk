use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, trace};

const RESUME_LIMIT: u8 = 3;
const CRASHES: u8 = RESUME_LIMIT + 1;
const TURNS: usize = RESUME_LIMIT as usize + 2;
const BUDGET: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Turn {
    Starting,
    Running,
    Cut,
    Stopped,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum By {
    Auto,
    Person,
    Queue,
    Wake,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Reserve {
    None,
    Pending,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Barred {
    No,
    Person,
    Held,
    Revoked,
    Waiting,
    Exhausted,
    Budget,
    Setting,
    Old,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    up: bool,
    turn: Turn,
    id: u8,
    by: By,
    cut: u8,
    starts: [u8; TURNS],
    reserve: Reserve,
    barred: Barred,
    stop_unsaved: bool,
    process: bool,
    held: bool,
    enabled: bool,
    queued: bool,
    waiting: bool,
    approval: Option<u8>,
    approval_used: Option<u8>,
    tries: u8,
    attempts: u8,
    crashes: u8,
    used: u8,
    real_used: u8,
    report_due: bool,
    change: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    StopBeforeSaving,
    BootOverwritesStop,
    ReleaseReopens,
    ResumesWaiting,
    AutoBeforeQueued,
    SkipRecheckBeforeStart,
    AutoIgnoresProcess,
    PersonIgnoresProcess,
    NoLimit,
    LimitExpires,
    CountOnlySuccess,
    ReservationNotConsumed,
    OldReservationRevived,
    AutoOmitsReport,
    QueueOmitsReport,
    BudgetForgotten,
    FullBudgetResumes,
    KeepApproval,
    WakeInsteadOfResume,
    SettingReopens,
    ScanOldRecords,
    NeverResume,
}

const MUTATIONS: [(Mutation, &str); 22] = [
    (Mutation::StopBeforeSaving, "RR1"),
    (Mutation::BootOverwritesStop, "RR1"),
    (Mutation::ReleaseReopens, "RR1"),
    (Mutation::ResumesWaiting, "RR1"),
    (Mutation::AutoBeforeQueued, "RR1"),
    (Mutation::SkipRecheckBeforeStart, "RR1"),
    (Mutation::AutoIgnoresProcess, "RR2"),
    (Mutation::PersonIgnoresProcess, "RR2"),
    (Mutation::NoLimit, "RR3"),
    (Mutation::LimitExpires, "RR3"),
    (Mutation::CountOnlySuccess, "RR3"),
    (Mutation::ReservationNotConsumed, "RR4"),
    (Mutation::OldReservationRevived, "RR4"),
    (Mutation::AutoOmitsReport, "RR5"),
    (Mutation::QueueOmitsReport, "RR5"),
    (Mutation::BudgetForgotten, "RR6"),
    (Mutation::FullBudgetResumes, "RR6"),
    (Mutation::KeepApproval, "RR7"),
    (Mutation::WakeInsteadOfResume, "RR8"),
    (Mutation::SettingReopens, "RR9"),
    (Mutation::ScanOldRecords, "RR10"),
    (Mutation::NeverResume, "L_RR"),
];

fn init(old_record: bool) -> State {
    State {
        up: true,
        turn: if old_record { Turn::Cut } else { Turn::Running },
        id: 0,
        by: By::Person,
        cut: 0,
        starts: [0; TURNS],
        reserve: Reserve::None,
        barred: if old_record { Barred::Old } else { Barred::No },
        stop_unsaved: false,
        process: false,
        held: false,
        enabled: true,
        queued: false,
        waiting: false,
        approval: None,
        approval_used: None,
        tries: 0,
        attempts: 0,
        crashes: 0,
        used: 0,
        real_used: 0,
        report_due: false,
        change: false,
    }
}

fn live(s: &State) -> bool {
    matches!(s.turn, Turn::Starting | Turn::Running)
}

fn room(s: &State) -> bool {
    usize::from(s.id) + 1 < TURNS
}

fn may_auto(s: &State, m: Mutation) -> bool {
    let idle = !live(s) || m == Mutation::ReservationNotConsumed;
    s.up && idle
        && room(s)
        && s.reserve == Reserve::Pending
        && !s.held
        && (!s.process || m == Mutation::AutoIgnoresProcess)
        && (!s.queued || m == Mutation::AutoBeforeQueued)
}

fn may_queue(s: &State) -> bool {
    s.up && !live(s) && room(s) && s.queued && !s.held && !s.process
}

fn violation(prev: &State, next: &State) -> Option<&'static str> {
    if next.starts.iter().any(|count| *count > 1) {
        return Some("RR4 끊긴 턴 하나에서 두 번 시작함");
    }
    if next.approval_used.is_some_and(|turn| turn != next.id) {
        return Some("RR7 다른 턴에서 받은 승인을 씀");
    }
    if prev.turn == Turn::Starting && next.turn == Turn::Running && next.barred != Barred::No {
        return Some("RR1 확보한 뒤 멈춘 일을 시작함");
    }
    if next.id == prev.id {
        return None;
    }
    if prev.process {
        return Some("RR2 이전 프로세스가 남았는데 시작함");
    }
    if prev.held {
        return Some("RR1 정지 중에 시작함");
    }
    if prev.turn == Turn::Cut && next.report_due {
        return Some("RR5 끝난 팀원과 끊긴 팀원을 알리지 않음");
    }
    match next.by {
        By::Auto if prev.queued => Some("RR1 새 말보다 먼저 이어 함"),
        By::Auto if next.tries > RESUME_LIMIT => Some("RR3 네 번째로 스스로 이어 함"),
        By::Auto => match prev.barred {
            Barred::No => None,
            Barred::Exhausted => Some("RR3 세 번 걸린 턴을 스스로 이어 함"),
            Barred::Budget => Some("RR6 상한을 다 쓴 팀을 이어 함"),
            Barred::Setting => Some("RR9 설정을 껐을 때 끊긴 턴을 이어 함"),
            Barred::Old => Some("RR10 이번 기동에서 끊기지 않은 옛 기록을 이어 함"),
            Barred::Person | Barred::Held | Barred::Revoked | Barred::Waiting => {
                Some("RR1 멈췄거나 기다리던 일을 이어 함")
            }
        },
        By::Wake if prev.turn == Turn::Cut => Some("RR8 끊긴 PM을 깨우기로 시작함"),
        _ => None,
    }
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

fn start(s: &State, m: Mutation, by: By) -> State {
    let mut next = *s;
    if matches!(s.turn, Turn::Cut) || s.reserve == Reserve::Pending {
        next.starts[usize::from(s.cut)] += 1;
    }
    next.id += 1;
    next.turn = Turn::Starting;
    next.by = by;
    next.barred = Barred::No;
    next.approval_used = None;
    if m != Mutation::ReservationNotConsumed {
        next.reserve = Reserve::None;
    }
    if by == By::Auto {
        next.tries += 1;
        if m != Mutation::CountOnlySuccess {
            next.attempts += 1;
        }
    } else {
        next.tries = 0;
        next.attempts = 0;
        if s.real_used >= BUDGET {
            next.used = 0;
            next.real_used = 0;
        }
    }
    let omitted = (by == By::Auto && m == Mutation::AutoOmitsReport)
        || (by == By::Queue && m == Mutation::QueueOmitsReport);
    next.report_due = s.report_due && omitted;
    next.change = false;
    next
}

fn boot(s: &State, m: Mutation) -> State {
    let mut next = *s;
    next.up = true;
    next.stop_unsaved = false;
    if m == Mutation::BootOverwritesStop && s.turn == Turn::Stopped && s.process {
        next.turn = Turn::Cut;
        next.cut = s.id;
        next.reserve = Reserve::Pending;
    }
    if m == Mutation::ScanOldRecords && s.turn == Turn::Cut && s.reserve == Reserve::None {
        next.reserve = Reserve::Pending;
    }
    if !live(s) {
        return next;
    }
    let revived = m == Mutation::OldReservationRevived && s.turn == Turn::Starting;
    next.turn = Turn::Cut;
    next.cut = if revived { s.cut } else { s.id };
    next.report_due = true;
    next.waiting = false;
    if m != Mutation::KeepApproval {
        next.approval = None;
    }
    if m == Mutation::BudgetForgotten {
        next.used = 0;
    }
    let close = (s.waiting && m != Mutation::ResumesWaiting)
        || (next.used >= BUDGET && m != Mutation::FullBudgetResumes)
        || (s.attempts >= RESUME_LIMIT && m != Mutation::NoLimit)
        || !s.enabled;
    next.reserve = if close {
        Reserve::Closed
    } else {
        Reserve::Pending
    };
    if s.barred == Barred::No {
        next.barred = if s.waiting {
            Barred::Waiting
        } else if s.real_used >= BUDGET {
            Barred::Budget
        } else if s.tries >= RESUME_LIMIT {
            Barred::Exhausted
        } else if !s.enabled {
            Barred::Setting
        } else {
            Barred::No
        };
    }
    next
}

fn bar(s: &State, m: Mutation, why: Barred) -> State {
    let mut next = *s;
    if s.turn == Turn::Starting && m == Mutation::SkipRecheckBeforeStart {
        next.barred = why;
        return next;
    }
    if live(s) {
        next.turn = Turn::Stopped;
        next.process = true;
        next.waiting = false;
        next.approval = None;
        next.barred = why;
    } else if s.turn == Turn::Cut && s.reserve == Reserve::Pending {
        next.reserve = Reserve::Closed;
        next.barred = why;
    }
    next
}

fn outside(s: &State, m: Mutation, steps: &mut Steps) {
    if s.crashes < CRASHES && (live(s) || s.process || s.turn == Turn::Cut) {
        for survivor in [false, true] {
            if survivor && !live(s) && !s.process {
                continue;
            }
            let mut next = *s;
            next.up = false;
            next.crashes += 1;
            next.process = survivor;
            steps.env(
                if survivor {
                    "env:서버 꺼짐, 프로세스가 남음"
                } else {
                    "env:서버 꺼짐"
                },
                next,
            );
        }
    }
    let pending = s.reserve == Reserve::Pending;
    if live(s) || pending {
        let mut stop = bar(s, m, Barred::Person);
        if s.turn == Turn::Running && m == Mutation::StopBeforeSaving {
            stop = *s;
            stop.stop_unsaved = true;
            stop.barred = Barred::Person;
        }
        if s.barred == Barred::No {
            steps.env("env:사람이 멈춤", stop);
            steps.env("env:보낸 기기의 연결이 풀림", bar(s, m, Barred::Revoked));
            let mut next = bar(s, m, Barred::Held);
            next.held = true;
            steps.env("env:비상 정지나 프로젝트 멈춤", next);
        }
    }
    if s.held {
        let mut next = *s;
        next.held = false;
        if m == Mutation::ReleaseReopens && s.turn == Turn::Cut && s.barred == Barred::Held {
            next.reserve = Reserve::Pending;
        }
        steps.env("env:정지를 풂", next);
    }
    let mut next = *s;
    next.enabled = !s.enabled;
    if s.enabled && pending && !live(s) {
        next.reserve = Reserve::Closed;
        next.barred = Barred::Setting;
    }
    if !s.enabled && m == Mutation::SettingReopens && s.barred == Barred::Setting {
        next.reserve = Reserve::Pending;
    }
    steps.env("env:설정을 바꿈", next);
    if s.process && !live(s) {
        let mut next = *s;
        next.process = false;
        steps.env("env:이전 프로세스가 끝난 것을 확인", next);
    }
    if s.tries > 0 && !live(s) {
        let mut next = *s;
        if s.barred != Barred::Exhausted {
            next.tries = 0;
            next.attempts = 0;
        } else if m == Mutation::LimitExpires {
            next.tries = 0;
            next.attempts = 0;
            next.reserve = Reserve::Pending;
        }
        if next != *s {
            steps.env("env:5분 지남", next);
        }
    }
    if !s.queued && !s.change {
        let mut next = *s;
        next.queued = true;
        steps.env("env:사람이 새 말을 보냄", next);
        let mut next = *s;
        next.change = true;
        steps.env("env:다른 작업이 끝남", next);
    }
}

fn running(s: &State, steps: &mut Steps) {
    if s.waiting {
        let mut next = *s;
        next.waiting = false;
        next.approval = Some(s.id);
        steps.env("env:사람이 도구를 승인함", next);
        return;
    }
    if s.approval.is_some() {
        let mut next = *s;
        next.approval = None;
        next.approval_used = s.approval;
        steps.env("env:받은 승인을 씀", next);
    } else if s.approval_used.is_none() {
        let mut next = *s;
        next.waiting = true;
        steps.env("env:도구 승인을 기다림", next);
    }
    if s.real_used < BUDGET {
        let mut next = *s;
        next.used += 1;
        next.real_used += 1;
        steps.env("env:토큰 씀", next);
        let mut next = *s;
        next.turn = Turn::Ended;
        next.approval = None;
        next.tries = 0;
        next.attempts = 0;
        next.approval_used = None;
        next.reserve = Reserve::None;
        steps.prog("prog:턴이 정상으로 끝남", next);
    } else {
        let mut next = *s;
        next.turn = Turn::Stopped;
        next.approval = None;
        next.process = true;
        next.barred = Barred::Budget;
        steps.prog("prog:상한으로 멈춤", next);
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
    if s.stop_unsaved {
        let mut next = *s;
        next.stop_unsaved = false;
        next.turn = Turn::Stopped;
        next.process = true;
        steps.prog("prog:멈춤을 뒤늦게 적음", next);
        return steps.out;
    }
    if s.turn == Turn::Starting {
        let mut next = *s;
        next.turn = Turn::Running;
        if s.by == By::Auto && m == Mutation::CountOnlySuccess {
            next.attempts += 1;
        }
        steps.prog("prog:다시 확인하고 CLI를 띄움", next);
    }
    if s.turn == Turn::Running {
        running(s, &mut steps);
    }
    if may_auto(s, m) && m != Mutation::NeverResume {
        steps.prog("prog:예약을 쓰고 이어 하기를 적음", start(s, m, By::Auto));
    }
    if may_queue(s) {
        let mut next = start(s, m, By::Queue);
        next.queued = false;
        steps.prog("prog:줄 선 말을 보냄", next);
    }
    let resting = !live(s) && room(s) && !s.held && !s.queued;
    if resting && s.turn == Turn::Cut && (!s.process || m == Mutation::PersonIgnoresProcess) {
        steps.env("env:사람이 이어 하기를 누름", start(s, m, By::Person));
    }
    let wake = s.turn != Turn::Cut || m == Mutation::WakeInsteadOfResume;
    if resting && s.change && !s.process && wake {
        steps.prog("prog:바뀐 작업으로 PM을 깨움", start(s, m, By::Wake));
    }
    steps.out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let closed_without_cause =
        s.turn == Turn::Cut && s.reserve == Reserve::Closed && s.barred == Barred::No;
    if !s.up
        || s.turn == Turn::Starting
        || may_auto(s, Mutation::None)
        || may_queue(s)
        || closed_without_cause
    {
        vec!["L_RR"]
    } else {
        Vec::new()
    }
}

fn run_one(mutation: Mutation, old_record: bool) -> ExploreResult<State> {
    let no_class: Option<fn(&State) -> &'static str> = None;
    let no_terminal: Option<fn(&State) -> bool> = None;
    explore(
        init(old_record),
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
    println!("== #4952: 서버가 꺼져 끊긴 대화와 팀을 이어 하는 모델 ==");
    let bases = [
        run_one(Mutation::None, false),
        run_one(Mutation::None, true),
    ];
    let mut states = 0;
    let mut moves = 0;
    for base in &bases {
        for key in base.viol.keys().chain(base.bad.keys()) {
            println!("반례 {key}: {}", path(base, key).unwrap_or_default());
        }
        assert!(
            base.viol.is_empty() && base.bad.is_empty(),
            "restart resume counterexample"
        );
        assert!(base.cycle.is_none(), "restart resume progress cycle");
        states += base.states;
        moves += base.transitions;
    }
    println!("이어 하기 모델  상태 {states}  전이 {moves}  반례 0  순환 0");

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 15] = [
        ("resumed_without_a_person_and_ended", |s| {
            s.turn == Turn::Ended && s.by == By::Auto
        }),
        ("crash_between_reserve_and_start", |s| {
            s.starts[0] == 1 && s.starts[1] == 1 && s.turn == Turn::Running && s.by == By::Auto
        }),
        ("third_failure_waits_for_person", |s| {
            s.up && s.turn == Turn::Cut && s.barred == Barred::Exhausted
        }),
        ("person_resumes_after_third_failure", |s| {
            usize::from(s.id) == TURNS - 1 && s.by == By::Person && s.turn == Turn::Running
        }),
        ("stop_then_crash_stays_stopped", |s| {
            s.up && s.crashes == 1 && s.turn == Turn::Stopped && s.barred == Barred::Person
        }),
        ("still_stopping_after_restart", |s| {
            s.up && s.crashes == 1 && s.turn == Turn::Stopped && s.process
        }),
        ("waiting_approval_shows_button", |s| {
            s.up && s.turn == Turn::Cut && s.barred == Barred::Waiting
        }),
        ("new_approval_after_restart_is_used", |s| {
            s.by == By::Auto && s.approval_used == Some(s.id)
        }),
        ("setting_off_shows_button", |s| {
            s.up && s.turn == Turn::Cut && s.barred == Barred::Setting && s.enabled
        }),
        ("released_hold_shows_button", |s| {
            s.turn == Turn::Cut && s.barred == Barred::Held && !s.held
        }),
        ("resumed_below_budget", |s| {
            s.turn == Turn::Running && s.by == By::Auto && s.used == BUDGET - 1
        }),
        ("full_budget_shows_button", |s| {
            s.up && s.turn == Turn::Cut && s.barred == Barred::Budget
        }),
        ("queued_message_goes_first", |s| {
            s.by == By::Queue && s.starts[0] == 1 && s.turn == Turn::Running
        }),
        ("revoked_sender_shows_button", |s| {
            s.turn == Turn::Cut && s.barred == Barred::Revoked
        }),
        ("old_record_waits_for_person", |s| {
            s.up && s.crashes > 0 && s.turn == Turn::Cut && s.barred == Barred::Old
        }),
    ];
    for (name, pred) in goals {
        assert!(
            bases.iter().any(|base| base.state_table.iter().any(pred)),
            "unreachable: {name}"
        );
        println!("  도달 {name}");
    }
    println!("이어 하기 도달 가능성: {} / {}", goals.len(), goals.len());

    let mut missed = 0;
    for (mutation, expected) in MUTATIONS {
        let old_record = mutation == Mutation::ScanOldRecords;
        match path(&run_one(mutation, old_record), expected) {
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
