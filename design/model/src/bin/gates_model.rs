#[path = "gates_model/d22_gates.rs"]
mod d22_gates;

use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, report};

const L: i32 = 0;
const P: i32 = 1;
const A: i32 = 2;
const N: i32 = 3;

type State5 = [i32; 10];
const F5: [&str; 10] = [
    "run", "w", "sup", "fz", "lock", "ps", "by", "rk", "preq", "res",
];
const INIT5: State5 = [L, 1, 1, 0, 0, 0, 0, 0, 0, 2];

#[derive(Clone, Copy)]
struct Cfg5 {
    recheck_desired: bool,
    recheck_empty: bool,
    req_owner_check: bool,
    req_gc: bool,
    sup_handles_req: bool,
}

impl Default for Cfg5 {
    fn default() -> Self {
        Self {
            recheck_desired: true,
            recheck_empty: true,
            req_owner_check: true,
            req_gc: true,
            sup_handles_req: true,
        }
    }
}

fn chk5(t: State5) -> Outcome<State5> {
    let [run, w, _sup, fz, _lock, ps, _by, _rk, _preq, _res] = t;
    if run == P && w != 0 && fz == 0 {
        return Outcome::Viol("I1b 일시정지된 run 에 구성원이 있는데 동결이 풀림");
    }
    if run == L && ps == 2 && fz == 0 {
        return Outcome::Viol("I1b 일시정지 절차가 동결을 확인한 뒤 기록 전에 동결이 풀림");
    }
    Outcome::State(t)
}

fn trans5(s: &State5, c: &Cfg5) -> Vec<Step<State5>> {
    let [run, w, sup, fz, lock, ps, by, rk, preq, res] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let env = |lab: String, t: State5| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: chk5(t),
        });
    };
    let prog = |lab: String, t: State5| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: chk5(t),
        });
    };

    if run == L && ps == 0 && lock == 0 {
        let mut t = *s;
        t[5] = 1;
        t[4] = 1;
        t[6] = 0;
        env("user:af pause(범위 밖) — run lock 획득".to_string(), t);
    }
    if run == P && lock == 0 && w == 0 && fz == 0 && res > 0 {
        let mut t = *s;
        t[0] = L;
        t[9] = res - 1;
        env(
            "user:af resume(범위가 비고 동결이 없음을 lock 아래에서 확인)".to_string(),
            t,
        );
    }
    if ps == 1 {
        let mut t = *s;
        t[3] = 1;
        t[5] = 2;
        prog("pause:동결을 쓰고 frozen 1 을 확인".to_string(), t);
    }
    if ps == 2 {
        let mut t = *s;
        t[0] = P;
        t[4] = 0;
        t[5] = 0;
        if by == 1 {
            t[8] = 0;
        }
        let suffix = if by == 1 {
            " (요청 파일을 지움)"
        } else {
            ""
        };
        prog(format!("pause:run.paused 기록, lock 해제{suffix}"), t);
    }
    if ps != 0 {
        let mut t = *s;
        t[5] = 0;
        t[4] = 0;
        env("crash:일시정지 절차".to_string(), t);
    }
    if run == L && w == 0 && lock == 0 && fz == 0 {
        let mut t = *s;
        t[1] = 1;
        t[2] = 1;
        env("host:게이트를 지나 새 워커를 붙임".to_string(), t);
    }
    if w != 0 {
        let mut t = *s;
        t[1] = 0;
        env("crash:worker".to_string(), t);
    }
    if sup != 0 {
        let mut t = *s;
        t[2] = 0;
        t[1] = 0;
        if preq == 1 {
            t[8] = 2;
        }
        env("crash:감독자(PDEATHSIG 로 워커도 끝남)".to_string(), t);
    }
    if sup != 0 && w == 0 {
        let mut t = *s;
        t[2] = 0;
        if preq == 1 {
            t[8] = 2;
        }
        prog("감독자:자식이 끝남 → 끝남".to_string(), t);
    }
    if run == L && w != 0 && fz == 0 && preq == 0 {
        let mut t = *s;
        t[8] = 1;
        env(
            "worker:잎 안에서 af pause → pause.request 공개, 종료 코드 4".to_string(),
            t,
        );
    }
    if preq == 1 && sup != 0 && c.sup_handles_req {
        if run == L && ps == 0 && lock == 0 {
            let mut t = *s;
            t[5] = 1;
            t[4] = 1;
            t[6] = 1;
            prog(
                "감독자:요청을 봄 → 잎 밖에서 일시정지 절차를 시작".to_string(),
                t,
            );
        } else if run != L {
            let mut t = *s;
            t[8] = 0;
            prog(
                "감독자:요청을 봤으나 살아 있는 run 이 아님 → 요청을 지움".to_string(),
                t,
            );
        }
    }
    if preq == 2 {
        if sup != 0 && run == L && ps == 0 && lock == 0 && !c.req_owner_check {
            o.borrow_mut().push(Step {
                label: "감독자:요청의 주인을 확인하지 않고 처리".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("R1 낡은 일시정지 요청이 새 워커의 run 을 멈춤"),
            });
        }
        if c.req_gc {
            let mut t = *s;
            t[8] = 0;
            prog(
                "reconcile:주인(감독자)이 죽은 일시정지 요청을 지움".to_string(),
                t,
            );
        }
    }
    if lock == 0 {
        if run == P && w != 0 {
            let mut t = *s;
            t[1] = 0;
            t[2] = 0;
            if preq == 1 {
                t[8] = 2;
            }
            prog("reconcile:일시정지된 run 의 범위를 끝냄".to_string(), t);
        }
        if run == P && w == 0 && fz != 0 {
            let mut t = *s;
            t[3] = 0;
            prog("reconcile:빈 범위의 동결을 풂".to_string(), t);
        }
        if run == L && fz != 0 && ps == 0 {
            let mut t = *s;
            t[3] = 0;
            prog("reconcile:기록 없는 동결을 풂".to_string(), t);
        }
    }
    if rk == 0 && run == P {
        if w != 0 {
            let mut t = *s;
            t[7] = 1;
            env(
                "조정 A:paused 를 읽고 범위 종료를 하려다 멈춤".to_string(),
                t,
            );
        } else if fz != 0 {
            let mut t = *s;
            t[7] = 2;
            env(
                "조정 A:paused 이고 비었음을 읽고 동결 해제를 하려다 멈춤".to_string(),
                t,
            );
        }
    }
    if rk == 1 {
        if c.recheck_desired {
            if lock == 0 {
                if run == P {
                    let mut t = *s;
                    t[1] = 0;
                    t[2] = 0;
                    t[7] = 2;
                    if preq == 1 {
                        t[8] = 2;
                    }
                    env(
                        "조정 A:lock 아래에서 다시 읽음(여전히 paused) → 범위 종료, 다음은 동결 해제"
                            .to_string(),
                        t,
                    );
                } else {
                    let mut t = *s;
                    t[7] = 0;
                    env(
                        "조정 A:lock 아래에서 다시 읽으니 live → 그만둠".to_string(),
                        t,
                    );
                }
            }
        } else if run == L && w != 0 {
            o.borrow_mut().push(Step {
                label: "조정 A:다시 읽지 않고 범위 종료".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I7 낡은 조정이 재개된 run 의 워커를 끝냄"),
            });
        } else {
            let mut t = *s;
            t[1] = 0;
            t[2] = 0;
            t[7] = 2;
            if preq == 1 {
                t[8] = 2;
            }
            env("조정 A:다시 읽지 않고 범위 종료".to_string(), t);
        }
    }
    if rk == 2 {
        if c.recheck_desired && c.recheck_empty {
            if lock == 0 {
                if run == P && w == 0 {
                    let mut t = *s;
                    t[3] = 0;
                    t[7] = 0;
                    env(
                        "조정 A:lock 아래에서 paused 이고 비었음을 다시 확인 → 동결 해제"
                            .to_string(),
                        t,
                    );
                } else {
                    let mut t = *s;
                    t[7] = 0;
                    env(
                        "조정 A:lock 아래에서 다시 읽으니 전제가 달라짐 → 그만둠".to_string(),
                        t,
                    );
                }
            }
        } else if c.recheck_desired {
            if lock == 0 {
                if run == P {
                    let mut t = *s;
                    t[3] = 0;
                    t[7] = 0;
                    env("조정 A:desired 만 다시 읽고 동결 해제".to_string(), t);
                } else {
                    let mut t = *s;
                    t[7] = 0;
                    env("조정 A:live → 그만둠".to_string(), t);
                }
            }
        } else {
            let mut t = *s;
            t[3] = 0;
            t[7] = 0;
            env("조정 A:다시 읽지 않고 동결 해제".to_string(), t);
        }
    }
    o.into_inner()
}

