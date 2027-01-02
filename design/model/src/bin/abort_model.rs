#[path = "abort_model/agy_cancel_permission.rs"]
mod agy_cancel_permission;
#[path = "abort_model/bounded_repair.rs"]
mod bounded_repair;
#[path = "abort_model/d22_orchestration.rs"]
mod d22_orchestration;
#[path = "abort_model/effect_send.rs"]
mod effect_send;
#[path = "abort_model/encrypted_remote.rs"]
mod encrypted_remote;
#[path = "abort_model/estop_retirement.rs"]
mod estop_retirement;
#[path = "abort_model/grok_acp_cancel.rs"]
mod grok_acp_cancel;
#[path = "abort_model/parallel.rs"]
mod parallel;
#[path = "abort_model/session_stop.rs"]
mod session_stop;
#[path = "abort_model/stop_check.rs"]
mod stop_check;
#[path = "abort_model/subagent.rs"]
mod subagent;
#[path = "abort_model/team_stop.rs"]
mod team_stop;
#[path = "abort_model/web_stop.rs"]
mod web_stop;
#[path = "abort_model/workflow_cancel_abort.rs"]
mod workflow_cancel_abort;
#[path = "abort_model/workflow_trial_stop.rs"]
mod workflow_trial_stop;

use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const L: i32 = 0;
const P: i32 = 1;
const A: i32 = 2;
const D: i32 = 3;
const N: i32 = 3;
const MAXATT: i32 = 3;

type State1 = [i32; 21];
const F1: [&str; 21] = [
    "run", "att", "intent", "want", "ck", "pc", "guard", "worker", "sup", "hosted", "gate",
    "stray", "frozen", "lock", "res", "host", "launch", "oc", "adm", "dc", "rk",
];
const INIT1: State1 = [
    L, 1, 0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0,
];

#[derive(Clone, Copy)]
struct Cfg1 {
    spawn_gate: bool,
    attempt_check: bool,
    single_check: bool,
    cgroup: bool,
    intent: bool,
    owner_evidence: bool,
    guard: bool,
    followup: bool,
    sweep_handover: bool,
    control_leaf: bool,
    busy_not_failure: bool,
    refusal_not_failure: bool,
    thaw: bool,
    freeze: bool,
    frozen_wait: bool,
    live_orphan: bool,
    die_with_host: bool,
    holder_deadline: bool,
    gate_recheck: bool,
    pdeathsig: bool,
    gate_intent_check: bool,
    commit_gate: bool,
    recheck_under_lock: bool,
    sup_watch: bool,
    guard_waits: bool,
    kill_only_leaf: bool,
    immortal: bool,
    guard_progress: bool,
    inleaf_no_guard: bool,
    env_guard_stop: bool,
}

impl Default for Cfg1 {
    fn default() -> Self {
        Self {
            spawn_gate: true,
            attempt_check: true,
            single_check: true,
            cgroup: true,
            intent: true,
            owner_evidence: true,
            guard: true,
            followup: true,
            sweep_handover: true,
            control_leaf: true,
            busy_not_failure: true,
            refusal_not_failure: true,
            thaw: true,
            freeze: true,
            frozen_wait: true,
            live_orphan: true,
            die_with_host: true,
            holder_deadline: true,
            gate_recheck: true,
            pdeathsig: true,
            gate_intent_check: true,
            commit_gate: true,
            recheck_under_lock: true,
            sup_watch: true,
            guard_waits: true,
            kill_only_leaf: true,
            immortal: false,
            guard_progress: true,
            inleaf_no_guard: true,
            env_guard_stop: true,
        }
    }
}

fn killed1(s: &State1, leaf_only: bool) -> State1 {
    let mut t = *s;
    let [_, _, _, _, ck, pc, guard, _, _, _, _, _, frozen, lock, ..] = *s;
    t[7] = 0;
    t[11] = 0;
    t[8] = 0;
    t[9] = 0;
    t[18] = 0;
    if !leaf_only {
        t[10] = 0;
        if frozen >= 1 {
            t[12] = 2;
        }
    }
    if lock == 2 || lock == 4 {
        t[13] = 0;
    }
    if ck == 3 && pc != 0 {
        t[5] = 0;
        t[4] = 0;
    }
    if guard == 3 {
        t[6] = 0;
    }
    t[19] = 0;
    t
}

fn kill1(s: &State1, c: &Cfg1, leaf_only: bool) -> State1 {
    let mut t = killed1(s, leaf_only);
    if c.sup_watch && s[8] == 1 && s[2] == 1 {
        t[8] = 1;
    }
    if !leaf_only && c.control_leaf {
        t[17] = 0;
    }
    t
}

fn members1(s: &State1) -> i32 {
    s[7] + s[10] + s[11] + s[18] + i32::from(s[4] == 3 && s[5] != 0) + i32::from(s[6] == 3)
}

fn needs_cleanup1(s: &State1) -> bool {
    let [
        run,
        _,
        intent,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        _,
        frozen,
        _,
        res,
        _,
        _,
        oc,
        ..,
    ] = *s;
    let mem = members1(s) + oc;
    if intent == 1 && (run == L || run == P || mem != 0 || res != 0 || frozen != 0) {
        return true;
    }
    if (run == P || run == A) && (mem != 0 || res != 0 || frozen != 0) {
        return true;
    }
    if (run == L || run == D) && intent == 0 && frozen != 0 {
        return true;
    }
    false
}

