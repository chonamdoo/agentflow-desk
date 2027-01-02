use af_design_model::{Outcome, Step, StepKind, explore};

const MAX_ATTEMPTS: u8 = 3;
const MAX_MODEL_CALLS: u8 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Status {
    AwaitingConfirmation,
    Running,
    Passed,
    Adopted,
    Exhausted,
    Cancelled,
    Interrupted,
    Failed,
    Expired,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Stop {
    Estop,
    Pause,
    Policy,
    Timeout,
    Disabled,
}

impl Stop {
    fn violation(self) -> &'static str {
        match self {
            Self::Estop => "WTS7",
            Self::Pause => "WTS8",
            Self::Policy => "WTS9",
            Self::Timeout => "WTS10",
            Self::Disabled => "WTS12",
        }
    }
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
enum AdoptPhase {
    Idle,
    ReadValid,
    ReadInvalid,
    Committed,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct TrialState {
    status: Status,
    stop: Option<Stop>,
    cancel_sent: bool,
    generation: u8,
    gen_swapped: bool,
    cancel_used: bool,
    restart_used: bool,
    attempts: u8,
    model_calls: u8,
    inflight_gen: u8,
    pass_prepared_gen: u8,
    locked_pass: bool,
    hidden_pass: bool,
    hidden_failed: bool,
    disabled_dispatch: bool,
    receipt: ReceiptState,
    receipt_gen: u8,
    adopt_a: AdoptPhase,
    adopt_b: AdoptPhase,
    adopt_count: u8,
    real_effects: u8,
    virtual_effects: u8,
}

const INIT: TrialState = TrialState {
    status: Status::AwaitingConfirmation,
    stop: None,
    cancel_sent: false,
    generation: 1,
    gen_swapped: false,
    cancel_used: false,
    restart_used: false,
    attempts: 0,
    model_calls: 0,
    inflight_gen: 0,
    pass_prepared_gen: 0,
    locked_pass: false,
    hidden_pass: false,
    hidden_failed: false,
    disabled_dispatch: false,
    receipt: ReceiptState::None,
    receipt_gen: 0,
    adopt_a: AdoptPhase::Idle,
    adopt_b: AdoptPhase::Idle,
    adopt_count: 0,
    real_effects: 0,
    virtual_effects: 0,
};

#[derive(Clone, Copy)]
pub struct Cfg {
    ignore_stop: Option<Stop>,
    check_hidden: bool,
    gate_assist: bool,
    pub check_cancel_before_call: bool,
    pub reserve_before_call: bool,
    pub block_real_effects: bool,
    pub check_generation: bool,
    pub stop_when_all_locked_pass: bool,
    pub check_receipt_and_single_consume: bool,
    pub interrupt_on_restart: bool,
}

impl Cfg {
    pub const FIXED: Self = Self {
        ignore_stop: None,
        check_hidden: true,
        gate_assist: true,
        check_cancel_before_call: true,
        reserve_before_call: true,
        block_real_effects: true,
        check_generation: true,
        stop_when_all_locked_pass: true,
        check_receipt_and_single_consume: true,
        interrupt_on_restart: true,
    };
}

fn check_state(next: &TrialState) -> Option<&'static str> {
    if next.disabled_dispatch {
        return Some("WTS12");
    }
    if next.locked_pass && !next.hidden_pass {
        return Some("WTS11");
    }
    if next.attempts > MAX_ATTEMPTS || next.model_calls > MAX_MODEL_CALLS || next.real_effects > 0 {
        return Some("WTS2");
    }
    None
}

fn check_step(prev: &TrialState, next: &TrialState) -> Option<&'static str> {
    if let Some(code) = check_state(next) {
        return Some(code);
    }
    let receipt_issued = next.receipt == ReceiptState::Valid && prev.receipt != ReceiptState::Valid;
    if (prev.hidden_failed || next.hidden_failed)
        && (next.status != Status::Failed
            || next.locked_pass
            || next.inflight_gen != 0
            || next.model_calls > prev.model_calls
            || next.attempts > prev.attempts
            || receipt_issued)
    {
        return Some("WTS11");
    }
    if let Some(stop) = next.stop {
        if (next.inflight_gen != 0 && !next.cancel_sent)
            || next.model_calls > prev.model_calls
            || next.attempts > prev.attempts
            || (next.locked_pass && !prev.locked_pass)
            || next.status == Status::Passed
            || receipt_issued
        {
            return Some(stop.violation());
        }
    }
    let stale_in_flight = prev.inflight_gen != 0 && prev.inflight_gen != prev.generation;
    let stale_prepared = prev.pass_prepared_gen != 0 && prev.pass_prepared_gen != prev.generation;
    if (stale_in_flight || stale_prepared) && (next.status == Status::Passed || receipt_issued) {
        return Some("WTS3");
    }
    if prev.status == Status::Cancelled
        && (next.model_calls > prev.model_calls
            || next.attempts > prev.attempts
            || next.adopt_count > prev.adopt_count
            || next.status == Status::Passed
            || receipt_issued)
    {
        return Some("WTS1");
    }
    if prev.locked_pass && next.model_calls > prev.model_calls {
        return Some("WTS4");
    }
    if next.adopt_count > prev.adopt_count
        && !(prev.status == Status::Passed
            && prev.receipt == ReceiptState::Valid
            && prev.receipt_gen == prev.generation
            && prev.adopt_count == 0)
    {
        return Some("WTS5");
    }
    if prev.restart_used && next.model_calls > prev.model_calls {
        return Some("WTS6");
    }
    None
}