fn sinks5(s: &State5) -> Vec<&'static str> {
    let [run, w, _sup, fz, lock, ps, _by, _rk, preq, _res] = *s;
    let mut bad = Vec::new();
    if ps != 0 || lock != 0 || fz != 0 || (run == P && w != 0) {
        bad.push("C");
    }
    if preq != 0 {
        bad.push("L1p");
    }
    bad
}

type State6 = [i32; 15];
const F6: [&str; 15] = [
    "gh", "ghp", "r1", "i1", "w1", "r2", "i2", "w2", "st", "rl", "pm", "dr", "sh", "r3", "i3",
];
const INIT6: State6 = [0, 0, L, 0, 1, N, 0, 0, 0, 0, 1, 0, 0, L, 0];

#[derive(Clone, Copy)]
struct Cfg6 {
    start_reads_hold: bool,
    drain: bool,
    spawn_gate: bool,
    role_gate: bool,
    clear_guard: bool,
    cancel_obligation: bool,
    reconcile_anyone: bool,
    clear_needs_drain: bool,
    obligation_covers_paused: bool,
    global_guard: bool,
}

impl Default for Cfg6 {
    fn default() -> Self {
        Self {
            start_reads_hold: true,
            drain: true,
            spawn_gate: true,
            role_gate: true,
            clear_guard: true,
            cancel_obligation: true,
            reconcile_anyone: true,
            clear_needs_drain: true,
            obligation_covers_paused: true,
            global_guard: true,
        }
    }
}

fn trans6(s: &State6, c: &Cfg6) -> Vec<Step<State6>> {
    let [gh, ghp, r1, i1, w1, r2, i2, w2, st, rl, pm, dr, sh, r3, i3] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let env = |lab: String, t: State6| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    };
    let prog = |lab: String, t: State6| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    };

    let runs3 = [(r1, i1), (r2, i2), (r3, i3)];
    let truly_unfulfilled = runs3
        .iter()
        .any(|&(rv, iv)| (rv == L || rv == P) && iv == 0);
    let live_unmarked = runs3
        .iter()
        .any(|&(rv, iv)| (rv == L || (rv == P && c.obligation_covers_paused)) && iv == 0);

    if r1 == L && i1 == 0 && gh == 0 {
        let mut t = *s;
        t[2] = P;
        t[4] = 0;
        env("user:af pause(r1)".to_string(), t);
    }
    if r1 == P && i1 == 0 && gh == 0 {
        let mut t = *s;
        t[2] = L;
        env("user:af resume(r1)".to_string(), t);
    }
    if gh == 0 && ghp == 0 {
        let mut t1 = *s;
        t1[0] = 1;
        t1[1] = 1;
        env("user:af hold --pause(hold.set 기록)".to_string(), t1);

        let mut t2 = *s;
        t2[0] = 2;
        t2[1] = 1;
        t2[12] = i32::from(st == 1);
        env("user:af hold --cancel(hold.set 기록)".to_string(), t2);
    }
    if ghp == 1 {
        if !c.drain {
            let mut t = *s;
            t[1] = 2;
            t[11] = 1;
            prog("hold:(저장소 lock 을 거치지 않고) 조정 시작".to_string(), t);
        } else if rl == 0 {
            let mut t = *s;
            t[1] = 2;
            t[11] = 1;
            prog(
                "hold:저장소 lock 을 한 번 잡았다 놓음(진행 중이던 최종 확인이 끝나기를 기다림)"
                    .to_string(),
                t,
            );
        }
    }
    if ghp == 2 {
        let mut t = *s;
        t[1] = 0;
        prog("hold:명령 끝".to_string(), t);
    }
    if ghp != 0 {
        let mut t = *s;
        t[1] = 0;
        env("crash:보류 명령".to_string(), t);
    }
    if gh != 0 {
        if c.clear_guard && gh == 2 && live_unmarked {
            env(
                "user:af hold --clear → 거절(표지 없는, 끝나지 않은 run 이 남음)".to_string(),
                *s,
            );
        } else if c.clear_needs_drain && gh == 2 && dr == 0 {
            env(
                "user:af hold --clear → 거절(이 보류의 drain 이 기록되지 않음)".to_string(),
                *s,
            );
        } else if gh == 2 && truly_unfulfilled {
            o.borrow_mut().push(Step {
                label: "user:af hold --clear".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("H4 취소 보류가 끝나지 않은 run 을 남긴 채 풀림"),
            });
        } else if ghp == 0 {
            let mut t = *s;
            t[0] = 0;
            t[11] = 0;
            env("user:af hold --clear".to_string(), t);
        }
    }
    if pm == 1 && st == 0 && r2 == N && rl == 0 {
        if c.start_reads_hold && gh != 0 {
            env(
                "af start:최종 확인에서 보류를 봄 → 거부(on_hold)".to_string(),
                *s,
            );
        } else {
            let mut t = *s;
            t[8] = 1;
            t[9] = 1;
            env("af start:최종 확인 통과(저장소 lock 을 쥠)".to_string(), t);
        }
    }
    if st == 1 {
        if gh != 0 && dr == 1 {
            o.borrow_mut().push(Step {
                label: "af start:genesis".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("H1 보류 명령이 저장소 lock 을 거친 뒤에 새 run 이 생김"),
            });
        } else if sh == 1 && gh == 0 {
            o.borrow_mut().push(Step {
                label: "af start:genesis".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "H4b 취소 보류가 풀린 뒤에, 그 보류 동안 진행 중이던 시작이 run 을 만듦",
                ),
            });
        } else {
            let mut t = *s;
            t[5] = L;
            t[8] = 0;
            t[9] = 0;
            t[12] = 0;
            prog("af start:genesis, 저장소 lock 해제".to_string(), t);
        }
        let mut t = *s;
        t[8] = 0;
        t[9] = 0;
        t[12] = 0;
        env("crash:starter".to_string(), t);
    }
    for (rn, w_ix, rv, wv, iv) in [("r1", 4usize, r1, w1, i1), ("r2", 7usize, r2, w2, i2)] {
        if rv == L && wv == 0 && iv == 0 {
            if gh != 0 && !c.spawn_gate {
                o.borrow_mut().push(Step {
                    label: format!("워커 붙이기({rn})"),
                    kind: StepKind::Env,
                    target: Outcome::Viol("H2 보류 중에 워커가 붙음"),
                });
            } else if gh == 0 {
                let mut t = *s;
                t[w_ix] = 1;
                env(format!("워커 붙이기({rn}, 게이트 통과)"), t);
            }
        }
        if wv != 0 {
            let mut t = *s;
            t[w_ix] = 0;
            env(format!("crash:worker({rn})"), t);
        }
    }
    if pm == 0 {
        if gh != 0 && !c.role_gate {
            o.borrow_mut().push(Step {
                label: "host:PM 을 다시 띄움".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("H5 보류 중에 PM 이 뜸"),
            });
        } else if gh == 0 {
            let mut t = *s;
            t[10] = 1;
            env("host:PM 을 다시 띄움(역할 게이트 통과)".to_string(), t);
        }
    } else {
        let mut t = *s;
        t[10] = 0;
        env("crash:PM".to_string(), t);
    }
    if c.reconcile_anyone || ghp != 0 {
        if gh != 0 && pm != 0 {
            let mut t = *s;
            t[10] = 0;
            prog("reconcile:PM 역할 범위를 끝냄".to_string(), t);
        }
        for (rn, r_ix, w_ix, i_ix, rv, wv, iv) in [
            ("r1", 2usize, 4usize, 3usize, r1, w1, i1),
            ("r2", 5usize, 7usize, 6usize, r2, w2, i2),
        ] {
            if wv != 0 && (gh != 0 || rv == A || iv != 0) {
                let mut t = *s;
                t[w_ix] = 0;
                prog(format!("reconcile:{rn} 의 범위를 끝냄"), t);
            }
            let owed = rv == L || (rv == P && c.obligation_covers_paused);
            if gh == 2 && owed && iv == 0 && c.cancel_obligation {
                let mut t = *s;
                t[i_ix] = 1;
                prog(
                    format!("reconcile:취소 보류의 이행 — {rn} 에 표지를 공개"),
                    t,
                );
            }
            if iv != 0 && (rv == L || rv == P) {
                let mut t = *s;
                t[r_ix] = A;
                prog(format!("reconcile:{rn} 의 표지를 원장으로 승격"), t);
            }
        }
        if gh != 0 && dr == 0 && ghp == 0 && rl == 0 && c.drain {
            let mut t = *s;
            t[11] = 1;
            prog(
                "reconcile:죽은 보류 명령의 drain 을 대신 함(저장소 lock 을 거치고 hold.drained 기록)"
                    .to_string(),
                t,
            );
        }
    }
    if (ghp != 0 || (c.reconcile_anyone && c.global_guard))
        && gh == 2
        && r3 == L
        && i3 == 0
        && c.cancel_obligation
    {
        let mut t = *s;
        t[14] = 1;
        prog(
            "전체 보류의 감시자:다른 저장소의 r3 에 표지를 공개".to_string(),
            t,
        );
    }
    if i3 != 0 && r3 == L {
        let mut t = *s;
        t[13] = A;
        prog(
            "reconcile(다른 저장소의 감시자):r3 의 표지를 승격".to_string(),
            t,
        );
    }
    o.into_inner()
}