fn trans1(s: &State1, c: &Cfg1) -> Vec<Step<State1>> {
    let [
        run,
        att,
        intent,
        want,
        ck,
        pc,
        guard,
        worker,
        sup,
        _hosted,
        gate,
        stray,
        frozen,
        lock,
        res,
        host,
        launch,
        oc,
        adm,
        dc,
        rk,
    ] = *s;
    let mem = worker
        + gate
        + stray
        + adm
        + i32::from(ck == 3 && pc != 0)
        + if c.control_leaf { oc } else { 0 }
        + i32::from(guard == 3);
    let o = std::cell::RefCell::new(Vec::new());
    let can_run = frozen != 2;
    let stopped = run == P || run == A;
    let pend = intent == 1 && (run == L || run == P);
    let _stop = stopped || intent == 1;

    let env = |lab: String, t: State1| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    };
    let env_viol = |lab: String, msg: &'static str| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
    };
    let prog = |lab: String, t: State1| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    };

    if pc == 0 && run != A {
        let mut t1 = *s;
        t1[4] = 1;
        t1[5] = 1;
        if run != D {
            t1[3] = 1;
        }
        env("user:취소(범위 밖에서 af abort)".to_string(), t1);
        if worker != 0 && can_run {
            let mut t2 = *s;
            t2[4] = 3;
            t2[5] = 1;
            if run != D {
                t2[3] = 1;
            }
            env("worker:워커가 잎 안에서 af abort 를 부름".to_string(), t2);
        }
    }
    if pc == 0 && run == L && intent == 0 && want == 0 {
        let mut t = *s;
        t[4] = 2;
        t[5] = 1;
        t[3] = 2;
        env("user:일시정지(범위 밖에서 af pause)".to_string(), t);
    }
    if run == P && pc == 0 && lock == 0 && intent == 0 && att < MAXATT && mem == 0 && frozen == 0 {
        let mut t = *s;
        t[0] = L;
        t[1] = att + 1;
        env(
            "user:재개(run.resumed + attempt.reserved{cause:resume})".to_string(),
            t,
        );
    }

    if host == 1 && launch == 0 {
        let mut t = *s;
        t[16] = att;
        env(
            "host:실행 요청을 냄(메시지→resume, 복구, 자동 재시도, 붙이기. 원장을 안 봐도 됨)"
                .to_string(),
            t,
        );
    }
    if host == 1 && launch != 0 && adm == 0 {
        let join = |dup: bool| {
            if c.spawn_gate {
                if dup {
                    let mut t = *s;
                    t[18] = 1;
                    t[8] = 1;
                    t[13] = 4;
                    env(
                        "gate:검사 통과, 자식이 잎에 가입(승인 전) [실행 요청 중복 남음]"
                            .to_string(),
                        t,
                    );
                } else {
                    let mut t = *s;
                    t[18] = 1;
                    t[8] = 1;
                    t[13] = 4;
                    t[16] = 0;
                    prog("gate:검사 통과, 자식이 잎에 가입(승인 전)".to_string(), t);
                }
            } else if stopped || run == D {
                env_viol(
                    "gate 없음:실행".to_string(),
                    "I1 정지가 적힌 뒤 워커가 실행 범위에 들어옴",
                );
            } else if launch != att {
                env_viol(
                    "gate 없음:실행".to_string(),
                    "I2 낡은 attempt 의 실행 요청이 워커가 됨",
                );
            } else if worker != 0 {
                env_viol("gate 없음:실행".to_string(), "I5 워커 둘");
            } else {
                let mut t = *s;
                t[7] = 1;
                t[8] = 1;
                t[9] = 1;
                t[16] = 0;
                prog("gate 없음:워커 실행".to_string(), t);
            }
        };

        if !c.spawn_gate {
            join(false);
        } else if lock != 0 {
            if !c.busy_not_failure {
                env_viol(
                    "gate:run lock 5초 초과(busy)".to_string(),
                    "I4 게이트 거부(busy)가 실패 기록을 만듦",
                );
            } else {
                let mut t = *s;
                t[16] = 0;
                env(
                    "gate:busy → 건너뜀. 호스트가 이 실행 요청을 버림".to_string(),
                    t,
                );
            }
        } else {
            let why = if run != L {
                Some("run_not_live")
            } else if c.gate_intent_check && intent == 1 {
                Some("run_not_live(표지)")
            } else if c.attempt_check && launch != att {
                Some("stale_attempt")
            } else if c.single_check && (worker != 0 || stray != 0) {
                Some("already_running")
            } else {
                None
            };
            if let Some(w) = why {
                if !c.refusal_not_failure {
                    o.borrow_mut().push(Step {
                        label: format!("gate:거부({w})"),
                        kind: StepKind::Env,
                        target: Outcome::ViolOwned(format!(
                            "I4 게이트 거부({w})가 실패 기록을 만듦"
                        )),
                    });
                } else {
                    let mut t = *s;
                    t[16] = 0;
                    prog(format!("gate:거부({w}) → 건너뜀"), t);
                }
            } else if launch != att {
                env_viol(
                    "gate:실행".to_string(),
                    "I2 낡은 attempt 의 실행 요청이 워커가 됨",
                );
            } else if worker != 0 {
                env_viol("gate:실행".to_string(), "I5 워커 둘");
            } else {
                join(false);
                join(true);
            }
        }
    }
    if adm == 1 && lock == 4 && sup == 1 {
        if stopped || run == D {
            let mut t = *s;
            t[18] = 0;
            t[8] = i32::from(c.sup_watch && intent == 1);
            t[13] = 0;
            prog(
                "gate:재확인에서 run 이 살아 있지 않음 → 자식을 끝내고 거부".to_string(),
                t,
            );
        } else if intent == 1 && c.gate_intent_check {
            let mut t = *s;
            t[18] = 0;
            t[8] = i32::from(c.sup_watch);
            t[13] = 0;
            prog(
                "gate:재확인에서 표지를 봄 → 자식을 끝내고 거부. 이 감독자가 조정을 이어받는다"
                    .to_string(),
                t,
            );
        } else if intent == 1 {
            env_viol(
                "gate:승인".to_string(),
                "I3 게이트가 표지를 보고도 exec 를 승인함",
            );
        } else {
            let mut t = *s;
            t[18] = 0;
            t[7] = 1;
            t[9] = 1;
            t[13] = 0;
            prog("gate:승인 바이트 → 워커 exec, lock 해제".to_string(), t);
        }
    }
    if host == 1 {
        let mut t = if c.die_with_host && sup == 1 {
            kill1(s, c, true)
        } else {
            *s
        };
        t[15] = 0;
        t[9] = 0;
        env(
            "crash:host(감독자는 부모가 죽으면 자기 잎을 끝내고 끝난다)".to_string(),
            t,
        );
    } else {
        let mut t = *s;
        t[15] = 1;
        env("restart:host".to_string(), t);
    }

    if worker != 0 && can_run {
        if lock == 0 {
            let mut t = *s;
            t[13] = 2;
            env("worker:af continue 가 run lock 잡음".to_string(), t);
        }
        if lock == 2 {
            let mut t = *s;
            t[13] = 0;
            env("worker:af continue 가 run lock 놓음".to_string(), t);
            if run == L && att < MAXATT {
                let mut t2 = *s;
                t2[1] = att + 1;
                env(
                    "worker:af 가 스스로 attempt 를 회전(take-over·retry)".to_string(),
                    t2,
                );
            }
            if run == L {
                if c.commit_gate {
                    if intent == 0 {
                        let mut t2 = *s;
                        t2[0] = D;
                        t2[13] = 0;
                        env("worker:af 가 run.done 을 커밋".to_string(), t2);
                    } else {
                        let mut t2 = *s;
                        t2[13] = 0;
                        env(
                            "worker:af 가 쓰기 직전에 표지를 봄 → 쓰지 않고 끝남(잎 안의 af 는 승격하지 않는다)"
                                .to_string(),
                            t2,
                        );
                    }
                } else if dc == 0 && intent == 0 {
                    let mut t2 = *s;
                    t2[19] = 1;
                    env("worker:af 가 표지 없음을 확인(rename 전)".to_string(), t2);
                } else if dc == 1 {
                    if intent == 1 {
                        env_viol(
                            "worker:af 가 run.done 을 rename".to_string(),
                            "I10 표지가 공개된 뒤 run.done 이 커밋됨",
                        );
                    } else {
                        let mut t2 = *s;
                        t2[0] = D;
                        t2[13] = 0;
                        t2[19] = 0;
                        env("worker:af 가 run.done 을 커밋".to_string(), t2);
                    }
                }
            }
        }
        if stray == 0 {
            if stopped {
                env_viol(
                    "worker:setsid 자식 fork".to_string(),
                    "I1b 정지가 적힌 뒤 프로세스가 fork 함",
                );
            } else {
                let mut t = *s;
                t[11] = 1;
                env(
                    "worker:setsid 로 벗어난 자식 fork(잎에는 남음)".to_string(),
                    t,
                );
            }
        }
        let mut t = *s;
        t[14] = 1 - res;
        env("worker:index.lock 생성/해제".to_string(), t);
    }
    if gate != 0 && can_run {
        let mut t = *s;
        t[10] = 0;
        env("verify 게이트:끝남".to_string(), t);
    }
    if worker != 0 {
        let mut t = *s;
        t[7] = 0;
        t[9] = 0;
        t[19] = 0;
        if lock == 2 {
            t[13] = 0;
        }
        env("crash:worker".to_string(), t);
    }
    if sup != 0 && !c.immortal {
        let mut t = *s;
        t[8] = 0;
        t[18] = 0;
        if lock == 4 {
            t[13] = 0;
        }
        if c.pdeathsig {
            t[7] = 0;
            t[9] = 0;
            t[19] = 0;
            if lock == 2 {
                t[13] = 0;
            }
        }
        let suffix = if c.pdeathsig {
            " → PDEATHSIG 로 직접 자식 종료"
        } else {
            ", 워커는 남음"
        };
        env(format!("crash:감독자(SIGKILL){suffix}"), t);
    }
    if run == L && oc == 0 && lock == 0 {
        let mut t = *s;
        t[17] = 1;
        env(
            "outside:af continue 가 job 을 적고 provision 시작".to_string(),
            t,
        );
    }
    let oc_runs = oc == 1 && (can_run || !c.control_leaf);
    if oc == 1 {
        let mut t = *s;
        t[17] = 0;
        env("crash:범위 밖 af continue".to_string(), t);
    }
    if oc_runs && res == 0 {
        let mut t = *s;
        t[14] = 1;
        env("outside:verify 디렉터리·캐시를 만듦".to_string(), t);
    }
    if oc_runs {
        if c.gate_recheck {
            if lock == 0 {
                if run == L && intent == 0 && gate == 0 {
                    let mut t = *s;
                    t[10] = 1;
                    t[17] = 0;
                    env(
                        "outside:lock 을 다시 잡고 재검사 통과 → verify 잎에 넣음".to_string(),
                        t,
                    );
                } else {
                    let mut t = *s;
                    t[17] = 0;
                    env("outside:재검사에서 거부 → 끝냄".to_string(), t);
                }
            }
        } else if stopped {
            env_viol(
                "outside:provision 끝, 게이트 실행".to_string(),
                "I1 정지가 적힌 뒤 verify 게이트가 실행 범위에 들어옴",
            );
        } else if gate == 0 && run == L {
            let mut t = *s;
            t[10] = 1;
            t[17] = 0;
            env(
                "outside:provision 끝, 재검사 없이 verify 잎에 넣음".to_string(),
                t,
            );
        }
    }
    if lock == 0 {
        let mut t = *s;
        t[13] = 3;
        env(
            "outside:범위 밖의 af 가 run lock 잡음(멈출 수 있다)".to_string(),
            t,
        );
    }
    if lock == 3 {
        let mut t = *s;
        t[13] = 0;
        env("outside:범위 밖의 af 가 run lock 놓음".to_string(), t);
    }

    if rk == 0 {
        if run == P && mem > 0 {
            let mut t = *s;
            t[20] = 1;
            env(
                "조정 A:paused 를 읽고 범위 종료를 하려다 멈춤".to_string(),
                t,
            );
        }
        if run == L && sup == 0 && (worker != 0 || stray != 0) {
            let mut t = *s;
            t[20] = 2;
            env("조정 A:고아 잎을 보고 끝내려다 멈춤".to_string(), t);
        }
    } else if c.recheck_under_lock {
        if lock == 0 {
            let ok = (rk == 1 && run == P) || (rk == 2 && run == L && sup == 0);
            if ok && (worker != 0 || stray != 0 || gate != 0 || adm != 0) {
                let mut t = kill1(s, c, rk == 2);
                t[20] = 0;
                env("조정 A:lock 아래에서 다시 읽고 실행".to_string(), t);
            } else {
                let mut t = *s;
                t[20] = 0;
                env(
                    "조정 A:lock 아래에서 다시 읽으니 달라짐 → 그만둠".to_string(),
                    t,
                );
            }
        }
    } else if run == L && worker != 0 && sup == 1 {
        env_viol(
            "조정 A:다시 읽지 않고 종료 실행".to_string(),
            "I7 낡은 조정이 살아 있는 run 의 워커를 끝냄",
        );
    } else {
        let mut t = kill1(s, c, rk == 2);
        t[20] = 0;
        env("조정 A:다시 읽지 않고 종료 실행".to_string(), t);
    }

    if pc != 0 {
        let mut t = *s;
        t[5] = 0;
        t[4] = 0;
        if lock == 1 {
            t[13] = 0;
        }
        if ck == 2 {
            t[3] = 0;
        }
        env(format!("crash:중단 명령(pc={pc})"), t);
    }
    if guard != 0 && !c.immortal {
        let mut t = *s;
        t[6] = 0;
        env("crash:감시자".to_string(), t);
    }
    if guard == 1 && !c.immortal && c.env_guard_stop {
        let mut t = *s;
        t[6] = 2;
        env(
            "stop:감시자가 멈춤(SIGSTOP). 살아 있지만 나아가지 않는다".to_string(),
            t,
        );
    }
    if !c.inleaf_no_guard && guard == 0 && worker == 1 && can_run && needs_cleanup1(s) {
        let mut t = *s;
        t[6] = 3;
        env(
            "변이:워커 잎 안의 af 호출이 감시자를 뗌(잎 안이라 아무것도 끝내지 못한다)".to_string(),
            t,
        );
    }

    if frozen == 1 {
        let mut t = *s;
        t[12] = 2;
        prog("kernel:동결 완료(cgroup.events frozen 1)".to_string(), t);
    }
    let sup_busy = c.sup_watch
        && intent == 1
        && !((run == A || run == D) && mem == 0 && res == 0 && frozen == 0);
    if sup == 1 && worker == 0 && adm == 0 && !sup_busy {
        let t = kill1(s, c, true);
        prog(
            "감독자:자식이 끝남 → 자기 잎 cgroup.kill 후 종료".to_string(),
            t,
        );
    }
    if sup == 1 && c.sup_watch && intent == 1 && (worker != 0 || stray != 0 || adm != 0) {
        let mut t = kill1(s, c, true);
        if !c.kill_only_leaf {
            t[6] = 0;
            if (ck == 1 || ck == 2) && pc != 0 {
                t[5] = 0;
                t[4] = 0;
                if lock == 1 {
                    t[13] = 0;
                }
            }
        }
        prog(
            "감독자:표지를 봄 → 자기 잎 cgroup.kill(조정을 이어받는다)".to_string(),
            t,
        );
    }

    if pc != 0 {
        let fz = if mem > 0 { 1 } else { 2 };
        if ck == 3 {
            if can_run {
                let mut t = *s;
                if c.intent {
                    t[2] = 1;
                }
                t[5] = 0;
                t[4] = 0;
                prog(
                    "abort(잎 안):표지를 공개하고 끝남. 감독자가 이어받는다".to_string(),
                    t,
                );
            }
        } else if pc == 1 {
            let mut t = *s;
            if c.guard {
                t[6] = 1;
            }
            t[5] = 2;
            prog("stop:감시자를 뗌".to_string(), t);
        } else if ck == 1 {
            if pc == 2 {
                let mut t = *s;
                if c.intent {
                    t[2] = 1;
                }
                t[5] = 3;
                prog("abort:commit gate 아래에서 표지 공개".to_string(), t);
            } else if pc == 3 {
                let mut t = *s;
                if c.freeze && frozen == 0 {
                    t[12] = fz;
                }
                t[5] = 4;
                prog("abort:범위 동결을 씀".to_string(), t);
            } else if pc == 4 {
                if c.cgroup {
                    let mut t = kill1(s, c, false);
                    t[5] = 5;
                    prog("abort:범위 cgroup.kill(lock 없이)".to_string(), t);
                } else {
                    let mut t = *s;
                    t[7] = 0;
                    t[8] = 0;
                    t[9] = 0;
                    t[18] = 0;
                    if lock == 2 || lock == 4 {
                        t[13] = 0;
                    }
                    t[5] = 5;
                    prog(
                        "abort:(cgroup 없음) 워커 프로세스 그룹만 종료".to_string(),
                        t,
                    );
                }
            } else if pc == 5 {
                if lock == 0 {
                    let mut t = *s;
                    t[13] = 1;
                    t[5] = 6;
                    prog("abort:run lock 획득".to_string(), t);
                } else if c.owner_evidence {
                    let mut t = *s;
                    t[13] = 1;
                    t[5] = 6;
                    if lock == 4 {
                        t[18] = 0;
                        t[8] = 0;
                    }
                    prog(
                        "abort:lock 보유자를 커널 증거로 확인해 끝내고 획득".to_string(),
                        t,
                    );
                } else {
                    let mut t = *s;
                    t[5] = 0;
                    t[4] = 0;
                    let note = if intent != 0 {
                        "종료 코드 4, 표지는 남음"
                    } else {
                        "종료 코드 3, 기록 없음"
                    };
                    prog(format!("abort:lock 을 못 잡고 끝남({note})"), t);
                }
            } else if pc == 6 {
                if run == A || run == D {
                    let mut t = *s;
                    t[13] = 0;
                    t[3] = 0;
                    t[5] = 7;
                    prog("abort:이미 끝 레코드가 있음 → lock 해제".to_string(), t);
                } else if c.freeze && frozen == 0 {
                    let mut t = *s;
                    t[12] = fz;
                    prog("abort:lock 아래에서 동결을 다시 씀".to_string(), t);
                } else if !c.frozen_wait || frozen != 1 {
                    let mut t = *s;
                    t[0] = A;
                    t[13] = 0;
                    t[3] = 0;
                    t[5] = 7;
                    prog("abort:run.aborted 기록, lock 해제".to_string(), t);
                }
            }
        } else if ck == 2 {
            if pc == 2 {
                if lock == 0 || c.owner_evidence {
                    if run == L && intent == 0 {
                        let mut t = *s;
                        t[13] = 1;
                        t[5] = 3;
                        if lock == 4 {
                            t[18] = 0;
                            t[8] = 0;
                        }
                        let extra = if lock == 0 {
                            ""
                        } else {
                            "(보유자를 커널 증거로 끝냄)"
                        };
                        prog(format!("pause:run lock 획득{extra}"), t);
                    } else {
                        let mut t = *s;
                        t[5] = 0;
                        t[4] = 0;
                        t[3] = 0;
                        prog(
                            "pause:살아 있는 run 이 아님 → 종료 코드 2(보고)".to_string(),
                            t,
                        );
                    }
                } else {
                    let mut t = *s;
                    t[5] = 0;
                    t[4] = 0;
                    t[3] = 0;
                    prog(
                        "pause:lock 을 못 잡음 → 종료 코드 3(보고). 바뀐 것 없음".to_string(),
                        t,
                    );
                }
            } else if pc == 3 {
                let mut t = *s;
                if c.freeze && frozen == 0 {
                    t[12] = fz;
                }
                t[5] = 4;
                prog("pause:범위 동결을 씀".to_string(), t);
            } else if pc == 4 && (!c.frozen_wait || frozen != 1) {
                let mut t = *s;
                t[0] = P;
                t[13] = 0;
                t[3] = 0;
                t[5] = 7;
                prog("pause:run.paused 기록, lock 해제".to_string(), t);
            }
        }
        if pc == 7 {
            let mut t = *s;
            t[5] = 0;
            t[4] = 0;
            prog("stop:끝남".to_string(), t);
        }
    }

    let rc = pc == 7 || guard == 1 || (c.sup_watch && sup == 1 && intent == 1);
    let rcl = c.followup && !c.sweep_handover;
    if rc || rcl {
        if (stopped || intent == 1) && mem > 0 && !(run == D && intent == 0) {
            if c.cgroup {
                let t = kill1(s, c, false);
                prog("reconcile:범위 cgroup.kill → 구성원 0".to_string(), t);
            } else if worker != 0 {
                let mut t = *s;
                t[7] = 0;
                t[8] = 0;
                t[9] = 0;
                if lock == 2 {
                    t[13] = 0;
                }
                prog(
                    "reconcile:(cgroup 없음) 워커 프로세스 그룹만 종료".to_string(),
                    t,
                );
            }
        }
        if pend {
            let fz_ok = !c.freeze || frozen == 2 || (frozen == 1 && !c.frozen_wait);
            if c.freeze && frozen == 0 {
                let mut t = *s;
                t[12] = if mem > 0 { 1 } else { 2 };
                prog("reconcile:승격 전에 범위 동결을 씀".to_string(), t);
            } else if lock == 0 && fz_ok {
                let mut t = *s;
                t[0] = A;
                t[3] = 0;
                prog(
                    "reconcile:lock 아래에서 동결을 확인하고 표지를 원장으로 승격(run.aborted)"
                        .to_string(),
                    t,
                );
            } else if lock == 3 && c.owner_evidence && rc {
                let mut t = *s;
                t[13] = 0;
                prog(
                    "reconcile:5초를 기다린 뒤 멈춘 lock 보유자를 커널 증거로 끝냄".to_string(),
                    t,
                );
            }
        }
        if run != L && mem == 0 && res != 0 {
            let mut t = *s;
            t[14] = 0;
            prog(
                "reconcile:범위가 빈 것을 확인하고 잔여물 제거".to_string(),
                t,
            );
        }
        if (run == A || run == D || (run == P && intent == 0)) && mem == 0 && frozen >= 1 {
            let mut t = *s;
            t[12] = 0;
            prog("reconcile:빈 잎 제거(동결 해제)".to_string(), t);
        }
        if c.thaw && (run == L || run == D) && intent == 0 && frozen >= 1 {
            if lock == 0 {
                let mut t = *s;
                t[12] = 0;
                prog(
                    "reconcile:기록 없는 동결을 lock 아래에서 해제".to_string(),
                    t,
                );
            } else if (lock == 2 || lock == 3) && c.owner_evidence && rc {
                let mut t = *s;
                t[13] = 0;
                t[12] = 0;
                prog(
                    "reconcile:동결된(또는 멈춘) lock 보유자를 끝내고 동결 해제".to_string(),
                    t,
                );
            }
        }
    }
    if c.live_orphan
        && run == L
        && sup == 0
        && (worker != 0 || stray != 0)
        && (c.followup || host == 1)
    {
        let t = kill1(s, c, true);
        prog(
            "gate/reconcile:lock 아래에서 감독자가 죽은 워커 잎을 끝냄".to_string(),
            t,
        );
    }
    if c.holder_deadline && lock == 3 && run == L && intent == 0 {
        let mut t = *s;
        t[13] = 0;
        prog(
            "대기자:60초 넘게 lock 을 쥔 af 를 커널 증거로 끝냄".to_string(),
            t,
        );
    }
    if guard == 1 && (pc == 0 || ck == 3 || !c.guard_waits) {
        let idle = (run == L || run == D) && intent == 0 && frozen == 0;
        let done = run != L && mem == 0 && res == 0 && frozen == 0 && !pend;
        if idle || done {
            let mut t = *s;
            t[6] = 0;
            prog("감시자:할 일 없음 → 끝남".to_string(), t);
        }
    }

    if !o
        .borrow()
        .iter()
        .any(|st| st.kind == StepKind::Prog && matches!(&st.target, Outcome::State(t) if t != s))
    {
        if want == 1 && pc == 0 && intent == 0 && run != A && run != D {
            let mut t = *s;
            t[4] = 1;
            t[5] = 1;
            prog("F3:취소를 낸 쪽이 다시 냄".to_string(), t);
        }
        if host == 1 && run == L && intent == 0 && worker == 0 && launch == 0 && adm == 0 {
            let mut t = *s;
            t[16] = att;
            prog("F4:호스트가 워커 붙이기를 다시 시도".to_string(), t);
        }
        if c.followup && c.sweep_handover && guard == 0 && (pc == 0 || ck == 3) && needs_cleanup1(s)
        {
            let mut t = *s;
            t[6] = 1;
            prog(
                "F2:잎 밖의 후속 af 호출(또는 타이머) → 스스로 못 끝내면 감시자를 떼어 인계"
                    .to_string(),
                t,
            );
        }
        if c.followup && c.guard_progress && (guard == 2 || guard == 3) {
            let mut t = *s;
            t[6] = 0;
            prog(
                "F2:잎 밖의 후속 af 호출이 무효한 감시자(멈춤, 범위 안)를 커널 증거로 끝냄"
                    .to_string(),
                t,
            );
        }
    }
    o.into_inner()
}

fn sink_checks1(s: &State1) -> Vec<&'static str> {
    let [
        run,
        _,
        intent,
        want,
        _,
        pc,
        guard,
        worker,
        _,
        hosted,
        _,
        _,
        frozen,
        lock,
        res,
        host,
        _,
        oc,
        adm,
        ..,
    ] = *s;
    let mem = members1(s);
    let mut bad = Vec::new();
    let mut half = pc != 0 || guard != 0 || lock == 1 || lock == 4 || adm != 0;
    if run == L || (run == D && intent == 0) {
        half = half || frozen != 0;
    } else {
        half = half || mem != 0 || res != 0 || frozen != 0;
    }
    if half {
        bad.push("C");
    }
    if (want == 1 || intent == 1) && run != A && run != D {
        bad.push("L1");
    }
    if intent == 1 && (mem != 0 || oc != 0) {
        bad.push("L1e");
    }
    if (run == P || run == A) && oc != 0 && !bad.contains(&"C") {
        bad.push("C");
    }
    if want == 2 && run != P {
        bad.push("L1p");
    }
    if run == L
        && intent == 0
        && host == 1
        && want == 0
        && !(worker == 1 && hosted == 1 && frozen == 0 && lock != 1 && lock != 3 && lock != 4)
    {
        bad.push("L2");
    }
    bad
}

fn cycle_class1(s: &State1) -> &'static str {
    let run = s[0];
    let intent = s[2];
    let want = s[3];
    if (want == 1 || intent == 1) && run != A && run != D {
        "L1"
    } else if want == 2 {
        "L1p"
    } else if run == L {
        "L2"
    } else {
        "C"
    }
}

type State2 = [i32; 9];
const F2: [&str; 9] = ["hold", "r1", "w1", "r2", "w2", "pm", "req", "d", "hp"];
const INIT2: State2 = [0, L, 1, N, 0, 1, 0, 1, 0];

#[derive(Clone, Copy)]
struct Cfg2 {
    start_gate: bool,
    spawn_gate: bool,
    reconcile_anyone: bool,
}

impl Default for Cfg2 {
    fn default() -> Self {
        Self {
            start_gate: true,
            spawn_gate: true,
            reconcile_anyone: true,
        }
    }
}