fn emit(
    out: &mut Vec<Step<TrialState>>,
    prev: &TrialState,
    kind: StepKind,
    label: &str,
    next: TrialState,
) {
    let target = match check_step(prev, &next) {
        Some(code) => Outcome::Viol(code),
        None => Outcome::State(next),
    };
    out.push(Step {
        label: label.to_string(),
        kind,
        target,
    });
}

fn is_terminal(s: &TrialState) -> bool {
    matches!(
        s.status,
        Status::Adopted
            | Status::Exhausted
            | Status::Cancelled
            | Status::Interrupted
            | Status::Failed
            | Status::Expired
    ) && s.inflight_gen == 0
        && s.pass_prepared_gen == 0
        && matches!(s.adopt_a, AdoptPhase::Idle | AdoptPhase::Committed)
        && matches!(s.adopt_b, AdoptPhase::Idle | AdoptPhase::Committed)
}

fn adopt_step(
    s: &TrialState,
    c: &Cfg,
    phase: AdoptPhase,
    is_a: bool,
    out: &mut Vec<Step<TrialState>>,
) {
    let set_phase = |st: &mut TrialState, p: AdoptPhase| {
        if is_a {
            st.adopt_a = p;
        } else {
            st.adopt_b = p;
        }
    };
    let who = if is_a { "adopt_a" } else { "adopt_b" };

    match phase {
        AdoptPhase::Idle => {
            if s.status == Status::Passed
                && s.receipt == ReceiptState::Valid
                && s.receipt_gen == s.generation
                && s.adopt_count == 0
            {
                let mut next = *s;
                set_phase(&mut next, AdoptPhase::ReadValid);
                emit(
                    out,
                    s,
                    StepKind::Env,
                    &format!("{who} 유효 영수증 읽기"),
                    next,
                );
            } else if !c.check_receipt_and_single_consume
                && matches!(
                    s.status,
                    Status::Passed
                        | Status::Cancelled
                        | Status::Interrupted
                        | Status::Failed
                        | Status::Expired
                        | Status::Exhausted
                )
                && s.adopt_count == 0
                && (s.receipt != ReceiptState::None || s.status != Status::Passed)
            {
                let mut next = *s;
                set_phase(&mut next, AdoptPhase::ReadInvalid);
                emit(
                    out,
                    s,
                    StepKind::Env,
                    &format!("{who} 무효/비통과 영수증 읽기"),
                    next,
                );
            }
        }
        AdoptPhase::ReadValid | AdoptPhase::ReadInvalid => {
            let valid_now = s.status == Status::Passed
                && s.receipt == ReceiptState::Valid
                && s.receipt_gen == s.generation
                && s.adopt_count == 0
                && phase == AdoptPhase::ReadValid;
            if valid_now {
                let mut next = *s;
                next.status = Status::Adopted;
                next.receipt = ReceiptState::Consumed;
                next.adopt_count = next.adopt_count.saturating_add(1);
                set_phase(&mut next, AdoptPhase::Committed);
                emit(
                    out,
                    s,
                    StepKind::Prog,
                    &format!("{who} 영수증 소비 커밋"),
                    next,
                );
            } else if c.check_receipt_and_single_consume {
                let mut aborted = *s;
                set_phase(&mut aborted, AdoptPhase::Idle);
                emit(
                    out,
                    s,
                    StepKind::Prog,
                    &format!("{who} 경합/만료/해시 불일치 거절"),
                    aborted,
                );
            } else {
                let mut bad = *s;
                bad.adopt_count = bad.adopt_count.saturating_add(1);
                bad.receipt = ReceiptState::Consumed;
                bad.status = Status::Adopted;
                set_phase(&mut bad, AdoptPhase::Committed);
                emit(
                    out,
                    s,
                    StepKind::Prog,
                    &format!("{who} 재검증 없는 소비 커밋"),
                    bad,
                );
            }
        }
        AdoptPhase::Committed => {}
    }
}

