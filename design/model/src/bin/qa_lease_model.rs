use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const Q: i32 = 0;
const LS: i32 = 1;
const RN: i32 = 2;
const UK: i32 = 3;
const RP: i32 = 4;
const CN: i32 = 5;

const F13: [&str; 15] = [
    "att", "h", "hs", "rw", "jn", "dv", "execs", "res", "jres", "link", "nd", "cq", "res0", "ev",
    "sc",
];

type State13 = [i32; 15];

#[derive(Clone, Copy)]
struct Cfg13 {
    lease_expiry: bool,
    requeue_running: bool,
    journal_exclusive: bool,
    start_ack_first: bool,
    rerun_on_restart: bool,
    reap_before_report: bool,
    cancel_optimistic: bool,
    first_wins: bool,
    accept_late_result: bool,
    reject_recovery: bool,
    recovery_ignores_cancel: bool,
    clock_jump: bool,
    cancel_ack_before_reap: bool,
    cancel_ack_drop_unsettled: bool,
    expiry_boundary_atomic: bool,
    expiry_boundary_accepts_any: bool,
    gate_loss_reports_interrupted: bool,
    stale_report_acks_cancel: bool,
}

impl Default for Cfg13 {
    fn default() -> Self {
        Self {
            lease_expiry: true,
            requeue_running: false,
            journal_exclusive: true,
            start_ack_first: true,
            rerun_on_restart: false,
            reap_before_report: true,
            cancel_optimistic: false,
            first_wins: true,
            accept_late_result: false,
            reject_recovery: false,
            recovery_ignores_cancel: false,
            clock_jump: false,
            cancel_ack_before_reap: false,
            cancel_ack_drop_unsettled: false,
            expiry_boundary_atomic: true,
            expiry_boundary_accepts_any: false,
            gate_loss_reports_interrupted: false,
            stale_report_acks_cancel: true,
        }
    }
}

const INIT13: State13 = [Q, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0];