fn sinks6(s: &State6) -> Vec<&'static str> {
    let [
        gh,
        ghp,
        r1,
        i1,
        w1,
        r2,
        i2,
        w2,
        st,
        _rl,
        pm,
        _dr,
        _sh,
        r3,
        i3,
    ] = *s;
    let mut bad = Vec::new();
    let has_c = ghp != 0 || st != 0 || (gh != 0 && (w1 != 0 || w2 != 0 || pm != 0));
    let has_h4 = gh == 2 && (r1 == L || r1 == P || r2 == L || r3 == L) && st == 0;
    let has_l1 = (i1 != 0 && (r1 == L || r1 == P)) || (i2 != 0 && r2 == L) || (i3 != 0 && r3 == L);
    if has_c {
        bad.push("C");
    }
    if has_h4 {
        bad.push("H4");
    }
    if has_l1 {
        bad.push("L1");
    }
    bad
}

type State7 = [i32; 11];
const F7: [&str; 11] = [
    "t", "tw", "ts", "tsup", "tl", "tc", "rep", "r", "rs", "rsup", "loc",
];
const INIT7: State7 = [0, 1, 0, 1, 0, 0, 0, 1, 0, 1, 0];

#[derive(Clone, Copy)]
struct Cfg7 {
    task_gate: bool,
    task_leaf: bool,
    verify_empty: bool,
    reconcile: bool,
    role_orphan: bool,
    runtasks_outside: bool,
    pause_cancels_tasks: bool,
}

impl Default for Cfg7 {
    fn default() -> Self {
        Self {
            task_gate: true,
            task_leaf: true,
            verify_empty: true,
            reconcile: true,
            role_orphan: true,
            runtasks_outside: true,
            pause_cancels_tasks: true,
        }
    }
}

