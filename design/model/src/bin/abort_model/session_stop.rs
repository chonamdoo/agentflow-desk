use af_design_model::{Outcome, Step, StepKind, explore, report};

const RUNNING: i32 = 0;
const STOPPED: i32 = 1;
const CUT: i32 = 2;
const BUTTON: i32 = 3;
const DONE: i32 = 4;

const STOP_NONE: i32 = 0;
const STOP_ASKED: i32 = 1;
const STOP_SAVED: i32 = 2;
const STOP_SAVE_FAILED: i32 = 3;

const NOBODY: i32 = 0;
const ANSWER: i32 = 1;
const WITH_TASKS: i32 = 2;
const EVERYTHING: i32 = 3;

const PARENT: usize = 0;
const TASK: usize = 1;
const HELPER: usize = 2;
const STOP: usize = 3;
const SCOPE: usize = 4;
const CLI: usize = 5;
const KILLED_BY_STOP: usize = 6;
const TASK_BARRED: usize = 7;
const HELPER_BARRED: usize = 8;
const COUNTED: usize = 9;
const AUTO_STARTS: usize = 10;
const BOOTS: usize = 11;

const START_LIMIT: i32 = 3;
const MAX_BOOTS: i32 = START_LIMIT + 2;

type StateS = [i32; 12];
const INIT_S: StateS = [
    RUNNING, RUNNING, RUNNING, STOP_NONE, NOBODY, 1, 0, 0, 0, 0, 0, 0,
];

#[derive(Clone, Copy)]
struct CfgS {
    save_before_kill: bool,
    save_estop_before_kill: bool,
    kill_when_save_fails: bool,
    stop_closes_waiting: bool,
    helper_follows_parent: bool,
    tasks_stop_with_work: bool,
    tasks_outlive_answer_stop: bool,
    wait_for_old_run: bool,
    limit_starts: bool,
    boot_keeps_count: bool,
}

impl Default for CfgS {
    fn default() -> Self {
        Self {
            save_before_kill: true,
            save_estop_before_kill: true,
            kill_when_save_fails: true,
            stop_closes_waiting: true,
            helper_follows_parent: true,
            tasks_stop_with_work: true,
            tasks_outlive_answer_stop: true,
            wait_for_old_run: true,
            limit_starts: true,
            boot_keeps_count: true,
        }
    }
}

fn step(kind: StepKind, label: &str, next: StateS) -> Step<StateS> {
    Step {
        label: label.to_string(),
        kind,
        target: Outcome::State(next),
    }
}

fn saved_stop(s: &StateS, c: &CfgS) -> StateS {
    let mut next = *s;
    next[STOP] = STOP_SAVED;
    if s[PARENT] == RUNNING || c.stop_closes_waiting {
        next[PARENT] = STOPPED;
    }
    if s[HELPER] != DONE {
        next[HELPER_BARRED] = 1;
    }
    if s[SCOPE] != ANSWER && s[TASK] != DONE {
        next[TASK_BARRED] = 1;
        if c.tasks_stop_with_work {
            next[TASK] = STOPPED;
        }
    }
    if s[SCOPE] == EVERYTHING && s[HELPER] != DONE {
        next[HELPER] = STOPPED;
    }
    next
}

fn stop_steps(s: &StateS, c: &CfgS, out: &mut Vec<Step<StateS>>) {
    if s[STOP] == STOP_NONE && matches!(s[PARENT], RUNNING | CUT) {
        for (scope, label) in [
            (ANSWER, "PM의 답만 정지"),
            (WITH_TASKS, "작업까지 정지"),
            (EVERYTHING, "비상 정지"),
        ] {
            let mut next = *s;
            next[STOP] = STOP_ASKED;
            next[SCOPE] = scope;
            out.push(step(StepKind::Env, label, next));
        }
    }
    if s[STOP] == STOP_ASKED {
        out.push(step(StepKind::Prog, "정지를 DB에 저장", saved_stop(s, c)));
        let mut failed = *s;
        failed[STOP] = STOP_SAVE_FAILED;
        out.push(step(StepKind::Env, "정지 저장 실패", failed));
    }
    let saves_first = if s[SCOPE] == EVERYTHING {
        c.save_estop_before_kill
    } else {
        c.save_before_kill
    };
    let may_kill = match s[STOP] {
        STOP_SAVED => true,
        STOP_ASKED => !saves_first,
        STOP_SAVE_FAILED => s[SCOPE] != EVERYTHING && c.kill_when_save_fails,
        _ => false,
    };
    if may_kill && s[CLI] == 1 {
        let mut next = *s;
        next[CLI] = 0;
        next[KILLED_BY_STOP] = i32::from(s[STOP] != STOP_SAVE_FAILED);
        out.push(step(StepKind::Prog, "실행을 끊음", next));
    }
}