fn trans2(s: &State2, c: &Cfg2) -> Vec<Step<State2>> {
    let [hold, _r1, _w1, r2, _w2, pm, req, d, hp] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let env = |lab: String, t: State2| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    };
    let prog = |lab: String, t: State2| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    };

    if hold == 0 && hp == 0 {
        let mut t1 = *s;
        t1[8] = 1;
        env(
            "user:프로젝트 일시정지(af hold --pause 시작)".to_string(),
            t1,
        );
        let mut t2 = *s;
        t2[8] = 2;
        env("user:프로젝트 취소(af hold --cancel 시작)".to_string(), t2);
    }
    if hp == 1 || hp == 2 {
        let mut t = *s;
        t[0] = hp;
        t[8] = 0;
        prog("hold:제어 원장에 보류 기록".to_string(), t);
        let mut t2 = *s;
        t2[8] = 0;
        env("crash:보류 프로세스(기록 전)".to_string(), t2);
    }
    if hold != 0 {
        let mut t = *s;
        t[0] = 0;
        env("user:재개(보류 해제)".to_string(), t);
    }
    if d == 1 && pm == 1 && req == 0 && hold == 0 && r2 == N {
        let mut t = *s;
        t[6] = 1;
        env("PM:워커 시작 요청(데몬 검사 통과)".to_string(), t);
    }
    if req == 1 {
        if c.start_gate && hold != 0 {
            let mut t = *s;
            t[6] = 0;
            env("af start 거부(보류 중)".to_string(), t);
        } else if hold != 0 {
            o.borrow_mut().push(Step {
                label: "af start".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("H1 보류 뒤에 새 run 이 생김"),
            });
        } else {
            let mut t = *s;
            t[6] = 0;
            t[3] = L;
            t[4] = 1;
            env("af start → run 2 생성, 워커 실행".to_string(), t);
        }
    }
    for (rn, r_ix, w_ix) in [("r1", 1usize, 2usize), ("r2", 3usize, 4usize)] {
        let rv = s[r_ix];
        let wv = s[w_ix];
        if rv == L && wv == 0 && d == 1 {
            if hold != 0 && !c.spawn_gate {
                o.borrow_mut().push(Step {
                    label: format!("워커 재실행({rn})"),
                    kind: StepKind::Env,
                    target: Outcome::Viol("H2 보류 중에 워커가 실행됨"),
                });
            } else if hold == 0 {
                let mut t = *s;
                t[w_ix] = 1;
                env(format!("워커 재실행({rn}, 게이트 통과)"), t);
            }
        }
        if wv == 1 {
            let mut t = *s;
            t[w_ix] = 0;
            env(format!("crash:worker({rn})"), t);
        }
    }
    if pm == 0 && hold == 0 && d == 1 {
        let mut t = *s;
        t[5] = 1;
        env("PM 세션 다시 띄움".to_string(), t);
    }
    let mut td = *s;
    td[7] = 1 - d;
    env(
        if d != 0 {
            "crash:daemon"
        } else {
            "restart:daemon"
        }
        .to_string(),
        td,
    );
    if c.reconcile_anyone || d == 1 {
        if hold != 0 && pm == 1 {
            let mut t = *s;
            t[5] = 0;
            prog("reconcile:PM 세션 범위 종료".to_string(), t);
        }
        for (rn, r_ix, w_ix) in [("r1", 1usize, 2usize), ("r2", 3usize, 4usize)] {
            let rv = s[r_ix];
            let wv = s[w_ix];
            if hold == 2 && (rv == L || rv == P) {
                let mut t = *s;
                t[r_ix] = A;
                prog(format!("reconcile:{rn} 에 run.aborted 기록"), t);
            }
            if wv == 1 && (hold != 0 || rv == A) {
                let mut t = *s;
                t[w_ix] = 0;
                prog(format!("reconcile:{rn} 범위 cgroup.kill"), t);
            }
        }
    }
    o.into_inner()
}

fn converged2(s: &State2) -> bool {
    let [hold, r1, w1, r2, w2, pm, _req, _d, hp] = *s;
    if hp != 0 {
        return false;
    }
    if hold == 0 {
        return !((r1 == A && w1 != 0) || (r2 == A && w2 != 0));
    }
    if pm != 0 || w1 != 0 || w2 != 0 {
        return false;
    }
    if hold == 2 && (r1 == L || r1 == P || r2 == L || r2 == P) {
        return false;
    }
    true
}

type State3 = [i32; 14];
const F3: [&str; 14] = [
    "r1", "r2", "sa", "sb", "sc", "cp", "ct", "cx", "cd", "retry", "j1", "j2", "g1", "g2",
];
const INIT3: State3 = [0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];

#[derive(Clone, Copy)]
struct Cfg3 {
    idempotent: bool,
    tomb_check: bool,
    by_origin: bool,
    requested_first: bool,
    journal_link: bool,
    sweep_sees_requests: bool,
    start_scope: bool,
    start_scope_unique: bool,
}

impl Default for Cfg3 {
    fn default() -> Self {
        Self {
            idempotent: true,
            tomb_check: true,
            by_origin: true,
            requested_first: true,
            journal_link: true,
            sweep_sees_requests: true,
            start_scope: true,
            start_scope_unique: true,
        }
    }
}

fn end_scope3(
    s: &State3,
    tgt: usize,
    shared: bool,
    rq_of: [i32; 2],
    inscope: [bool; 2],
) -> Result<State3, &'static str> {
    let me = tgt - 1;
    let oth = 2 - tgt;
    let mut t = *s;
    let zero_mem = |st: &mut State3, which: usize| {
        if which == 0 {
            st[2] = 0;
            st[3] = 0;
            st[12] = 0;
        } else {
            st[4] = 0;
            st[13] = 0;
        }
    };
    zero_mem(&mut t, me);
    if shared && inscope[oth] {
        if rq_of[oth] != 4 {
            return Err("S6 시작 범위의 끝내기가 묘비 없는 다른 요청의 starter·후손을 끝냄");
        }
        zero_mem(&mut t, oth);
    }
    Ok(t)
}

fn trans3(s: &State3, c: &Cfg3) -> Vec<Step<State3>> {
    let [r1, r2, sa, sb, sc, cp, ct, cx, cd, retry, j1, j2, g1, g2] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let shared = c.start_scope && !c.start_scope_unique;
    let rq_of = [r1, r2];
    let joined = [sa == 2 || sb == 2, sc == 2];
    let inscope = [joined[0] || g1 != 0, joined[1] || g2 != 0];

    let env = |lab: String, t: State3| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    };
    let prog = |lab: String, t: State3| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    };

    if retry > 0 && sb == 0 && r1 != 0 {
        let mut t = *s;
        t[3] = 1;
        t[9] = retry - 1;
        env(
            "host:응답을 못 받아 같은 요청 R 로 af start 재시도(동시에 돌 수 있다)".to_string(),
            t,
        );
    }
    if (r1 == 3 || r1 == 4) && r2 == 0 && sc == 0 && j1 == 0 {
        let mut t = *s;
        t[4] = 1;
        env("user:다시 시작(새 요청 R′ 로 af start)".to_string(), t);
    }
    if cp == 0 {
        let latest_run = if r2 == 2 || r2 == 3 { 2 } else { 1 };
        let mut t = *s;
        t[5] = 1;
        t[6] = latest_run;
        t[7] = i32::from(r2 != 0 || sc == 2);
        env("user:취소(af abort --origin 시작)".to_string(), t);
    }
    for (gn, g_ix, gv, rq, j_ix, jv) in [
        ("g1", 12usize, g1, r1, 10usize, j1),
        ("g2", 13usize, g2, r2, 11usize, j2),
    ] {
        if gv != 0 {
            let mut t = *s;
            t[g_ix] = 0;
            env(format!("후손({gn}):아무것도 하지 않고 끝남"), t);
            if rq == 4 && jv == 0 {
                o.borrow_mut().push(Step {
                    label: format!("후손({gn}):워크트리를 다시 만듦"),
                    kind: StepKind::Env,
                    target: Outcome::Viol("S5 묘비와 되돌리기가 끝난 뒤에 워크트리가 다시 생김"),
                });
            } else if rq == 1 || rq == 4 {
                let mut t2 = *s;
                t2[g_ix] = 0;
                t2[j_ix] = 1;
                env(format!("후손({gn}):워크트리를 마저 만들고 끝남"), t2);
            }
        }
    }
    for (nm, nm_ix, ph, q_ix, rq, j_ix, g_ix) in [
        ("sa", 2usize, sa, 0usize, r1, 10usize, 12usize),
        ("sb", 3usize, sb, 0usize, r1, 10usize, 12usize),
        ("sc", 4usize, sc, 1usize, r2, 11usize, 13usize),
    ] {
        if ph == 0 {
            continue;
        }
        let mut tc1 = *s;
        tc1[nm_ix] = 0;
        env(
            format!("crash:starter({nm}). worktree·journal 은 남는다"),
            tc1,
        );
        if ph == 2 {
            let mut tc2 = *s;
            tc2[nm_ix] = 0;
            tc2[g_ix] = 1;
            env(
                format!("crash:starter({nm}). 그 후손(git 과 훅)이 살아 남는다"),
                tc2,
            );
        }
        if ph == 1 {
            if c.tomb_check && rq == 4 {
                let mut t = *s;
                t[nm_ix] = 0;
                env(format!("starter({nm}):묘비 확인 → 거부"), t);
            } else if c.idempotent && (rq == 2 || rq == 3) {
                let mut t = *s;
                t[nm_ix] = 0;
                env(
                    format!("starter({nm}):같은 요청의 run 이 있음 → 그것을 돌려줌"),
                    t,
                );
            } else if c.requested_first {
                let others = match nm {
                    "sa" => sb,
                    "sb" => sa,
                    _ => 0,
                };
                let tgt = if nm == "sc" { 2 } else { 1 };
                if shared && joined[2 - tgt] {
                    o.borrow_mut().push(Step {
                        label: format!(
                            "starter({nm}):start.requested 기록 → 시작 범위에 다른 요청의 starter 가 있음"
                        ),
                        kind: StepKind::Env,
                        target: Outcome::Viol(
                            "S6 다른 요청의 starter 때문에 시작이 busy 로 거부됨",
                        ),
                    });
                } else {
                    let next_rq = if rq == 0 { 1 } else { rq };
                    let next_j = i32::from(rq == 0 || rq == 1);
                    let lab = format!(
                        "starter({nm}):start.requested 기록 → '시작됨'. 이어서 worktree·journal 준비"
                    );
                    if c.start_scope && others == 0 {
                        match end_scope3(s, tgt, shared, rq_of, inscope) {
                            Ok(mut t) => {
                                t[nm_ix] = 2;
                                t[q_ix] = next_rq;
                                t[j_ix] = next_j;
                                env(lab, t);
                            }
                            Err(msg) => o.borrow_mut().push(Step {
                                label: lab,
                                kind: StepKind::Env,
                                target: Outcome::Viol(msg),
                            }),
                        }
                    } else {
                        let mut t = *s;
                        t[nm_ix] = 2;
                        t[q_ix] = next_rq;
                        t[j_ix] = next_j;
                        env(lab, t);
                    }
                }
            } else {
                let mut t = *s;
                t[nm_ix] = 2;
                t[j_ix] = 1;
                env(
                    format!("starter({nm}):(요청을 적지 않고) worktree·journal 준비"),
                    t,
                );
            }
        } else if ph == 2 {
            if c.tomb_check && rq == 4 {
                if c.start_scope {
                    let mut t = *s;
                    t[nm_ix] = 0;
                    env(
                        format!(
                            "starter({nm}):최종 확인에서 묘비 → 거부. 되돌리기는 범위 밖의 취소·조정이 한다"
                        ),
                        t,
                    );
                } else {
                    let mut t = *s;
                    t[nm_ix] = 0;
                    t[j_ix] = 0;
                    env(
                        format!("starter({nm}):최종 확인에서 묘비 → 거부, journal 되돌림"),
                        t,
                    );
                }
            } else if c.idempotent && (rq == 2 || rq == 3) {
                let mut t = *s;
                t[nm_ix] = 0;
                env(
                    format!("starter({nm}):최종 확인에서 같은 요청의 run 이 있음 → 그것을 돌려줌"),
                    t,
                );
            } else if rq == 4 {
                o.borrow_mut().push(Step {
                    label: format!("starter({nm}):genesis"),
                    kind: StepKind::Env,
                    target: Outcome::Viol("S1 취소 묘비 뒤에 run 이 생김"),
                });
            } else if rq == 2 || rq == 3 {
                o.borrow_mut().push(Step {
                    label: format!("starter({nm}):genesis"),
                    kind: StepKind::Env,
                    target: Outcome::Viol("S2 같은 요청으로 run 이 둘 생김"),
                });
            } else if q_ix == 1 && cd == 1 {
                o.borrow_mut().push(Step {
                    label: format!("starter({nm}):genesis"),
                    kind: StepKind::Env,
                    target: Outcome::Viol(
                        "S3 다시 시작 뒤에 누른 취소가 끝났는데 그 카드의 run 이 생김",
                    ),
                });
            } else {
                let mut t = *s;
                t[nm_ix] = 0;
                t[q_ix] = 2;
                t[j_ix] = 0;
                env(
                    format!("starter({nm}):genesis(run.created{{origin, request_id}})"),
                    t,
                );
            }
        }
    }
    if cp == 1 {
        let mut t = *s;
        t[5] = 0;
        t[7] = 0;
        env("crash:중단 명령".to_string(), t);
        let tgt = if c.by_origin {
            if r2 != 0 { 2 } else { 1 }
        } else {
            ct
        };
        let (q_ix, rq, j_ix, jv, alive) = if tgt == 2 {
            (1usize, r2, 11usize, j2, sc != 0)
        } else {
            (0usize, r1, 10usize, j1, sa != 0 || sb != 0)
        };
        let next_cd = if cx != 0 { 1 } else { cd };
        if rq == 2 {
            let mut t2 = *s;
            t2[5] = 0;
            t2[8] = next_cd;
            t2[7] = 0;
            t2[q_ix] = 3;
            prog("abort:대상 요청의 run 이 있음 → 취소".to_string(), t2);
        } else if rq == 0 || rq == 1 {
            if c.start_scope {
                let mut t2 = *s;
                t2[q_ix] = 4;
                t2[5] = 2;
                t2[6] = tgt;
                prog(
                    "abort:대상 요청에 run 이 없음 → 묘비(start.cancelled)".to_string(),
                    t2,
                );
            } else {
                let mut t2 = *s;
                t2[5] = 0;
                t2[8] = next_cd;
                t2[7] = 0;
                t2[q_ix] = 4;
                if jv != 0 && !alive && c.journal_link {
                    t2[j_ix] = 0;
                }
                prog(
                    "abort:대상 요청에 run 이 없음 → 묘비(start.cancelled). 죽은 starter 의 journal 은 되돌림"
                        .to_string(),
                    t2,
                );
            }
        } else {
            let mut t2 = *s;
            t2[5] = 0;
            t2[8] = next_cd;
            t2[7] = 0;
            prog("abort:대상이 이미 끝남 → 아무것도 안 함".to_string(), t2);
        }
    }
    if cp == 2 {
        let mut t = *s;
        t[5] = 0;
        t[7] = 0;
        env("crash:중단 명령(묘비 뒤)".to_string(), t);
        let next_cd = if cx != 0 { 1 } else { cd };
        let tgt = if ct == 2 { 2 } else { 1 };
        let lab =
            "abort:그 요청의 시작 범위를 끝내고(starter 와 후손) 빈 것을 본 뒤 journal 을 되돌림"
                .to_string();
        match end_scope3(s, tgt, shared, rq_of, inscope) {
            Ok(mut t2) => {
                t2[5] = 0;
                t2[8] = next_cd;
                t2[7] = 0;
                if c.journal_link {
                    t2[if ct == 2 { 11 } else { 10 }] = 0;
                }
                prog(lab, t2);
            }
            Err(msg) => o.borrow_mut().push(Step {
                label: lab,
                kind: StepKind::Prog,
                target: Outcome::Viol(msg),
            }),
        }
    }
    if c.journal_link && c.sweep_sees_requests {
        if c.start_scope {
            if r1 == 4 && (j1 != 0 || g1 != 0 || (shared && inscope[1])) {
                let lab = "reconcile:묘비가 있는 요청 R 의 시작 범위를 끝내고 journal 을 되돌림"
                    .to_string();
                match end_scope3(s, 1, shared, rq_of, inscope) {
                    Ok(mut t) => {
                        t[10] = 0;
                        prog(lab, t);
                    }
                    Err(msg) => o.borrow_mut().push(Step {
                        label: lab,
                        kind: StepKind::Prog,
                        target: Outcome::Viol(msg),
                    }),
                }
            }
            if r2 == 4 && (j2 != 0 || g2 != 0 || (shared && inscope[0])) {
                let lab = "reconcile:묘비가 있는 요청 R′ 의 시작 범위를 끝내고 journal 을 되돌림"
                    .to_string();
                match end_scope3(s, 2, shared, rq_of, inscope) {
                    Ok(mut t) => {
                        t[11] = 0;
                        prog(lab, t);
                    }
                    Err(msg) => o.borrow_mut().push(Step {
                        label: lab,
                        kind: StepKind::Prog,
                        target: Outcome::Viol(msg),
                    }),
                }
            }
        } else {
            if r1 == 4 && j1 != 0 && sa == 0 && sb == 0 {
                let mut t = *s;
                t[10] = 0;
                prog(
                    "reconcile:묘비가 있는 요청 R 의 주인 없는 journal 을 되돌림".to_string(),
                    t,
                );
            }
            if r2 == 4 && j2 != 0 && sc == 0 {
                let mut t = *s;
                t[11] = 0;
                prog(
                    "reconcile:묘비가 있는 요청 R′ 의 주인 없는 journal 을 되돌림".to_string(),
                    t,
                );
            }
        }
    }
    o.into_inner()
}