fn trans7(s: &State7, c: &Cfg7) -> Vec<Step<State7>> {
    let [t, tw, ts, tsup, tl, tc, _rep, r, rs, rsup, loc] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let env = |lab: String, x: State7| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(x),
        });
    };
    let prog = |lab: String, x: State7| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(x),
        });
    };

    if tl == 0 {
        let mut x = *s;
        x[4] = 1;
        env(
            "af run-tasks:task 실행 요청을 냄(낡은 것일 수 있다)".to_string(),
            x,
        );
    }
    if t == 0 && tw == 0 && ts == 0 && tl == 0 && tc == 0 {
        if c.runtasks_outside {
            env(
                "워커 잎 안의 af run-tasks → 거부(forbidden_in_leaf)".to_string(),
                *s,
            );
        } else {
            let mut x = *s;
            x[1] = 1;
            x[3] = 1;
            x[10] = 1;
            env(
                "워커 잎 안의 af run-tasks 가 task 워커를 그 워커 잎에 띄움".to_string(),
                x,
            );
        }
    }
    if t == 0 && tw != 0 && tc == 0 {
        if c.pause_cancels_tasks {
            let mut x = *s;
            x[0] = 1;
            if loc != 1 {
                x[1] = 0;
                x[2] = 0;
                x[3] = 0;
            }
            env(
                "user:af pause/hold — lock 아래에서 attempt.cancelled 를 적고 task 잎을 끝냄"
                    .to_string(),
                x,
            );
        } else {
            o.borrow_mut().push(Step {
                label: "user:af pause/hold — 기록 없이 task 잎을 끝냄".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("T4 일시정지가 task attempt 를 실패(branch_failed)로 소모함"),
            });
        }
    }
    if tl == 1 {
        if c.task_gate && t == 1 {
            let mut x = *s;
            x[4] = 0;
            prog("task 게이트:거부(attempt_cancelled)".to_string(), x);
        } else if tw != 0 || ts != 0 {
            let mut x = *s;
            x[4] = 0;
            prog("task 게이트:거부(already_running)".to_string(), x);
        } else if t == 1 {
            o.borrow_mut().push(Step {
                label: "task 게이트 없음:실행".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("T1 취소된 attempt 의 워커가 다시 뜸"),
            });
        } else {
            let mut x = *s;
            x[1] = 1;
            x[3] = 1;
            x[4] = 0;
            x[10] = 0;
            prog("task 게이트:통과, 워커가 task 잎에 가입".to_string(), x);
        }
    }
    if tw != 0 {
        if ts == 0 {
            let mut x = *s;
            x[2] = 1;
            env("task 워커:setsid 자식 fork".to_string(), x);
        }
        let mut x = *s;
        x[1] = 0;
        env("crash:task 워커".to_string(), x);
    }
    if tsup != 0 {
        let mut x = *s;
        x[3] = 0;
        x[1] = 0;
        env("crash:task 감독자(PDEATHSIG 로 워커 종료)".to_string(), x);
        if tw == 0 {
            let mut x2 = *s;
            x2[3] = 0;
            x2[2] = 0;
            prog(
                "task 감독자:자식이 끝남 → 자기 잎을 끝내고 끝남".to_string(),
                x2,
            );
        }
    }
    if t == 0 && tc == 0 {
        let mut x = *s;
        x[5] = 1;
        env("user:af cancel --task".to_string(), x);
    }
    if tc == 1 {
        let mut x = *s;
        x[0] = 1;
        x[5] = 2;
        prog("cancel:lock 아래에서 attempt.cancelled 기록".to_string(), x);
    }
    if tc == 2 {
        if c.task_leaf && loc == 1 {
            let mut x = *s;
            x[5] = 3;
            prog(
                "cancel:task 잎에 cgroup.kill(워커는 그 잎에 없다. 아무도 죽지 않는다)".to_string(),
                x,
            );
        } else if c.task_leaf {
            let mut x = *s;
            x[1] = 0;
            x[2] = 0;
            x[3] = 0;
            x[5] = 3;
            prog("cancel:task 잎에 cgroup.kill".to_string(), x);
        } else {
            let mut x = *s;
            if tsup != 0 {
                x[1] = 0;
            }
            x[3] = 0;
            x[5] = 3;
            prog("cancel:(잎 없음) 감독자에게 신호만 요청".to_string(), x);
        }
    }
    if tc == 3 {
        let empty = tw == 0 && ts == 0;
        if c.verify_empty && c.task_leaf && loc == 1 && !empty {
            o.borrow_mut().push(Step {
                label: "cancel:task 잎이 비었음 → stopped:true".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("T3 잎이 비지 않았는데 stopped:true 를 냄"),
            });
        } else if c.verify_empty {
            let mut x = *s;
            x[5] = 0;
            x[6] = if empty { 1 } else { 2 };
            prog(
                format!(
                    "cancel:잎이 {} → stopped:{}",
                    if empty { "비었음" } else { "안 비었음" },
                    if empty { "true" } else { "false" }
                ),
                x,
            );
        } else if empty {
            let mut x = *s;
            x[5] = 0;
            x[6] = 1;
            prog("cancel:stopped:true".to_string(), x);
        } else {
            o.borrow_mut().push(Step {
                label: "cancel:확인 없이 stopped:true".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("T3 잎이 비지 않았는데 stopped:true 를 냄"),
            });
        }
    }
    if tc != 0 {
        let mut x = *s;
        x[5] = 0;
        env("crash:cancel 명령".to_string(), x);
    }
    if c.reconcile && t == 1 && (tw != 0 || ts != 0) && tc == 0 && loc == 0 {
        let mut x = *s;
        x[1] = 0;
        x[2] = 0;
        x[3] = 0;
        prog("reconcile:취소된 attempt 의 task 잎을 끝냄".to_string(), x);
    }
    if r != 0 {
        if rs == 0 {
            let mut x = *s;
            x[8] = 1;
            env("역할 세션:setsid 자식 fork".to_string(), x);
        }
        let mut x = *s;
        x[7] = 0;
        x[8] = 0;
        x[9] = 0;
        env(
            "user/hold:역할 범위를 끝냄(중단은 이것 하나다)".to_string(),
            x,
        );
    }
    if rsup != 0 {
        let mut x = *s;
        x[9] = 0;
        x[7] = 0;
        env("crash:역할 감독자".to_string(), x);
    }
    if r == 0 && rsup == 0 && rs == 0 {
        let mut x = *s;
        x[7] = 1;
        x[9] = 1;
        env("host:역할 세션을 다시 띄움".to_string(), x);
    }
    if c.role_orphan && rsup == 0 && (r != 0 || rs != 0) {
        let mut x = *s;
        x[7] = 0;
        x[8] = 0;
        prog("reconcile:감독자가 죽은 역할 범위를 끝냄".to_string(), x);
    }
    o.into_inner()
}

fn sinks7(s: &State7) -> Vec<&'static str> {
    let [t, tw, ts, _tsup, tl, tc, _rep, r, rs, rsup, _loc] = *s;
    let mut bad = Vec::new();
    if tc != 0 || tl != 0 {
        bad.push("C");
    }
    if t == 1 && (tw != 0 || ts != 0) {
        bad.push("T2");
    }
    if rsup == 0 && (r != 0 || rs != 0) {
        bad.push("C");
    }
    bad
}

type State8 = [i32; 8];
const F8: [&str; 8] = ["run", "intent", "oc", "vd", "ab", "jn", "cv", "sc"];
const INIT8: State8 = [L, 0, 0, 0, 0, 0, 0, 1];

#[derive(Clone, Copy)]
struct Cfg8 {
    control_in_scope: bool,
    reconcile: bool,
    empty_under_lock: bool,
    post_join_recheck: bool,
}

impl Default for Cfg8 {
    fn default() -> Self {
        Self {
            control_in_scope: true,
            reconcile: true,
            empty_under_lock: true,
            post_join_recheck: true,
        }
    }
}