fn continue_steps(s: &StateS, c: &CfgS, out: &mut Vec<Step<StateS>>) {
    let mut push = |label: &str, next: StateS, broken: Option<&'static str>| {
        out.push(Step {
            label: label.to_string(),
            kind: StepKind::Prog,
            target: broken.map_or(Outcome::State(next), Outcome::Viol),
        });
    };
    if s[PARENT] == CUT && s[STOP] != STOP_ASKED && (s[CLI] == 0 || !c.wait_for_old_run) {
        let mut next = *s;
        next[PARENT] = RUNNING;
        next[CLI] = 1;
        next[COUNTED] += 1;
        next[AUTO_STARTS] += 1;
        let broken = if s[KILLED_BY_STOP] == 1 || s[STOP] == STOP_SAVED {
            Some("S1 정지한 대화가 되살아남")
        } else if s[CLI] == 1 {
            Some("S4 이전 실행이 남았는데 이음")
        } else if s[AUTO_STARTS] >= START_LIMIT {
            Some("S5 같은 일을 네 번째로 스스로 시작함")
        } else {
            None
        };
        push("부모를 자동으로 이음", next, broken);
    }
    if s[TASK] == CUT && (c.tasks_outlive_answer_stop || s[PARENT] != STOPPED) {
        let mut next = *s;
        next[TASK] = RUNNING;
        let broken = (s[TASK_BARRED] == 1).then_some("S2 정지한 범위의 작업이 되살아남");
        push("작업을 자동으로 이음", next, broken);
    }
    if s[HELPER] == CUT {
        let mut next = *s;
        if s[HELPER_BARRED] == 1 && c.helper_follows_parent {
            next[HELPER] = STOPPED;
            push("부모와 함께 멈춘 대화를 닫음", next, None);
        } else {
            next[HELPER] = RUNNING;
            let broken = (s[HELPER_BARRED] == 1).then_some("S2 정지한 부모의 대화가 되살아남");
            push("PM이 연 대화를 자동으로 이음", next, broken);
        }
    }
}

fn restart_steps(s: &StateS, c: &CfgS, out: &mut Vec<Step<StateS>>) {
    if s[BOOTS] == MAX_BOOTS {
        return;
    }
    for survives in [false, true] {
        if survives && s[CLI] == 0 {
            continue;
        }
        let mut next = *s;
        next[BOOTS] += 1;
        next[CLI] = i32::from(survives);
        if s[STOP] != STOP_SAVED {
            next[STOP] = STOP_NONE;
            next[SCOPE] = NOBODY;
        }
        if !c.boot_keeps_count {
            next[COUNTED] = 0;
        }
        if s[PARENT] == RUNNING {
            next[PARENT] = if c.limit_starts && s[COUNTED] >= START_LIMIT {
                BUTTON
            } else {
                CUT
            };
        }
        for child in [TASK, HELPER] {
            if s[child] == RUNNING {
                next[child] = CUT;
            }
        }
        let label = if survives {
            "서버가 꺼졌다 켜짐, 이전 실행이 남음"
        } else {
            "서버가 꺼졌다 켜짐"
        };
        out.push(step(StepKind::Env, label, next));
    }
}