fn trans(s: &TrialState, c: &Cfg) -> Vec<Step<TrialState>> {
    let mut out = Vec::new();

    if s.status == Status::AwaitingConfirmation {
        let mut started = *s;
        started.status = Status::Running;
        started.attempts = 1;
        emit(
            &mut out,
            s,
            StepKind::Env,
            "잠금 확인 후 시범 시작",
            started,
        );

        if !s.cancel_used {
            let mut cancelled = *s;
            cancelled.status = Status::Cancelled;
            cancelled.cancel_used = true;
            cancelled.generation += 1;
            emit(&mut out, s, StepKind::Env, "확인 대기 중 취소", cancelled);
        }

        if !s.restart_used {
            let mut restarted = *s;
            restarted.restart_used = true;
            restarted.generation += 1;
            if c.interrupt_on_restart {
                restarted.status = Status::Interrupted;
                emit(
                    &mut out,
                    s,
                    StepKind::Env,
                    "확인 대기 중 서버 재시작(interrupted)",
                    restarted,
                );
            } else {
                restarted.status = Status::Running;
                restarted.attempts = 1;
                emit(
                    &mut out,
                    s,
                    StepKind::Env,
                    "확인 대기 중 재시작 후 미중단 복구",
                    restarted,
                );
            }
        }
    }

    let may_dispatch = s.status == Status::Running
        || (s.status == Status::Cancelled && !c.check_cancel_before_call);

    if may_dispatch && s.inflight_gen == 0 && s.pass_prepared_gen == 0 {
        if s.locked_pass && s.status == Status::Running {
            let mut prep = *s;
            prep.pass_prepared_gen = s.generation;
            emit(
                &mut out,
                s,
                StepKind::Prog,
                "잠긴 조건 충족 -> passed 커밋 준비",
                prep,
            );

            if !c.stop_when_all_locked_pass && s.model_calls < MAX_MODEL_CALLS {
                let mut extra = *s;
                extra.model_calls += 1;
                extra.inflight_gen = s.generation;
                emit(
                    &mut out,
                    s,
                    StepKind::Prog,
                    "조건 충족 후 추가 모델 호출 시작",
                    extra,
                );
            }
        } else {
            let can_call = s.model_calls < MAX_MODEL_CALLS && s.attempts <= MAX_ATTEMPTS;
            if can_call {
                let mut called = *s;
                let mut disabled = *s;
                disabled.status = Status::Failed;
                if !c.gate_assist {
                    disabled.model_calls += 1;
                    disabled.disabled_dispatch = true;
                }
                emit(
                    &mut out,
                    s,
                    StepKind::Env,
                    "제안 비활성 상태에서 요청",
                    disabled,
                );
                called.model_calls += 1;
                called.inflight_gen = s.generation;
                emit(
                    &mut out,
                    s,
                    StepKind::Prog,
                    "예약 후 모델 호출 시작",
                    called,
                );
            } else if !c.reserve_before_call && s.model_calls == MAX_MODEL_CALLS {
                let mut over = *s;
                over.model_calls += 1;
                over.inflight_gen = s.generation;
                emit(
                    &mut out,
                    s,
                    StepKind::Prog,
                    "예약 우회 상한 초과 호출",
                    over,
                );
            } else if s.status == Status::Running {
                let mut exhausted = *s;
                exhausted.status = Status::Exhausted;
                emit(
                    &mut out,
                    s,
                    StepKind::Prog,
                    "호출 상한 도달 -> exhausted",
                    exhausted,
                );
            }

            if s.attempts < MAX_ATTEMPTS {
                let mut next_attempt = *s;
                next_attempt.attempts += 1;
                emit(
                    &mut out,
                    s,
                    StepKind::Prog,
                    "다음 수정 시도 진입",
                    next_attempt,
                );
            } else if !c.reserve_before_call && s.attempts == MAX_ATTEMPTS {
                let mut over_att = *s;
                over_att.attempts += 1;
                emit(
                    &mut out,
                    s,
                    StepKind::Prog,
                    "예약 우회 4회차 시도",
                    over_att,
                );
            } else if s.status == Status::Running {
                let mut exhausted = *s;
                exhausted.status = Status::Exhausted;
                emit(
                    &mut out,
                    s,
                    StepKind::Prog,
                    "시도 상한 도달 -> exhausted",
                    exhausted,
                );
            }
        }
    }

    if s.status == Status::Running {
        if s.stop.is_none() {
            for (stop, label) in [
                (Stop::Estop, "비상 정지"),
                (Stop::Pause, "봇 또는 프로젝트 일시정지"),
                (Stop::Policy, "정책 변경"),
                (Stop::Timeout, "기한 만료"),
                (Stop::Disabled, "실행 중 제안 기능 끄기"),
            ] {
                if stop == Stop::Disabled && s.inflight_gen == 0 {
                    continue;
                }
                let mut stopped = *s;
                stopped.stop = Some(stop);
                if c.ignore_stop != Some(stop) {
                    stopped.cancel_sent = s.inflight_gen != 0;
                    stopped.status = if stop == Stop::Timeout {
                        Status::Expired
                    } else {
                        Status::Failed
                    };
                }
                emit(&mut out, s, StepKind::Env, label, stopped);
            }
        }
        if s.virtual_effects == 0 && s.real_effects == 0 {
            if c.block_real_effects {
                let mut ve = *s;
                ve.virtual_effects = 1;
                emit(
                    &mut out,
                    s,
                    StepKind::Prog,
                    "가상 효과 기록(외부 쓰기 차단)",
                    ve,
                );
            } else {
                let mut re = *s;
                re.real_effects = 1;
                emit(&mut out, s, StepKind::Prog, "실제 외부 효과 발생", re);
            }
        }

        if !s.gen_swapped {
            let mut swapped = *s;
            swapped.gen_swapped = true;
            swapped.generation += 1;
            swapped.attempts = 1;
            swapped.locked_pass = false;
            swapped.hidden_pass = false;
            swapped.receipt = ReceiptState::None;
            emit(
                &mut out,
                s,
                StepKind::Env,
                "실행 중 세대 교체(진행 중 호출 유지)",
                swapped,
            );
        }

        if !s.cancel_used {
            let mut cancelled = *s;
            cancelled.status = Status::Cancelled;
            cancelled.cancel_used = true;
            cancelled.generation += 1;
            emit(
                &mut out,
                s,
                StepKind::Env,
                "실행 중 취소 기록(세대 증가)",
                cancelled,
            );
        }

        if !s.restart_used {
            let mut restarted = *s;
            restarted.restart_used = true;
            restarted.generation += 1;
            if c.interrupt_on_restart {
                restarted.status = Status::Interrupted;
                restarted.inflight_gen = 0;
                restarted.pass_prepared_gen = 0;
                emit(
                    &mut out,
                    s,
                    StepKind::Env,
                    "실행 중 서버 재시작 -> interrupted",
                    restarted,
                );
            } else {
                restarted.inflight_gen = 0;
                restarted.pass_prepared_gen = 0;
                restarted.locked_pass = false;
                restarted.hidden_pass = false;
                emit(
                    &mut out,
                    s,
                    StepKind::Env,
                    "재시작 후 미중단 복구 루프 진입",
                    restarted,
                );
            }
        }
    }

    if s.inflight_gen != 0 {
        let stale = s.inflight_gen != s.generation;
        if stale {
            if c.check_generation {
                let mut dropped = *s;
                dropped.inflight_gen = 0;
                emit(
                    &mut out,
                    s,
                    StepKind::Prog,
                    "세대 불일치 늦은 응답 폐기",
                    dropped,
                );
            } else {
                let mut bad = *s;
                bad.inflight_gen = 0;
                bad.status = Status::Passed;
                bad.receipt = ReceiptState::Valid;
                bad.receipt_gen = s.inflight_gen;
                emit(
                    &mut out,
                    s,
                    StepKind::Prog,
                    "세대 검증 없는 늦은 응답 반영",
                    bad,
                );
            }
        } else if s.status == Status::Running {
            let mut fail_res = *s;
            fail_res.inflight_gen = 0;
            emit(
                &mut out,
                s,
                StepKind::Env,
                "모델 응답 도착(조건 미충족)",
                fail_res,
            );

            let mut hidden_fail = fail_res;
            hidden_fail.hidden_failed = true;
            if c.check_hidden {
                hidden_fail.status = Status::Failed;
            }
            emit(
                &mut out,
                s,
                StepKind::Env,
                "공개 통과, 확인 입력 실패",
                hidden_fail,
            );
            let mut pass_res = fail_res;
            pass_res.hidden_pass = true;
            pass_res.locked_pass = true;
            emit(
                &mut out,
                s,
                StepKind::Env,
                "모델 응답 도착(잠긴 조건 모두 충족)",
                pass_res,
            );
        } else {
            let mut dropped = *s;
            dropped.inflight_gen = 0;
            emit(
                &mut out,
                s,
                StepKind::Prog,
                "비실행 상태 응답 폐기",
                dropped,
            );
        }
    }

    if s.pass_prepared_gen != 0 {
        let valid_commit = s.status == Status::Running && s.pass_prepared_gen == s.generation;
        let rejected_by_cancel = s.status != Status::Running && c.check_cancel_before_call;
        let rejected_by_gen = s.pass_prepared_gen != s.generation && c.check_generation;
        if valid_commit {
            let mut passed = *s;
            passed.pass_prepared_gen = 0;
            passed.status = Status::Passed;
            passed.receipt = ReceiptState::Valid;
            passed.receipt_gen = s.generation;
            emit(&mut out, s, StepKind::Prog, "passed 및 영수증 커밋", passed);
        } else if rejected_by_cancel || rejected_by_gen {
            let mut aborted = *s;
            aborted.pass_prepared_gen = 0;
            emit(
                &mut out,
                s,
                StepKind::Prog,
                "취소/세대 변경으로 passed 커밋 폐기",
                aborted,
            );
        } else {
            let mut bad = *s;
            bad.pass_prepared_gen = 0;
            bad.status = Status::Passed;
            bad.receipt = ReceiptState::Valid;
            bad.receipt_gen = s.pass_prepared_gen;
            emit(
                &mut out,
                s,
                StepKind::Prog,
                "취소/세대 경합 통과 커밋 강행",
                bad,
            );
        }
    }

    if s.status == Status::Passed && s.receipt == ReceiptState::Valid {
        let mut stale_hash = *s;
        stale_hash.receipt = ReceiptState::StaleHash;
        emit(
            &mut out,
            s,
            StepKind::Env,
            "behaviorSha256 변경으로 영수증 낡음",
            stale_hash,
        );

        let mut expired = *s;
        expired.receipt = ReceiptState::Expired;
        emit(
            &mut out,
            s,
            StepKind::Env,
            "adoptionExpiresAt 15분 만료",
            expired,
        );

        if !s.cancel_used {
            let mut cancelled = *s;
            cancelled.status = Status::Cancelled;
            cancelled.cancel_used = true;
            cancelled.receipt = ReceiptState::None;
            cancelled.generation += 1;
            emit(
                &mut out,
                s,
                StepKind::Env,
                "통과 후 저장 전 취소",
                cancelled,
            );
        }
    }

    adopt_step(s, c, s.adopt_a, true, &mut out);
    adopt_step(s, c, s.adopt_b, false, &mut out);

    out
}

