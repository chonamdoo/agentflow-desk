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
}