fn trans_s(s: &StateS, c: &CfgS) -> Vec<Step<StateS>> {
    let mut out = Vec::new();
    stop_steps(s, c, &mut out);
    continue_steps(s, c, &mut out);
    restart_steps(s, c, &mut out);
    if s[PARENT] != RUNNING && s[CLI] == 1 {
        let mut next = *s;
        next[CLI] = 0;
        out.push(step(StepKind::Env, "이전 실행이 끝난 것을 확인", next));
    }
    if s[PARENT] == RUNNING && s[STOP] == STOP_NONE && s[CLI] == 1 {
        let mut next = *s;
        next[PARENT] = DONE;
        next[CLI] = 0;
        next[COUNTED] = 0;
        next[AUTO_STARTS] = 0;
        out.push(step(StepKind::Env, "부모의 답이 정상으로 끝남", next));
    }
    if matches!(s[PARENT], STOPPED | BUTTON) && s[CLI] == 0 {
        let mut next = *s;
        next[PARENT] = RUNNING;
        next[CLI] = 1;
        next[STOP] = STOP_NONE;
        next[SCOPE] = NOBODY;
        next[KILLED_BY_STOP] = 0;
        next[COUNTED] = 0;
        next[AUTO_STARTS] = 0;
        out.push(step(StepKind::Env, "사람이 이어 하기를 누름", next));
    }
    if s[STOP] == STOP_SAVED && s[CLI] == 0 {
        let mut next = *s;
        next[STOP] = STOP_NONE;
        next[SCOPE] = NOBODY;
        out.push(step(StepKind::Env, "멈춤·보관·비상 정지 해제", next));
    }
    out
}

fn sinks_s(s: &StateS) -> Vec<&'static str> {
    let mut bad = Vec::new();
    let stop_answered =
        s[STOP] == STOP_SAVED || (s[STOP] == STOP_SAVE_FAILED && s[SCOPE] != EVERYTHING);
    if s[CLI] == 1 && stop_answered {
        bad.push("S3");
    }
    if s[TASK] == CUT && s[TASK_BARRED] == 0 {
        bad.push("S6");
    }
    bad
}

fn check_s(name: &str, cfg: &CfgS, must: &[&str], show: bool) -> bool {
    let no_class: Option<fn(&StateS) -> &'static str> = None;
    let no_terminal: Option<fn(&StateS) -> bool> = None;
    let res = explore(INIT_S, cfg, show, trans_s, sinks_s, no_class, no_terminal);
    let limit_reached = !must.is_empty()
        || res
            .state_table
            .iter()
            .any(|s| s[PARENT] == BUTTON && s[AUTO_STARTS] == START_LIMIT);
    report(
        name,
        &res,
        &[
            "parent",
            "task",
            "helper",
            "stop",
            "scope",
            "cli",
            "killed",
            "task_bar",
            "helper_bar",
            "counted",
            "starts",
            "boots",
        ],
        must.is_empty(),
        Some(must),
        show,
    ) && limit_reached
}

pub fn check(show: bool) -> bool {
    println!("== 대화 정지 #4952: 정지 저장 순서와 재시작 뒤 자동 이어 하기 ==");
    let design = CfgS::default();
    let mut ok = check_s("설계(정지를 먼저 저장)", &design, &[], show);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    let mutations: [(fn(&mut CfgS), &str, &str); 10] = [
        (
            |c| c.save_before_kill = false,
            "실행을 끊은 뒤에 정지를 저장",
            "S1",
        ),
        (
            |c| c.save_estop_before_kill = false,
            "실행을 끊은 뒤에 비상 정지를 저장",
            "S1",
        ),
        (
            |c| c.stop_closes_waiting = false,
            "이어 하기를 기다리는 동안의 정지를 빠뜨림",
            "S1",
        ),
        (
            |c| c.helper_follows_parent = false,
            "PM이 연 대화가 부모의 정지를 따르지 않음",
            "S2",
        ),
        (
            |c| c.tasks_stop_with_work = false,
            "작업까지 정지했는데 작업에 적지 않음",
            "S2",
        ),
        (
            |c| c.kill_when_save_fails = false,
            "저장에 실패하면 실행을 끊지 않음",
            "S3",
        ),
        (
            |c| c.wait_for_old_run = false,
            "이전 실행이 끝났는지 보지 않음",
            "S4",
        ),
        (|c| c.limit_starts = false, "시작 횟수를 보지 않음", "S5"),
        (
            |c| c.boot_keeps_count = false,
            "다시 켜질 때 횟수를 0으로 돌림",
            "S5",
        ),
        (
            |c| c.tasks_outlive_answer_stop = false,
            "PM의 답만 멈췄는데 작업도 잇지 않음",
            "S6",
        ),
    ];
    for (change, name, must) in mutations {
        let mut cfg = design;
        change(&mut cfg);
        ok &= check_s(name, &cfg, &[must], show);
    }
    ok
}