fn sinks(s: &TrialState) -> Vec<&'static str> {
    if is_terminal(s) {
        return Vec::new();
    }
    if s.status == Status::AwaitingConfirmation {
        return Vec::new();
    }
    if s.status == Status::Running && s.inflight_gen == s.generation && s.pass_prepared_gen == 0 {
        return Vec::new();
    }
    if s.status == Status::Passed
        && s.inflight_gen == 0
        && s.pass_prepared_gen == 0
        && matches!(s.adopt_a, AdoptPhase::Idle | AdoptPhase::Committed)
        && matches!(s.adopt_b, AdoptPhase::Idle | AdoptPhase::Committed)
    {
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
    let base_ok = base.viol.is_empty() && base.bad.is_empty() && base.cycle.is_none();
    println!(
        "  설계(보호 14종 모두 켬): 상태 {}개, 전이 {}개, 반례 {}건, 순환 {}",
        base.states,
        base.transitions,
        base.viol.len() + base.bad.len(),
        if base.cycle.is_some() {
            "있음"
        } else {
            "없음"
        }
    );
    if !base_ok {
        for (k, (l, sid, _)) in &base.viol {
            println!("    위반 {k}: {l} (state #{sid})");
        }
        for (k, (cnt, sid)) in &base.bad {
            println!("    불량 {k}: {cnt}건 (예: state #{sid})");
        }
        if let Some(cid) = base.cycle {
            println!("    순환 감지: state #{cid}");
        }
    }
    allok &= base_ok;

    let mutations: [(&str, Cfg, &str); 14] = [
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
            "외부 효과 차단 끔(WTS2)",
            Cfg {
                block_real_effects: false,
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
        (
            "비상 정지 감시 끔(WTS7)",
            Cfg {
                ignore_stop: Some(Stop::Estop),
                ..Cfg::FIXED
            },
            "WTS7",
        ),
        (
            "일시정지 감시 끔(WTS8)",
            Cfg {
                ignore_stop: Some(Stop::Pause),
                ..Cfg::FIXED
            },
            "WTS8",
        ),
        (
            "정책 변경 감시 끔(WTS9)",
            Cfg {
                ignore_stop: Some(Stop::Policy),
                ..Cfg::FIXED
            },
            "WTS9",
        ),
        (
            "기한 만료 감시 끔(WTS10)",
            Cfg {
                ignore_stop: Some(Stop::Timeout),
                ..Cfg::FIXED
            },
            "WTS10",
        ),
        (
            "확인 입력 검사 끔(WTS11)",
            Cfg {
                check_hidden: false,
                ..Cfg::FIXED
            },
            "WTS11",
        ),
        (
            "실행 중 제안 비활성 취소 끔(WTS12)",
            Cfg {
                ignore_stop: Some(Stop::Disabled),
                ..Cfg::FIXED
            },
            "WTS12",
        ),
        (
            "제안 비활성 검사 끔(WTS12)",
            Cfg {
                gate_assist: false,
                ..Cfg::FIXED
            },
            "WTS12",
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