fn trans13(s: &State13, c: &Cfg13) -> Vec<Step<State13>> {
    let [
        att,
        h,
        hs,
        rw,
        jn,
        dv,
        execs,
        res,
        jres,
        link,
        nd,
        cq,
        res0,
        ev,
        _sc,
    ] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let up = link == 1 && nd == 1;

    let env = |lab: String, t: State13| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    };
    let prog = |lab: String, t: State13| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    };
    let start = |lab: &str, force: bool, next_rw: i32| {
        if jn != 0 && c.journal_exclusive && !force {
            let mut nx = *s;
            nx[1] = if jres != 0 { 4 } else { 5 };
            nx[4] = 1;
            nx[3] = next_rw;
            o.borrow_mut().push(Step {
                label: format!("{lab} → 저널에 이미 있음: 실행하지 않고 저널의 것으로 보고"),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        } else if execs >= 1 {
            o.borrow_mut().push(Step {
                label: lab.to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("Q1 같은 작업이 기기에서 두 번 실행을 시작했다"),
            });
        } else {
            let mut nx = *s;
            nx[1] = 3;
            nx[4] = 1;
            nx[5] = 1;
            nx[6] = execs + 1;
            nx[3] = next_rw;
            o.borrow_mut().push(Step {
                label: lab.to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        }
    };

    if (att == RP || att == CN) && dv == 1 {
        o.borrow_mut().push(Step {
            label: "검사".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("Q3 끝 상태인데 기기가 점유돼 있다"),
        });
    }
    if res0 != 0 && res != res0 {
        o.borrow_mut().push(Step {
            label: "검사".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("Q2 기록된 결과가 처음 기록과 다르다"),
        });
    }

    if link == 1 {
        let mut t = *s;
        t[9] = 0;
        t[3] = 0;
        env("net:연결 끊김(가던 응답은 유실)".to_string(), t);
    } else {
        let mut t = *s;
        t[9] = 1;
        env("net:연결 복구".to_string(), t);
    }
    if nd == 1 {
        let mut t = *s;
        t[10] = 0;
        t[3] = 0;
        t[1] = match h {
            1 | 2 => 0,
            3 => 5,
            _ => h,
        };
        env(
            "fault:노드 프로세스가 죽음(자식은 기기에 남을 수 있다)".to_string(),
            t,
        );
    } else {
        let mut t = *s;
        t[10] = 1;
        env("노드 재시작".to_string(), t);
    }
    if rw != 0 {
        let mut t = *s;
        t[3] = 0;
        env("net:응답 유실".to_string(), t);
    }
    if cq == 0 && (att == Q || att == LS || att == RN || att == UK) {
        if att == Q {
            let mut t = *s;
            t[11] = 1;
            t[0] = CN;
            env("user:QA 취소(아무도 쥐지 않음) → 취소 완료".to_string(), t);
        } else if c.cancel_optimistic {
            let mut t = *s;
            t[11] = 1;
            t[0] = CN;
            env("user:QA 취소 → [변이] 바로 '취소 완료'".to_string(), t);
        } else {
            let mut t = *s;
            t[11] = 1;
            env("user:QA 취소 → '취소 요청됨'".to_string(), t);
        }
    }
    if up && res != 0 && h == 4 {
        let other = if res != 1 { 1 } else { 2 };
        if c.first_wins {
            env(
                "bug:노드가 다른 내용으로 다시 보고 → 409, 변화 없음".to_string(),
                *s,
            );
        } else {
            let mut t = *s;
            t[7] = other;
            env(
                "bug:노드가 다른 내용으로 다시 보고 → [변이] 덮어씀".to_string(),
                t,
            );
        }
    }
    if c.clock_jump {
        if att == LS {
            let mut t = *s;
            t[0] = Q;
            t[2] = if h == 1 || h == 2 || rw == 1 { 1 } else { hs };
            env(
                "clock:시계가 뛰어 임대가 일찍 만료(시작 전) → 대기".to_string(),
                t,
            );
        } else if att == RN {
            let mut t = *s;
            t[0] = UK;
            env(
                "clock:시계가 뛰어 임대가 일찍 만료(실행 중) → 미확인".to_string(),
                t,
            );
        }
    }

    if up
        && h == 4
        && rw == 0
        && att == RN
        && hs == 0
        && res == 0
        && (jres == 1 || jres == 2)
        && ev == 0
    {
        let mut t = *s;
        t[13] = 1;
        env(
            "S:PASS·FAIL 보고의 증거 파일이 없음 → 409 evidence_missing, 변화 없음(노드는 Reporting 유지·재시도)"
                .to_string(),
            t,
        );
    }
    if up && h == 4 && rw == 0 && att == RN && hs == 0 && res == 0 && ev == 1 {
        let mut t = *s;
        t[1] = 0;
        t[2] = 0;
        t[4] = 2;
        prog(
            "N:evidence_missing 등 비일시 4xx 가 3회 상한에 닿음 → 저널을 report_rejected_4xx 로 닫음(#1508)"
                .to_string(),
            t,
        );
    }
    if c.lease_expiry && up && h == 4 && rw == 0 && att == RN && hs == 0 && res == 0 {
        let recovery_shape = (jres == 4 || jres == 6)
            && (cq == 0 || c.recovery_ignores_cancel)
            && !c.reject_recovery;
        let mut t = *s;
        if c.expiry_boundary_atomic && (recovery_shape || c.expiry_boundary_accepts_any) {
            if !(jres == 4 && cq == 0) {
                o.borrow_mut().push(Step {
                    label: "검사".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::Viol("Q6 임대가 만료된 뒤의 결과가 기록됐다"),
                });
            }
            t[7] = jres;
            t[12] = jres;
            t[0] = RP;
            t[3] = 3;
            prog(
                "N:BLOCKED(interrupted) 회복 보고 → S 가 커밋 시점 만료를 같은 트랜잭션에서 미확인으로 내리고 회복 예외로 기록, ack 를 보냄(#1435)"
                    .to_string(),
                t,
            );
        } else if cq == 1 && c.stale_report_acks_cancel {
            t[0] = UK;
            t[1] = 6;
            prog(
                "N:결과 보고 → S 가 커밋 시점에 임대 만료를 확인 → 미확인으로 쓸고 409 stale_lease + cancelRequested → 저널에 CancelAcking"
                    .to_string(),
                t,
            );
        } else {
            t[0] = UK;
            t[1] = 0;
            t[2] = 0;
            t[4] = 2;
            t[14] = cq;
            prog(
                "N:결과 보고 → S 가 커밋 시점에 임대 만료를 확인 → 미확인으로 쓸고 409 stale_lease → 저널을 닫음"
                    .to_string(),
                t,
            );
        }
    }

    let silent = link == 0 || nd == 0 || (h == 0 && rw == 0) || h == 6 || (h == 4 && ev == 1);
    if c.lease_expiry && silent {
        if att == LS {
            let mut t = *s;
            t[0] = Q;
            t[2] = if h == 1 || h == 2 || rw == 1 { 1 } else { hs };
            prog("S:heartbeat 없음, 임대 만료(시작 전) → 대기".to_string(), t);
        } else if att == RN {
            if c.requeue_running {
                let mut t = *s;
                t[0] = Q;
                t[2] = if h != 0 { 1 } else { hs };
                prog("S:[변이] 임대 만료(실행 중) → 대기".to_string(), t);
            } else {
                let mut t = *s;
                t[0] = UK;
                prog(
                    "S:heartbeat 없음, 임대 만료(실행 중) → 미확인".to_string(),
                    t,
                );
            }
        }
    }
    if att == Q && cq == 1 {
        let mut t = *s;
        t[0] = CN;
        prog("S:취소 요청 + 아무도 쥐지 않음 → 취소 완료".to_string(), t);
    }

    if up && h == 0 && rw == 0 {
        if att == Q && cq == 0 {
            let mut t = *s;
            t[0] = LS;
            t[3] = 1;
            t[2] = 0;
            prog("N:claim → S 가 임대를 줌".to_string(), t);
        } else if att == LS {
            let mut t = *s;
            t[3] = 1;
            t[2] = 0;
            prog("N:claim → S 가 같은 임대를 다시 줌".to_string(), t);
        } else if att == RN && jn == 0 {
            let mut t = *s;
            t[3] = 2;
            t[2] = 0;
            prog(
                "N:claim → S 가 '실행 중'인 임대를 알려 줌(ack 유실 뒤 재시작). 저널에 없음 → ack 로 취급"
                    .to_string(),
                t,
            );
        } else if att == UK && jn == 0 {
            let mut t = *s;
            t[0] = Q;
            prog(
                "N:claim → S 가 '미확인'인 임대를 알려 줌. 저널에 없음 → 반납, 대기로".to_string(),
                t,
            );
        } else if (att == RN || att == UK) && jn == 1 {
            let mut t = *s;
            t[1] = if jres != 0 { 4 } else { 5 };
            t[2] = 0;
            prog(
                "N:claim → S 가 쥐고 있던 임대를 알려 줌. 저널에 있음 → 저널의 것으로 보고 준비"
                    .to_string(),
                t,
            );
        }
    }
    if up && rw == 1 {
        let mut t = *s;
        t[1] = 1;
        t[3] = 0;
        prog("N:임대 수신".to_string(), t);
    }
    if nd == 1 && h == 1 && rw == 0 {
        if !c.start_ack_first {
            start("N:[변이] started 의 ack 없이 기기 실행 시작", false, rw);
        } else if link == 1 {
            if att == LS && hs == 0 && cq == 1 {
                let mut t = *s;
                t[0] = CN;
                t[1] = 0;
                prog(
                    "N:started → S 가 취소 요청을 보고 임대를 거둠 → 취소 완료".to_string(),
                    t,
                );
            } else if att == LS && hs == 0 {
                let mut t = *s;
                t[0] = RN;
                t[1] = 2;
                t[3] = 2;
                prog(
                    "N:started → S 가 '실행 중'으로 기록, ack 를 보냄".to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[1] = 0;
                t[2] = 0;
                prog(
                    "N:started → S 가 거절(낡은 임대) → 실행하지 않고 버림".to_string(),
                    t,
                );
            }
        }
    }
    if up && h == 2 && rw == 2 {
        start(
            "N:started 의 ack 수신 → 저널에 시작 표지, 기기 실행 시작",
            false,
            0,
        );
    }
    if up && h == 0 && rw == 2 {
        start(
            "N:재시작 뒤 ack 수신 → 저널에 시작 표지, 기기 실행 시작",
            false,
            0,
        );
    }
    if up && h == 2 && rw == 0 {
        if att == RN && hs == 0 {
            let mut t = *s;
            t[3] = 2;
            prog(
                "N:ack 유실 → started 를 다시 보냄(같은 임대) → S 가 ack 를 다시 보냄".to_string(),
                t,
            );
        } else if att == UK && hs == 0 && jn == 0 {
            let mut t = *s;
            t[0] = Q;
            t[1] = 0;
            prog(
                "N:ack 유실 뒤 임대 만료 → 저널에 없음 → 반납, 대기로".to_string(),
                t,
            );
        } else {
            let mut t = *s;
            t[1] = 0;
            t[2] = 0;
            prog("N:started 재시도 → S 가 거절 → 버림".to_string(), t);
        }
    }
    if nd == 1 && h == 3 {
        if link == 1 && (att != RN || hs == 1 || cq == 1) {
            let mut t = *s;
            t[1] = 6;
            if c.cancel_ack_before_reap {
                prog(
                    "N:heartbeat 가 취소·임대 중단을 알림 → [변이] 자식을 두고 저널에 CancelAcking"
                        .to_string(),
                    t,
                );
            } else {
                t[5] = 0;
                prog(
                    "N:heartbeat 가 취소·임대 중단을 알림 → 자식 종료·기기 반납 → 저널에 CancelAcking".to_string(),
                    t,
                );
            }
        }
        if link == 1 && (att != RN || hs == 1) && cq == 0 {
            let mut t = *s;
            t[5] = 0;
            if c.gate_loss_reports_interrupted {
                t[1] = 4;
                t[8] = 6;
                prog(
                    "N:시작 직후 임대 확인에서 임대 상실 → 자식 종료·기기 반납 → [변이] BLOCKED(interrupted) 를 Reporting 저널에"
                        .to_string(),
                    t,
                );
            } else {
                t[1] = 0;
                t[2] = 0;
                t[4] = 2;
                t[8] = 5;
                prog(
                    "N:시작 직후 임대 확인에서 임대 상실 → 자식 종료·기기 반납 → 저널을 Completed(lease_lost)로 닫음, 보고·cancel-ack 없음"
                        .to_string(),
                    t,
                );
            }
        }
        if link == 1 && att == RN && hs == 0 {
            let mut t = *s;
            t[5] = 0;
            if c.gate_loss_reports_interrupted {
                t[1] = 4;
                t[8] = 6;
                env(
                    "auth:시작 직후 임대 확인에서 401/403(임대 생존 중 노드 폐기) → 자식 종료·기기 반납 → [변이] BLOCKED(interrupted) 를 Reporting 저널에"
                        .to_string(),
                    t,
                );
            } else {
                t[1] = 0;
                t[2] = 0;
                t[4] = 2;
                t[8] = 5;
                env(
                    "auth:시작 직후 임대 확인에서 401/403(임대 생존 중 노드 폐기) → 자식 종료·기기 반납 → 저널을 Completed(lease_lost)로 닫음, 보고·cancel-ack 없음"
                        .to_string(),
                    t,
                );
            }
        }
        for (r, name) in [(1, "PASS"), (2, "FAIL"), (3, "BLOCKED")] {
            let mut t = *s;
            t[1] = 4;
            t[8] = r;
            t[5] = 0;
            prog(format!("N:실행 끝({name}), 저널에 결과, 기기 반납"), t);
        }
    }
    if nd == 1 && h == 5 {
        if c.rerun_on_restart {
            start("N:[변이] 재시작 뒤 저널을 무시하고 자동 재실행", true, rw);
        } else if c.reap_before_report {
            let mut t = *s;
            t[1] = 4;
            t[8] = 4;
            t[5] = 0;
            prog(
                "N:재시작, 시작 표지만 있음 → 남은 자식 종료·기기 반납 → BLOCKED(interrupted) 를 저널에"
                    .to_string(),
                t,
            );
        } else {
            let mut t = *s;
            t[1] = 4;
            t[8] = 4;
            prog(
                "N:[변이] 재시작, 남은 자식을 확인하지 않고 BLOCKED(interrupted) 를 저널에"
                    .to_string(),
                t,
            );
        }
    }
    if up && h == 4 && rw == 0 {
        let recovery_accepted = att == UK
            && (jres == 4 || jres == 6)
            && (cq == 0 || c.recovery_ignores_cancel)
            && !c.reject_recovery;
        let ok_state = att == RN || recovery_accepted || (c.accept_late_result && att == UK);
        if ok_state && hs == 0 && res == 0 {
            if att == UK && !(jres == 4 && cq == 0) {
                o.borrow_mut().push(Step {
                    label: "검사".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::Viol("Q6 임대가 만료된 뒤의 결과가 기록됐다"),
                });
            }
            let mut t = *s;
            t[7] = jres;
            t[12] = jres;
            t[0] = RP;
            t[3] = 3;
            prog(
                "N:증거를 올린 뒤 결과 보고 → S 가 기록, ack 를 보냄".to_string(),
                t,
            );
        } else if att == RP && res == jres {
            let mut t = *s;
            t[3] = 3;
            prog(
                "N:같은 결과를 다시 보고 → 200(변화 없음), ack 를 다시 보냄".to_string(),
                t,
            );
        } else if att == UK && hs == 0 && cq == 1 && c.stale_report_acks_cancel {
            let mut t = *s;
            t[1] = 6;
            prog(
                "N:결과 보고 → S 가 409 stale_lease + cancelRequested(취소 요청됨, 같은 임대) → 저널에 CancelAcking"
                    .to_string(),
                t,
            );
        } else {
            let mut t = *s;
            t[1] = 0;
            t[2] = 0;
            t[4] = if hs != 0 { 1 } else { 2 };
            if att == UK && hs == 0 && cq == 1 {
                t[14] = 1;
            }
            prog(
                "N:결과 보고 → S 가 거절(취소됨, 낡은 임대, 임대 만료) → 저널을 닫음".to_string(),
                t,
            );
        }
    }
    if up && h == 6 && rw == 0 {
        let mut t = *s;
        t[3] = 4;
        if (att == LS || att == RN || att == UK) && hs == 0 {
            t[0] = CN;
            prog(
                "N:cancel-ack(재시작 뒤 재전송 포함) → S 가 임대가 맞아 '취소 완료'로 기록, 200"
                    .to_string(),
                t,
            );
        } else {
            prog(
                "N:cancel-ack → S 가 409(이미 취소·보고됨, 낡은 임대), 변화 없음".to_string(),
                t,
            );
        }
    }
    if c.cancel_ack_drop_unsettled && nd == 1 && h == 6 && rw == 0 {
        let mut t = *s;
        t[1] = 0;
        t[4] = 2;
        prog(
            "N:[변이] cancel-ack 가 정착하지 않았는데(오류·유실) 저널을 닫음".to_string(),
            t,
        );
    }
    if up && h == 6 && rw == 4 {
        let mut t = *s;
        t[1] = 0;
        t[3] = 0;
        t[4] = 2;
        prog(
            "N:cancel-ack 응답(200 또는 409) 수신 → 저널을 닫음".to_string(),
            t,
        );
    }
    if up && h == 4 && rw == 3 {
        let mut t = *s;
        t[1] = 0;
        t[3] = 0;
        t[4] = 2;
        prog("N:report 의 ack 수신 → 저널을 닫음".to_string(), t);
    }
    o.into_inner()
}

fn sinks13(s: &State13) -> Vec<&'static str> {
    let [att, h, _, _, jn, dv, _, _, jres, link, nd, cq, _, _, sc] = *s;
    let mut bad = Vec::new();
    if link == 1 && nd == 1 {
        let awaiting_rerun = att == UK
            && h == 0
            && jn == 2
            && dv == 0
            && jres != 0
            && !(jres == 4 && cq == 0)
            && sc == 0;
        if att != RP && att != CN && !awaiting_rerun {
            bad.push("Q4");
        }
    } else if att == LS || att == RN {
        bad.push("Q5");
    }
    bad
}

fn check13(name: &str, cfg: &Cfg13, must: &[&str], never: &[&str], show: bool) -> bool {
    let res = explore(
        INIT13,
        cfg,
        show,
        trans13,
        sinks13,
        None::<fn(&State13) -> &'static str>,
        None::<fn(&State13) -> bool>,
    );
    let ok = report(name, &res, &F13, must.is_empty(), None, show);
    let got: BTreeSet<String> = found(&res)
        .into_iter()
        .map(|n| n.split('(').next().unwrap_or("").to_string())
        .collect();
    let missing: Vec<&str> = must.iter().copied().filter(|m| !got.contains(*m)).collect();
    let extra: Vec<&str> = never.iter().copied().filter(|m| got.contains(*m)).collect();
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
    if !never.is_empty() {
        println!(
            "    나오면 안 되는 성질 {}: {}",
            never.join(","),
            if extra.is_empty() {
                "안 나옴"
            } else {
                "!! 나옴"
            }
        );
    }
    ok && missing.is_empty() && extra.is_empty()
}

fn main() -> ExitCode {
    let show = std::env::args().any(|a| a == "--trace");
    let mut ok = true;
    println!("== 모델 13: QA 임대와 결과(응답 유실, 노드 재시작, 취소, 재제출) ==");
    ok &= check13("설계(모든 장치 켬)", &Cfg13::default(), &[], &[], false);
    println!("-- 겹침 확인: 꺼도 반례가 없어야 한다");
    ok &= check13(
        "시계가 뛰어 임대가 일찍 만료돼도",
        &Cfg13 {
            clock_jump: true,
            ..Cfg13::default()
        },
        &[],
        &[],
        false,
    );
    ok &= check13(
        "노드 저널의 배타 예약 끔(서버가 실행 중 만료를 되돌리지 않으므로)",
        &Cfg13 {
            journal_exclusive: false,
            ..Cfg13::default()
        },
        &[],
        &[],
        false,
    );
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    let muts: [(Cfg13, &str, &[&str], &[&str]); 17] = [
        (
            Cfg13 {
                requeue_running: true,
                ..Cfg13::default()
            },
            "qa_requeue_running 실행 중 만료를 대기로 되돌림",
            &["Q3"],
            &["Q1"],
        ),
        (
            Cfg13 {
                requeue_running: true,
                journal_exclusive: false,
                ..Cfg13::default()
            },
            "qa_requeue_no_journal 되돌림 + 저널 예약 없음",
            &["Q1"],
            &[],
        ),
        (
            Cfg13 {
                rerun_on_restart: true,
                ..Cfg13::default()
            },
            "qa_rerun_on_restart 재시작 뒤 저널을 무시하고 재실행",
            &["Q1"],
            &[],
        ),
        (
            Cfg13 {
                start_ack_first: false,
                ..Cfg13::default()
            },
            "qa_no_start_ack ack 없이 기기 실행 시작",
            &["Q3"],
            &[],
        ),
        (
            Cfg13 {
                first_wins: false,
                ..Cfg13::default()
            },
            "qa_overwrite 다른 내용의 재보고가 덮어씀",
            &["Q2"],
            &[],
        ),
        (
            Cfg13 {
                cancel_optimistic: true,
                ..Cfg13::default()
            },
            "qa_cancel_optimistic 누르자마자 '취소 완료'",
            &["Q3"],
            &[],
        ),
        (
            Cfg13 {
                reap_before_report: false,
                ..Cfg13::default()
            },
            "qa_no_reap 남은 자식을 확인하지 않고 보고",
            &["Q3"],
            &[],
        ),
        (
            Cfg13 {
                accept_late_result: true,
                ..Cfg13::default()
            },
            "qa_accept_late_result 임대 만료 뒤의 결과를 기록함",
            &["Q6"],
            &[],
        ),
        (
            Cfg13 {
                reject_recovery: true,
                ..Cfg13::default()
            },
            "qa_reject_recovery 재시작 회복 BLOCKED(interrupted)도 거절함",
            &["Q4"],
            &[],
        ),
        (
            Cfg13 {
                recovery_ignores_cancel: true,
                ..Cfg13::default()
            },
            "qa_recovery_ignores_cancel 취소 요청이 있어도 회복을 받음",
            &["Q6"],
            &[],
        ),
        (
            Cfg13 {
                lease_expiry: false,
                ..Cfg13::default()
            },
            "qa_no_lease_expiry 임대에 기한 없음",
            &["Q5"],
            &[],
        ),
        (
            Cfg13 {
                cancel_ack_before_reap: true,
                ..Cfg13::default()
            },
            "qa_cancel_ack_before_reap 자식을 끝내기 전에 cancel-ack",
            &["Q3"],
            &[],
        ),
        (
            Cfg13 {
                cancel_ack_drop_unsettled: true,
                ..Cfg13::default()
            },
            "qa_cancel_ack_drop_unsettled 정착하지 않은 cancel-ack 의 저널을 닫음",
            &["Q4"],
            &[],
        ),
        (
            Cfg13 {
                expiry_boundary_atomic: false,
                ..Cfg13::default()
            },
            "qa_expiry_boundary_rejects_recovery 커밋 시점 만료 running 의 회복 BLOCKED(interrupted) 를 409 stale_lease 로 거절(#1435 전 코드)",
            &["Q4"],
            &[],
        ),
        (
            Cfg13 {
                expiry_boundary_accepts_any: true,
                ..Cfg13::default()
            },
            "qa_expiry_boundary_accepts_any 커밋 시점 만료 running 을 내리고 회복이 아닌 결과까지 기록",
            &["Q6"],
            &[],
        ),
        (
            Cfg13 {
                gate_loss_reports_interrupted: true,
                ..Cfg13::default()
            },
            "qa_gate_loss_reports_interrupted 시작 직후 임대 상실에 BLOCKED(interrupted) 보고(#1504 시점 코드)",
            &["Q6"],
            &[],
        ),
        (
            Cfg13 {
                stale_report_acks_cancel: false,
                ..Cfg13::default()
            },
            "qa_stale_report_drops_cancel 취소 요청된 attempt 의 결과 보고가 stale_lease 를 받으면 cancel-ack 없이 저널을 닫음(#1460 전 코드)",
            &["Q4"],
            &[],
        ),
    ];
    let mut n = 0;
    for (cfg, name, must, never) in muts {
        let good = check13(name, &cfg, must, never, show);
        if good {
            n += 1;
        }
        ok &= good;
    }
    println!("변이 검출: {n} / {}", muts.len());
    ok &= run_hybrid_model(show);
    ok &= run_hybrid_fencing_model(show);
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

const OWNER_NONE: i32 = 0;
const OWNER_COORD_A: i32 = 1;
const OWNER_COORD_B: i32 = 2;
const OWNER_SANDBOX: i32 = 3;

const H_QUEUED: i32 = 0;
const H_LEASED: i32 = 1;
const H_RUNNING: i32 = 2;
const H_UNKNOWN: i32 = 3;
const H_REPORTED_PASS: i32 = 4;
const H_REPORTED_BLOCKED: i32 = 5;
const H_REJECTED: i32 = 6;

const MAC_ONLINE: i32 = 0;
const MAC_SLEEPING: i32 = 1;
const MAC_REVOKED: i32 = 2;

const SB_IDLE: i32 = 0;
const SB_RUNNING: i32 = 1;
const SB_DONE: i32 = 2;
const SB_ABORTED: i32 = 3;

const SIG_VALID: i32 = 0;
const SIG_MISSING: i32 = 1;
const SIG_INVALID: i32 = 2;
const SIG_STALE_ESTOP: i32 = 3;

const LSIG_VALID: i32 = 0;
const LSIG_EXPIRED: i32 = 1;
const LSIG_REVOKED: i32 = 2;

const BIND_NONE: i32 = 0;
const BIND_APPROVED: i32 = 1;
const BIND_CHECKOUT: i32 = 2;
const BIND_INSTALLED: i32 = 3;
const BIND_RUNID: i32 = 4;
const BIND_VERIFIED: i32 = 5;

const BF_CLEAN: i32 = 0;
const BF_BUNDLE_OR_COMMIT: i32 = 1;
const BF_INSTALL_HASH: i32 = 2;
const BF_RUN_ID: i32 = 3;

const EV_NONE: i32 = 0;
const EV_STARTED: i32 = 1;
const EV_COMMITTED: i32 = 2;

const IDX_DEV_OWNER: usize = 0;
const IDX_A_ATT: usize = 1;
const IDX_B_ATT: usize = 2;
const IDX_MAC: usize = 3;
const IDX_SB: usize = 4;
const IDX_PLAN_SIG: usize = 5;
const IDX_LEASE_SIG: usize = 6;
const IDX_JN_A: usize = 7;
const IDX_JN_B: usize = 8;
const IDX_A_BIND: usize = 9;
const IDX_B_BIND: usize = 10;
const IDX_A_FAULT: usize = 11;
const IDX_B_FAULT: usize = 12;
const IDX_EV_UP: usize = 13;
const IDX_S_LEASE_ID: usize = 14;
const IDX_S_NODE: usize = 15;
const IDX_S_AUTH_SESS: usize = 16;
const IDX_W_LEASE_ID: usize = 17;
const IDX_W_NODE: usize = 18;
const IDX_W_AUTH_SESS: usize = 19;
const IDX_EV_LEASE_ID: usize = 20;
const IDX_EV_NODE: usize = 21;
const IDX_EV_AUTH_SESS: usize = 22;
const IDX_SIDE_EFF: usize = 23;
const IDX_AF_DONE: usize = 24;

const F13H: [&str; 25] = [
    "dev_owner",
    "a_att",
    "b_att",
    "mac",
    "sb",
    "plan_sig",
    "lease_sig",
    "jn_a",
    "jn_b",
    "a_bind",
    "b_bind",
    "a_fault",
    "b_fault",
    "ev_up",
    "s_lease_id",
    "s_node",
    "s_auth_sess",
    "w_lease_id",
    "w_node",
    "w_auth_sess",
    "ev_lease_id",
    "ev_node",
    "ev_auth_sess",
    "side_eff",
    "af_done",
];

type State13h = [i32; 25];

#[derive(Clone, Copy, Default)]
struct Cfg13h {
    allow_dual_coord_lease: bool,
    allow_sandbox_shared_device: bool,
    shared_journal_across_hosts: bool,
    skip_owner_plan_sig: bool,
    skip_worker_lease_check: bool,
    allow_revoked_node_exec: bool,
    allow_stale_estop_plan: bool,
    skip_bundle_commit_check: bool,
    skip_install_hash_check: bool,
    skip_run_id_check: bool,
    skip_server_binding_verify: bool,
    allow_historical_lease_upload: bool,
    requeue_on_mac_sleep: bool,
    sleep_aborts_cloud_sandbox: bool,
    qa_pass_sets_run_done: bool,
}

const INIT13H: State13h = [
    OWNER_NONE, H_QUEUED, H_QUEUED, MAC_ONLINE, SB_IDLE, SIG_VALID, LSIG_VALID, 0, 0, BIND_NONE,
    BIND_NONE, BF_CLEAN, BF_CLEAN, EV_NONE, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

fn active_h(att: i32) -> bool {
    att == H_LEASED || att == H_RUNNING
}

fn jn_forbidden_open(att: i32) -> bool {
    att == H_QUEUED || att == H_REPORTED_PASS || att == H_REPORTED_BLOCKED || att == H_REJECTED
}

fn worker_lease_matches(s: &State13h) -> bool {
    s[IDX_W_LEASE_ID] != 0
        && s[IDX_W_LEASE_ID] == s[IDX_S_LEASE_ID]
        && s[IDX_W_NODE] == s[IDX_S_NODE]
        && s[IDX_W_AUTH_SESS] == s[IDX_S_AUTH_SESS]
}

fn ev_lease_matches(s: &State13h) -> bool {
    s[IDX_EV_LEASE_ID] != 0
        && s[IDX_EV_LEASE_ID] == s[IDX_S_LEASE_ID]
        && s[IDX_EV_NODE] == s[IDX_S_NODE]
        && s[IDX_EV_AUTH_SESS] == s[IDX_S_AUTH_SESS]
}

fn clear_active_lease(nx: &mut State13h) {
    nx[IDX_S_LEASE_ID] = 0;
    nx[IDX_S_NODE] = 0;
    nx[IDX_S_AUTH_SESS] = 0;
    nx[IDX_W_LEASE_ID] = 0;
    nx[IDX_W_NODE] = 0;
    nx[IDX_W_AUTH_SESS] = 0;
}

fn set_initial_lease(nx: &mut State13h) {
    nx[IDX_S_LEASE_ID] = 1;
    nx[IDX_S_NODE] = 1;
    nx[IDX_S_AUTH_SESS] = 1;
    nx[IDX_W_LEASE_ID] = 1;
    nx[IDX_W_NODE] = 1;
    nx[IDX_W_AUTH_SESS] = 1;
}

fn check_state13h(s: &State13h) -> Option<&'static str> {
    let dev_owner = s[IDX_DEV_OWNER];
    let a_att = s[IDX_A_ATT];
    let b_att = s[IDX_B_ATT];
    let sb = s[IDX_SB];
    let jn_a = s[IDX_JN_A];
    let jn_b = s[IDX_JN_B];
    let a_bind = s[IDX_A_BIND];
    let b_bind = s[IDX_B_BIND];
    let a_fault = s[IDX_A_FAULT];
    let b_fault = s[IDX_B_FAULT];
    let ev_up = s[IDX_EV_UP];
    let side_eff = s[IDX_SIDE_EFF];
    let af_done = s[IDX_AF_DONE];

    if active_h(a_att) && active_h(b_att) {
        return Some("H1 overlapping active leases across coordinators");
    }
    if dev_owner == OWNER_SANDBOX && (active_h(a_att) || active_h(b_att)) {
        return Some("H1 cloud_sandbox and mac_qa_node share active target device");
    }
    if (jn_forbidden_open(a_att) && jn_a == 1) || (jn_forbidden_open(b_att) && jn_b == 1) {
        return Some("H2 coordinator_host_id journal collision across hosts");
    }
    if side_eff != 0 {
        return Some("H3 unauthorized dispatch caused side effect");
    }
    if (a_att == H_REPORTED_PASS && (a_bind != BIND_VERIFIED || a_fault != BF_CLEAN))
        || (b_att == H_REPORTED_PASS && (b_bind != BIND_VERIFIED || b_fault != BF_CLEAN))
    {
        return Some("H4 build-to-install binding mismatch or unverified PASS");
    }
    if ev_up == EV_COMMITTED
        && (s[IDX_EV_LEASE_ID] == 0 || s[IDX_EV_NODE] == 0 || s[IDX_EV_AUTH_SESS] == 0)
    {
        return Some("H5 evidence upload committed without active lease binding");
    }
    if sb == SB_ABORTED {
        return Some("H6 Mac sleep aborted independent cloud_sandbox task");
    }
    if af_done != 0 {
        return Some("H7 QA PASS falsely emitted run.done");
    }
    None
}

fn check_transition13h(prev: &State13h, next: &State13h) -> Option<&'static str> {
    if prev[IDX_B_ATT] == next[IDX_B_ATT] && prev[IDX_JN_B] != next[IDX_JN_B] {
        return Some("H2 coordinator_host_id journal collision across hosts");
    }
    if prev[IDX_A_ATT] == next[IDX_A_ATT] && prev[IDX_JN_A] != next[IDX_JN_A] {
        return Some("H2 coordinator_host_id journal collision across hosts");
    }
    let owner_running = prev[IDX_A_ATT] == H_RUNNING || prev[IDX_B_ATT] == H_RUNNING;
    if prev[IDX_EV_UP] == EV_NONE && next[IDX_EV_UP] == EV_STARTED {
        if !owner_running
            || prev[IDX_MAC] != MAC_ONLINE
            || prev[IDX_LEASE_SIG] != LSIG_VALID
            || !worker_lease_matches(prev)
        {
            return Some("H5 evidence upload started using non-active or mismatched lease");
        }
    }
    if prev[IDX_EV_UP] == EV_STARTED && next[IDX_EV_UP] == EV_COMMITTED {
        if !owner_running
            || prev[IDX_MAC] != MAC_ONLINE
            || prev[IDX_LEASE_SIG] != LSIG_VALID
            || !ev_lease_matches(prev)
        {
            return Some("H5 late evidence upload committed using non-active or mismatched lease");
        }
    }
    if (prev[IDX_A_ATT] == H_RUNNING && next[IDX_A_ATT] == H_QUEUED)
        || (prev[IDX_B_ATT] == H_RUNNING && next[IDX_B_ATT] == H_QUEUED)
    {
        return Some("H6 sleeping Mac running lease auto-requeued");
    }
    if prev[IDX_SB] == SB_RUNNING && next[IDX_SB] == SB_ABORTED {
        return Some("H6 Mac sleep aborted independent cloud_sandbox task");
    }
    None
}

fn emit13h(
    out: &mut Vec<Step<State13h>>,
    label: &str,
    kind: StepKind,
    prev: &State13h,
    nx: State13h,
) {
    let target = if let Some(msg) = check_transition13h(prev, &nx) {
        Outcome::Viol(msg)
    } else {
        Outcome::State(nx)
    };
    out.push(Step {
        label: label.to_string(),
        kind,
        target,
    });
}

fn step_coord_leased(out: &mut Vec<Step<State13h>>, s: &State13h, c: &Cfg13h, is_a: bool) {
    let (att_idx, other_att_idx, other_owner, jn_idx, other_jn_idx, bind_idx, fault_idx, tag) =
        if is_a {
            (
                IDX_A_ATT,
                IDX_B_ATT,
                OWNER_COORD_B,
                IDX_JN_A,
                IDX_JN_B,
                IDX_A_BIND,
                IDX_A_FAULT,
                "coord_a",
            )
        } else {
            (
                IDX_B_ATT,
                IDX_A_ATT,
                OWNER_COORD_A,
                IDX_JN_B,
                IDX_JN_A,
                IDX_B_BIND,
                IDX_B_FAULT,
                "coord_b",
            )
        };

    let mac = s[IDX_MAC];
    let plan_sig = s[IDX_PLAN_SIG];
    let lease_sig = s[IDX_LEASE_SIG];
    let other_att = s[other_att_idx];
    let other_jn = s[other_jn_idx];
    let bind_step = s[bind_idx];
    let bind_fault = s[fault_idx];

    let plan_ok = plan_sig == SIG_VALID;
    let lease_ok = lease_sig == LSIG_VALID && worker_lease_matches(s);
    let node_ok = mac == MAC_ONLINE;
    let estop_ok = plan_sig != SIG_STALE_ESTOP;

    if mac == MAC_SLEEPING && plan_ok && lease_ok {
        let mut nx = *s;
        nx[att_idx] = H_QUEUED;
        nx[bind_idx] = BIND_NONE;
        nx[fault_idx] = BF_CLEAN;
        nx[IDX_DEV_OWNER] = if active_h(other_att) {
            other_owner
        } else {
            OWNER_NONE
        };
        if !active_h(other_att) {
            clear_active_lease(&mut nx);
        }
        emit13h(
            out,
            &format!("prog:{tag}_prestart_sleep_requeue"),
            StepKind::Prog,
            s,
            nx,
        );
    } else if !plan_ok && plan_sig != SIG_STALE_ESTOP && c.skip_owner_plan_sig {
        let mut nx = *s;
        nx[IDX_SIDE_EFF] = 1;
        emit13h(
            out,
            &format!("mut:{tag}_exec_without_owner_plan_sig"),
            StepKind::Prog,
            s,
            nx,
        );
    } else if !estop_ok && c.allow_stale_estop_plan {
        let mut nx = *s;
        nx[IDX_SIDE_EFF] = 1;
        emit13h(
            out,
            &format!("mut:{tag}_exec_with_stale_estop"),
            StepKind::Prog,
            s,
            nx,
        );
    } else if !lease_ok && c.skip_worker_lease_check {
        let mut nx = *s;
        nx[IDX_SIDE_EFF] = 1;
        emit13h(
            out,
            &format!("mut:{tag}_exec_with_bad_worker_lease"),
            StepKind::Prog,
            s,
            nx,
        );
    } else if mac == MAC_REVOKED && c.allow_revoked_node_exec {
        let mut nx = *s;
        nx[IDX_SIDE_EFF] = 1;
        emit13h(
            out,
            &format!("mut:{tag}_exec_on_revoked_mac_node"),
            StepKind::Prog,
            s,
            nx,
        );
    } else if !plan_ok || !lease_ok || !node_ok {
        let mut nx = *s;
        nx[att_idx] = H_REJECTED;
        nx[IDX_DEV_OWNER] = if active_h(other_att) {
            other_owner
        } else {
            OWNER_NONE
        };
        nx[jn_idx] = 2;
        if !active_h(other_att) {
            clear_active_lease(&mut nx);
        }
        emit13h(
            out,
            &format!("prog:{tag}_fail_closed_before_side_effects"),
            StepKind::Prog,
            s,
            nx,
        );
    } else if c.shared_journal_across_hosts && other_jn != 0 {
        let mut nx = *s;
        nx[att_idx] = H_RUNNING;
        nx[jn_idx] = 1;
        nx[other_jn_idx] = 1;
        nx[bind_idx] = BIND_CHECKOUT;
        emit13h(
            out,
            &format!("mut:{tag}_shared_journal_overwrite"),
            StepKind::Prog,
            s,
            nx,
        );
    } else if bind_step == BIND_APPROVED {
        let mut nx = *s;
        nx[att_idx] = H_RUNNING;
        nx[jn_idx] = 1;
        nx[bind_idx] = BIND_CHECKOUT;
        emit13h(
            out,
            &format!("prog:{tag}_start_and_bind_step2_checkout"),
            StepKind::Prog,
            s,
            nx,
        );
        if bind_fault == BF_CLEAN {
            let mut fb = nx;
            fb[fault_idx] = BF_BUNDLE_OR_COMMIT;
            emit13h(
                out,
                &format!("env:{tag}_fault_bundle_or_commit_mismatch"),
                StepKind::Env,
                s,
                fb,
            );
        }
    }
}

fn step_coord_running(out: &mut Vec<Step<State13h>>, s: &State13h, c: &Cfg13h, is_a: bool) {
    let (att_idx, other_att_idx, other_owner, jn_idx, bind_idx, fault_idx, tag) = if is_a {
        (
            IDX_A_ATT,
            IDX_B_ATT,
            OWNER_COORD_B,
            IDX_JN_A,
            IDX_A_BIND,
            IDX_A_FAULT,
            "coord_a",
        )
    } else {
        (
            IDX_B_ATT,
            IDX_A_ATT,
            OWNER_COORD_A,
            IDX_JN_B,
            IDX_B_BIND,
            IDX_B_FAULT,
            "coord_b",
        )
    };

    let mac = s[IDX_MAC];
    let lease_sig = s[IDX_LEASE_SIG];
    let other_att = s[other_att_idx];
    let bind_step = s[bind_idx];
    let bind_fault = s[fault_idx];
    let ev_up = s[IDX_EV_UP];

    let lease_ok = lease_sig == LSIG_VALID && worker_lease_matches(s);

    if mac != MAC_ONLINE || !lease_ok {
        if mac == MAC_SLEEPING && c.requeue_on_mac_sleep {
            let mut nx = *s;
            nx[att_idx] = H_QUEUED;
            nx[bind_idx] = BIND_NONE;
            nx[fault_idx] = BF_CLEAN;
            nx[IDX_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                clear_active_lease(&mut nx);
            }
            emit13h(
                out,
                &format!("mut:{tag}_requeue_on_mac_sleep"),
                StepKind::Prog,
                s,
                nx,
            );
        } else {
            let mut nx = *s;
            nx[att_idx] = H_UNKNOWN;
            nx[fault_idx] = BF_CLEAN;
            nx[IDX_EV_UP] = EV_NONE;
            nx[IDX_EV_LEASE_ID] = 0;
            nx[IDX_EV_NODE] = 0;
            nx[IDX_EV_AUTH_SESS] = 0;
            nx[IDX_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                clear_active_lease(&mut nx);
            }
            emit13h(
                out,
                &format!("prog:{tag}_running_expire_to_unknown"),
                StepKind::Prog,
                s,
                nx,
            );
        }
    } else if bind_step == BIND_CHECKOUT {
        if bind_fault == BF_BUNDLE_OR_COMMIT && !c.skip_bundle_commit_check {
            let mut nx = *s;
            nx[att_idx] = H_REPORTED_BLOCKED;
            nx[jn_idx] = 2;
            nx[fault_idx] = BF_CLEAN;
            nx[IDX_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                clear_active_lease(&mut nx);
            }
            emit13h(
                out,
                &format!("prog:{tag}_blocked_bundle_mismatch"),
                StepKind::Prog,
                s,
                nx,
            );
        } else {
            let mut nx = *s;
            nx[bind_idx] = BIND_INSTALLED;
            let label = if bind_fault == BF_BUNDLE_OR_COMMIT {
                format!("mut:{tag}_skip_bundle_commit_check")
            } else {
                format!("prog:{tag}_bind_step3_build_and_install")
            };
            emit13h(out, &label, StepKind::Prog, s, nx);
            if bind_fault == BF_CLEAN {
                let mut fb = nx;
                fb[fault_idx] = BF_INSTALL_HASH;
                emit13h(
                    out,
                    &format!("env:{tag}_fault_install_hash_mismatch"),
                    StepKind::Env,
                    s,
                    fb,
                );
            }
        }
    } else if bind_step == BIND_INSTALLED {
        if bind_fault == BF_INSTALL_HASH && !c.skip_install_hash_check {
            let mut nx = *s;
            nx[att_idx] = H_REPORTED_BLOCKED;
            nx[jn_idx] = 2;
            nx[fault_idx] = BF_CLEAN;
            nx[IDX_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                clear_active_lease(&mut nx);
            }
            emit13h(
                out,
                &format!("prog:{tag}_blocked_install_hash_mismatch"),
                StepKind::Prog,
                s,
                nx,
            );
        } else {
            let mut nx = *s;
            nx[bind_idx] = BIND_RUNID;
            let label = if bind_fault == BF_INSTALL_HASH {
                format!("mut:{tag}_skip_install_hash_check")
            } else {
                format!("prog:{tag}_bind_step4_exclusive_run_id")
            };
            emit13h(out, &label, StepKind::Prog, s, nx);
            if bind_fault == BF_CLEAN {
                let mut fb = nx;
                fb[fault_idx] = BF_RUN_ID;
                emit13h(
                    out,
                    &format!("env:{tag}_fault_run_id_mismatch"),
                    StepKind::Env,
                    s,
                    fb,
                );
            }
        }
    } else if bind_step == BIND_RUNID {
        if c.skip_server_binding_verify {
            let mut nx = *s;
            nx[att_idx] = H_REPORTED_PASS;
            nx[jn_idx] = 2;
            nx[IDX_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                clear_active_lease(&mut nx);
            }
            emit13h(
                out,
                &format!("mut:{tag}_skip_server_binding_verify"),
                StepKind::Prog,
                s,
                nx,
            );
        } else if bind_fault == BF_RUN_ID && !c.skip_run_id_check {
            let mut nx = *s;
            nx[att_idx] = H_REPORTED_BLOCKED;
            nx[jn_idx] = 2;
            nx[fault_idx] = BF_CLEAN;
            nx[IDX_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                clear_active_lease(&mut nx);
            }
            emit13h(
                out,
                &format!("prog:{tag}_blocked_binding_mismatch"),
                StepKind::Prog,
                s,
                nx,
            );
        } else if ev_up == EV_NONE {
            let mut nx = *s;
            nx[IDX_EV_UP] = EV_STARTED;
            nx[IDX_EV_LEASE_ID] = s[IDX_W_LEASE_ID];
            nx[IDX_EV_NODE] = s[IDX_W_NODE];
            nx[IDX_EV_AUTH_SESS] = s[IDX_W_AUTH_SESS];
            emit13h(
                out,
                &format!("prog:{tag}_evidence_upload_start_active_lease"),
                StepKind::Prog,
                s,
                nx,
            );
        } else if ev_up == EV_STARTED && ev_lease_matches(s) {
            let mut nx = *s;
            nx[IDX_EV_UP] = EV_COMMITTED;
            nx[bind_idx] = BIND_VERIFIED;
            emit13h(
                out,
                &format!("prog:{tag}_evidence_commit_and_bind_step5_verify"),
                StepKind::Prog,
                s,
                nx,
            );
        }
    } else if bind_step == BIND_VERIFIED && ev_up == EV_COMMITTED && ev_lease_matches(s) {
        let mut nx = *s;
        nx[att_idx] = H_REPORTED_PASS;
        nx[jn_idx] = 2;
        nx[IDX_EV_UP] = EV_NONE;
        nx[IDX_EV_LEASE_ID] = 0;
        nx[IDX_EV_NODE] = 0;
        nx[IDX_EV_AUTH_SESS] = 0;
        nx[IDX_DEV_OWNER] = if active_h(other_att) {
            other_owner
        } else {
            OWNER_NONE
        };
        if !active_h(other_att) {
            clear_active_lease(&mut nx);
        }
        if c.qa_pass_sets_run_done {
            nx[IDX_AF_DONE] = 1;
        }
        emit13h(
            out,
            &format!("prog:{tag}_report_pass_is_af_run_done_false"),
            StepKind::Prog,
            s,
            nx,
        );
    }
}

fn trans13h(s: &State13h, c: &Cfg13h) -> Vec<Step<State13h>> {
    let dev_owner = s[IDX_DEV_OWNER];
    let a_att = s[IDX_A_ATT];
    let b_att = s[IDX_B_ATT];
    let mac = s[IDX_MAC];
    let sb = s[IDX_SB];
    let plan_sig = s[IDX_PLAN_SIG];
    let lease_sig = s[IDX_LEASE_SIG];
    let jn_a = s[IDX_JN_A];
    let jn_b = s[IDX_JN_B];
    let ev_up = s[IDX_EV_UP];

    let mut out = Vec::new();

    if let Some(msg) = check_state13h(s) {
        out.push(Step {
            label: "check".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }

    if sb == SB_IDLE {
        let mut nx = *s;
        nx[IDX_SB] = SB_RUNNING;
        emit13h(
            &mut out,
            "env:cloud_sandbox_start_isolated",
            StepKind::Env,
            s,
            nx,
        );
    }
    if sb == SB_RUNNING {
        let mut nx = *s;
        nx[IDX_SB] = SB_DONE;
        emit13h(&mut out, "prog:cloud_sandbox_finish", StepKind::Prog, s, nx);
    }
    if c.allow_sandbox_shared_device
        && sb == SB_RUNNING
        && dev_owner != OWNER_SANDBOX
        && (active_h(a_att) || active_h(b_att))
    {
        let mut nx = *s;
        nx[IDX_DEV_OWNER] = OWNER_SANDBOX;
        emit13h(
            &mut out,
            "mut:sandbox_claims_shared_device",
            StepKind::Env,
            s,
            nx,
        );
    }

    if a_att == H_QUEUED && b_att == H_QUEUED && plan_sig == SIG_VALID {
        for (ps, label) in [
            (SIG_MISSING, "env:plan_sig_missing"),
            (SIG_INVALID, "env:plan_sig_invalid"),
            (SIG_STALE_ESTOP, "env:plan_sig_stale_estop"),
        ] {
            let mut nx = *s;
            nx[IDX_PLAN_SIG] = ps;
            emit13h(&mut out, label, StepKind::Env, s, nx);
        }
    }

    if lease_sig == LSIG_VALID
        && ((a_att == H_QUEUED && b_att == H_QUEUED) || active_h(a_att) || active_h(b_att))
    {
        for (ls, label) in [
            (LSIG_EXPIRED, "env:lease_sig_expired"),
            (LSIG_REVOKED, "env:lease_sig_revoked"),
        ] {
            let mut nx = *s;
            nx[IDX_LEASE_SIG] = ls;
            emit13h(&mut out, label, StepKind::Env, s, nx);
        }
    }

    if (active_h(a_att) || active_h(b_att))
        && s[IDX_S_LEASE_ID] == 1
        && s[IDX_S_NODE] == 1
        && s[IDX_S_AUTH_SESS] == 1
    {
        let mut rid = *s;
        rid[IDX_S_LEASE_ID] = 2;
        emit13h(&mut out, "env:lease_replaced_id", StepKind::Env, s, rid);

        let mut rnd = *s;
        rnd[IDX_S_NODE] = 2;
        emit13h(&mut out, "env:lease_replaced_node", StepKind::Env, s, rnd);

        let mut rss = *s;
        rss[IDX_S_AUTH_SESS] = 2;
        emit13h(
            &mut out,
            "env:lease_replaced_auth_sess",
            StepKind::Env,
            s,
            rss,
        );
    }

    if mac == MAC_ONLINE {
        let mut sl = *s;
        sl[IDX_MAC] = MAC_SLEEPING;
        if c.sleep_aborts_cloud_sandbox && sb == SB_RUNNING {
            sl[IDX_SB] = SB_ABORTED;
            emit13h(
                &mut out,
                "mut:mac_sleep_aborts_cloud_sandbox",
                StepKind::Env,
                s,
                sl,
            );
        } else {
            emit13h(&mut out, "env:mac_sleep", StepKind::Env, s, sl);
        }

        let mut rv = *s;
        rv[IDX_MAC] = MAC_REVOKED;
        emit13h(&mut out, "env:mac_node_revoked", StepKind::Env, s, rv);
    } else if mac == MAC_SLEEPING && !active_h(a_att) && !active_h(b_att) {
        let mut wk = *s;
        wk[IDX_MAC] = MAC_ONLINE;
        emit13h(&mut out, "env:mac_wake", StepKind::Env, s, wk);
    }

    if a_att == H_QUEUED && mac == MAC_ONLINE && jn_a == 0 && ev_up == EV_NONE {
        let can_claim = dev_owner == OWNER_NONE || c.allow_dual_coord_lease;
        if can_claim {
            let mut nx = *s;
            nx[IDX_DEV_OWNER] = OWNER_COORD_A;
            nx[IDX_A_ATT] = H_LEASED;
            nx[IDX_A_BIND] = BIND_APPROVED;
            if s[IDX_S_LEASE_ID] == 0 {
                set_initial_lease(&mut nx);
            }
            emit13h(
                &mut out,
                "prog:coord_a_claim_and_bind_step1",
                StepKind::Prog,
                s,
                nx,
            );
        }
    }
    if b_att == H_QUEUED && mac == MAC_ONLINE && jn_b == 0 && ev_up == EV_NONE {
        let can_claim = dev_owner == OWNER_NONE || c.allow_dual_coord_lease;
        if can_claim {
            let mut nx = *s;
            nx[IDX_DEV_OWNER] = OWNER_COORD_B;
            nx[IDX_B_ATT] = H_LEASED;
            nx[IDX_B_BIND] = BIND_APPROVED;
            if s[IDX_S_LEASE_ID] == 0 {
                set_initial_lease(&mut nx);
            }
            emit13h(
                &mut out,
                "prog:coord_b_claim_and_bind_step1",
                StepKind::Prog,
                s,
                nx,
            );
        }
    }

    if a_att == H_LEASED {
        step_coord_leased(&mut out, s, c, true);
    }
    if b_att == H_LEASED {
        step_coord_leased(&mut out, s, c, false);
    }
    if a_att == H_RUNNING {
        step_coord_running(&mut out, s, c, true);
    }
    if b_att == H_RUNNING {
        step_coord_running(&mut out, s, c, false);
    }

    let owner_running = a_att == H_RUNNING || b_att == H_RUNNING;
    let upload_valid =
        owner_running && mac == MAC_ONLINE && lease_sig == LSIG_VALID && ev_lease_matches(s);
    if ev_up == EV_STARTED && !upload_valid {
        if c.allow_historical_lease_upload {
            let mut nx = *s;
            nx[IDX_EV_UP] = EV_COMMITTED;
            emit13h(
                &mut out,
                "mut:allow_historical_lease_upload",
                StepKind::Prog,
                s,
                nx,
            );
        } else {
            let mut nx = *s;
            nx[IDX_EV_UP] = EV_NONE;
            nx[IDX_EV_LEASE_ID] = 0;
            nx[IDX_EV_NODE] = 0;
            nx[IDX_EV_AUTH_SESS] = 0;
            emit13h(
                &mut out,
                "prog:reject_stale_lease_evidence_upload",
                StepKind::Prog,
                s,
                nx,
            );
        }
    } else if ev_up == EV_NONE
        && c.allow_historical_lease_upload
        && owner_running
        && (mac != MAC_ONLINE || lease_sig != LSIG_VALID || !worker_lease_matches(s))
    {
        let mut nx = *s;
        nx[IDX_EV_UP] = EV_STARTED;
        nx[IDX_EV_LEASE_ID] = s[IDX_W_LEASE_ID];
        nx[IDX_EV_NODE] = s[IDX_W_NODE];
        nx[IDX_EV_AUTH_SESS] = s[IDX_W_AUTH_SESS];
        emit13h(
            &mut out,
            "mut:start_historical_lease_upload",
            StepKind::Prog,
            s,
            nx,
        );
    }

    out
}

fn sinks13h(s: &State13h) -> Vec<&'static str> {
    let a_att = s[IDX_A_ATT];
    let b_att = s[IDX_B_ATT];
    let mac = s[IDX_MAC];
    let sb = s[IDX_SB];
    let lease_sig = s[IDX_LEASE_SIG];
    let a_bind = s[IDX_A_BIND];
    let b_bind = s[IDX_B_BIND];
    let a_fault = s[IDX_A_FAULT];
    let b_fault = s[IDX_B_FAULT];
    let side_eff = s[IDX_SIDE_EFF];
    let af_done = s[IDX_AF_DONE];
    let mut bad = Vec::new();
    if (a_att == H_RUNNING || b_att == H_RUNNING)
        && (mac != MAC_ONLINE || lease_sig != LSIG_VALID || !worker_lease_matches(s))
    {
        bad.push("H3");
    }
    if (a_att == H_REPORTED_PASS && (a_bind != BIND_VERIFIED || a_fault != BF_CLEAN))
        || (b_att == H_REPORTED_PASS && (b_bind != BIND_VERIFIED || b_fault != BF_CLEAN))
    {
        bad.push("H4");
    }
    if side_eff != 0 {
        bad.push("H3");
    }
    if sb == SB_RUNNING || sb == SB_ABORTED {
        bad.push("H6");
    }
    if af_done != 0 {
        bad.push("H7");
    }
    bad
}

fn check13h(name: &str, cfg: &Cfg13h, must: &[&str], show: bool) -> bool {
    let res = explore(
        INIT13H,
        cfg,
        show,
        trans13h,
        sinks13h,
        None::<fn(&State13h) -> &'static str>,
        None::<fn(&State13h) -> bool>,
    );
    let ok = report(name, &res, &F13H, must.is_empty(), None, show);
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

fn run_hybrid_model(show: bool) -> bool {
    let mut ok = true;
    println!();
    println!("== 모델 13b: 하이브리드 PM 멀티호스트 QA 임대·이중 서명(H0-H3)·§27.3 5단계 결속 ==");
    ok &= check13h("설계(모든 장치 켬)", &Cfg13h::default(), &[], show);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    let muts: [(Cfg13h, &str, &[&str]); 15] = [
        (
            Cfg13h {
                allow_dual_coord_lease: true,
                ..Cfg13h::default()
            },
            "h_dual_coord_lease 두 코디네이터 중복 임대",
            &["H1"],
        ),
        (
            Cfg13h {
                allow_sandbox_shared_device: true,
                ..Cfg13h::default()
            },
            "h_sandbox_shared_device cloud_sandbox와 Mac 대상 기기 동시 점유",
            &["H1"],
        ),
        (
            Cfg13h {
                shared_journal_across_hosts: true,
                ..Cfg13h::default()
            },
            "h_shared_journal coordinator_host_id 저널 미분리",
            &["H2"],
        ),
        (
            Cfg13h {
                skip_owner_plan_sig: true,
                ..Cfg13h::default()
            },
            "h_skip_owner_plan_sig OwnerApprovedPlan 서명 생략",
            &["H3"],
        ),
        (
            Cfg13h {
                skip_worker_lease_check: true,
                ..Cfg13h::default()
            },
            "h_skip_worker_lease WorkerTaskLease 만료·철회 검사 생략",
            &["H3"],
        ),
        (
            Cfg13h {
                allow_revoked_node_exec: true,
                ..Cfg13h::default()
            },
            "h_revoked_node_exec 철회된 Mac 노드 실행 허용",
            &["H3"],
        ),
        (
            Cfg13h {
                allow_stale_estop_plan: true,
                ..Cfg13h::default()
            },
            "h_stale_estop_plan 낡은 estop_epoch 계획 수락",
            &["H3"],
        ),
        (
            Cfg13h {
                skip_bundle_commit_check: true,
                ..Cfg13h::default()
            },
            "h_skip_bundle_commit §27.3 2단계 커밋·번들 불일치 PASS 허용",
            &["H4"],
        ),
        (
            Cfg13h {
                skip_install_hash_check: true,
                ..Cfg13h::default()
            },
            "h_skip_install_hash §27.3 3단계 산출물·설치본 해시 불일치 PASS 허용",
            &["H4"],
        ),
        (
            Cfg13h {
                skip_run_id_check: true,
                ..Cfg13h::default()
            },
            "h_skip_run_id §27.3 4단계 run-id 불일치 PASS 허용",
            &["H4"],
        ),
        (
            Cfg13h {
                skip_server_binding_verify: true,
                ..Cfg13h::default()
            },
            "h_skip_server_verify §27.3 5단계 서버 검증 생략",
            &["H4"],
        ),
        (
            Cfg13h {
                allow_historical_lease_upload: true,
                ..Cfg13h::default()
            },
            "h_historical_evidence 과거 임대로 늦은 증거 업로드 확정",
            &["H5"],
        ),
        (
            Cfg13h {
                requeue_on_mac_sleep: true,
                ..Cfg13h::default()
            },
            "h_requeue_mac_sleep Mac 잠자기 시 실행 중 임대 자동 대기 복귀",
            &["H6"],
        ),
        (
            Cfg13h {
                sleep_aborts_cloud_sandbox: true,
                ..Cfg13h::default()
            },
            "h_sleep_aborts_sandbox Mac 잠자기가 cloud_sandbox 작업 중단",
            &["H6"],
        ),
        (
            Cfg13h {
                qa_pass_sets_run_done: true,
                ..Cfg13h::default()
            },
            "h_qa_pass_run_done QA PASS가 run.done 생성",
            &["H7"],
        ),
    ];
    let mut n = 0;
    for (cfg, name, must) in muts {
        let good = check13h(name, &cfg, must, show);
        if good {
            n += 1;
        }
        ok &= good;
    }
    println!("모델 13b 변이 검출: {n} / {}", muts.len());
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_loss_401_403_covers_live_running_lease_without_counterexamples() {
        let res = explore(
            INIT13,
            &Cfg13::default(),
            false,
            trans13,
            sinks13,
            None::<fn(&State13) -> &'static str>,
            None::<fn(&State13) -> bool>,
        );
        assert!(
            found(&res).is_empty(),
            "design must remain counterexample-free: {:?}",
            found(&res)
        );
        let saw_live_lease_revoked = res
            .state_table
            .iter()
            .any(|s| s[0] == RN && s[1] == 0 && s[2] == 0 && s[4] == 2 && s[5] == 0 && s[8] == 5);
        assert!(
            saw_live_lease_revoked,
            "model must explore 401/403 gate loss while server lease is still RN && hs == 0"
        );
    }

    #[test]
    fn hybrid_pm_qa_lease_model_clean_and_all_mutations_detected() {
        assert!(run_hybrid_model(false));
    }

    #[test]
    fn hybrid_model_covers_midrun_lease_faults_and_sleep_semantics() {
        let res = explore(
            INIT13H,
            &Cfg13h::default(),
            false,
            trans13h,
            sinks13h,
            None::<fn(&State13h) -> &'static str>,
            None::<fn(&State13h) -> bool>,
        );
        assert!(found(&res).is_empty());
        assert!(res.state_table.iter().any(|s| {
            s[IDX_A_ATT] == H_RUNNING
                && s[IDX_EV_UP] == EV_STARTED
                && (s[IDX_LEASE_SIG] != LSIG_VALID || !ev_lease_matches(s))
        }));
        assert!(res.state_table.iter().any(|s| {
            s[IDX_A_ATT] == H_LEASED
                && s[IDX_MAC] == MAC_SLEEPING
                && s[IDX_LEASE_SIG] == LSIG_VALID
                && s[IDX_PLAN_SIG] == SIG_VALID
        }));
        assert!(
            res.state_table
                .iter()
                .any(|s| { s[IDX_B_ATT] == H_REPORTED_PASS && s[IDX_B_BIND] == BIND_VERIFIED })
        );
    }

    #[test]
    fn hybrid_model_clears_committed_evidence_on_sleep_to_unknown_so_coord_b_can_run() {
        fn step_to(s: &State13h, cfg: &Cfg13h, want_label: &str) -> State13h {
            let step = trans13h(s, cfg)
                .into_iter()
                .find(|st| st.label == want_label)
                .unwrap_or_else(|| panic!("missing transition {want_label} from {s:?}"));
            match step.target {
                Outcome::State(nx) => nx,
                Outcome::Viol(msg) => panic!("unexpected violation on {want_label}: {msg}"),
                Outcome::ViolOwned(msg) => panic!("unexpected violation on {want_label}: {msg}"),
            }
        }

        let cfg = Cfg13h::default();
        let mut s = INIT13H;
        for label in [
            "prog:coord_a_claim_and_bind_step1",
            "prog:coord_a_start_and_bind_step2_checkout",
            "prog:coord_a_bind_step3_build_and_install",
            "prog:coord_a_bind_step4_exclusive_run_id",
            "prog:coord_a_evidence_upload_start_active_lease",
            "prog:coord_a_evidence_commit_and_bind_step5_verify",
        ] {
            s = step_to(&s, &cfg, label);
        }
        assert_eq!(s[IDX_A_ATT], H_RUNNING);
        assert_eq!(s[IDX_A_BIND], BIND_VERIFIED);
        assert_eq!(s[IDX_EV_UP], EV_COMMITTED);

        s = step_to(&s, &cfg, "env:mac_sleep");
        s = step_to(&s, &cfg, "prog:coord_a_running_expire_to_unknown");
        assert_eq!(s[IDX_A_ATT], H_UNKNOWN);
        assert_eq!(s[IDX_EV_UP], EV_NONE);
        assert_eq!(s[IDX_EV_LEASE_ID], 0);
        assert_eq!(s[IDX_EV_NODE], 0);
        assert_eq!(s[IDX_EV_AUTH_SESS], 0);
        assert_eq!(check_state13h(&s), None);

        s = step_to(&s, &cfg, "env:mac_wake");
        for label in [
            "prog:coord_b_claim_and_bind_step1",
            "prog:coord_b_start_and_bind_step2_checkout",
            "prog:coord_b_bind_step3_build_and_install",
            "prog:coord_b_bind_step4_exclusive_run_id",
            "prog:coord_b_evidence_upload_start_active_lease",
            "prog:coord_b_evidence_commit_and_bind_step5_verify",
            "prog:coord_b_report_pass_is_af_run_done_false",
        ] {
            s = step_to(&s, &cfg, label);
        }
        assert_eq!(s[IDX_B_ATT], H_REPORTED_PASS);
        assert_eq!(s[IDX_B_BIND], BIND_VERIFIED);
        assert_eq!(s[IDX_EV_UP], EV_NONE);
        assert_eq!(check_state13h(&s), None);
    }

    #[test]
    fn hybrid_fencing_model_clean_and_all_mutations_detected() {
        assert!(run_hybrid_fencing_model(false));
    }

    #[test]
    fn hybrid_fencing_model_covers_conn_gen_cutover_revocation_and_sleep() {
        let res = explore(
            INIT13C,
            &Cfg13c::default(),
            false,
            trans13c,
            sinks13c,
            None::<fn(&State13c) -> &'static str>,
            None::<fn(&State13c) -> bool>,
        );
        assert!(found(&res).is_empty());
        assert!(res.state_table.iter().any(|s| {
            s[C_S_CGEN] == 2 && s[C_W_CGEN] == 1 && (active_h(s[C_A_ATT]) || active_h(s[C_B_ATT]))
        }));
        assert!(
            res.state_table
                .iter()
                .any(|s| s[C_MAC] == MAC_REVOKED && s[C_EV_UP] == EV_STARTED)
        );
        assert!(
            res.state_table.iter().any(|s| s[C_MAC] == MAC_SLEEPING
                && (s[C_A_ATT] == H_RUNNING || s[C_B_ATT] == H_RUNNING))
        );
        assert!(res.state_table.iter().any(|s| {
            s[C_MAC] == MAC_SLEEPING && (s[C_A_ATT] == H_LEASED || s[C_B_ATT] == H_LEASED)
        }));
        let mut saw_wake_while_running = false;
        let mut saw_revoke_from_sleeping = false;
        let mut saw_leased_sleep_requeue = false;
        for s in &res.state_table {
            for step in trans13c(s, &Cfg13c::default()) {
                let Outcome::State(nx) = step.target else {
                    continue;
                };
                if step.label == "env:mac_wake"
                    && s[C_MAC] == MAC_SLEEPING
                    && (s[C_A_ATT] == H_RUNNING || s[C_B_ATT] == H_RUNNING)
                    && nx[C_MAC] == MAC_ONLINE
                {
                    saw_wake_while_running = true;
                }
                if step.label == "env:mac_revoke"
                    && s[C_MAC] == MAC_SLEEPING
                    && nx[C_MAC] == MAC_REVOKED
                {
                    saw_revoke_from_sleeping = true;
                }
                if (step.label == "prog:a_leased_sleep_requeue"
                    && s[C_A_ATT] == H_LEASED
                    && nx[C_A_ATT] == H_QUEUED)
                    || (step.label == "prog:b_leased_sleep_requeue"
                        && s[C_B_ATT] == H_LEASED
                        && nx[C_B_ATT] == H_QUEUED)
                {
                    saw_leased_sleep_requeue = true;
                }
            }
        }
        assert!(saw_wake_while_running);
        assert!(saw_revoke_from_sleeping);
        assert!(saw_leased_sleep_requeue);
    }
}

const C_DEV_OWNER: usize = 0;
const C_A_ATT: usize = 1;
const C_B_ATT: usize = 2;
const C_MAC: usize = 3;
const C_S_LEASE: usize = 4;
const C_S_NODE: usize = 5;
const C_S_AUTH: usize = 6;
const C_S_CGEN: usize = 7;
const C_W_LEASE: usize = 8;
const C_W_NODE: usize = 9;
const C_W_AUTH: usize = 10;
const C_W_CGEN: usize = 11;
const C_EV_UP: usize = 12;
const C_EV_LEASE: usize = 13;
const C_EV_NODE: usize = 14;
const C_EV_AUTH: usize = 15;
const C_EV_CGEN: usize = 16;

const F13C: [&str; 17] = [
    "dev_owner",
    "a_att",
    "b_att",
    "mac",
    "s_lease",
    "s_node",
    "s_auth",
    "s_cgen",
    "w_lease",
    "w_node",
    "w_auth",
    "w_cgen",
    "ev_up",
    "ev_lease",
    "ev_node",
    "ev_auth",
    "ev_cgen",
];

type State13c = [i32; 17];

#[derive(Clone, Copy, Default)]
struct Cfg13c {
    skip_conn_gen_write_fence: bool,
    skip_conn_gen_evidence_fence: bool,
    skip_conn_gen_report_pass_ev_fence: bool,
    allow_duplicate_coord_lease: bool,
    allow_revoked_node_keep_lease: bool,
    allow_revoked_node_wake: bool,
    allow_revoked_late_evidence: bool,
    allow_sleep_admission: bool,
    requeue_running_on_sleep: bool,
    skip_evidence_start_revalidation: bool,
    skip_evidence_commit_revalidation: bool,
    drop_ev_node_binding: bool,
    drop_ev_lease_binding: bool,
    drop_ev_auth_binding: bool,
}

const INIT13C: State13c = [
    OWNER_NONE, H_QUEUED, H_QUEUED, MAC_ONLINE, 0, 0, 0, 0, 0, 0, 0, 0, EV_NONE, 0, 0, 0, 0,
];

fn c_worker_lease_ok(s: &State13c) -> bool {
    s[C_S_LEASE] != 0
        && s[C_W_LEASE] == s[C_S_LEASE]
        && s[C_W_NODE] == s[C_S_NODE]
        && s[C_W_AUTH] == s[C_S_AUTH]
}

fn c_worker_cgen_ok(s: &State13c) -> bool {
    s[C_S_CGEN] != 0 && s[C_W_CGEN] == s[C_S_CGEN]
}

fn c_ev_lease_ok(s: &State13c) -> bool {
    s[C_S_LEASE] != 0
        && s[C_EV_LEASE] == s[C_S_LEASE]
        && s[C_EV_NODE] == s[C_S_NODE]
        && s[C_EV_AUTH] == s[C_S_AUTH]
}

fn c_ev_cgen_ok(s: &State13c) -> bool {
    s[C_S_CGEN] != 0 && s[C_EV_CGEN] == s[C_S_CGEN]
}

fn c_ev_lease_guard(s: &State13c, c: &Cfg13c) -> bool {
    s[C_S_LEASE] != 0
        && (c.drop_ev_lease_binding || s[C_EV_LEASE] == s[C_S_LEASE])
        && (c.drop_ev_node_binding || s[C_EV_NODE] == s[C_S_NODE])
        && (c.drop_ev_auth_binding || s[C_EV_AUTH] == s[C_S_AUTH])
}

fn c_clear_server_and_worker(nx: &mut State13c) {
    nx[C_S_LEASE] = 0;
    nx[C_S_NODE] = 0;
    nx[C_S_AUTH] = 0;
    nx[C_S_CGEN] = 0;
    nx[C_W_LEASE] = 0;
    nx[C_W_NODE] = 0;
    nx[C_W_AUTH] = 0;
    nx[C_W_CGEN] = 0;
}

fn c_clear_ev(nx: &mut State13c) {
    nx[C_EV_UP] = EV_NONE;
    nx[C_EV_LEASE] = 0;
    nx[C_EV_NODE] = 0;
    nx[C_EV_AUTH] = 0;
    nx[C_EV_CGEN] = 0;
}

fn c_init_lease(nx: &mut State13c) {
    nx[C_S_LEASE] = 1;
    nx[C_S_NODE] = 1;
    nx[C_S_AUTH] = 1;
    nx[C_S_CGEN] = 1;
    nx[C_W_LEASE] = 1;
    nx[C_W_NODE] = 1;
    nx[C_W_AUTH] = 1;
    nx[C_W_CGEN] = 1;
}

fn check_state13c(s: &State13c) -> Option<&'static str> {
    if active_h(s[C_A_ATT]) && active_h(s[C_B_ATT]) {
        return Some("G3 duplicate lease accepted across coordinators");
    }
    if s[C_MAC] == MAC_REVOKED && (active_h(s[C_A_ATT]) || active_h(s[C_B_ATT])) {
        return Some("G4 revoked node retained active lease");
    }
    None
}

fn check_transition13c(prev: &State13c, next: &State13c) -> Option<&'static str> {
    let report_pass = (prev[C_A_ATT] == H_RUNNING && next[C_A_ATT] == H_REPORTED_PASS)
        || (prev[C_B_ATT] == H_RUNNING && next[C_B_ATT] == H_REPORTED_PASS);
    if ((prev[C_A_ATT] == H_LEASED && next[C_A_ATT] == H_RUNNING)
        || (prev[C_B_ATT] == H_LEASED && next[C_B_ATT] == H_RUNNING)
        || report_pass)
        && prev[C_S_CGEN] != 0
        && prev[C_W_CGEN] != prev[C_S_CGEN]
    {
        return Some("G1 stale connection_generation write accepted after cutover");
    }
    if report_pass && prev[C_S_CGEN] != 0 && prev[C_EV_CGEN] != prev[C_S_CGEN] {
        return Some("G2 stale connection_generation committed evidence accepted for report_pass");
    }
    if prev[C_MAC] == MAC_REVOKED && next[C_MAC] != MAC_REVOKED {
        return Some("G4 revoked node resumed online state");
    }
    if prev[C_MAC] == MAC_SLEEPING
        && ((prev[C_A_ATT] == H_QUEUED && next[C_A_ATT] == H_LEASED)
            || (prev[C_B_ATT] == H_QUEUED && next[C_B_ATT] == H_LEASED))
    {
        return Some("G5 sleeping Mac admitted a new leased task");
    }
    if (prev[C_A_ATT] == H_RUNNING && next[C_A_ATT] == H_QUEUED)
        || (prev[C_B_ATT] == H_RUNNING && next[C_B_ATT] == H_QUEUED)
    {
        return Some("G6 sleeping Mac running task auto-requeued");
    }
    let owner_running = prev[C_A_ATT] == H_RUNNING || prev[C_B_ATT] == H_RUNNING;
    if prev[C_EV_UP] == EV_NONE && next[C_EV_UP] == EV_STARTED {
        if prev[C_MAC] == MAC_REVOKED {
            return Some("G4 revoked node started late evidence upload");
        }
        if prev[C_S_CGEN] != 0 && prev[C_W_CGEN] != prev[C_S_CGEN] {
            return Some("G2 stale connection_generation evidence started after cutover");
        }
        if !owner_running
            || prev[C_MAC] != MAC_ONLINE
            || prev[C_S_LEASE] == 0
            || prev[C_W_LEASE] != prev[C_S_LEASE]
            || prev[C_W_NODE] != prev[C_S_NODE]
            || prev[C_W_AUTH] != prev[C_S_AUTH]
        {
            return Some("G7 evidence upload started without active lease revalidation");
        }
    }
    if prev[C_EV_UP] == EV_STARTED && next[C_EV_UP] == EV_COMMITTED {
        if prev[C_MAC] == MAC_REVOKED {
            return Some("G4 revoked node committed late evidence upload");
        }
        if prev[C_S_CGEN] != 0 && prev[C_EV_CGEN] != prev[C_S_CGEN] {
            return Some("G2 stale connection_generation evidence committed after cutover");
        }
        if !owner_running
            || prev[C_MAC] != MAC_ONLINE
            || prev[C_S_LEASE] == 0
            || prev[C_EV_LEASE] != prev[C_S_LEASE]
            || prev[C_EV_NODE] != prev[C_S_NODE]
            || prev[C_EV_AUTH] != prev[C_S_AUTH]
        {
            return Some("G7 late evidence upload committed without active lease revalidation");
        }
    }
    None
}

fn emit13c(
    out: &mut Vec<Step<State13c>>,
    label: &str,
    kind: StepKind,
    prev: &State13c,
    nx: State13c,
) {
    let target = if let Some(msg) = check_transition13c(prev, &nx) {
        Outcome::Viol(msg)
    } else {
        Outcome::State(nx)
    };
    out.push(Step {
        label: label.to_string(),
        kind,
        target,
    });
}

fn step_c_coord(out: &mut Vec<Step<State13c>>, s: &State13c, c: &Cfg13c, is_a: bool) {
    let (att_idx, other_att_idx, other_owner, tag) = if is_a {
        (C_A_ATT, C_B_ATT, OWNER_COORD_B, "a")
    } else {
        (C_B_ATT, C_A_ATT, OWNER_COORD_A, "b")
    };
    let att = s[att_idx];
    let other_att = s[other_att_idx];
    let mac = s[C_MAC];

    if att == H_LEASED {
        let lease_ok = c_worker_lease_ok(s);
        let cgen_ok = c_worker_cgen_ok(s);
        let cgen_guard = cgen_ok || c.skip_conn_gen_write_fence;
        if mac == MAC_SLEEPING {
            let mut nx = *s;
            nx[att_idx] = H_QUEUED;
            nx[C_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                c_clear_server_and_worker(&mut nx);
            }
            emit13c(
                out,
                &format!("prog:{tag}_leased_sleep_requeue"),
                StepKind::Prog,
                s,
                nx,
            );
        } else if mac == MAC_ONLINE && lease_ok && cgen_guard {
            let mut nx = *s;
            nx[att_idx] = H_RUNNING;
            emit13c(
                out,
                &format!("prog:{tag}_start_running"),
                StepKind::Prog,
                s,
                nx,
            );
        } else {
            let mut nx = *s;
            nx[att_idx] = H_REJECTED;
            nx[C_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                c_clear_server_and_worker(&mut nx);
            }
            emit13c(
                out,
                &format!("prog:{tag}_leased_rejected"),
                StepKind::Prog,
                s,
                nx,
            );
        }
    } else if att == H_RUNNING {
        let lease_ok = c_worker_lease_ok(s);
        let cgen_ok = c_worker_cgen_ok(s);
        let write_cgen_guard = cgen_ok || c.skip_conn_gen_write_fence;
        if mac == MAC_SLEEPING && c.requeue_running_on_sleep {
            let mut nx = *s;
            nx[att_idx] = H_QUEUED;
            nx[C_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                c_clear_server_and_worker(&mut nx);
            }
            emit13c(
                out,
                &format!("mut:{tag}_sleep_requeue_running"),
                StepKind::Prog,
                s,
                nx,
            );
        } else if mac != MAC_ONLINE || !lease_ok || !write_cgen_guard {
            let mut nx = *s;
            nx[att_idx] = H_UNKNOWN;
            nx[C_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                c_clear_server_and_worker(&mut nx);
            }
            emit13c(
                out,
                &format!("prog:{tag}_running_expire_unknown"),
                StepKind::Prog,
                s,
                nx,
            );
        } else if s[C_EV_UP] == EV_NONE && cgen_ok {
            let mut nx = *s;
            nx[C_EV_UP] = EV_STARTED;
            nx[C_EV_LEASE] = s[C_W_LEASE];
            nx[C_EV_NODE] = s[C_W_NODE];
            nx[C_EV_AUTH] = s[C_W_AUTH];
            nx[C_EV_CGEN] = s[C_W_CGEN];
            emit13c(out, &format!("prog:{tag}_ev_start"), StepKind::Prog, s, nx);
        } else if s[C_EV_UP] == EV_COMMITTED
            && c_ev_lease_ok(s)
            && write_cgen_guard
            && (c_ev_cgen_ok(s) || c.skip_conn_gen_report_pass_ev_fence)
        {
            let mut nx = *s;
            nx[att_idx] = H_REPORTED_PASS;
            c_clear_ev(&mut nx);
            nx[C_DEV_OWNER] = if active_h(other_att) {
                other_owner
            } else {
                OWNER_NONE
            };
            if !active_h(other_att) {
                c_clear_server_and_worker(&mut nx);
            }
            emit13c(
                out,
                &format!("prog:{tag}_report_pass"),
                StepKind::Prog,
                s,
                nx,
            );
        }
        if s[C_EV_UP] == EV_STARTED
            && mac == MAC_ONLINE
            && c_ev_lease_guard(s, c)
            && c_ev_cgen_ok(s)
        {
            let mut nx = *s;
            nx[C_EV_UP] = EV_COMMITTED;
            emit13c(out, &format!("prog:{tag}_ev_commit"), StepKind::Prog, s, nx);
        }
    }
}

fn trans13c(s: &State13c, c: &Cfg13c) -> Vec<Step<State13c>> {
    let mut out = Vec::new();
    if let Some(msg) = check_state13c(s) {
        out.push(Step {
            label: "check".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }

    let dev_owner = s[C_DEV_OWNER];
    let a_att = s[C_A_ATT];
    let b_att = s[C_B_ATT];
    let mac = s[C_MAC];
    let any_active = active_h(a_att) || active_h(b_att);
    let any_running = a_att == H_RUNNING || b_att == H_RUNNING;

    if any_active
        && mac == MAC_ONLINE
        && s[C_S_LEASE] == 1
        && s[C_S_NODE] == 1
        && s[C_S_AUTH] == 1
        && s[C_S_CGEN] == 1
    {
        let mut cg = *s;
        cg[C_S_CGEN] = 2;
        emit13c(&mut out, "env:conn_gen_cutover", StepKind::Env, s, cg);

        let mut rl = *s;
        rl[C_S_LEASE] = 2;
        emit13c(&mut out, "env:lease_replaced", StepKind::Env, s, rl);

        let mut rn = *s;
        rn[C_S_NODE] = 2;
        emit13c(&mut out, "env:node_replaced", StepKind::Env, s, rn);

        let mut ra = *s;
        ra[C_S_AUTH] = 2;
        emit13c(&mut out, "env:auth_sess_replaced", StepKind::Env, s, ra);
    }

    if any_active && mac == MAC_ONLINE && s[C_S_CGEN] == 2 && s[C_W_CGEN] == 1 {
        let mut up = *s;
        up[C_W_CGEN] = 2;
        emit13c(
            &mut out,
            "prog:worker_adopt_new_cgen",
            StepKind::Prog,
            s,
            up,
        );
    }

    if mac == MAC_ONLINE {
        let mut sl = *s;
        sl[C_MAC] = MAC_SLEEPING;
        emit13c(&mut out, "env:mac_sleep", StepKind::Env, s, sl);
    } else if mac == MAC_SLEEPING {
        let mut wk = *s;
        wk[C_MAC] = MAC_ONLINE;
        emit13c(&mut out, "env:mac_wake", StepKind::Env, s, wk);
    } else if mac == MAC_REVOKED && c.allow_revoked_node_wake {
        let mut wk = *s;
        wk[C_MAC] = MAC_ONLINE;
        emit13c(&mut out, "mut:revoked_node_wake", StepKind::Env, s, wk);
    }

    if mac == MAC_ONLINE || mac == MAC_SLEEPING {
        let mut rv = *s;
        rv[C_MAC] = MAC_REVOKED;
        if !c.allow_revoked_node_keep_lease {
            if rv[C_A_ATT] == H_LEASED {
                rv[C_A_ATT] = H_REJECTED;
            } else if rv[C_A_ATT] == H_RUNNING {
                rv[C_A_ATT] = H_UNKNOWN;
            }
            if rv[C_B_ATT] == H_LEASED {
                rv[C_B_ATT] = H_REJECTED;
            } else if rv[C_B_ATT] == H_RUNNING {
                rv[C_B_ATT] = H_UNKNOWN;
            }
            rv[C_DEV_OWNER] = OWNER_NONE;
            rv[C_S_LEASE] = 0;
            rv[C_S_NODE] = 0;
            rv[C_S_AUTH] = 0;
            rv[C_S_CGEN] = 0;
        }
        emit13c(&mut out, "env:mac_revoke", StepKind::Env, s, rv);
    }

    if a_att == H_QUEUED && s[C_EV_UP] == EV_NONE {
        let sleep_ok = mac == MAC_ONLINE || (mac == MAC_SLEEPING && c.allow_sleep_admission);
        let owner_ok = dev_owner == OWNER_NONE || c.allow_duplicate_coord_lease;
        if sleep_ok && owner_ok {
            let mut nx = *s;
            nx[C_DEV_OWNER] = OWNER_COORD_A;
            nx[C_A_ATT] = H_LEASED;
            if s[C_S_LEASE] == 0 {
                c_init_lease(&mut nx);
            }
            emit13c(&mut out, "prog:a_claim", StepKind::Prog, s, nx);
        }
    }
    if b_att == H_QUEUED && s[C_EV_UP] == EV_NONE {
        let sleep_ok = mac == MAC_ONLINE || (mac == MAC_SLEEPING && c.allow_sleep_admission);
        let owner_ok = dev_owner == OWNER_NONE || c.allow_duplicate_coord_lease;
        if sleep_ok && owner_ok {
            let mut nx = *s;
            nx[C_DEV_OWNER] = OWNER_COORD_B;
            nx[C_B_ATT] = H_LEASED;
            if s[C_S_LEASE] == 0 {
                c_init_lease(&mut nx);
            }
            emit13c(&mut out, "prog:b_claim", StepKind::Prog, s, nx);
        }
    }

    step_c_coord(&mut out, s, c, true);
    step_c_coord(&mut out, s, c, false);

    let ev_start_invalid =
        any_running && (mac != MAC_ONLINE || !c_worker_lease_ok(s) || !c_worker_cgen_ok(s));
    if s[C_EV_UP] == EV_NONE && ev_start_invalid {
        let bypass_cgen = !c_worker_cgen_ok(s) && c.skip_conn_gen_evidence_fence;
        let bypass_reval =
            (!c_worker_lease_ok(s) || mac != MAC_ONLINE) && c.skip_evidence_start_revalidation;
        if bypass_cgen || bypass_reval {
            let mut nx = *s;
            nx[C_EV_UP] = EV_STARTED;
            nx[C_EV_LEASE] = s[C_W_LEASE];
            nx[C_EV_NODE] = s[C_W_NODE];
            nx[C_EV_AUTH] = s[C_W_AUTH];
            nx[C_EV_CGEN] = s[C_W_CGEN];
            let label = if bypass_cgen {
                "mut:stale_cgen_ev_start"
            } else {
                "mut:ev_start_without_reval"
            };
            emit13c(&mut out, label, StepKind::Prog, s, nx);
        }
    }

    let ev_commit_valid = any_running && mac == MAC_ONLINE && c_ev_lease_ok(s) && c_ev_cgen_ok(s);
    if s[C_EV_UP] == EV_STARTED && !ev_commit_valid {
        let bypass_revoked = mac == MAC_REVOKED && c.allow_revoked_late_evidence;
        let bypass_cgen = !c_ev_cgen_ok(s) && c.skip_conn_gen_evidence_fence;
        let bypass_reval = (!any_running || mac != MAC_ONLINE || !c_ev_lease_ok(s))
            && c.skip_evidence_commit_revalidation;
        if bypass_revoked || bypass_cgen || bypass_reval {
            let mut nx = *s;
            nx[C_EV_UP] = EV_COMMITTED;
            let label = if bypass_revoked {
                "mut:revoked_late_ev_commit"
            } else if bypass_cgen {
                "mut:stale_cgen_ev_commit"
            } else {
                "mut:ev_commit_without_reval"
            };
            emit13c(&mut out, label, StepKind::Prog, s, nx);
        } else {
            let mut nx = *s;
            c_clear_ev(&mut nx);
            emit13c(&mut out, "prog:reject_late_evidence", StepKind::Prog, s, nx);
        }
    }

    if s[C_EV_UP] == EV_COMMITTED
        && (!any_running || mac != MAC_ONLINE || !c_ev_lease_ok(s) || !c_ev_cgen_ok(s))
    {
        let mut nx = *s;
        c_clear_ev(&mut nx);
        emit13c(
            &mut out,
            "prog:discard_stale_committed_evidence",
            StepKind::Prog,
            s,
            nx,
        );
    }

    out
}

fn sinks13c(s: &State13c) -> Vec<&'static str> {
    let mut bad = Vec::new();
    if active_h(s[C_A_ATT]) && active_h(s[C_B_ATT]) {
        bad.push("G3");
    }
    if s[C_MAC] == MAC_REVOKED && (active_h(s[C_A_ATT]) || active_h(s[C_B_ATT])) {
        bad.push("G4");
    }
    if s[C_EV_UP] == EV_STARTED {
        bad.push("G7");
    }
    bad
}

fn check13c(name: &str, cfg: &Cfg13c, must: &[&str], show: bool) -> bool {
    let res = explore(
        INIT13C,
        cfg,
        show,
        trans13c,
        sinks13c,
        None::<fn(&State13c) -> &'static str>,
        None::<fn(&State13c) -> bool>,
    );
    let ok = report(name, &res, &F13C, must.is_empty(), None, show);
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

fn run_hybrid_fencing_model(show: bool) -> bool {
    let mut ok = true;
    println!();
    println!(
        "== 모델 13c: 연결 세대 펜싱·중복 임대·노드 철회·잠자기 수락 차단·늦은 증거 재검증 =="
    );
    ok &= check13c("설계(모든 장치 켬)", &Cfg13c::default(), &[], show);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    let muts: [(Cfg13c, &str, &[&str]); 14] = [
        (
            Cfg13c {
                skip_conn_gen_write_fence: true,
                ..Cfg13c::default()
            },
            "c_stale_cgen_write 세대 교체 뒤 낡은 쓰기 수락",
            &["G1"],
        ),
        (
            Cfg13c {
                skip_conn_gen_evidence_fence: true,
                ..Cfg13c::default()
            },
            "c_stale_cgen_evidence 세대 교체 뒤 낡은 증거 수락",
            &["G2"],
        ),
        (
            Cfg13c {
                skip_conn_gen_report_pass_ev_fence: true,
                ..Cfg13c::default()
            },
            "c_stale_cgen_report_pass_ev 세대 교체 뒤 낡은 확정 증거로 통과 보고 수락",
            &["G2"],
        ),
        (
            Cfg13c {
                allow_duplicate_coord_lease: true,
                ..Cfg13c::default()
            },
            "c_dup_coord_lease 코디네이터 간 중복 임대 허용",
            &["G3"],
        ),
        (
            Cfg13c {
                allow_revoked_node_keep_lease: true,
                ..Cfg13c::default()
            },
            "c_revoked_keep_lease 철회된 노드가 활성 임대 유지",
            &["G4"],
        ),
        (
            Cfg13c {
                allow_revoked_node_wake: true,
                ..Cfg13c::default()
            },
            "c_revoked_wake 철회된 노드가 다시 온라인 전환",
            &["G4"],
        ),
        (
            Cfg13c {
                allow_revoked_late_evidence: true,
                ..Cfg13c::default()
            },
            "c_revoked_late_ev 철회된 노드의 늦은 증거 확정",
            &["G4"],
        ),
        (
            Cfg13c {
                allow_sleep_admission: true,
                ..Cfg13c::default()
            },
            "c_sleep_admit 잠자기 중 신규 임대 수락",
            &["G5"],
        ),
        (
            Cfg13c {
                requeue_running_on_sleep: true,
                ..Cfg13c::default()
            },
            "c_sleep_requeue 잠자기 중 실행 작업을 대기로 복귀",
            &["G6"],
        ),
        (
            Cfg13c {
                skip_evidence_start_revalidation: true,
                ..Cfg13c::default()
            },
            "c_ev_start_no_reval 증거 시작 시 현재 임대 재검증 생략",
            &["G7"],
        ),
        (
            Cfg13c {
                skip_evidence_commit_revalidation: true,
                ..Cfg13c::default()
            },
            "c_ev_commit_no_reval 증거 확정 시 과거 임대로 수락",
            &["G7"],
        ),
        (
            Cfg13c {
                drop_ev_node_binding: true,
                ..Cfg13c::default()
            },
            "c_ev_drop_node 증거 확정 시 node_id 결속 생략",
            &["G7"],
        ),
        (
            Cfg13c {
                drop_ev_lease_binding: true,
                ..Cfg13c::default()
            },
            "c_ev_drop_lease 증거 확정 시 lease_id 결속 생략",
            &["G7"],
        ),
        (
            Cfg13c {
                drop_ev_auth_binding: true,
                ..Cfg13c::default()
            },
            "c_ev_drop_auth 증거 확정 시 auth_session_id 결속 생략",
            &["G7"],
        ),
    ];
    let mut n = 0;
    for (cfg, name, must) in muts {
        let good = check13c(name, &cfg, must, show);
        if good {
            n += 1;
        }
        ok &= good;
    }
    println!("모델 13c 변이 검출: {n} / {}", muts.len());
    ok
}