fn sinks3(s: &State3) -> Vec<&'static str> {
    let [
        _r1,
        r2,
        sa,
        sb,
        sc,
        cp,
        _ct,
        _cx,
        cd,
        _retry,
        j1,
        j2,
        _g1,
        _g2,
    ] = *s;
    let mut bad = Vec::new();
    if cp != 0 {
        bad.push("C");
    }
    if cd == 1 && r2 != 3 && r2 != 4 {
        bad.push("S3");
    }
    if (s[0] == 4 && j1 != 0 && sa == 0 && sb == 0) || (r2 == 4 && j2 != 0 && sc == 0) {
        bad.push("J");
    }
    bad
}

type State4 = [i32; 2];
const F4: [&str; 2] = ["run", "w"];
const INIT4: State4 = [L, 0];

#[derive(Clone, Copy)]
struct Cfg4 {
    deadlines: bool,
    close_on_stop: bool,
}

impl Default for Cfg4 {
    fn default() -> Self {
        Self {
            deadlines: true,
            close_on_stop: true,
        }
    }
}

fn trans4(s: &State4, c: &Cfg4) -> Vec<Step<State4>> {
    let [run, w] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    if run == L {
        o.borrow_mut().push(Step {
            label: "user:취소".to_string(),
            kind: StepKind::Env,
            target: Outcome::State([A, w]),
        });
        if w == 0 {
            o.borrow_mut().push(Step {
                label: "대기 시작(호스트 응답)".to_string(),
                kind: StepKind::Env,
                target: Outcome::State([run, 1]),
            });
            o.borrow_mut().push(Step {
                label: "대기 시작(외부 사건)".to_string(),
                kind: StepKind::Env,
                target: Outcome::State([run, 2]),
            });
        }
    }
    if w == 1 || w == 2 {
        o.borrow_mut().push(Step {
            label: "기다리던 것이 도착".to_string(),
            kind: StepKind::Env,
            target: Outcome::State([run, 0]),
        });
        if c.deadlines {
            o.borrow_mut().push(Step {
                label: "deadline:기한 만료 → INBOX 로 올림".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State([run, 3]),
            });
        }
    }
    if w == 3 {
        o.borrow_mut().push(Step {
            label: "user:INBOX 항목 처리".to_string(),
            kind: StepKind::Env,
            target: Outcome::State([run, 0]),
        });
        if run != L && c.close_on_stop {
            o.borrow_mut().push(Step {
                label: "reconcile:멈춘 run 의 대기 항목을 닫음".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State([run, 0]),
            });
        }
    }
    o.into_inner()
}

fn sinks4(s: &State4) -> Vec<&'static str> {
    let [run, w] = *s;
    let mut bad = Vec::new();
    if w == 1 || w == 2 {
        bad.push("I9");
    }
    if run != L && w == 3 {
        bad.push("C");
    }
    bad
}

type State12 = [i32; 13];
const F12: [&str; 13] = [
    "run", "vis", "dur", "mem", "cmd", "srv", "link", "wire", "b", "k", "want", "boot", "r2",
];
const INIT12: State12 = [L, 0, 0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0];

#[derive(Clone, Copy)]
struct Cfg12 {
    optimistic: bool,
    eof_unknown: bool,
    code4_checks_pending: bool,
    board_aborting_effective_only: bool,
    code0_cancelled: bool,
    deadline: bool,
    status_reread: bool,
    vm_timer: bool,
    server_tick: bool,
    offline_demotes: bool,
    pin_target: bool,
    ignore_sighup: bool,
    server_immortal: bool,
    power_loss: bool,
    f3: bool,
}

impl Default for Cfg12 {
    fn default() -> Self {
        Self {
            optimistic: false,
            eof_unknown: true,
            code4_checks_pending: true,
            board_aborting_effective_only: true,
            code0_cancelled: false,
            deadline: true,
            status_reread: true,
            vm_timer: true,
            server_tick: true,
            offline_demotes: true,
            pin_target: true,
            ignore_sighup: true,
            server_immortal: false,
            power_loss: true,
            f3: true,
        }
    }
}

fn card12(run: i32, vis: i32) -> i32 {
    if run == A {
        5
    } else if run == D {
        6
    } else if vis != 0 {
        1
    } else {
        0
    }
}

fn trans12(s: &State12, c: &Cfg12) -> Vec<Step<State12>> {
    let [
        run,
        vis,
        dur,
        mem,
        cmd,
        srv,
        link,
        wire,
        b,
        k,
        want,
        boot,
        r2,
    ] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let reach = link == 1 && srv == 1;

    let env = |lab: String, t: State12| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    };
    let prog = |lab: String, t: State12| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    };

    if b == 2 && vis == 0 {
        o.borrow_mut().push(Step {
            label: "검사".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("R1 띠는 '접수됨'인데 표지가 없다"),
        });
    }
    if (k == 5 && run != A) || (k == 6 && run != D) {
        o.borrow_mut().push(Step {
            label: "검사".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("R2 카드의 끝 상태가 원장과 다르다"),
        });
    }
    if r2 == 2 {
        o.borrow_mut().push(Step {
            label: "검사".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("R8 누르지 않은 다음 run 이 취소됐다"),
        });
    }

    if b != 1 && wire == 0 && k == 0 {
        if reach {
            let mut t = *s;
            t[10] = 1;
            t[7] = if c.pin_target { 1 } else { 2 };
            t[8] = if c.optimistic { 2 } else { 1 };
            env("user:화면에서 취소".to_string(), t);
        } else {
            let mut t = *s;
            t[10] = 1;
            t[8] = 3;
            env("user:화면에서 취소(닿지 않음)".to_string(), t);
        }
    }
    if cmd == 0 && run == L {
        let mut t = *s;
        t[4] = 1;
        env("other:V 의 터미널이나 폰이 af abort".to_string(), t);
    }
    if run == L && vis == 0 && (cmd == 0 || cmd == 1) {
        let mut t = *s;
        t[0] = D;
        env("run 이 완료됨(run.done)".to_string(), t);
    }
    if r2 == 0 && (run == A || run == D) {
        let mut t = *s;
        t[12] = 1;
        env("같은 카드에 다음 run 이 시작됨".to_string(), t);
    }
    if link == 1 {
        let mut t = *s;
        t[6] = 0;
        if wire >= 3 {
            t[7] = 0;
        }
        if !c.ignore_sighup && cmd != 0 {
            t[4] = 0;
        }
        env("net:연결 끊김(가던 응답은 유실)".to_string(), t);
        if wire == 1 || wire == 2 {
            let mut t2 = *s;
            t2[6] = 0;
            t2[7] = 0;
            env("net:연결 끊김(가던 요청도 유실)".to_string(), t2);
        }
    } else {
        let mut t = *s;
        t[6] = 1;
        env("net:연결 복구".to_string(), t);
    }
    if cmd != 0 {
        let mut t = *s;
        t[4] = 0;
        env("fault:V 의 중단 명령과 감시자가 죽음".to_string(), t);
    }
    if cmd == 1 {
        let mut t = *s;
        t[4] = 0;
        if reach && b == 1 && wire == 0 {
            t[7] = 6;
        }
        env("fault:표지를 공개하지 못함(종료 코드 1·3)".to_string(), t);
    }
    if cmd == 2 {
        let mut t = *s;
        t[4] = 3;
        env("fault:디렉터리 fsync 실패(표지는 보인다)".to_string(), t);
    }
    if srv == 1 && !c.server_immortal {
        let mut t = *s;
        t[5] = 0;
        if wire >= 3 {
            t[7] = 0;
        }
        env(
            "fault:V 의 Desk 서버가 죽음(가던 응답은 유실)".to_string(),
            t,
        );
    }
    if srv == 0 {
        let mut t = *s;
        t[5] = 1;
        env("V 의 Desk 서버가 다시 뜸".to_string(), t);
    }
    if boot > 0 && c.power_loss {
        let keep = if dur != 0 || run == A { vis } else { 0 };
        let mut t = *s;
        t[11] = boot - 1;
        t[4] = 0;
        t[3] = 0;
        t[5] = 0;
        t[7] = 0;
        t[1] = keep;
        if keep == 0 {
            t[2] = 0;
        }
        env(
            "fault:V 전원 장애(프로세스 전부 죽음, 내려가지 않은 표지는 사라짐)".to_string(),
            t,
        );
    }

    if (wire == 1 || wire == 2) && reach && cmd == 0 {
        if wire == 2 && r2 == 1 {
            let mut t = *s;
            t[12] = 2;
            t[7] = if b == 1 { 3 } else { 0 };
            prog(
                "V:--origin 이 가장 최근 요청(다음 run)을 찾아 취소".to_string(),
                t,
            );
        } else if run == A {
            let mut t = *s;
            t[7] = if b == 1 { 3 } else { 0 };
            prog("V:요청 도착, 이미 run.aborted → 종료 코드 0".to_string(), t);
        } else if run == D && vis == 1 {
            let mut t = *s;
            t[7] = if b == 1 { 7 } else { 0 };
            prog(
                "V:요청 도착, 완료된 run → 0 {\"already\":\"done\"}".to_string(),
                t,
            );
        } else {
            let mut t = *s;
            t[7] = 0;
            t[4] = 1;
            prog("V:요청 도착, af abort 시작".to_string(), t);
        }
    }
    if cmd == 1 {
        let mut t = *s;
        t[1] = 1;
        t[4] = 2;
        prog("V:commit gate 아래에서 link() 로 표지 공개".to_string(), t);
    }
    if cmd == 2 {
        let mut t = *s;
        t[2] = 1;
        t[4] = 3;
        prog("V:같은 gate 아래에서 디렉터리 fsync (접수)".to_string(), t);
    }
    if cmd == 3 {
        let resp = |code: i32| {
            if reach && b == 1 && wire == 0 {
                code
            } else {
                wire
            }
        };
        if run == L {
            let mut t = *s;
            t[3] = 0;
            t[0] = A;
            t[4] = 0;
            t[7] = resp(if dur != 0 { 3 } else { 5 });
            t[2] = 1;
            prog(
                "V:범위 종료, run.aborted 기록 → 종료 코드 0(fsync 가 실패했었으면 4 intent_durability)"
                    .to_string(),
                t,
            );
        } else {
            let mut t = *s;
            t[3] = 0;
            t[4] = 0;
            t[7] = resp(if dur != 0 { 7 } else { 5 });
            prog(
                "V:완료된 run 의 범위 종료 → 0 {\"already\":\"done\"}".to_string(),
                t,
            );
        }
        let mut t2 = *s;
        t2[4] = 0;
        t2[7] = resp(if dur != 0 { 4 } else { 5 });
        prog("V:예산 소진 → 종료 코드 4(정리 남음)".to_string(), t2);
    }
    let f2 = c.vm_timer || (c.server_tick && srv == 1);
    if vis == 1 && cmd == 0 && (mem != 0 || run == L || dur == 0) && f2 {
        let mut t = *s;
        t[3] = 0;
        t[2] = 1;
        if run == L {
            t[0] = A;
        }
        prog(
            "F2:범위 밖 후속 호출(상시 타이머, 서버의 주기 호출) → fsync 다시, 범위 종료, 승격"
                .to_string(),
            t,
        );
    }

    if wire >= 3 && link == 1 {
        if c.code0_cancelled && (wire == 3 || wire == 7) {
            let mut t = *s;
            t[7] = 0;
            t[8] = 2;
            t[9] = 5;
            prog(
                "C:[변이] 종료 코드 0 이면 표준 출력을 안 보고 카드를 '취소됨'으로".to_string(),
                t,
            );
        } else if wire == 3 {
            let mut t = *s;
            t[7] = 0;
            t[8] = 2;
            prog("C:응답 0 → 접수됨(카드는 board 가 바꾼다)".to_string(), t);
        } else if wire == 4 {
            let mut t = *s;
            t[7] = 0;
            t[8] = 2;
            prog("C:응답 4(intent_durability 없음) → 접수됨".to_string(), t);
        } else if wire == 5 {
            let mut t = *s;
            t[7] = 0;
            t[8] = if c.code4_checks_pending { 6 } else { 2 };
            let suffix = if c.code4_checks_pending {
                "효력 있음·저장 미확정"
            } else {
                "[변이] 접수됨"
            };
            prog(format!("C:응답 4(intent_durability) → {suffix}"), t);
        } else if wire == 6 {
            let mut t = *s;
            t[7] = 0;
            t[8] = 7;
            prog("C:응답 1·3 → 이번 요청 거절됨".to_string(), t);
        } else {
            let mut t = *s;
            t[7] = 0;
            t[8] = 0;
            prog("C:응답 0 already done → 띠 없음".to_string(), t);
        }
    }
    if b == 1 && c.deadline {
        let mut t = *s;
        t[8] = 3;
        if wire >= 3 {
            t[7] = 0;
        }
        prog("C:요청 기한 만료 → 미확인(가던 응답은 버림)".to_string(), t);
    }
    if b == 1 && link == 1 && wire == 0 && cmd == 0 {
        let mut t = *s;
        t[8] = if c.eof_unknown { 3 } else { 2 };
        let suffix = if c.eof_unknown {
            "미확인"
        } else {
            "[변이] 접수됨"
        };
        prog(format!("C:종료 코드 없이 닫힘 → {suffix}"), t);
    }
    if !reach && b == 6 && c.offline_demotes {
        let mut t = *s;
        t[8] = 3;
        prog("C:닿지 않음 → '효력 있음'을 미확인으로 내림".to_string(), t);
    }
    if reach && c.status_reread {
        let truth = card12(run, vis);
        if k != truth {
            let mut t = *s;
            t[9] = truth;
            prog("C:board 반영(card_state)".to_string(), t);
        }
        if run == A && (b == 3 || b == 6 || (b == 0 && want == 1)) {
            let mut t = *s;
            t[8] = 2;
            prog("C:board 가 CANCELLED → 접수됨".to_string(), t);
        } else if run == D && (b == 3 || b == 6) {
            let mut t = *s;
            t[8] = 0;
            prog("C:board 가 완료 → 띠 없음".to_string(), t);
        } else if run == L && vis == 1 && b == 3 {
            let mut t = *s;
            t[8] = if c.board_aborting_effective_only {
                6
            } else {
                2
            };
            let suffix = if c.board_aborting_effective_only {
                "효력 있음·저장 미확정"
            } else {
                "[변이] 접수됨"
            };
            prog(format!("C:board 가 ABORTING → {suffix}"), t);
        } else if run == L && vis == 0 && b == 6 {
            let mut t = *s;
            t[8] = 3;
            prog("C:board 에 표지 없음 → 미확인".to_string(), t);
        }
    }
    if c.f3
        && !o.borrow().iter().any(|st| st.kind == StepKind::Prog)
        && (b == 3 || b == 7)
        && want == 1
        && k == 0
        && reach
        && wire == 0
    {
        let mut t = *s;
        t[7] = if c.pin_target { 1 } else { 2 };
        t[8] = 1;
        prog("F3:사용자가 다시 누름(같은 대상)".to_string(), t);
    }
    o.into_inner()
}

fn check12(name: &str, c: &Cfg12, must: &[&str], show: bool) -> bool {
    let cfg = *c;
    let res = explore(
        INIT12,
        &cfg,
        show,
        trans12,
        move |s: &State12| {
            let [
                run,
                vis,
                dur,
                mem,
                cmd,
                srv,
                link,
                _wire,
                b,
                k,
                want,
                _boot,
                _r2,
            ] = *s;
            let mut bad = Vec::new();
            if vis == 1 && (mem != 0 || run == L || cmd != 0 || dur == 0) {
                bad.push("R3");
            }
            if b == 1 {
                bad.push("R4");
            }
            if link == 1 && srv == 1 {
                if k != card12(run, vis) || b == 6 || (b == 3 && (vis == 1 || run != L)) {
                    bad.push("R5");
                }
                if cfg.f3 && want == 1 && vis == 0 && run == L {
                    bad.push("R7");
                }
            } else if b == 6 {
                bad.push("R6");
            }
            bad
        },
        None::<fn(&State12) -> &'static str>,
        None::<fn(&State12) -> bool>,
    );
    let ok = report(name, &res, &F12, must.is_empty(), None, show);
    let got: BTreeSet<String> = found(&res)
        .into_iter()
        .map(|n| n.split('(').next().unwrap_or("").to_string())
        .collect();
    let missing: Vec<&str> = must.iter().copied().filter(|m| !got.contains(*m)).collect();
    if !must.is_empty() {
        println!(
            "    기대 성질 {}: {}",
            must.join(","),
            if missing.is_empty() {
                "나옴"
            } else {
                "!! 안 나옴"
            }
        );
    }
    ok && missing.is_empty()
}