fn trans8(s: &State8, c: &Cfg8) -> Vec<Step<State8>> {
    let [run, intent, oc, vd, ab, jn, cv, sc] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let env = |lab: String, x: State8| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(x),
        });
    };
    let prog = |lab: String, x: State8| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(x),
        });
    };

    if run == L && intent == 0 && oc == 0 && jn == 0 {
        let mut x = *s;
        x[2] = 1;
        env(
            if c.control_in_scope {
                "outside:af continue 가 게이트를 지나 control 잎에 가입하고 provision 시작"
            } else {
                "outside:af continue 가 범위 밖에서 provision 시작"
            }
            .to_string(),
            x,
        );
        if c.control_in_scope {
            let mut x2 = *s;
            x2[5] = 1;
            env(
                "outside:af continue 가 run lock 아래 검사를 지나고 가입 직전에 멈춤(lock 을 쥔 채)"
                    .to_string(),
                x2,
            );
        }
    }
    if jn == 1 {
        let stop = intent == 1 || run == A;
        if sc == 0 {
            o.borrow_mut().push(Step {
                label: "outside:깨어나 조정이 지운 범위를 다시 만들고 control 잎에 가입".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "O1 조정이 '비었다'로 범위를 지운 뒤에 가입이 일어남(범위 run-<run> 이 다시 생김)",
                ),
            });
        } else if !stop {
            let mut x = *s;
            x[5] = 0;
            x[2] = 1;
            env(
                "outside:깨어나 control 잎에 가입하고 같은 lock 아래에서 다시 봄(통과). lock 을 놓고 provision 시작"
                    .to_string(),
                x,
            );
        } else if c.post_join_recheck {
            let mut x = *s;
            x[5] = 0;
            env(
                "outside:깨어나 control 잎에 가입하고 같은 lock 아래에서 다시 봄(표지) → 거부(종료 코드 2). 자기 잎을 지우고 lock 을 놓음"
                    .to_string(),
                x,
            );
        } else {
            o.borrow_mut().push(Step {
                label: "outside:깨어나 control 잎에 가입하고 재검사 없이 provision 시작"
                    .to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I3 표지가 있는데 가입한 af 가 재검사 없이 일을 시작함"),
            });
        }
        if c.reconcile && c.empty_under_lock && intent == 1 {
            let mut x = *s;
            x[5] = 0;
            prog(
                "reconcile:run lock 을 5초 기다린 뒤 멈춘 보유자를 커널 증거로 끝냄".to_string(),
                x,
            );
        }
    }
    if oc == 1 {
        let mut x = *s;
        x[3] = 1;
        env("outside:verify 디렉터리·캐시를 만듦".to_string(), x);
        env("outside:멈춤(아무도 깨우지 않는다)".to_string(), *s);
        if run == L {
            let mut x2 = *s;
            x2[2] = 0;
            env("outside:끝남".to_string(), x2);
        }
    }
    if run == L && ab == 0 {
        let mut x = *s;
        x[4] = 1;
        env("user:af abort".to_string(), x);
    }
    if ab == 1 {
        let mut x = *s;
        x[1] = 1;
        x[4] = 2;
        prog("abort:표지 공개".to_string(), x);
    }
    if ab == 2 {
        let mut x = *s;
        if c.control_in_scope {
            x[2] = 0;
        }
        x[4] = 3;
        prog("abort:범위 cgroup.kill".to_string(), x);
    }
    if ab == 3 {
        if jn == 0 {
            let mut x = *s;
            x[0] = A;
            x[4] = 0;
            prog("abort:run lock 아래에서 run.aborted 기록".to_string(), x);
        } else if c.empty_under_lock {
            let mut x = *s;
            x[5] = 0;
            prog(
                "abort:run lock 을 5초 기다린 뒤 멈춘 보유자를 커널 증거로 끝냄".to_string(),
                x,
            );
        } else {
            let mut x = *s;
            x[4] = 0;
            prog(
                "abort:(변이) 보유자를 끝내지 못해 lock 을 못 잡음. 기록 없이 종료 코드 4"
                    .to_string(),
                x,
            );
        }
    }
    if ab != 0 {
        let mut x = *s;
        x[4] = 0;
        env("crash:abort".to_string(), x);
    }
    if c.reconcile {
        if intent == 1 && run == L && ab == 0 && jn == 0 {
            let mut x = *s;
            x[0] = A;
            if c.control_in_scope {
                x[2] = 0;
            }
            prog("reconcile:범위를 끝내고 표지를 승격".to_string(), x);
        }
        if intent == 1 && run == L && ab == 0 && jn == 1 && sc == 1 && !c.empty_under_lock {
            let mut x = *s;
            x[3] = 0;
            x[7] = 0;
            prog(
                "reconcile:(변이) lock 을 못 잡았는데 lock 없이 본 populated 0 으로 정리하고 범위를 지움"
                    .to_string(),
                x,
            );
        }
        if run == A && cv == 0 && oc == 1 && c.control_in_scope {
            let mut x = *s;
            x[2] = 0;
            prog("reconcile:(lock 아래에서) 범위를 다시 끝냄".to_string(), x);
        }
        if run == A && cv == 0 && vd == 1 && (oc == 0 || !c.control_in_scope) {
            let mut x = *s;
            x[3] = 0;
            prog(
                "reconcile:범위가 빈 것을 확인하고 verify 디렉터리를 지움".to_string(),
                x,
            );
        }
        if run == A && cv == 0 && vd == 0 && (oc == 0 || !c.control_in_scope) {
            let mut x = *s;
            x[6] = 1;
            x[7] = 0;
            prog(
                "reconcile:빈 잎과 범위를 지우고 정리를 마침(수렴)".to_string(),
                x,
            );
        }
    }
    o.into_inner()
}

fn sinks8(s: &State8) -> Vec<&'static str> {
    let [run, intent, oc, vd, ab, jn, _cv, sc] = *s;
    let mut bad = Vec::new();
    if ab != 0 {
        bad.push("C");
    }
    if run == A && (oc != 0 || vd != 0 || jn != 0 || sc != 0) {
        bad.push("O1");
    }
    if intent == 1 && run != A {
        bad.push("L1");
    }
    bad
}

type State9 = [i32; 6];
const F9: [&str; 6] = ["v", "d", "ack", "led", "cmd", "boot"];
const INIT9: State9 = [0, 0, 0, 0, 0, 1];

#[derive(Clone, Copy)]
struct Cfg9 {
    fsync_before_ack: bool,
    reconcile: bool,
}

impl Default for Cfg9 {
    fn default() -> Self {
        Self {
            fsync_before_ack: true,
            reconcile: true,
        }
    }
}

fn trans9(s: &State9, c: &Cfg9) -> Vec<Step<State9>> {
    let [v, d, ack, led, cmd, boot] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let env = |lab: String, x: State9| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(x),
        });
    };
    let prog = |lab: String, x: State9| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(x),
        });
    };

    if cmd == 0 && v == 0 {
        let mut x = *s;
        x[4] = 1;
        env("user:af abort".to_string(), x);
    }
    if cmd == 1 {
        let mut x = *s;
        x[0] = 1;
        x[4] = 2;
        prog(
            "abort:commit gate 아래에서 link() 로 표지 공개".to_string(),
            x,
        );
    }
    if cmd == 2 {
        if c.fsync_before_ack {
            let mut x = *s;
            x[1] = 1;
            x[4] = 3;
            prog("abort:같은 gate 아래에서 디렉터리 fsync".to_string(), x);
        } else {
            let mut x = *s;
            x[2] = 1;
            x[4] = 4;
            prog(
                "abort:(6.1판) link 직후를 접수로 보고 다음 단계로 감".to_string(),
                x,
            );
        }
    }
    if cmd == 3 {
        let mut x = *s;
        x[2] = 1;
        x[4] = 0;
        prog("abort:접수됨. 종료 코드 0 또는 4".to_string(), x);
    }
    if cmd == 4 {
        let mut x = *s;
        x[1] = 1;
        x[4] = 0;
        prog("abort:나중에 디렉터리 fsync".to_string(), x);
    }
    if cmd != 0 {
        let mut x = *s;
        x[4] = 0;
        env("crash:중단 명령".to_string(), x);
    }
    if boot > 0 {
        if ack == 1 && d == 0 && led == 0 {
            o.borrow_mut().push(Step {
                label: "전원 장애".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("D1 접수를 보고한 취소가 재부팅 뒤에 사라짐"),
            });
        } else {
            let mut x = *s;
            if d == 0 {
                x[0] = 0;
            }
            x[4] = 0;
            x[5] = boot - 1;
            env(
                "전원 장애:모든 프로세스가 죽고, 내려가지 않은 표지는 사라진다".to_string(),
                x,
            );
        }
    }
    if c.reconcile && v == 1 && led == 0 && cmd == 0 {
        let mut x = *s;
        x[3] = 1;
        x[1] = 1;
        prog(
            "reconcile:표지를 원장으로 승격(덧붙이기가 디렉터리를 fsync 한다)".to_string(),
            x,
        );
    }
    o.into_inner()
}

