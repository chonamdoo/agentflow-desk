use af_design_model::{Outcome, Step, StepKind, explore};

const MAX_ATTEMPTS: u8 = 3;
const MAX_MODEL_CALLS: u8 = 4;
const MAX_GEN: u8 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Status {
    AwaitingConfirmation,
    Running,
    Passed,
    Adopted,
    Exhausted,
    Cancelled,
    Interrupted,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum ReceiptState {
    None,
    Valid,
    StaleHash,
    Expired,
    Consumed,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct TrialState {
    status: Status,
    generation: u8,
    attempts: u8,
    model_calls: u8,
    inflight_gen: u8,
    locked_pass: bool,
    receipt: ReceiptState,
    receipt_gen: u8,
    adopt_count: u8,
    real_effects: u8,
    restarted: bool,
}

const INIT: TrialState = TrialState {
    status: Status::AwaitingConfirmation,
    generation: 1,
    attempts: 0,
    model_calls: 0,
    inflight_gen: 0,
    locked_pass: false,
    receipt: ReceiptState::None,
    receipt_gen: 0,
    adopt_count: 0,
    real_effects: 0,
    restarted: false,
};

#[derive(Clone, Copy)]
pub struct Cfg {
    pub check_cancel_before_call: bool,
    pub reserve_before_call: bool,
    pub check_generation: bool,
    pub stop_when_all_locked_pass: bool,
    pub check_receipt_and_single_consume: bool,
    pub interrupt_on_restart: bool,
}

impl Cfg {
    pub const FIXED: Self = Self {
        check_cancel_before_call: true,
        reserve_before_call: true,
        check_generation: true,
        stop_when_all_locked_pass: true,
        check_receipt_and_single_consume: true,
        interrupt_on_restart: true,
    };
}

fn step(kind: StepKind, label: &str, next: TrialState) -> Step<TrialState> {
    Step {
        label: label.to_string(),
        kind,
        target: Outcome::State(next),
    }
}

fn viol(kind: StepKind, label: &str, code: &'static str) -> Step<TrialState> {
    Step {
        label: label.to_string(),
        kind,
        target: Outcome::Viol(code),
    }
}

fn is_terminal(s: &TrialState) -> bool {
    matches!(
        s.status,
        Status::Passed
            | Status::Adopted
            | Status::Exhausted
            | Status::Cancelled
            | Status::Interrupted
    ) && s.inflight_gen == 0
}

fn trans(s: &TrialState, c: &Cfg) -> Vec<Step<TrialState>> {
    let mut out = Vec::new();

    if s.real_effects > 0 {
        out.push(viol(StepKind::Prog, "실제 외부 효과 발생", "WTS2"));
        return out;
    }

    if s.status == Status::AwaitingConfirmation {
        let mut started = *s;
        started.status = Status::Running;
        started.attempts = 1;
        out.push(step(StepKind::Env, "잠금 확인 후 시범 시작", started));

        let mut cancelled = *s;
        cancelled.status = Status::Cancelled;
        if cancelled.generation < MAX_GEN {
            cancelled.generation += 1;
        }
        out.push(step(StepKind::Env, "확인 대기 중 취소", cancelled));

        if !s.restarted {
            let mut restarted = *s;
            restarted.restarted = true;
            if c.interrupt_on_restart {
                restarted.status = Status::Interrupted;
                if restarted.generation < MAX_GEN {
                    restarted.generation += 1;
                }
                out.push(step(
                    StepKind::Env,
                    "확인 대기 중 서버 재시작(중단 전환)",
                    restarted,
                ));
            } else {
                out.push(viol(StepKind::Env, "확인 대기 중 재시작 후 미중단", "WTS6"));
            }
        }
    }

    if s.status == Status::Running && s.inflight_gen == 0 {
        if s.locked_pass {
            let mut passed = *s;
            passed.status = Status::Passed;
            passed.receipt = ReceiptState::Valid;
            passed.receipt_gen = s.generation;
            out.push(step(
                StepKind::Prog,
                "잠긴 조건 모두 충족 -> 즉시 passed 종료",
                passed,
            ));

            if !c.stop_when_all_locked_pass {
                out.push(viol(StepKind::Prog, "조건 충족 후 추가 모델 호출", "WTS4"));
            }
        } else {
            let within_attempt = s.attempts <= MAX_ATTEMPTS;
            let within_calls = s.model_calls < MAX_MODEL_CALLS;
            if within_attempt && within_calls {
                let mut called = *s;
                called.model_calls += 1;
                called.inflight_gen = s.generation;
                out.push(step(StepKind::Prog, "예약 후 모델 호출 시작", called));
            } else if !c.reserve_before_call {
                out.push(viol(StepKind::Prog, "상한 초과 모델 호출", "WTS2"));
            } else {
                let mut exhausted = *s;
                exhausted.status = Status::Exhausted;
                out.push(step(
                    StepKind::Prog,
                    "호출 상한 도달 -> exhausted",
                    exhausted,
                ));
            }

            if s.attempts < MAX_ATTEMPTS {
                let mut next_attempt = *s;
                next_attempt.attempts += 1;
                out.push(step(StepKind::Prog, "다음 수정 시도 진입", next_attempt));
            } else if !c.reserve_before_call {
                out.push(viol(StepKind::Prog, "시도 3회 초과 진입", "WTS2"));
            } else {
                let mut exhausted = *s;
                exhausted.status = Status::Exhausted;
                out.push(step(
                    StepKind::Prog,
                    "시도 상한 도달 -> exhausted",
                    exhausted,
                ));
            }
        }
    }

    if s.status == Status::Running {
        let mut cancelled = *s;
        cancelled.status = Status::Cancelled;
        if cancelled.generation < MAX_GEN {
            cancelled.generation += 1;
        }
        out.push(step(
            StepKind::Env,
            "실행 중 취소 기록(세대 증가)",
            cancelled,
        ));

        if s.inflight_gen == 0 && s.generation < MAX_GEN {
            let mut reswapped = *s;
            reswapped.generation += 1;
            reswapped.attempts = 1;
            reswapped.locked_pass = false;
            reswapped.receipt = ReceiptState::None;
            out.push(step(StepKind::Env, "세대 교체(새 판 확인)", reswapped));
        }

        if !s.restarted {
            let mut restarted = *s;
            restarted.restarted = true;
            if c.interrupt_on_restart {
                restarted.status = Status::Interrupted;
                restarted.inflight_gen = 0;
                if restarted.generation < MAX_GEN {
                    restarted.generation += 1;
                }
                out.push(step(
                    StepKind::Env,
                    "실행 중 서버 재시작 -> interrupted",
                    restarted,
                ));
            } else {
                out.push(viol(
                    StepKind::Env,
                    "재시작 후 미완료 시범 자동 모델 재호출",
                    "WTS6",
                ));
            }
        }
    }

    if s.inflight_gen != 0 {
        let stale = s.inflight_gen != s.generation;
        if stale {
            if c.check_generation {
                let mut dropped = *s;
                dropped.inflight_gen = 0;
                out.push(step(StepKind::Prog, "세대 불일치 늦은 결과 폐기", dropped));
            } else {
                out.push(viol(
                    StepKind::Prog,
                    "취소·세대 교체 후 늦은 결과가 상태·영수증 변경",
                    "WTS3",
                ));
            }
        } else if s.status == Status::Running {
            let mut fail_res = *s;
            fail_res.inflight_gen = 0;
            out.push(step(StepKind::Env, "모델 응답 도착(조건 미충족)", fail_res));

            let mut pass_res = *s;
            pass_res.inflight_gen = 0;
            pass_res.locked_pass = true;
            out.push(step(
                StepKind::Env,
                "모델 응답 도착(잠긴 조건 모두 충족)",
                pass_res,
            ));
        } else {
            let mut dropped = *s;
            dropped.inflight_gen = 0;
            out.push(step(StepKind::Prog, "비실행 상태 응답 폐기", dropped));
        }
    }

    if s.status == Status::Cancelled && !c.check_cancel_before_call {
        out.push(viol(
            StepKind::Prog,
            "취소 기록 후 새 모델 호출·시도·영수증·저장",
            "WTS1",
        ));
    }

    if s.status == Status::Passed && s.receipt == ReceiptState::Valid {
        let mut stale_hash = *s;
        stale_hash.receipt = ReceiptState::StaleHash;
        out.push(step(
            StepKind::Env,
            "behaviorSha256 변경으로 영수증 낡음",
            stale_hash,
        ));

        let mut expired = *s;
        expired.receipt = ReceiptState::Expired;
        out.push(step(StepKind::Env, "adoptionExpiresAt 15분 만료", expired));

        let mut cancelled = *s;
        cancelled.status = Status::Cancelled;
        cancelled.receipt = ReceiptState::None;
        if cancelled.generation < MAX_GEN {
            cancelled.generation += 1;
        }
        out.push(step(StepKind::Env, "통과 후 저장 전 취소", cancelled));
    }

    if matches!(s.status, Status::Passed | Status::Adopted) {
        let valid_for_adopt = s.status == Status::Passed
            && s.receipt == ReceiptState::Valid
            && s.receipt_gen == s.generation
            && s.adopt_count == 0;
        if valid_for_adopt {
            let mut adopted = *s;
            adopted.status = Status::Adopted;
            adopted.receipt = ReceiptState::Consumed;
            adopted.adopt_count = 1;
            out.push(step(
                StepKind::Prog,
                "유효 영수증 1회 소비 후 저장",
                adopted,
            ));
        } else if !c.check_receipt_and_single_consume
            && (s.receipt != ReceiptState::None || s.adopt_count >= 1)
        {
            out.push(viol(
                StepKind::Prog,
                "무효·만료·중복 영수증으로 adopt 소비",
                "WTS5",
            ));
        }
    }

    out
}

fn sinks(s: &TrialState) -> Vec<&'static str> {
    if is_terminal(s) {
        return Vec::new();
    }
    if s.status == Status::AwaitingConfirmation {
        return Vec::new();
    }
    if s.status == Status::Running && s.inflight_gen == s.generation {
        return Vec::new();
    }
    vec!["진행 불가 비종결 상태"]
}

pub fn check(tr: bool) -> bool {
    let mut allok = true;
    let base = explore(
        INIT,
        &Cfg::FIXED,
        tr,
        trans,
        sinks,
        None::<fn(&TrialState) -> &'static str>,
        Some(is_terminal),
    );
    println!("=== U18 시범 실행 중단·재시작·세대·단일 소비 모델 (workflow_trial_stop) ===");
    let base_ok = base.viol.is_empty() && base.bad.is_empty();
    println!(
        "  설계(보호 6종 모두 켬): 상태 {}개, 전이 {}개, 반례 {}건",
        base.states,
        base.transitions,
        base.viol.len() + base.bad.len()
    );
    if !base_ok {
        for (k, (l, sid, _)) in &base.viol {
            println!("    위반 {k}: {l} (state #{sid})");
        }
        for (k, (cnt, sid)) in &base.bad {
            println!("    불량 {k}: {cnt}건 (예: state #{sid})");
        }
    }
    allok &= base_ok;

    let mutations: [(&str, Cfg, &str); 6] = [
        (
            "취소 전 확인 끔(WTS1)",
            Cfg {
                check_cancel_before_call: false,
                ..Cfg::FIXED
            },
            "WTS1",
        ),
        (
            "호출·시도 예약 상한 끔(WTS2)",
            Cfg {
                reserve_before_call: false,
                ..Cfg::FIXED
            },
            "WTS2",
        ),
        (
            "generation 비교 끔(WTS3)",
            Cfg {
                check_generation: false,
                ..Cfg::FIXED
            },
            "WTS3",
        ),
        (
            "조건 충족 즉시 종료 끔(WTS4)",
            Cfg {
                stop_when_all_locked_pass: false,
                ..Cfg::FIXED
            },
            "WTS4",
        ),
        (
            "영수증 해시·만료·단일 소비 끔(WTS5)",
            Cfg {
                check_receipt_and_single_consume: false,
                ..Cfg::FIXED
            },
            "WTS5",
        ),
        (
            "재시작 시 interrupted 전환 끔(WTS6)",
            Cfg {
                interrupt_on_restart: false,
                ..Cfg::FIXED
            },
            "WTS6",
        ),
    ];

    let mut caught = 0;
    for (name, cfg, expected) in mutations {
        let res = explore(
            INIT,
            &cfg,
            false,
            trans,
            sinks,
            None::<fn(&TrialState) -> &'static str>,
            Some(is_terminal),
        );
        let hit = res.viol.contains_key(expected) || res.bad.contains_key(expected);
        if hit {
            caught += 1;
        }
        println!(
            "  변이 [{name}] -> {} (기대 {expected})",
            if hit { "검출" } else { "놓침" }
        );
    }
    println!("  변이 검출: {caught} / {}", mutations.len());
    allok &= caught == mutations.len();
    allok
}