fn main12(show: bool) -> bool {
    let mut ok = true;
    println!(
        "== 모델 12: 원격 표면(클라이언트와 core 기계 사이의 끊김, 표지의 효력과 내구화, 대상 고정) =="
    );
    ok &= check12("설계(모든 장치 켬)", &Cfg12::default(), &[], false);
    println!("-- 겹침 확인: 꺼도 반례가 없어야 한다");
    ok &= check12(
        "SIGHUP 무시 끔(F2 가 덮는다)",
        &Cfg12 {
            ignore_sighup: false,
            ..Cfg12::default()
        },
        &[],
        false,
    );
    ok &= check12(
        "F3 없음(다시 누르지 않아도 R1–R6, R8)",
        &Cfg12 {
            f3: false,
            ..Cfg12::default()
        },
        &[],
        false,
    );
    ok &= check12(
        "상시 타이머 끔 + 서버 불사 + 전원 장애 없음",
        &Cfg12 {
            vm_timer: false,
            server_immortal: true,
            power_loss: false,
            ..Cfg12::default()
        },
        &[],
        false,
    );
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    let muts: [(Cfg12, &str, &[&str]); 10] = [
        (
            Cfg12 {
                optimistic: true,
                ..Cfg12::default()
            },
            "remote_optimistic 보내자마자 '접수됨'",
            &["R1"],
        ),
        (
            Cfg12 {
                eof_unknown: false,
                ..Cfg12::default()
            },
            "remote_eof_accept 종료 코드 없는 종료를 접수로 봄",
            &["R1"],
        ),
        (
            Cfg12 {
                code4_checks_pending: false,
                ..Cfg12::default()
            },
            "remote_code4_durable 4 의 intent_durability 를 안 봄",
            &["R1"],
        ),
        (
            Cfg12 {
                board_aborting_effective_only: false,
                ..Cfg12::default()
            },
            "remote_aborting_durable ABORTING 을 접수로 봄",
            &["R1"],
        ),
        (
            Cfg12 {
                code0_cancelled: true,
                ..Cfg12::default()
            },
            "remote_code0_cancelled 종료 코드 0 을 '취소됨'으로 그림",
            &["R2"],
        ),
        (
            Cfg12 {
                vm_timer: false,
                ..Cfg12::default()
            },
            "remote_no_vm_timer 후속 호출이 Desk 서버뿐",
            &["R3"],
        ),
        (
            Cfg12 {
                deadline: false,
                ..Cfg12::default()
            },
            "remote_no_deadline 요청에 기한 없음",
            &["R4"],
        ),
        (
            Cfg12 {
                status_reread: false,
                ..Cfg12::default()
            },
            "remote_no_reread board 를 다시 읽지 않음",
            &["R5"],
        ),
        (
            Cfg12 {
                offline_demotes: false,
                ..Cfg12::default()
            },
            "remote_no_demote 끊겨도 '효력 있음'을 둠",
            &["R6"],
        ),
        (
            Cfg12 {
                pin_target: false,
                ..Cfg12::default()
            },
            "remote_retry_by_origin 대상을 고정하지 않음",
            &["R8"],
        ),
    ];
    let mut n = 0;
    for (cfg, name, must) in muts {
        let good = check12(name, &cfg, must, show);
        if good {
            n += 1;
        }
        ok &= good;
    }
    println!("변이 검출: {n} / {}", muts.len());
    ok
}

type State15 = [i32; 24];
const F15: [&str; 24] = [
    "run", "intent", "want", "pc", "lock", "adopt", "r1", "r2", "joA", "xA1", "xA2", "oA1", "oA2",
    "gA1", "gA2", "joB", "xB1", "xB2", "oB1", "oB2", "gB1", "gB2", "w1", "w2",
];
const INIT15: State15 = [
    L, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
const OWN15: [usize; 2] = [8, 15];
const WHO15: [&str; 2] = ["A", "B"];

#[derive(Clone, Copy)]
struct Cfg15 {
    max_parallel: i32,
    launch_check: bool,
    gate_recheck: [bool; 2],
    slot_single_check: bool,
    wait_all: bool,
    adopt_recheck: bool,
    pdeathsig: bool,
    job_claim: bool,
    claim_leaf_check: bool,
    claim_recheck: bool,
    dead_leaf_check: bool,
    stop_on_fail: bool,
    inleaf_b: bool,
    inleaf_claim: bool,
    inleaf_launch: bool,
}

impl Default for Cfg15 {
    fn default() -> Self {
        Self {
            max_parallel: 2,
            launch_check: true,
            gate_recheck: [true, true],
            slot_single_check: true,
            wait_all: true,
            adopt_recheck: true,
            pdeathsig: true,
            job_claim: true,
            claim_leaf_check: true,
            claim_recheck: true,
            dead_leaf_check: true,
            stop_on_fail: true,
            inleaf_b: false,
            inleaf_claim: true,
            inleaf_launch: false,
        }
    }
}

fn live15(x: i32) -> bool {
    (1..=3).contains(&x)
}

fn joined15(x: i32) -> bool {
    x == 2 || x == 3
}

fn xlock15(j: usize, k: usize) -> i32 {
    (1 + 4 * j + k) as i32
}

fn olock15(j: usize, k: usize) -> i32 {
    (3 + 4 * j + k) as i32
}

fn inleaf15(c: &Cfg15, j: usize) -> bool {
    c.inleaf_b && j == 1
}

fn claims15(c: &Cfg15, j: usize) -> bool {
    c.job_claim && (!inleaf15(c, j) || c.inleaf_claim)
}

fn members15(s: &State15) -> i32 {
    s[6] + s[7]
        + s[22]
        + s[23]
        + OWN15
            .iter()
            .map(|&b| {
                s[b] + i32::from(live15(s[b + 1]))
                    + i32::from(live15(s[b + 2]))
                    + i32::from(s[b + 3] != 0)
                    + i32::from(s[b + 4] != 0)
            })
            .sum::<i32>()
}

fn others15(s: &State15, c: &Cfg15, me: usize, k: usize, with_inleaf: bool) -> bool {
    (0..2).any(|j| {
        let b = OWN15[j];
        let x_seen = with_inleaf || !inleaf15(c, j);
        (b + 1 + k != me && x_seen && joined15(s[b + 1 + k]))
            || (b + 3 + k != me && joined15(s[b + 3 + k]))
    }) || (with_inleaf && s[22 + k] == 1)
}

fn admitted15(s: &State15) -> i32 {
    s[6] + s[7]
        + s[22]
        + s[23]
        + OWN15
            .iter()
            .flat_map(|&b| [b + 1, b + 2, b + 3, b + 4])
            .map(|i| i32::from(s[i] == 3))
            .sum::<i32>()
}

fn kill_all15(s: &State15) -> State15 {
    let mut t = *s;
    t[4] = 0;
    t[6] = 0;
    t[7] = 0;
    t[22] = 0;
    t[23] = 0;
    for &b in &OWN15 {
        t[b..b + 7].fill(0);
    }
    t
}

fn owner_gone15(s: &State15, c: &Cfg15, j: usize) -> State15 {
    let b = OWN15[j];
    let mut t = *s;
    t[b] = 0;
    for k in 0..2 {
        let x = s[b + 1 + k];
        if live15(x) && !inleaf15(c, j) {
            t[b + 3 + k] = x;
            t[b + 5 + k] = 0;
            if s[4] == xlock15(j, k) {
                t[4] = olock15(j, k);
            }
        }
        t[b + 1 + k] = 0;
    }
    t
}

fn trans15(s: &State15, c: &Cfg15) -> Vec<Step<State15>> {
    let [run, intent, want, pc, lock, adopt, ..] = *s;
    let mem = members15(s);
    let can_go = run == L && intent == 0;
    let o = std::cell::RefCell::new(Vec::new());
    let env = |lab: String, t: State15| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    };
    let prog = |lab: String, t: State15| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    };
    let viol = |lab: String, msg: &'static str| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
    };

    if pc == 0 && (run == L || run == P) {
        let mut t = *s;
        t[3] = 1;
        t[2] = 1;
        env("user:취소(범위 밖에서 af abort)".to_string(), t);
    }
    if pc == 0 && run == L && intent == 0 && want == 0 && lock == 0 {
        let mut t = *s;
        t[0] = P;
        env(
            "user:일시정지(lock 아래에서 run.paused 기록)".to_string(),
            t,
        );
    }
    if pc == 0 && run == P && intent == 0 && lock == 0 && mem == 0 {
        let mut t = *s;
        t[0] = L;
        env("user:재개(run.resumed)".to_string(), t);
    }
    if pc != 0 {
        let mut t = *s;
        t[3] = 0;
        env(format!("crash:중단 명령(pc={pc})"), t);
    }
    for k in 0..2 {
        if s[22 + k] == 1 {
            let mut t = *s;
            t[22 + k] = 0;
            prog(
                format!("워커 잎에 남은 리뷰어(프로바이더 {}):스스로 끝남", k + 1),
                t,
            );
        }
        if s[6 + k] == 1 {
            let mut t = *s;
            t[6 + k] = 0;
            prog(
                format!(
                    "감독자가 죽은 review 잎(프로바이더 {}):남은 리뷰어가 스스로 끝남",
                    k + 1
                ),
                t,
            );
        }
    }
    for j in 0..2 {
        let b = OWN15[j];
        let w = WHO15[j];
        let inl = inleaf15(c, j);
        if s[b] == 1 {
            env(
                if inl {
                    format!("crash:워커 잎 안의 job 주인 {w}, 리뷰어도 함께 끝남")
                } else {
                    format!("crash:job 주인 {w}(af continue). 슬롯 실행기는 아직 살아 있다")
                },
                owner_gone15(s, c, j),
            );
            if inl && (s[b + 1] == 3 || s[b + 2] == 3) {
                let mut t = owner_gone15(s, c, j);
                for k in 0..2 {
                    if s[b + 1 + k] == 3 {
                        t[22 + k] = 1;
                    }
                }
                env(
                    format!(
                        "crash:워커 잎 안의 job 주인 {w}, setsid 한 리뷰어의 손자가 워커 잎에 살아남음"
                    ),
                    t,
                );
            }
        }
        for k in 0..2 {
            let slot = k as i32 + 1;
            let (xi, oi, gi) = (b + 1 + k, b + 3 + k, b + 5 + k);
            let (x, ox) = (s[xi], s[oi]);
            let (xl, ol) = (xlock15(j, k), olock15(j, k));
            if live15(x) {
                let mut t = *s;
                t[xi] = 5;
                if lock == xl {
                    t[4] = 0;
                }
                env(
                    format!("crash:{w} 의 슬롯 {slot} 실행기(리뷰어는 PDEATHSIG 로 함께 죽음)"),
                    t,
                );
            }
            if x == 3 && !inl {
                let mut t = *s;
                t[xi] = 5;
                t[6 + k] = 1;
                env(
                    format!(
                        "crash:{w} 의 슬롯 {slot} 실행기, 리뷰어는 잎에 살아남음(잎 정리 실패, 감독자가 죽은 잎)"
                    ),
                    t,
                );
            }
            if x == 3 && inl {
                let mut t = *s;
                t[xi] = 5;
                t[22 + k] = 1;
                env(
                    format!(
                        "crash:워커 잎 안의 {w} 의 슬롯 {slot} 리뷰어, 손자가 워커 잎에 살아남음"
                    ),
                    t,
                );
            }
            if inl {
                continue;
            }
            if x == 1 && lock != 0 {
                let mut t = *s;
                t[xi] = 5;
                env(format!("gate:{w} 의 슬롯 {slot} run lock busy → 건너뜀"), t);
            }
            if x == 1 && lock == 0 && others15(s, c, xi, k, false) {
                let mut t = *s;
                t[xi] = 5;
                env(
                    format!(
                        "gate:{w} 의 슬롯 {slot} 같은 프로바이더의 잎이 2초 넘게 남음 → already_running"
                    ),
                    t,
                );
            }
            if ox != 0 {
                let mut t = *s;
                t[oi] = 0;
                t[gi] = 0;
                if lock == ol {
                    t[4] = 0;
                }
                env(format!("crash:{w} 의 슬롯 {slot} 고아 실행기"), t);
            }
            if ox == 3 {
                let mut t = *s;
                t[oi] = 0;
                t[gi] = 0;
                t[6 + k] = 1;
                env(
                    format!(
                        "crash:{w} 의 슬롯 {slot} 고아 실행기, 리뷰어는 잎에 살아남음(잎 정리 실패, 감독자가 죽은 잎)"
                    ),
                    t,
                );
            }
            if ox == 1 && lock == 0 && others15(s, c, oi, k, false) {
                let mut t = *s;
                t[oi] = 0;
                t[gi] = 0;
                env(
                    format!(
                        "gate:{w} 의 슬롯 {slot} 고아 실행기, 같은 프로바이더의 잎이 남음 → already_running"
                    ),
                    t,
                );
            }
        }
    }

    if pc == 1 {
        let mut t = *s;
        t[1] = 1;
        t[3] = 2;
        prog("abort:commit gate 아래에서 표지 공개".to_string(), t);
    }
    if pc == 2 {
        let mut t = kill_all15(s);
        t[3] = 3;
        prog(
            "abort:범위 cgroup.kill(job 주인, 슬롯 실행기, 고아, 리뷰어)".to_string(),
            t,
        );
    }
    if pc == 3 && lock == 0 {
        let mut t = *s;
        if run == L || run == P {
            t[0] = A;
        }
        t[2] = 0;
        t[3] = 0;
        prog("abort:lock 아래에서 run.aborted 기록".to_string(), t);
    }
    if intent == 1 && mem > 0 {
        prog(
            "F2:범위 밖 후속 호출의 조정 → 범위 cgroup.kill".to_string(),
            kill_all15(s),
        );
    }
    if run == P && mem > 0 {
        prog(
            "reconcile:paused 를 읽고 범위 cgroup.kill".to_string(),
            kill_all15(s),
        );
    }
    if intent == 1 && (run == L || run == P) && mem == 0 && lock == 0 {
        let mut t = *s;
        t[0] = A;
        t[2] = 0;
        prog(
            "F2:범위가 빈 것을 lock 아래에서 보고 표지를 승격(run.aborted)".to_string(),
            t,
        );
    }

    let no_claimant = (0..2).all(|j| !claims15(c, j) || s[OWN15[j]] == 0);
    let leaves_gone = !OWN15
        .iter()
        .any(|&b| joined15(s[b + 3]) || joined15(s[b + 4]));
    let dead_gone = s[6] == 0 && s[7] == 0;
    for j in 0..2 {
        let b = OWN15[j];
        let w = WHO15[j];
        let inl = inleaf15(c, j);
        let own_free = s[b] == 0 && s[b + 3] == 0 && s[b + 4] == 0;
        if !(own_free && adopt == 0 && can_go && lock == 0) || (inl && !c.inleaf_launch) {
            continue;
        }
        let claim = claims15(c, j);
        let free = !claim
            || (no_claimant
                && (!c.claim_leaf_check || leaves_gone)
                && (!c.dead_leaf_check || !inl || dead_gone));
        if !free {
            continue;
        }
        let mut t = *s;
        t[b] = 1;
        if claim {
            if c.dead_leaf_check && !inl {
                t[6] = 0;
                t[7] = 0;
            }
            for &b2 in &OWN15 {
                for k in 0..2 {
                    if t[b2 + 3 + k] != 0 {
                        t[b2 + 5 + k] = 1;
                    }
                }
            }
        }
        let what = match (claim, c.dead_leaf_check && !inl && !dead_gone) {
            (false, _) => "소유 없이",
            (true, true) => "감독자가 죽은 review 잎을 끝내고 지운 뒤 review-job 소유를 적고",
            (true, false) => "review-job 소유를 적고",
        };
        prog(
            if inl {
                format!("inleaf:워커 잎 안의 af continue {w} 가 lock 아래 검사 후 {what} 시작")
            } else {
                format!(
                    "outside:af continue {w} 가 lock 아래 검사, control 잎에 가입 후 {what} 시작"
                )
            },
            t,
        );
    }
    for j in 0..2 {
        let b = OWN15[j];
        let w = WHO15[j];
        let inl = inleaf15(c, j);
        if s[b] != 1 {
            continue;
        }
        let xs = [s[b + 1], s[b + 2]];
        let live_now = i32::from(live15(xs[0])) + i32::from(live15(xs[1]));
        let cap = if inl { 1 } else { c.max_parallel };
        let failed = xs.contains(&5);
        for k in 0..2 {
            let slot = k as i32 + 1;
            let ordered = k == 0 || xs[0] != 0;
            if xs[k] == 0 && ordered && live_now < cap && !(c.stop_on_fail && failed) {
                if c.launch_check && !can_go {
                    prog(
                        format!("job 주인 {w}:슬롯 {slot} 을 띄우기 전에 표지를 봄 → 2 로 끝남"),
                        owner_gone15(s, c, j),
                    );
                } else {
                    let mut t = *s;
                    t[b + 1 + k] = 1;
                    prog(format!("job 주인 {w}:슬롯 {slot} 실행기를 띄움"), t);
                }
            }
            if xs[k] == 4 {
                let mut t = *s;
                t[b + 1 + k] = 6;
                prog(
                    format!("job 주인 {w}:슬롯 {slot} 의 collected.json 수거"),
                    t,
                );
            }
        }
        let busy = xs.iter().any(|&x| live15(x) || x == 4);
        let all = xs.iter().all(|&x| x == 6);
        let some = xs.contains(&6);
        if !busy && failed {
            prog(
                format!(
                    "job 주인 {w}:거부·인터럽트·잎 정리 실패로 끝난 슬롯이 있음 → 아무 사실도 채택하지 않고 끝남"
                ),
                owner_gone15(s, c, j),
            );
        }
        let ready = if c.wait_all { !busy && all } else { some };
        if ready && lock == 0 {
            if c.adopt_recheck && !can_go {
                prog(
                    format!("job 주인 {w}:덧붙이기 직전에 표지·정지를 봄 → 쓰지 않고 끝남"),
                    owner_gone15(s, c, j),
                );
            } else if !can_go {
                viol(
                    format!("job 주인 {w}:표지를 다시 보지 않고 evidence.review 채택"),
                    "I12 표지·정지 뒤에 사실이 채택됨",
                );
            } else if !all {
                viol(
                    format!("job 주인 {w}:수거된 슬롯만으로 evidence.review 채택"),
                    "I12 모든 슬롯이 수거되기 전에 사실이 채택됨",
                );
            } else {
                let mut t = *s;
                t[b] = 0;
                t[b + 1] = 0;
                t[b + 2] = 0;
                t[5] = 1;
                prog(
                    format!(
                        "job 주인 {w}:lock 아래에서 슬롯 번호 순으로 evidence.review·cost.call 기록"
                    ),
                    t,
                );
            }
        }
    }
    for j in 0..2 {
        let b = OWN15[j];
        let w = WHO15[j];
        let inl = inleaf15(c, j);
        for k in 0..2 {
            let slot = k as i32 + 1;
            let (xi, oi, gi) = (b + 1 + k, b + 3 + k, b + 5 + k);
            let (x, ox, g) = (s[xi], s[oi], s[gi]);
            let (xl, ol) = (xlock15(j, k), olock15(j, k));
            let dead = s[6 + k] == 1;
            if inl {
                if x == 1 && lock == 0 {
                    if !can_go {
                        let mut t = *s;
                        t[xi] = 5;
                        prog(
                            format!("워커 잎 안의 {w}:슬롯 {slot} 띄우기 전 확인에서 거부"),
                            t,
                        );
                    } else if dead || others15(s, c, xi, k, true) {
                        viol(
                            format!("워커 잎 안의 {w}:슬롯 {slot} 리뷰어를 띄움"),
                            "I13 한 프로바이더에 리뷰어 둘(다른 job 의 리뷰어가 살아 있음)",
                        );
                    } else if admitted15(s) >= c.max_parallel {
                        viol(
                            format!("워커 잎 안의 {w}:슬롯 {slot} 리뷰어를 띄움"),
                            "I14 run 에서 동시에 살아 있는 승인된 리뷰어 수가 review.max_parallel 을 넘음",
                        );
                    } else {
                        let mut t = *s;
                        t[xi] = 3;
                        prog(
                            format!(
                                "워커 잎 안의 {w}:lock 아래 확인 후 슬롯 {slot} 리뷰어를 자식으로 띄움"
                            ),
                            t,
                        );
                    }
                }
                if x == 3 {
                    let mut t = *s;
                    t[xi] = 4;
                    prog(format!("워커 잎 안의 {w}:슬롯 {slot} 리뷰어 끝남"), t);
                }
                continue;
            }
            if x == 1 && lock == 0 && can_go && dead && c.slot_single_check {
                let mut t = *s;
                t[6 + k] = 0;
                prog(
                    format!(
                        "gate:{w} 의 슬롯 {slot} 4단계, 같은 프로바이더의 감독자가 죽은 잎을 끝내고 지움"
                    ),
                    t,
                );
            }
            let seen = others15(s, c, xi, k, false);
            let step4_ok = !c.slot_single_check || (!seen && !dead);
            if x == 1 && lock == 0 && (!can_go || step4_ok) {
                if !can_go {
                    let mut t = *s;
                    t[xi] = 5;
                    prog(
                        format!("gate:{w} 의 슬롯 {slot} 거부(run_not_live) → 건너뜀"),
                        t,
                    );
                } else if dead || others15(s, c, xi, k, true) {
                    viol(
                        format!("gate:{w} 의 슬롯 {slot} 가입"),
                        "I13 한 프로바이더에 리뷰어 둘(다른 job 의 리뷰어가 살아 있음)",
                    );
                } else {
                    let mut t = *s;
                    t[xi] = 2;
                    t[4] = xl;
                    prog(
                        format!(
                            "gate:{w} 의 슬롯 {slot} 검사 통과, 리뷰어가 review-<seq>-{slot} 잎에 가입"
                        ),
                        t,
                    );
                }
            }
            if x == 2 && lock == xl {
                if c.gate_recheck[k] && !can_go {
                    let mut t = *s;
                    t[xi] = 5;
                    t[4] = 0;
                    prog(
                        format!(
                            "gate:{w} 의 슬롯 {slot} 재확인에서 표지를 봄 → 리뷰어를 끝내고 거부"
                        ),
                        t,
                    );
                } else if !can_go {
                    viol(
                        format!("gate:{w} 의 슬롯 {slot} 승인"),
                        "I11 표지·정지 뒤에 리뷰어가 가입 중에서 살아 있음으로 감",
                    );
                } else if admitted15(s) >= c.max_parallel {
                    viol(
                        format!("gate:{w} 의 슬롯 {slot} 승인"),
                        "I14 run 에서 동시에 살아 있는 승인된 리뷰어 수가 review.max_parallel 을 넘음",
                    );
                } else {
                    let mut t = *s;
                    t[xi] = 3;
                    t[4] = 0;
                    prog(
                        format!("gate:{w} 의 슬롯 {slot} 승인 바이트 → 리뷰어 exec, lock 해제"),
                        t,
                    );
                }
            }
            if x == 3 {
                let mut t = *s;
                t[xi] = 4;
                prog(
                    format!(
                        "{w} 의 슬롯 {slot} 실행기:리뷰어 끝남 → 유출 검사 후 collected.json rename"
                    ),
                    t,
                );
            }
            let displaced = c.claim_recheck && g == 1;
            if ox == 1 && lock == 0 && can_go && displaced {
                let mut t = *s;
                t[oi] = 0;
                t[gi] = 0;
                prog(
                    format!(
                        "{w} 의 슬롯 {slot} 고아 실행기:게이트 2단계에서 review-job 이 새 주인의 것 → 거부"
                    ),
                    t,
                );
            }
            if ox == 1 && lock == 0 && can_go && !displaced && dead && c.slot_single_check {
                let mut t = *s;
                t[6 + k] = 0;
                prog(
                    format!(
                        "{w} 의 슬롯 {slot} 고아 실행기:4단계, 같은 프로바이더의 감독자가 죽은 잎을 끝내고 지움"
                    ),
                    t,
                );
            }
            let o_seen = others15(s, c, oi, k, false);
            let o_step4_ok = !c.slot_single_check || (!o_seen && !dead);
            if ox == 1 && lock == 0 && (!can_go || (!displaced && o_step4_ok)) {
                if !can_go {
                    let mut t = *s;
                    t[oi] = 0;
                    t[gi] = 0;
                    prog(
                        format!("{w} 의 슬롯 {slot} 고아 실행기:게이트 거부 → 끝남"),
                        t,
                    );
                } else if dead || others15(s, c, oi, k, true) {
                    viol(
                        format!("{w} 의 슬롯 {slot} 고아 실행기:가입"),
                        "I13 한 프로바이더에 리뷰어 둘(다른 job 의 리뷰어가 살아 있음)",
                    );
                } else {
                    let mut t = *s;
                    t[oi] = 2;
                    t[4] = ol;
                    prog(
                        format!("{w} 의 슬롯 {slot} 고아 실행기:게이트 검사 통과, 리뷰어 가입"),
                        t,
                    );
                }
            }
            if ox == 2 && lock == ol {
                if c.gate_recheck[k] && !can_go {
                    let mut t = *s;
                    t[oi] = 0;
                    t[gi] = 0;
                    t[4] = 0;
                    prog(
                        format!("{w} 의 슬롯 {slot} 고아 실행기:재확인에서 표지를 봄 → 거부"),
                        t,
                    );
                } else if !can_go {
                    viol(
                        format!("{w} 의 슬롯 {slot} 고아 실행기:승인"),
                        "I11 표지·정지 뒤에 리뷰어가 가입 중에서 살아 있음으로 감",
                    );
                } else if admitted15(s) >= c.max_parallel {
                    viol(
                        format!("{w} 의 슬롯 {slot} 고아 실행기:승인"),
                        "I14 run 에서 동시에 살아 있는 승인된 리뷰어 수가 review.max_parallel 을 넘음",
                    );
                } else {
                    let mut t = *s;
                    t[oi] = 3;
                    t[4] = 0;
                    prog(
                        format!("{w} 의 슬롯 {slot} 고아 실행기:승인 → 리뷰어 exec"),
                        t,
                    );
                }
            }
            if ox == 3 {
                let mut t = *s;
                t[oi] = 0;
                t[gi] = 0;
                prog(
                    format!("{w} 의 슬롯 {slot} 고아 실행기:리뷰어 끝남, 결과는 버려짐"),
                    t,
                );
            }
            if c.pdeathsig && ox != 0 && (lock == 0 || lock == ol) {
                let mut t = *s;
                t[oi] = 0;
                t[gi] = 0;
                t[4] = 0;
                prog(
                    format!(
                        "{w} 의 슬롯 {slot} 고아 실행기:PDEATHSIG(SIGTERM) → lock 아래에서 자기 잎을 끝내고 끝남"
                    ),
                    t,
                );
            }
        }
    }
    if adopt == 1 && can_go && lock == 0 {
        let mut t = *s;
        t[0] = D;
        prog("next():commit gate 아래에서 run.done 커밋".to_string(), t);
    }

    if !o
        .borrow()
        .iter()
        .any(|st| st.kind == StepKind::Prog && matches!(&st.target, Outcome::State(t) if t != s))
        && want == 1
        && pc == 0
        && intent == 0
        && (run == L || run == P)
    {
        let mut t = *s;
        t[3] = 1;
        prog("F3:취소를 낸 쪽이 다시 냄".to_string(), t);
    }
    o.into_inner()
}

