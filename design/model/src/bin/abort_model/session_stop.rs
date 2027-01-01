use af_design_model::{Outcome, Step, StepKind, explore, report};

const RUNNING: i32 = 0;
const STOPPED: i32 = 1;
const CUT: i32 = 2;
const CONTINUED: i32 = 3;

const STOP_NONE: i32 = 0;
const STOP_ASKED: i32 = 1;
const STOP_SAVED: i32 = 2;
const STOP_SAVE_FAILED: i32 = 3;

const PARENT: usize = 0;
const CHILD: usize = 1;
const STOP: usize = 2;
const CLI: usize = 3;
const RESTARTED: usize = 4;
const KILLED_BY_STOP: usize = 5;

type StateS = [i32; 6];
const INIT_S: StateS = [RUNNING, RUNNING, STOP_NONE, 1, 0, 0];

#[derive(Clone, Copy)]
struct CfgS {
    save_before_kill: bool,
    kill_when_save_fails: bool,
    child_follows_parent: bool,
}

impl Default for CfgS {
    fn default() -> Self {
        Self {
            save_before_kill: true,
            kill_when_save_fails: true,
            child_follows_parent: true,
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

fn stop_steps(s: &StateS, c: &CfgS, out: &mut Vec<Step<StateS>>) {
    if s[STOP] == STOP_NONE && s[PARENT] == RUNNING {
        let mut next = *s;
        next[STOP] = STOP_ASKED;
        out.push(step(StepKind::Env, "사용자가 부모 대화를 정지", next));
    }
    if s[STOP] == STOP_ASKED {
        let mut saved = *s;
        saved[STOP] = STOP_SAVED;
        saved[PARENT] = STOPPED;
        out.push(step(StepKind::Prog, "정지를 DB에 저장", saved));
        let mut failed = *s;
        failed[STOP] = STOP_SAVE_FAILED;
        out.push(step(StepKind::Env, "정지 저장 실패", failed));
    }
    let may_kill = match s[STOP] {
        STOP_SAVED => true,
        STOP_ASKED => !c.save_before_kill,
        STOP_SAVE_FAILED => c.kill_when_save_fails,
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
    if s[PARENT] == CUT {
        let mut next = *s;
        next[PARENT] = CONTINUED;
        out.push(Step {
            label: "부모를 자동으로 이음".to_string(),
            kind: StepKind::Prog,
            target: if s[KILLED_BY_STOP] == 1 {
                Outcome::Viol("S1 정지로 끊은 대화가 되살아남")
            } else {
                Outcome::State(next)
            },
        });
    }
    if s[CHILD] == CUT && (s[PARENT] != STOPPED || !c.child_follows_parent) {
        let mut next = *s;
        next[CHILD] = CONTINUED;
        out.push(Step {
            label: "자식을 자동으로 이음".to_string(),
            kind: StepKind::Prog,
            target: if s[PARENT] == STOPPED {
                Outcome::Viol("S2 정지한 부모의 자식이 되살아남")
            } else {
                Outcome::State(next)
            },
        });
    }
}

fn trans_s(s: &StateS, c: &CfgS) -> Vec<Step<StateS>> {
    let mut out = Vec::new();
    if s[RESTARTED] == 1 {
        continue_steps(s, c, &mut out);
        return out;
    }
    stop_steps(s, c, &mut out);
    let mut next = *s;
    next[RESTARTED] = 1;
    next[CLI] = 0;
    for turn in [PARENT, CHILD] {
        if next[turn] == RUNNING {
            next[turn] = CUT;
        }
    }
    out.push(step(StepKind::Env, "서버가 꺼졌다 켜짐", next));
    out
}

fn sinks_s(s: &StateS) -> Vec<&'static str> {
    if s[RESTARTED] == 0 && s[CLI] == 1 && matches!(s[STOP], STOP_SAVED | STOP_SAVE_FAILED) {
        vec!["S3"]
    } else {
        Vec::new()
    }
}

fn check_s(name: &str, cfg: &CfgS, must: &[&str], show: bool) -> bool {
    let no_class: Option<fn(&StateS) -> &'static str> = None;
    let no_terminal: Option<fn(&StateS) -> bool> = None;
    let res = explore(INIT_S, cfg, show, trans_s, sinks_s, no_class, no_terminal);
    report(
        name,
        &res,
        &["parent", "child", "stop", "cli", "restarted", "killed"],
        must.is_empty(),
        Some(must),
        show,
    )
}

pub fn check(show: bool) -> bool {
    println!("== 대화 정지 #4952: 정지 저장 순서와 재시작 뒤 자동 이어 하기 ==");
    let mut ok = check_s("설계(정지를 먼저 저장)", &CfgS::default(), &[], show);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    for (cfg, name, must) in [
        (
            CfgS {
                save_before_kill: false,
                ..CfgS::default()
            },
            "실행을 끊은 뒤에 정지를 저장",
            "S1",
        ),
        (
            CfgS {
                child_follows_parent: false,
                ..CfgS::default()
            },
            "부모의 정지를 자식이 따르지 않음",
            "S2",
        ),
        (
            CfgS {
                kill_when_save_fails: false,
                ..CfgS::default()
            },
            "저장에 실패하면 실행을 끊지 않음",
            "S3",
        ),
    ] {
        ok &= check_s(name, &cfg, &[must], show);
    }
    ok
}