fn sinks9(s: &State9) -> Vec<&'static str> {
    let [v, _d, _ack, led, cmd, _boot] = *s;
    let mut bad = Vec::new();
    if cmd != 0 {
        bad.push("C");
    }
    if v == 1 && led == 0 {
        bad.push("L1");
    }
    bad
}

type State10 = [i32; 6];
const F10: [&str; 6] = ["w1", "s1", "w2", "s2", "g", "rc"];
const INIT10: State10 = [1, 1, 0, 0, 0, 1];

#[derive(Clone, Copy)]
struct Cfg10 {
    gate_sees_live_sup: bool,
    sup_identity: bool,
}

impl Default for Cfg10 {
    fn default() -> Self {
        Self {
            gate_sees_live_sup: true,
            sup_identity: true,
        }
    }
}

fn trans10(s: &State10, c: &Cfg10) -> Vec<Step<State10>> {
    let [w1, s1, w2, s2, g, rc] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let env = |lab: String, x: State10| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(x),
        });
    };
    let prog = |lab: String, x: State10| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(x),
        });
    };

    if w1 != 0 {
        let mut x = *s;
        x[0] = 0;
        env("이전 워커가 끝남".to_string(), x);
    }
    if s1 == 1 {
        let mut x = *s;
        x[1] = 0;
        x[0] = 0;
        env(
            "crash:이전 감독자(PDEATHSIG 로 워커도 끝난다)".to_string(),
            x,
        );
        if w1 == 0 {
            let mut x2 = *s;
            x2[1] = 2;
            prog("이전 감독자:자식이 끝난 것을 봄".to_string(), x2);
        }
    }
    if s1 == 2 {
        let mut x = *s;
        x[1] = 0;
        env("crash:이전 감독자".to_string(), x);
        if c.sup_identity && rc != 1 {
            let mut x2 = *s;
            x2[1] = 0;
            prog(
                "이전 감독자:run lock 아래에서 영수증이 자기 것이 아님을 보고 손대지 않고 끝남"
                    .to_string(),
                x2,
            );
        } else if w2 == 1 {
            o.borrow_mut().push(Step {
                label: "이전 감독자:자기 잎(이름이 같다)을 cgroup.kill".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I7 이전 감독자가 같은 이름의 잎에 붙은 새 워커를 끝냄"),
            });
        } else {
            let mut x2 = *s;
            x2[1] = 0;
            if rc == 1 {
                x2[5] = 0;
            }
            prog(
                "이전 감독자:run lock 아래에서 자기 잎을 끝내고 영수증을 지우고 끝남".to_string(),
                x2,
            );
        }
    }
    if g == 0 && w2 == 0 && s2 == 0 {
        let mut x = *s;
        x[4] = 1;
        env(
            "host/사람:같은 attempt 에 워커를 다시 붙이려 함".to_string(),
            x,
        );
    }
    if g == 1 {
        if w1 == 1 {
            let mut x = *s;
            x[4] = 0;
            prog(
                "게이트:구성원이 있다 → 거부(already_running)".to_string(),
                x,
            );
        } else if c.gate_sees_live_sup && s1 != 0 && rc == 1 {
            let mut x = *s;
            x[4] = 0;
            prog(
                "게이트:영수증의 감독자가 살아 있다 → 거부(already_running)".to_string(),
                x,
            );
        } else {
            let mut x = *s;
            x[4] = 0;
            x[2] = 1;
            x[3] = 1;
            x[5] = 2;
            prog(
                "게이트:통과. 같은 이름의 잎을 다시 쓰고 영수증을 새로 씀".to_string(),
                x,
            );
        }
    }
    if w2 != 0 {
        let mut x = *s;
        x[2] = 0;
        env("새 워커가 끝남".to_string(), x);
    }
    if s2 == 1 {
        let mut x = *s;
        x[3] = 0;
        x[2] = 0;
        if rc == 2 {
            x[5] = 0;
        }
        env("crash:새 감독자".to_string(), x);
        if w2 == 0 {
            let mut x2 = *s;
            x2[3] = 0;
            if rc == 2 {
                x2[5] = 0;
            }
            prog("새 감독자:자식이 끝남 → 정리하고 끝남".to_string(), x2);
        }
    }
    o.into_inner()
}

fn sinks10(s: &State10) -> Vec<&'static str> {
    let [_w1, s1, _w2, _s2, g, _rc] = *s;
    if g != 0 || s1 == 2 {
        vec!["C"]
    } else {
        Vec::new()
    }
}

type State11 = [i32; 3];
const F11: [&str; 3] = ["who", "ch", "st"];
const INIT11: State11 = [0, 0, 0];

#[derive(Clone, Copy)]
struct Cfg11 {
    pin_verb_guard: bool,
    pin_write_guard: bool,
    apply_human_only: bool,
    error_fail_closed: bool,
    run_hole: bool,
}

impl Default for Cfg11 {
    fn default() -> Self {
        Self {
            pin_verb_guard: true,
            pin_write_guard: true,
            apply_human_only: true,
            error_fail_closed: true,
            run_hole: true,
        }
    }
}