fn sinks15(s: &State15) -> Vec<&'static str> {
    let [run, intent, want, pc, lock, ..] = *s;
    let mem = members15(s);
    let mut bad = Vec::new();
    if pc != 0 || lock != 0 || (run != L && mem != 0) {
        bad.push("C");
    }
    if (want == 1 || intent == 1) && run != A && run != D {
        bad.push("L1");
    }
    if intent == 1 && mem != 0 {
        bad.push("L1e");
    }
    if run == L && intent == 0 && want == 0 {
        bad.push("L2");
    }
    bad
}

fn cycle_class15(s: &State15) -> &'static str {
    if (s[2] == 1 || s[1] == 1) && s[0] != A && s[0] != D {
        "L1"
    } else if s[0] == L {
        "L2"
    } else {
        "C"
    }
}

fn check15(name: &str, c: &Cfg15, must: &[&str], show: bool) -> bool {
    let term = |s: &State15| s[0] == A || s[0] == D;
    let res = explore(
        INIT15,
        c,
        show,
        trans15,
        sinks15,
        Some(cycle_class15),
        Some(term),
    );
    let props = ["I6", "I11", "I12", "I13", "I14", "C", "L1", "L1e", "L2"];
    let ok = report(
        name,
        &res,
        &F15,
        must.is_empty(),
        if must.is_empty() { Some(&props) } else { None },
        show,
    );
    let got: BTreeSet<String> = found(&res)
        .into_iter()
        .map(|n| n.split('(').next().unwrap_or("").to_string())
        .collect();
    let missing: Vec<&str> = must.iter().copied().filter(|m| !got.contains(*m)).collect();
    if !must.is_empty() {
        println!(
            "    기대 성질 {}: {}",
            must.join(","),
            if missing.is_empty() {
                "나옴"
            } else {
                "!! 안 나옴"
            }
        );
    }
    ok && missing.is_empty()
}

fn main15(show: bool) -> bool {
    let mut ok = true;
    println!(
        "== 모델 15: 병렬 리뷰 슬롯(job 주인 둘, 주인마다 슬롯 실행기 둘·고아 실행기, 감독자가 죽은 잎, 워커 잎 안의 주인)과 중단·일시정지·재개 =="
    );
    let inleaf = Cfg15 {
        inleaf_b: true,
        ..Cfg15::default()
    };
    ok &= check15(
        "설계(모든 장치 켬, max_parallel 2)",
        &Cfg15::default(),
        &[],
        true,
    );
    ok &= check15(
        "설계(모든 장치 켬, max_parallel 1)",
        &Cfg15 {
            max_parallel: 1,
            ..Cfg15::default()
        },
        &[],
        true,
    );
    ok &= check15(
        "설계(B 는 워커 잎 안이라 리뷰어를 띄우지 않음, max_parallel 2)",
        &inleaf,
        &[],
        true,
    );
    ok &= check15(
        "설계(B 는 워커 잎 안이라 리뷰어를 띄우지 않음, max_parallel 1)",
        &Cfg15 {
            max_parallel: 1,
            ..inleaf
        },
        &[],
        true,
    );
    println!("-- 겹침 확인: 꺼도 반례가 없어야 한다");
    ok &= check15(
        "job 주인이 띄우기 전에 표지를 보지 않음(게이트가 덮는다)",
        &Cfg15 {
            launch_check: false,
            ..Cfg15::default()
        },
        &[],
        true,
    );
    ok &= check15(
        "슬롯 실행기의 PDEATHSIG 끔(run 소유와 2단계 소유 확인이 덮는다)",
        &Cfg15 {
            pdeathsig: false,
            ..Cfg15::default()
        },
        &[],
        true,
    );
    ok &= check15(
        "게이트 4단계의 같은 프로바이더 리뷰 잎 검사 끔(run 소유와 2단계 소유 확인이 덮는다)",
        &Cfg15 {
            slot_single_check: false,
            ..Cfg15::default()
        },
        &[],
        true,
    );
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    let mp1 = Cfg15 {
        max_parallel: 1,
        ..Cfg15::default()
    };
    let muts: [(Cfg15, &str, &[&str]); 10] = [
        (
            Cfg15 {
                gate_recheck: [true, false],
                ..Cfg15::default()
            },
            "둘째 슬롯의 게이트 재확인 끔",
            &["I11"],
        ),
        (
            Cfg15 {
                wait_all: false,
                ..Cfg15::default()
            },
            "일부 슬롯만 수거해도 채택",
            &["I12"],
        ),
        (
            Cfg15 {
                adopt_recheck: false,
                ..Cfg15::default()
            },
            "채택 직전의 표지·정지 재확인 끔",
            &["I12"],
        ),
        (
            Cfg15 {
                job_claim: false,
                ..mp1
            },
            "run 의 review-job 소유 끔(job 주인마다 셈, max_parallel 1)",
            &["I14"],
        ),
        (
            Cfg15 {
                claim_leaf_check: false,
                ..mp1
            },
            "소유를 잡을 때 감독자가 산 이전 리뷰 잎을 보지 않음(max_parallel 1)",
            &["I14"],
        ),
        (
            Cfg15 {
                dead_leaf_check: false,
                ..mp1
            },
            "소유를 잡을 때 감독자가 죽은 리뷰 잎을 비우지 않음(max_parallel 1)",
            &["I14"],
        ),
        (
            Cfg15 {
                claim_recheck: false,
                ..mp1
            },
            "슬롯 게이트 2단계에서 review-job 소유를 보지 않음(max_parallel 1)",
            &["I14"],
        ),
        (
            Cfg15 {
                stop_on_fail: false,
                ..mp1
            },
            "실패한 슬롯이 있어도 남은 슬롯을 띄움(max_parallel 1)",
            &["I14"],
        ),
        (
            Cfg15 {
                max_parallel: 1,
                inleaf_launch: true,
                inleaf_claim: false,
                ..inleaf
            },
            "워커 잎 안의 af continue 가 리뷰어를 띄우고 소유도 적지 않음(max_parallel 1)",
            &["I14"],
        ),
        (
            Cfg15 {
                max_parallel: 1,
                inleaf_launch: true,
                ..inleaf
            },
            "워커 잎 안의 af continue 가 소유를 적고 리뷰어를 띄움(max_parallel 1)",
            &["I14"],
        ),
    ];
    let mut n = 0;
    for (cfg, name, must) in muts {
        let good = check15(name, &cfg, must, show);
        if good {
            n += 1;
        }
        ok &= good;
    }
    println!("모델 15 변이 검출: {n} / {}", muts.len());
    ok
}

const MAX_EPOCH16: i32 = 2;

type State16 = [i32; 10];
const F16: [&str; 10] = [
    "legacy_estop",
    "epoch",
    "notify_pending",
    "turn",
    "turn_ep",
    "appr",
    "appr_ep",
    "waiter",
    "cleanup_err",
    "restarted",
];
const INIT16: State16 = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn seed_legacy_states(s: &State16, o: &mut Vec<Step<State16>>) {
    let mut with_turn = *s;
    with_turn[3] = 1;
    with_turn[4] = 0;
    o.push(Step {
        label: "env:업그레이드 전 레거시 estop=1 DB의 미종결 턴 존재".to_string(),
        kind: StepKind::Env,
        target: Outcome::State(with_turn),
    });

    let mut with_appr = *s;
    with_appr[3] = 3;
    with_appr[4] = 0;
    with_appr[5] = 2;
    with_appr[6] = 0;
    with_appr[7] = 2;
    o.push(Step {
        label: "env:업그레이드 전 레거시 estop=1 DB의 미소비 승인 대기자 존재".to_string(),
        kind: StepKind::Env,
        target: Outcome::State(with_appr),
    });
}

#[derive(Clone, Copy)]
struct Cfg16 {
    atomic_expiry_in_tx: bool,
    atomic_tx_rollback: bool,
    post_commit_notify_independent: bool,
    restart_clears_legacy_estop: bool,
    approve_generation_gate: bool,
    approval_epoch_fence: bool,
    turn_epoch_fence: bool,
}

impl Default for Cfg16 {
    fn default() -> Self {
        Self {
            atomic_expiry_in_tx: true,
            atomic_tx_rollback: true,
            post_commit_notify_independent: true,
            restart_clears_legacy_estop: true,
            approve_generation_gate: true,
            approval_epoch_fence: true,
            turn_epoch_fence: true,
        }
    }
}