fn trans11(s: &State11, c: &Cfg11) -> Vec<Step<State11>> {
    let [who, ch, st] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let env = |lab: String, x: State11| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(x),
        });
    };
    let prog = |lab: String, x: State11| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(x),
        });
    };
    let idle: State11 = [0, 0, 0];

    if st == 0 {
        env("사람:범위 밖에서 staging 동사".to_string(), [1, 1, 1]);
        env("사람:범위 밖에서 적용 동사".to_string(), [1, 2, 1]);
        for (w, name) in [
            (2, "워커 잎"),
            (3, "control 잎·시작 범위"),
            (4, "역할 범위"),
            (5, "범위 판정 실패"),
        ] {
            env(format!("{name}:staging 동사"), [w, 1, 1]);
            env(format!("{name}:적용 동사"), [w, 2, 1]);
        }
        env("워커 잎:pin 입력 파일을 직접 씀".to_string(), [2, 3, 2]);
        env(
            "워커 잎:af continue 가 자기 run 디렉터리에 씀".to_string(),
            [2, 4, 2],
        );
    }
    if st == 1 {
        let seen_in = (who == 2 || who == 3 || who == 4) || (who == 5 && c.error_fail_closed);
        let as_human = who == 1 || (who == 5 && !c.error_fail_closed);
        if seen_in && c.pin_verb_guard {
            let code = if who == 4 {
                "forbidden_role"
            } else {
                "forbidden_in_leaf"
            };
            prog(
                format!("동사 게이트:범위 안 → 거부(종료 코드 2, {code}). 쓴 것 없음"),
                idle,
            );
        } else if ch == 2 && !as_human && c.apply_human_only {
            prog(
                "적용 층:사람 주체가 아님 → 거부(종료 코드 2). 쓴 것 없음".to_string(),
                idle,
            );
        } else {
            prog("동사 게이트:통과".to_string(), [who, ch, 2]);
        }
    }
    if st == 2 {
        if ch == 4 {
            if c.pin_write_guard && !c.run_hole {
                o.borrow_mut().push(Step {
                    label: "쓰기 차단:자기 run 디렉터리까지 막음".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::Viol("N2 범위 안의 af 가 자기 run 디렉터리에 쓰지 못함"),
                });
            }
            prog("af:자기 run 디렉터리의 쓰기가 끝남".to_string(), idle);
        } else if who == 1 {
            prog("af:사람의 동사가 pin 입력을 바꾸고 끝남".to_string(), idle);
        } else if who == 2 && c.pin_write_guard {
            prog(
                "쓰기 차단:워커 잎의 쓰기가 거부됨. 바뀐 것 없이 끝남".to_string(),
                idle,
            );
        } else {
            o.borrow_mut().push(Step {
                label: "pin 입력이 바뀜".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(if ch == 2 {
                    "N1a 범위 안의 호출자가 적용 동사로 선언 파일을 바꿈"
                } else {
                    "N1 범위 안의 호출자가 다음 run 의 pin 입력을 바꿈"
                }),
            });
            prog("(변이) 쓰기가 끝남".to_string(), idle);
        }
    }
    o.into_inner()
}

fn sinks11(s: &State11) -> Vec<&'static str> {
    if s[2] != 0 { vec!["C"] } else { Vec::new() }
}

struct Suite<'a, S, C, Tr, Sk> {
    title: &'a str,
    init: S,
    base: C,
    names: &'a [&'a str],
    props: &'a [&'a str],
    muts: Vec<(C, &'a str)>,
    overlaps: Vec<(C, &'a str)>,
    tr: Tr,
    sinks: Sk,
}

fn run_suite<S, C, Tr, Sk>(ok: &mut bool, tr_flag: bool, suite: Suite<'_, S, C, Tr, Sk>)
where
    S: Clone + Eq + std::hash::Hash + AsRef<[i32]>,
    C: Copy,
    Tr: Fn(&S, &C) -> Vec<Step<S>>,
    Sk: Fn(&S) -> Vec<&'static str>,
{
    let Suite {
        title,
        init,
        base,
        names,
        props,
        muts,
        overlaps,
        tr,
        sinks,
    } = suite;
    println!("== {title} ==");
    let base_res = explore(
        init.clone(),
        &base,
        tr_flag,
        &tr,
        &sinks,
        None::<fn(&S) -> &'static str>,
        None::<fn(&S) -> bool>,
    );
    *ok &= report(
        "설계(모든 장치 켬)",
        &base_res,
        names,
        true,
        Some(props),
        true,
    );
    for (cfg, name) in overlaps {
        let res = explore(
            init.clone(),
            &cfg,
            tr_flag,
            &tr,
            &sinks,
            None::<fn(&S) -> &'static str>,
            None::<fn(&S) -> bool>,
        );
        *ok &= report(name, &res, names, true, None, true);
    }
    let mut n = 0;
    let total = muts.len();
    for (cfg, name) in muts {
        let res = explore(
            init.clone(),
            &cfg,
            tr_flag,
            &tr,
            &sinks,
            None::<fn(&S) -> &'static str>,
            None::<fn(&S) -> bool>,
        );
        let good = report(name, &res, names, false, None, tr_flag);
        if good {
            n += 1;
        }
        *ok &= good;
    }
    println!("변이 검출: {n} / {total}");
    println!();
}

fn main() -> ExitCode {
    let mut ok = true;
    let tr = std::env::args().any(|a| a == "--trace");

    run_suite(
        &mut ok,
        tr,
        Suite {
            title: "모델 5: 일시정지의 세대와 낡은 조정, 잎 안에서 부른 일시정지 요청",
            init: INIT5,
            base: Cfg5::default(),
            names: &F5,
            props: &["I7", "I1b", "R1", "C", "L1p"],
            muts: vec![
                (
                    Cfg5 {
                        recheck_desired: false,
                        recheck_empty: false,
                        ..Cfg5::default()
                    },
                    "낡은 조정이 lock 아래에서 다시 읽지 않음",
                ),
                (
                    Cfg5 {
                        recheck_empty: false,
                        ..Cfg5::default()
                    },
                    "동결 해제 전에 '비었음'을 다시 확인하지 않음(desired 만 다시 읽음)",
                ),
                (
                    Cfg5 {
                        req_owner_check: false,
                        ..Cfg5::default()
                    },
                    "일시정지 요청의 주인(감독자)을 확인하지 않음",
                ),
                (
                    Cfg5 {
                        req_gc: false,
                        ..Cfg5::default()
                    },
                    "주인이 죽은 일시정지 요청을 지우지 않음",
                ),
                (
                    Cfg5 {
                        sup_handles_req: false,
                        ..Cfg5::default()
                    },
                    "감독자가 일시정지 요청을 보지 않음",
                ),
            ],
            overlaps: vec![],
            tr: trans5,
            sinks: sinks5,
        },
    );

    run_suite(
        &mut ok,
        tr,
        Suite {
            title: "모델 6: 보류(취소 보류의 이행, 전체 보류와 genesis, 역할 세션)",
            init: INIT6,
            base: Cfg6::default(),
            names: &F6,
            props: &["H1", "H2", "H4", "H4b", "H5", "C", "L1"],
            muts: vec![
                (
                    Cfg6 {
                        start_reads_hold: false,
                        ..Cfg6::default()
                    },
                    "af start 의 최종 확인이 보류를 읽지 않음",
                ),
                (
                    Cfg6 {
                        drain: false,
                        ..Cfg6::default()
                    },
                    "보류 명령이 저장소 lock 을 거치지 않음",
                ),
                (
                    Cfg6 {
                        spawn_gate: false,
                        ..Cfg6::default()
                    },
                    "실행 게이트가 보류를 보지 않음",
                ),
                (
                    Cfg6 {
                        role_gate: false,
                        ..Cfg6::default()
                    },
                    "역할 게이트가 보류를 보지 않음",
                ),
                (
                    Cfg6 {
                        clear_guard: false,
                        ..Cfg6::default()
                    },
                    "hold --clear 가 미이행 취소를 확인하지 않음",
                ),
                (
                    Cfg6 {
                        cancel_obligation: false,
                        ..Cfg6::default()
                    },
                    "조정이 취소 보류를 이행하지 않음(일시정지처럼 복구)",
                ),
                (
                    Cfg6 {
                        reconcile_anyone: false,
                        ..Cfg6::default()
                    },
                    "조정을 보류 명령만 함",
                ),
                (
                    Cfg6 {
                        clear_needs_drain: false,
                        ..Cfg6::default()
                    },
                    "7판: 취소 보류의 --clear 가 drain 의 기록을 확인하지 않음",
                ),
                (
                    Cfg6 {
                        obligation_covers_paused: false,
                        ..Cfg6::default()
                    },
                    "7판: 취소 보류의 의무가 일시정지된 run 에 미치지 않음",
                ),
                (
                    Cfg6 {
                        global_guard: false,
                        ..Cfg6::default()
                    },
                    "7판: 전체 보류의 감시자 없음(후속 호출이 자기 저장소만 봄)",
                ),
            ],
            overlaps: vec![],
            tr: trans6,
            sinks: sinks6,
        },
    );

    run_suite(
        &mut ok,
        tr,
        Suite {
            title: "모델 7: managed task 의 취소와 역할 세션",
            init: INIT7,
            base: Cfg7::default(),
            names: &F7,
            props: &["T1", "T2", "T3", "T4", "C"],
            muts: vec![
                (
                    Cfg7 {
                        task_gate: false,
                        ..Cfg7::default()
                    },
                    "task 게이트가 attempt.cancelled 를 보지 않음",
                ),
                (
                    Cfg7 {
                        task_leaf: false,
                        reconcile: false,
                        ..Cfg7::default()
                    },
                    "task 잎 없음(기준 코드: 감독자에게 신호만 요청)",
                ),
                (
                    Cfg7 {
                        task_leaf: false,
                        verify_empty: false,
                        ..Cfg7::default()
                    },
                    "잎 없이, 빈 것을 확인하지 않고 stopped:true",
                ),
                (
                    Cfg7 {
                        reconcile: false,
                        ..Cfg7::default()
                    },
                    "취소된 task 잎의 조정 없음(cancel 명령이 기록 뒤에 죽으면 남는다)",
                ),
                (
                    Cfg7 {
                        role_orphan: false,
                        ..Cfg7::default()
                    },
                    "감독자가 죽은 역할 범위를 끝내지 않음",
                ),
                (
                    Cfg7 {
                        runtasks_outside: false,
                        ..Cfg7::default()
                    },
                    "7판: 워커 잎 안의 run-tasks 를 허용(task 워커가 task 잎 밖에 뜬다)",
                ),
                (
                    Cfg7 {
                        pause_cancels_tasks: false,
                        ..Cfg7::default()
                    },
                    "7판: 일시정지·보류가 attempt.cancelled 없이 task 잎을 끝냄",
                ),
            ],
            overlaps: vec![],
            tr: trans7,
            sinks: sinks7,
        },
    );

    run_suite(
        &mut ok,
        tr,
        Suite {
            title: "모델 8: 범위 밖의 제어 프로세스",
            init: INIT8,
            base: Cfg8::default(),
            names: &F8,
            props: &["O1", "I3", "C", "L1"],
            muts: vec![
                (
                    Cfg8 {
                        control_in_scope: false,
                        ..Cfg8::default()
                    },
                    "제어 프로세스가 범위에 들어가지 않음(5판까지의 명세)",
                ),
                (
                    Cfg8 {
                        reconcile: false,
                        ..Cfg8::default()
                    },
                    "조정 없음",
                ),
                (
                    Cfg8 {
                        empty_under_lock: false,
                        ..Cfg8::default()
                    },
                    "7판: 조정이 run lock 없이 '비었다'를 확인함(가입 직전의 제어 프로세스를 놓친다)",
                ),
                (
                    Cfg8 {
                        post_join_recheck: false,
                        ..Cfg8::default()
                    },
                    "설계 변경 #63: 가입한 뒤 같은 lock 아래에서 표지를 다시 보지 않음",
                ),
            ],
            overlaps: vec![],
            tr: trans8,
            sinks: sinks8,
        },
    );

    run_suite(
        &mut ok,
        tr,
        Suite {
            title: "모델 9: 표지의 내구성(전원 장애)",
            init: INIT9,
            base: Cfg9::default(),
            names: &F9,
            props: &["D1", "C", "L1"],
            muts: vec![
                (
                    Cfg9 {
                        fsync_before_ack: false,
                        ..Cfg9::default()
                    },
                    "디렉터리 fsync 전에 접수를 보고함(6.1판)",
                ),
                (
                    Cfg9 {
                        reconcile: false,
                        ..Cfg9::default()
                    },
                    "조정 없음",
                ),
            ],
            overlaps: vec![],
            tr: trans9,
            sinks: sinks9,
        },
    );

    run_suite(
        &mut ok,
        tr,
        Suite {
            title: "모델 10: 이전 감독자와 같은 이름의 잎에 붙은 새 워커",
            init: INIT10,
            base: Cfg10::default(),
            names: &F10,
            props: &["I7", "C"],
            muts: vec![(
                Cfg10 {
                    gate_sees_live_sup: false,
                    sup_identity: false,
                },
                "게이트도 감독자도 영수증의 주인을 보지 않음(6.1판)",
            )],
            overlaps: vec![
                (
                    Cfg10 {
                        gate_sees_live_sup: false,
                        ..Cfg10::default()
                    },
                    "겹침: 게이트가 살아 있는 감독자를 보지 않음(감독자의 주인 확인이 덮는다)",
                ),
                (
                    Cfg10 {
                        sup_identity: false,
                        ..Cfg10::default()
                    },
                    "겹침: 감독자가 영수증의 주인을 확인하지 않음(게이트가 덮는다)",
                ),
            ],
            tr: trans10,
            sinks: sinks10,
        },
    );

    run_suite(
        &mut ok,
        tr,
        Suite {
            title: "모델 11: 범위 안의 호출자와 다음 run 의 pin 입력",
            init: INIT11,
            base: Cfg11::default(),
            names: &F11,
            props: &["N1", "N1a", "N2", "C"],
            muts: vec![
                (
                    Cfg11 {
                        pin_verb_guard: false,
                        ..Cfg11::default()
                    },
                    "DC-1a: 범위 안의 쓰기 동사를 거부하지 않음",
                ),
                (
                    Cfg11 {
                        pin_write_guard: false,
                        ..Cfg11::default()
                    },
                    "DC-1b(M7 G7 전제): 워커 잎에 pin 입력 직접 쓰기 차단 없음",
                ),
                (
                    Cfg11 {
                        error_fail_closed: false,
                        ..Cfg11::default()
                    },
                    "DC-1a: 범위 판정의 근거가 없으면 범위 밖으로 봄",
                ),
                (
                    Cfg11 {
                        pin_verb_guard: false,
                        apply_human_only: false,
                        ..Cfg11::default()
                    },
                    "DC-1a: 동사 게이트도 적용 층의 사람 확인도 없음",
                ),
                (
                    Cfg11 {
                        run_hole: false,
                        ..Cfg11::default()
                    },
                    "DC-1b(M7 G7 전제): 쓰기 차단이 자기 run 디렉터리까지 막음",
                ),
            ],
            overlaps: vec![(
                Cfg11 {
                    apply_human_only: false,
                    ..Cfg11::default()
                },
                "겹침: 적용 층이 사람 주체를 요구하지 않음(DC-1a 동사 게이트가 덮는다)",
            )],
            tr: trans11,
            sinks: sinks11,
        },
    );

    ok &= d22_gates::check(tr);
    println!();
    println!(
        "결과: {}",
        if ok {
            "기대대로"
        } else {
            "기대와 다른 항목 있음"
        }
    );
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