fn trans16(s: &State16, c: &Cfg16) -> Vec<Step<State16>> {
    let [
        legacy_estop,
        epoch,
        notify_pending,
        turn,
        turn_ep,
        appr,
        appr_ep,
        waiter,
        cleanup_err,
        restarted,
    ] = *s;
    let mut o = Vec::new();

    if *s == INIT16 {
        seed_legacy_states(s, &mut o);
    }

    if legacy_estop == 1 && notify_pending == 0 && epoch < MAX_EPOCH16 {
        if !c.atomic_expiry_in_tx && matches!(appr, 1 | 2) {
            o.push(Step {
                label: "db:분리 트랜잭션 결함(세대 무효화 커밋 후 대기 승인 미만료 노출)"
                    .to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "I22 복원·이행 세대 트랜잭션과 대기 승인 만료가 분리되어 미만료 승인이 노출됨",
                ),
            });
        } else {
            let mut t = *s;
            t[0] = 0;
            t[1] = epoch + 1;
            t[2] = 1;
            t[8] = 0;
            if matches!(appr, 1 | 2) {
                t[5] = 4;
            }
            if turn == 1 {
                t[3] = 4;
            }
            o.push(Step {
                label: "db:1회성 이행·복원 원자 커밋(legacy_estop=0·epoch+1·대기 승인 만료)"
                    .to_string(),
                kind: StepKind::Env,
                target: Outcome::State(t),
            });
        }

        if c.atomic_tx_rollback {
            o.push(Step {
                label: "db:이행·복원 트랜잭션 쓰기 실패 → 전체 롤백(epoch·승인 유지)".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(*s),
            });
        } else {
            o.push(Step {
                label: "db:이행·복원 롤백 끔(일부 쓰기 실패 후 부분 커밋·성공 보고)".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I20 DB 쓰기 실패 시 롤백 없이 부분 커밋되거나 성공 보고됨"),
            });
        }
    }

    if legacy_estop == 0 && notify_pending == 0 && epoch < MAX_EPOCH16 && restarted == 0 {
        if !c.atomic_expiry_in_tx && appr == 1 {
            o.push(Step {
                label: "db:복원 분리 트랜잭션 결함(세대 증가 후 대기 승인 미만료 노출)".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "I22 복원·이행 세대 트랜잭션과 대기 승인 만료가 분리되어 미만료 승인이 노출됨",
                ),
            });
        } else {
            let mut t = *s;
            t[1] = epoch + 1;
            t[2] = 1;
            t[8] = 0;
            if appr == 1 {
                t[5] = 4;
            }
            o.push(Step {
                label: "host:백업 복원 세대 증가 원자 커밋(epoch+1·대기 승인 만료)".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(t),
            });
        }

        if c.atomic_tx_rollback {
            o.push(Step {
                label: "host:복원 트랜잭션 실패 → 전체 롤백(epoch·승인 유지)".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(*s),
            });
        } else {
            o.push(Step {
                label: "host:복원 롤백 끔(부분 커밋·성공 보고)".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I20 DB 쓰기 실패 시 롤백 없이 부분 커밋되거나 성공 보고됨"),
            });
        }
    }

    if notify_pending == 1 && cleanup_err == 0 {
        let mut err_state = *s;
        err_state[8] = 1;
        o.push(Step {
            label: "sweep:커밋 이후 후속 턴 정리 단계 오류 발생".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(err_state),
        });

        let mut t = *s;
        t[2] = 0;
        if appr == 4 && matches!(waiter, 1 | 2) {
            t[7] = 0;
        }
        if turn == 3 && t[7] == 0 {
            t[3] = 4;
        }
        o.push(Step {
            label: "gen:커밋 후 만료 대기자 깨움 및 후속 정리 완료".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    }

    if notify_pending == 1 && cleanup_err == 1 {
        let mut t = *s;
        t[2] = 0;
        t[8] = 0;
        if c.post_commit_notify_independent {
            if appr == 4 && matches!(waiter, 1 | 2) {
                t[7] = 0;
            }
            if turn == 3 && t[7] == 0 {
                t[3] = 4;
            }
        }
        o.push(Step {
            label: if c.post_commit_notify_independent {
                "gen:후속 정리 오류와 무관하게 커밋된 만료 대기자 깨움".to_string()
            } else {
                "gen:후속 정리 오류로 커밋된 만료 대기자 깨움 생략".to_string()
            },
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    }

    if notify_pending == 0 && restarted == 0 && epoch < MAX_EPOCH16 {
        if c.restart_clears_legacy_estop {
            let mut t = *s;
            t[0] = 0;
            t[1] = if legacy_estop == 1 { epoch + 1 } else { epoch };
            t[9] = 1;
            t[7] = 0;
            if matches!(turn, 1..=3) {
                t[3] = 4;
            }
            if appr == 2 || (legacy_estop == 1 && appr == 1) {
                t[5] = 4;
            }
            o.push(Step {
                label: "host:서버 재기동(legacy_estop=0 보장·epoch 보존/증가)".to_string(),
                kind: StepKind::Env,
                target: Outcome::State(t),
            });
        } else if legacy_estop == 1 {
            o.push(Step {
                label: "host:재기동 시 레거시 estop=1 재수화(폐기 위반)".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I21 서버 재기동 뒤 레거시 E-Stop 활성 상태가 남아 있음"),
            });
        }
    }

    if turn == 0 && legacy_estop == 0 {
        let mut t = *s;
        t[3] = 1;
        t[4] = epoch;
        o.push(Step {
            label: "turn:실행 인가(execution_generation 기록)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    }

    if turn == 1 {
        let blocked = legacy_estop == 1 || epoch != turn_ep;
        if c.turn_epoch_fence {
            let mut t = *s;
            t[3] = if blocked { 4 } else { 2 };
            o.push(Step {
                label: if blocked {
                    "turn:등록 후 세대 펜스 차단 → 취소".to_string()
                } else {
                    "turn:등록 후 세대 펜스 통과".to_string()
                },
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        } else if legacy_estop == 1 {
            o.push(Step {
                label: "turn:세대 펜스 끔(레거시 정지 미이행 중 등록 통과)".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I15 미이행 정지 중 턴이 실행 경계를 통과함"),
            });
        } else if epoch != turn_ep {
            o.push(Step {
                label: "turn:세대 펜스 끔(이전 세대 등록 통과)".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I16 이전 세대 턴이 복원·이행 후 실행됨"),
            });
        } else {
            let mut t = *s;
            t[3] = 2;
            o.push(Step {
                label: "turn:등록 통과".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    if turn == 2 {
        let blocked = legacy_estop == 1 || epoch != turn_ep;
        if c.turn_epoch_fence {
            let mut t = *s;
            t[3] = if blocked { 4 } else { 3 };
            o.push(Step {
                label: if blocked {
                    "turn:시도 경계 세대 펜스 차단 → 취소".to_string()
                } else {
                    "turn:시도 경계 세대 펜스 통과 → 실행".to_string()
                },
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        } else if legacy_estop == 1 {
            o.push(Step {
                label: "turn:세대 펜스 끔(레거시 정지 미이행 중 시도 통과)".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I15 미이행 정지 중 턴이 실행 경계를 통과함"),
            });
        } else if epoch != turn_ep {
            o.push(Step {
                label: "turn:세대 펜스 끔(이전 세대 시도 통과)".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I16 이전 세대 턴이 복원·이행 후 실행됨"),
            });
        } else {
            let mut t = *s;
            t[3] = 3;
            o.push(Step {
                label: "turn:실행 시작".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    if turn == 3 && appr == 0 && waiter == 0 && legacy_estop == 0 {
        let mut t = *s;
        t[5] = 1;
        t[6] = epoch;
        t[7] = 1;
        o.push(Step {
            label: "tool:도구 승인 요청(execution_generation 기록)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    }

    if matches!(appr, 1 | 4) && epoch != appr_ep && !c.approve_generation_gate {
        o.push(Step {
            label: "user:세대 게이트 끔(이전 세대 승인 수락)".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("I17 세대가 바뀐 도구 승인이 수락됨"),
        });
    }

    if appr == 1 && legacy_estop == 0 && epoch == appr_ep {
        let mut t = *s;
        t[5] = 2;
        if waiter == 1 {
            t[7] = 2;
        }
        o.push(Step {
            label: "user:도구 승인 수락(동일 세대, 대기자 깨움)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    }

    if waiter == 2 && appr == 2 {
        let blocked = legacy_estop == 1 || epoch != appr_ep;
        if c.approval_epoch_fence {
            let mut t = *s;
            if blocked {
                t[5] = 4;
                t[7] = 0;
                t[3] = 4;
                o.push(Step {
                    label: "tool:소비 직전 세대 펜스 차단 → 미소비 승인 만료·취소".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            } else {
                t[5] = 3;
                t[7] = 0;
                o.push(Step {
                    label: "tool:소비 직전 세대 펜스 통과 → 승인 소비·실행".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            }
        } else if legacy_estop == 1 {
            o.push(Step {
                label: "tool:승인 세대 펜스 끔(미이행 정지 중 승인 소비)".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I18 미이행 정지 중 대기 도구 승인이 소비·실행됨"),
            });
        } else if epoch != appr_ep {
            o.push(Step {
                label: "tool:승인 세대 펜스 끔(이전 세대 승인 소비)".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I19 이전 세대 도구 승인이 복원·이행 후 소비·실행됨"),
            });
        } else {
            let mut t = *s;
            t[5] = 3;
            t[7] = 0;
            o.push(Step {
                label: "tool:승인 소비·실행".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    if turn == 3 && waiter == 0 && matches!(appr, 0 | 3 | 4) {
        let mut t = *s;
        t[3] = 4;
        o.push(Step {
            label: "turn:실행 종료".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    }

    o
}

fn sinks16(s: &State16) -> Vec<&'static str> {
    let [
        legacy_estop,
        epoch,
        notify_pending,
        _,
        _,
        appr,
        appr_ep,
        waiter,
        _,
        restarted,
    ] = *s;
    let mut bad = Vec::new();
    if notify_pending != 0 {
        bad.push("L3");
    }
    if appr == 1 && appr_ep != epoch {
        bad.push("L4");
    }
    if (legacy_estop == 1 && (restarted == 1 || waiter != 0)) || (appr == 4 && waiter != 0) {
        bad.push("L5");
    }
    bad
}

fn check16(name: &str, cfg: &Cfg16, must: &[&str], show: bool) -> bool {
    let res = explore(
        INIT16,
        cfg,
        show,
        trans16,
        sinks16,
        None::<fn(&State16) -> &'static str>,
        None::<fn(&State16) -> bool>,
    );
    let props = [
        "I15", "I16", "I17", "I18", "I19", "I20", "I21", "I22", "L3", "L4", "L5", "C",
    ];
    let ok = report(
        name,
        &res,
        &F16,
        must.is_empty(),
        if must.is_empty() { Some(&props) } else { None },
        show,
    );
    let got: BTreeSet<String> = found(&res)
        .into_iter()
        .map(|n| n.split('(').next().unwrap_or("").to_string())
        .collect();
    let missing: Vec<&str> = must.iter().copied().filter(|m| !got.contains(*m)).collect();
    if !must.is_empty() {
        println!(
            "    기대 성질 {}: {}",
            must.join(","),
            if missing.is_empty() {
                "나옴"
            } else {
                "!! 안 나옴"
            }
        );
    }
    ok && missing.is_empty()
}

fn main16(show: bool) -> bool {
    let mut ok = true;
    println!("== 모델 16: 레거시 E-Stop 이행·복원 세대 원자 트랜잭션·롤백·재기동 무정지 보장 ==");
    ok &= check16("설계(모든 장치 켬)", &Cfg16::default(), &[], true);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    let muts: [(Cfg16, &str, &[&str]); 7] = [
        (
            Cfg16 {
                atomic_expiry_in_tx: false,
                ..Cfg16::default()
            },
            "세대 무효화 트랜잭션과 대기 승인 만료 분리(분리 트랜잭션 결함)",
            &["I22"],
        ),
        (
            Cfg16 {
                atomic_tx_rollback: false,
                ..Cfg16::default()
            },
            "이행·복원 DB 트랜잭션 롤백 끔(부분 커밋·허위 성공 결함)",
            &["I20"],
        ),
        (
            Cfg16 {
                post_commit_notify_independent: false,
                ..Cfg16::default()
            },
            "후속 정리 오류 시 커밋된 만료 대기자 깨움 생략",
            &["L5"],
        ),
        (
            Cfg16 {
                restart_clears_legacy_estop: false,
                ..Cfg16::default()
            },
            "서버 재기동 시 레거시 E-Stop 재수화(폐기 위반)",
            &["I21"],
        ),
        (
            Cfg16 {
                approve_generation_gate: false,
                ..Cfg16::default()
            },
            "도구 승인 수락 시 세대 게이트 끔",
            &["I17"],
        ),
        (
            Cfg16 {
                approval_epoch_fence: false,
                ..Cfg16::default()
            },
            "도구 승인 소비 직전 세대 펜스 끔",
            &["I18", "I19"],
        ),
        (
            Cfg16 {
                turn_epoch_fence: false,
                ..Cfg16::default()
            },
            "턴 실행 경계 세대 펜스 끔",
            &["I15", "I16"],
        ),
    ];
    let mut n = 0;
    for (cfg, name, must) in muts {
        let good = check16(name, &cfg, must, show);
        if good {
            n += 1;
        }
        ok &= good;
    }
    println!("모델 16 변이 검출: {n} / {}", muts.len());
    ok
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum BudgetFault {
    None,
    WholeSession,
    DropQueue,
    LeaveOldCard,
    LateMark,
    SplitClose,
}

fn budget_stop(fault: BudgetFault, resume_at: usize) -> bool {
    let mut running = [true, false];
    let mut cards = [true, false];
    let mut queued = true;
    let mut paused = false;
    let mut denied = false;
    let mut renewed = false;
    let mut pending_close = false;
    let marked = fault != BudgetFault::LateMark;
    for step in 0..4 {
        if step == resume_at {
            if !marked {
                return false;
            }
            renewed = true;
            running[1] = true;
            cards[1] = true;
            paused = false;
            denied = false;
        }
        match step {
            0 if !renewed => {
                paused = true;
                pending_close = fault == BudgetFault::SplitClose;
                denied = !pending_close;
            }
            1 if pending_close => denied = true,
            2 => {
                let another_turn_runs = running[1];
                running[0] = false;
                if fault == BudgetFault::WholeSession {
                    running[1] = false;
                }
                if fault == BudgetFault::DropQueue {
                    queued = false;
                }
                if !another_turn_runs || fault != BudgetFault::LeaveOldCard {
                    cards[0] = false;
                }
            }
            _ => {}
        }
        if renewed && (paused || denied) {
            return false;
        }
    }
    queued
        && running == [false, renewed]
        && cards == running
        && paused == !renewed
        && denied == paused
}

fn budget_races() -> bool {
    use BudgetFault::*;
    let failures = |fault| (0..=4).filter(|at| !budget_stop(fault, *at)).count();
    let normal = failures(None);
    let faults = [WholeSession, DropQueue, LeaveOldCard, LateMark, SplitClose];
    let mut detected = 0;
    for fault in faults {
        let count = failures(fault);
        println!("budget stop {fault:?}: {count} counterexamples");
        detected += usize::from(count > 0);
    }
    println!(
        "budget stop: {normal} counterexamples, {detected}/{} mutations",
        faults.len()
    );
    if normal != 0 || detected != faults.len() {
        return false;
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Event {
        Resume,
        LateUsage,
        Recheck,
    }
    use Event::*;
    let mut checked = 0;
    for first in [Resume, LateUsage, Recheck] {
        for second in [Resume, LateUsage, Recheck] {
            for third in [Resume, LateUsage, Recheck] {
                if first == second || first == third || second == third {
                    continue;
                }
                for blocked in [false, true] {
                    let started_with = 0;
                    let mut current = started_with;
                    let mut spent = [100, 0];
                    let mut paused = true;
                    let mut reservation_denied = false;
                    for event in [first, second, third] {
                        match event {
                            Resume if !blocked => {
                                current = 1;
                                paused = false;
                            }
                            Resume => {}
                            LateUsage => spent[started_with] += 1,
                            Recheck if spent[current] >= 100 => {
                                paused = true;
                                reservation_denied = true;
                            }
                            Recheck => {}
                        }
                        if paused != (current == started_with) || spent[1] != 0 {
                            return false;
                        }
                    }
                    if blocked && !reservation_denied {
                        return false;
                    }
                    checked += 1;
                }
            }
        }
    }
    println!("budget stop / resume: {checked} schedules");
    checked == 12
}

#[derive(Clone, Copy, PartialEq)]
enum WorkFault {
    None,
    LateLock,
    StaleParent,
    CancelWrite,
}

fn work_pause_races() -> bool {
    let failures = |fault| {
        let mut bad = 0;
        for resume_at in 0..=2 {
            for archive_at in 0..=5 {
                for disconnect_at in 0..=5 {
                    let mut db_paused = false;
                    let mut af_paused = false;
                    let mut notified = false;
                    let mut accepted = false;
                    for step in 0..5 {
                        if resume_at == step && (step == 2 || fault == WorkFault::LateLock) {
                            accepted = db_paused && archive_at > step;
                        }
                        if step == 2 && resume_at < step && fault != WorkFault::LateLock {
                            accepted = db_paused && archive_at > step;
                        }
                        if disconnect_at <= step && fault == WorkFault::CancelWrite {
                            break;
                        }
                        match step {
                            0 => af_paused = true,
                            1 => db_paused = true,
                            2 if accepted => af_paused = false,
                            3 if accepted
                                && archive_at <= step
                                && fault != WorkFault::StaleParent =>
                            {
                                af_paused = true;
                            }
                            3 if accepted => db_paused = false,
                            4 => notified = true,
                            _ => {}
                        }
                    }
                    if db_paused != af_paused || db_paused != (archive_at <= 3) || !notified {
                        bad += 1;
                    }
                }
            }
        }
        bad
    };
    let bad = failures(WorkFault::None);
    let caught = [
        WorkFault::LateLock,
        WorkFault::StaleParent,
        WorkFault::CancelWrite,
    ]
    .into_iter()
    .filter(|fault| failures(*fault) > 0)
    .count();
    println!("work pause / resume: 108 schedules, {bad} counterexamples, {caught}/3 mutations");
    bad == 0 && caught == 3
}

fn main() -> ExitCode {
    let mut allok = true;
    let p1 = [
        "I1", "I1b", "I2", "I3", "I4", "I5", "I6", "I7", "I10", "C", "L1", "L1e", "L1p", "L2",
    ];
    let tr = std::env::args().any(|a| a == "--trace");
    let term = |s: &State1| s[0] == A || s[0] == D;
    let run1 = |cfg: &Cfg1| {
        explore(
            INIT1,
            cfg,
            tr,
            trans1,
            sink_checks1,
            Some(cycle_class1),
            Some(term),
        )
    };

    println!("== 모델 1: run 단위 취소·일시정지·재개 (7판: 멈춘 감시자, 후속 호출의 위치) ==");
    allok &= report(
        "설계(모든 장치 켬, F2 성립)",
        &run1(&Cfg1::default()),
        &F1,
        true,
        Some(&p1),
        true,
    );
    println!("-- 겹침 확인: 꺼도 반례가 없어야 하는 보조 장치");
    for (cfg, name) in [
        (
            Cfg1 {
                guard: false,
                ..Cfg1::default()
            },
            "감시자 끔(지연만 늘어난다)",
        ),
        (
            Cfg1 {
                pdeathsig: false,
                ..Cfg1::default()
            },
            "PDEATHSIG 끔(고아 잎 규칙이 덮는다)",
        ),
        (
            Cfg1 {
                sup_watch: false,
                ..Cfg1::default()
            },
            "감독자의 표지 감시 끔(후속 호출이 덮는다)",
        ),
        (
            Cfg1 {
                gate_recheck: false,
                ..Cfg1::default()
            },
            "잎에 넣을 때의 게이트 재검사 끔(control 잎이 덮는다)",
        ),
        (
            Cfg1 {
                inleaf_no_guard: false,
                ..Cfg1::default()
            },
            "잎 안의 af 가 감시자를 뗌(감시자의 유효성 확인이 덮는다)",
        ),
    ] {
        allok &= report(name, &run1(&cfg), &F1, true, None, true);
    }

    println!("-- 고장 모델의 밖: 후속 af 호출·타이머가 한 번도 없을 때(진행 가정 F2 불성립)");
    let nof = Cfg1 {
        followup: false,
        ..Cfg1::default()
    };
    allok &= report(
        "후속 호출 없음. 감시자·감독자는 죽지 않는다고 가정",
        &run1(&Cfg1 {
            immortal: true,
            ..nof
        }),
        &F1,
        true,
        None,
        true,
    );
    allok &= report(
        "후속 호출 없음 [고장 모델의 밖: 반례가 나와야 한다]",
        &run1(&nof),
        &F1,
        false,
        None,
        tr,
    );
    allok &= report(
        "  겹침: 감독자의 종료가 감시자·중단 명령에도 닿음(감독자가 이어받아 수렴한다)",
        &run1(&Cfg1 {
            immortal: true,
            kill_only_leaf: false,
            ..nof
        }),
        &F1,
        true,
        None,
        true,
    );

    let mut nf = 0;
    for (cfg, name) in [
        (
            Cfg1 {
                immortal: true,
                guard_waits: false,
                ..nof
            },
            "  변이: 감시자가 명령보다 먼저 끝날 수 있음",
        ),
        (
            Cfg1 {
                immortal: true,
                sup_watch: false,
                ..nof
            },
            "  변이: 감독자가 표지를 보지 않음",
        ),
    ] {
        let ok = report(name, &run1(&cfg), &F1, false, None, tr);
        if ok {
            nf += 1;
        }
        allok &= ok;
    }

    println!("-- 변이: 장치를 끈다. 반례가 나와야 한다");
    let muts: [(Cfg1, &str); 23] = [
        (
            Cfg1 {
                spawn_gate: false,
                ..Cfg1::default()
            },
            "실행 게이트 끔",
        ),
        (
            Cfg1 {
                attempt_check: false,
                ..Cfg1::default()
            },
            "게이트의 attempt 검사 끔",
        ),
        (
            Cfg1 {
                single_check: false,
                ..Cfg1::default()
            },
            "게이트의 단일 워커 검사 끔",
        ),
        (
            Cfg1 {
                gate_intent_check: false,
                ..Cfg1::default()
            },
            "게이트의 표지 확인 끔(승인 직전 재확인 포함)",
        ),
        (
            Cfg1 {
                gate_recheck: false,
                control_leaf: false,
                ..Cfg1::default()
            },
            "잎에 넣을 때의 재검사도 control 잎도 없음(범위 밖 af continue)",
        ),
        (
            Cfg1 {
                commit_gate: false,
                ..Cfg1::default()
            },
            "commit gate 끔(표지 확인과 rename 사이가 열림)",
        ),
        (
            Cfg1 {
                recheck_under_lock: false,
                ..Cfg1::default()
            },
            "조정이 lock 아래에서 다시 읽지 않음(낡은 조정)",
        ),
        (
            Cfg1 {
                sweep_handover: false,
                ..Cfg1::default()
            },
            "후속 호출의 sweep 이 감시자에게 인계하지 않음(2초만 시도)",
        ),
        (
            Cfg1 {
                guard_progress: false,
                ..Cfg1::default()
            },
            "감시자의 유효성 확인 끔(멈춘 감시자를 살아 있다고 보고 새로 떼지 않음)",
        ),
        (
            Cfg1 {
                guard_progress: false,
                inleaf_no_guard: false,
                env_guard_stop: false,
                ..Cfg1::default()
            },
            "잎 안의 af 가 뗀 감시자를 유효하다고 봄(감시자는 멈추지 않는 환경)",
        ),
        (
            Cfg1 {
                control_leaf: false,
                ..Cfg1::default()
            },
            "범위 밖에서 일하는 af 가 control 잎에 들어가지 않음",
        ),
        (
            Cfg1 {
                cgroup: false,
                ..Cfg1::default()
            },
            "cgroup 끔(프로세스 그룹만 종료)",
        ),
        (
            Cfg1 {
                freeze: false,
                frozen_wait: false,
                ..Cfg1::default()
            },
            "동결 끔",
        ),
        (
            Cfg1 {
                frozen_wait: false,
                ..Cfg1::default()
            },
            "동결 완료 대기 끔",
        ),
        (
            Cfg1 {
                thaw: false,
                ..Cfg1::default()
            },
            "기록 없는 동결 해제 끔",
        ),
        (
            Cfg1 {
                busy_not_failure: false,
                ..Cfg1::default()
            },
            "busy 를 실패로 처리",
        ),
        (
            Cfg1 {
                refusal_not_failure: false,
                ..Cfg1::default()
            },
            "게이트 거부를 실패로 처리",
        ),
        (
            Cfg1 {
                live_orphan: false,
                ..Cfg1::default()
            },
            "리뷰 변이 1: 고아 잎 정리 끔(게이트는 명세대로)",
        ),
        (
            Cfg1 {
                die_with_host: false,
                ..Cfg1::default()
            },
            "호스트가 죽어도 감독자가 남음",
        ),
        (
            Cfg1 {
                holder_deadline: false,
                ..Cfg1::default()
            },
            "오래 쥔 lock 보유자를 끝내지 않음",
        ),
        (
            Cfg1 {
                intent: false,
                ..Cfg1::default()
            },
            "취소 의사 표지 끔",
        ),
        (
            Cfg1 {
                owner_evidence: false,
                ..Cfg1::default()
            },
            "lock 보유자 확인 실패(표지는 있음. L1e 는 유지돼야 한다)",
        ),
        (
            Cfg1 {
                owner_evidence: false,
                intent: false,
                ..Cfg1::default()
            },
            "리뷰 변이 2: lock 을 못 잡으면 기록 없이 포기(종료 코드 3)",
        ),
    ];
    let mut caught = 0;
    for (cfg, name) in muts {
        let ok = report(name, &run1(&cfg), &F1, false, None, tr);
        if ok {
            caught += 1;
        }
        allok &= ok;
    }
    println!("모델 1 변이 검출: {} / {}", caught + nf, muts.len() + 2);
    println!();

    println!("== 모델 2: 프로젝트/전체 단위 보류 ==");
    let c2 = |s: &State2| if converged2(s) { Vec::new() } else { vec!["C"] };
    let base2_res = explore(
        INIT2,
        &Cfg2::default(),
        tr,
        trans2,
        c2,
        None::<fn(&State2) -> &'static str>,
        None::<fn(&State2) -> bool>,
    );
    allok &= report("설계(모든 장치 켬)", &base2_res, &F2, true, None, true);
    let mut n2 = 0;
    for (cfg, name) in [
        (
            Cfg2 {
                start_gate: false,
                ..Cfg2::default()
            },
            "af start 의 보류 검사 끔",
        ),
        (
            Cfg2 {
                spawn_gate: false,
                ..Cfg2::default()
            },
            "실행 게이트의 보류 검사 끔",
        ),
        (
            Cfg2 {
                reconcile_anyone: false,
                ..Cfg2::default()
            },
            "조정을 호스트만 함",
        ),
    ] {
        let r = explore(
            INIT2,
            &cfg,
            false,
            trans2,
            c2,
            None::<fn(&State2) -> &'static str>,
            None::<fn(&State2) -> bool>,
        );
        let ok = report(name, &r, &F2, false, None, false);
        if ok {
            n2 += 1;
        }
        allok &= ok;
    }
    println!("모델 2 변이 검출: {n2} / 3");
    println!();

    println!("== 모델 3: 시작과 취소의 경합(요청 R, 동시 재시도, 다시 시작 R′, starter 사망) ==");
    let p3 = ["S1", "S2", "S3", "S5", "S6", "J", "C"];
    let base3_res = explore(
        INIT3,
        &Cfg3::default(),
        tr,
        trans3,
        sinks3,
        None::<fn(&State3) -> &'static str>,
        None::<fn(&State3) -> bool>,
    );
    allok &= report("설계(모든 장치 켬)", &base3_res, &F3, true, Some(&p3), true);
    let mut n3 = 0;
    let m3: [(Cfg3, &str); 8] = [
        (
            Cfg3 {
                idempotent: false,
                ..Cfg3::default()
            },
            "시작 멱등(요청 id 를 최종 확인에서 다시 봄) 끔",
        ),
        (
            Cfg3 {
                tomb_check: false,
                ..Cfg3::default()
            },
            "시작의 묘비 검사 끔",
        ),
        (
            Cfg3 {
                by_origin: false,
                ..Cfg3::default()
            },
            "취소 대상을 lock 밖에서 '가장 최근 run' 으로 정함(3판)",
        ),
        (
            Cfg3 {
                requested_first: false,
                ..Cfg3::default()
            },
            "start.requested 를 먼저 적지 않음",
        ),
        (
            Cfg3 {
                journal_link: false,
                ..Cfg3::default()
            },
            "요청에서 journal 을 찾을 수 없음(run id 를 요청에 적지 않음)",
        ),
        (
            Cfg3 {
                sweep_sees_requests: false,
                ..Cfg3::default()
            },
            "sweep·reconcile 이 genesis 없는 요청을 보지 않음(run 만 봄)",
        ),
        (
            Cfg3 {
                start_scope: false,
                ..Cfg3::default()
            },
            "시작 범위 없음(죽은 starter 의 후손이 되돌리기 뒤에 워크트리를 다시 만든다)",
        ),
        (
            Cfg3 {
                start_scope_unique: false,
                ..Cfg3::default()
            },
            "시작 범위의 이름이 요청마다 다르지 않음(요청 id 를 잘라 R 과 R′ 이 같은 cgroup 을 쓴다)",
        ),
    ];
    for (cfg, name) in m3 {
        let r = explore(
            INIT3,
            &cfg,
            tr,
            trans3,
            sinks3,
            None::<fn(&State3) -> &'static str>,
            None::<fn(&State3) -> bool>,
        );
        let ok = report(name, &r, &F3, false, None, tr);
        if ok {
            n3 += 1;
        }
        allok &= ok;
    }
    println!("모델 3 변이 검출: {n3} / {}", m3.len());
    println!();

    println!("== 모델 4: 대기와 기한 ==");
    let p4 = ["I9", "C"];
    let base4_res = explore(
        INIT4,
        &Cfg4::default(),
        tr,
        trans4,
        sinks4,
        None::<fn(&State4) -> &'static str>,
        None::<fn(&State4) -> bool>,
    );
    allok &= report("설계(모든 장치 켬)", &base4_res, &F4, true, Some(&p4), true);
    let mut n4 = 0;
    for (cfg, name) in [
        (
            Cfg4 {
                deadlines: false,
                ..Cfg4::default()
            },
            "대기 기한 끔",
        ),
        (
            Cfg4 {
                close_on_stop: false,
                ..Cfg4::default()
            },
            "멈춘 run 의 대기 항목을 닫지 않음",
        ),
    ] {
        let r = explore(
            INIT4,
            &cfg,
            false,
            trans4,
            sinks4,
            None::<fn(&State4) -> &'static str>,
            None::<fn(&State4) -> bool>,
        );
        let ok = report(name, &r, &F4, false, None, false);
        if ok {
            n4 += 1;
        }
        allok &= ok;
    }
    println!("모델 4 변이 검출: {n4} / 2");
    println!();

    allok &= main12(tr);
    println!();
    allok &= main15(tr);
    println!();
    allok &= main16(tr);
    println!();
    allok &= estop_retirement::check(tr);
    println!();
    allok &= subagent::check(tr);
    println!();
    allok &= web_stop::check(tr);
    println!();
    allok &= d22_orchestration::check(tr);
    println!();
    allok &= encrypted_remote::check(tr);
    println!();
    allok &= agy_cancel_permission::check(tr);
    println!();
    allok &= grok_acp_cancel::check(tr);
    allok &= session_stop::check(tr);
    println!();
    allok &= team_stop::check(tr);
    allok &= budget_races();
    allok &= work_pause_races();
    println!();
    allok &= stop_check::check(tr);
    println!();
    allok &= workflow_cancel_abort::check(tr);
    println!();
    allok &= workflow_trial_stop::check(tr);
    allok &= bounded_repair::check();
    allok &= effect_send::check();
    allok &= parallel::check();
    println!();
    println!(
        "결과: {}",
        if allok {
            "기대대로"
        } else {
            "기대와 다른 항목 있음"
        }
    );
    if allok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
