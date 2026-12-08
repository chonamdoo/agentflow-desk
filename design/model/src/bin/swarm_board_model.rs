use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const SW: usize = 13;
const PH: usize = 0;
const MD: usize = 1;
const PV: usize = 2;
const DC: usize = 3;
const LS: usize = 4;
const SA: usize = 5;
const EP: usize = 6;
const AF: usize = 7;
const AN: usize = 8;
const CC: usize = 9;
const CW: usize = 10;
const DN: usize = 11;
const OM: usize = 12;
const TURN: usize = 26;
const WKU: usize = 27;
const PLAN: usize = 28;
const PA: usize = 29;
const PB: usize = 30;
const ES: usize = 31;
const SRV: usize = 32;
const CF: usize = 33;
const FZ: usize = 34;
const NA: usize = 35;

const P_NONE: i32 = 0;
const P_DRAFT: i32 = 1;
const P_SCOPED: i32 = 2;
const P_APPROVED: i32 = 3;
const P_SUBMITTING: i32 = 4;
const P_SUBMITTED: i32 = 5;
const P_WITHDRAWN: i32 = 6;
const P_UNKNOWN: i32 = 7;

const M_SINGLE: i32 = 1;
const M_PLAN: i32 = 2;

const T_NONE: i32 = 0;
const T_USER: i32 = 1;
const T_OTHER: i32 = 2;

const AX: i32 = 1;
const AY: i32 = 2;
const APROT: i32 = 4;

const AF_NONE: i32 = 0;
const AF_LIVE: i32 = 1;
const AF_PROSE: i32 = 2;
const AF_DONE: i32 = 3;
const AF_MERGED: i32 = 4;
const AF_ABORTED: i32 = 5;

const OM_NONE: i32 = 0;
const OM_MATCH: i32 = 1;
const OM_MISMATCH: i32 = 2;
const OM_FLAGGED: i32 = 3;

const F_A: [&str; NA] = [
    "ph0", "md0", "pv0", "dc0", "ls0", "sa0", "ep0", "af0", "an0", "cc0", "cw0", "dn0", "om0",
    "ph1", "md1", "pv1", "dc1", "ls1", "sa1", "ep1", "af1", "an1", "cc1", "cw1", "dn1", "om1",
    "turn", "wku", "plan", "pa", "pb", "es", "srv", "cf", "fz",
];

type AState = [i32; NA];

const INIT_A: AState = [0; NA];

#[derive(Clone, Copy, Default)]
struct ACfg {
    agy: bool,
    no_lease_admission: bool,
    allow_protected_decl: bool,
    lease_release_on_done: bool,
    commit_only_diff: bool,
    conflict_freezes_run: bool,
    done_from_report: bool,
    start_any_provenance: bool,
    stage4_no_approval: bool,
    approval_reusable: bool,
    approval_not_bound: bool,
    stage3_requires_approval: bool,
    stage4_requires_user_wake: bool,
    mark_at_enqueue: bool,
    estop_flag_only: bool,
    no_estop_recheck: bool,
    pm_crash_drops_cards: bool,
    restart_resubmits: bool,
    skip_lock_check: bool,
    pm_model_override: bool,
    mismatch_unflagged: bool,
}

fn ga(s: &AState, i: usize, f: usize) -> i32 {
    s[i * SW + f]
}

fn sa(t: &mut AState, i: usize, f: usize, v: i32) {
    t[i * SW + f] = v;
}

fn unmerged(s: &AState, i: usize) -> bool {
    matches!(ga(s, i, AF), AF_LIVE | AF_PROSE | AF_DONE)
}

fn holding(s: &AState, i: usize) -> bool {
    matches!(
        ga(s, i, PH),
        P_APPROVED | P_SUBMITTING | P_SUBMITTED | P_UNKNOWN
    ) && !matches!(ga(s, i, AF), AF_MERGED | AF_ABORTED)
}

fn seen_changes(s: &AState, i: usize, commit_only: bool) -> i32 {
    if commit_only {
        ga(s, i, CC)
    } else {
        ga(s, i, CC) | ga(s, i, CW)
    }
}

fn live_overlap(s: &AState, commit_only: bool) -> bool {
    unmerged(s, 0)
        && unmerged(s, 1)
        && (seen_changes(s, 0, commit_only) & seen_changes(s, 1, commit_only)) != 0
}

fn blocked_by_changes(s: &AState, i: usize, commit_only: bool) -> bool {
    let j = 1 - i;
    unmerged(s, j) && (ga(s, i, DC) & seen_changes(s, j, commit_only)) != 0
}

fn inv_a(s: &AState) -> Vec<&'static str> {
    let mut out = Vec::new();
    let both = holding(s, 0) && holding(s, 1) && (ga(s, 0, DC) & ga(s, 1, DC)) != 0;
    let prot = (0..2).any(|i| holding(s, i) && (ga(s, i, DC) & APROT) != 0);
    if both || prot {
        out.push("B1 ACTIVE 임대가 겹치거나 보호 경로를 덮는다");
    }
    if (0..2).any(|i| ga(s, i, DN) == 1 && !matches!(ga(s, i, AF), AF_DONE | AF_MERGED)) {
        out.push("B3 run.done 없이 보드가 완료를 표시했다");
    }
    if s[PA] > 1 {
        out.push("B4 계획 승인 CAS가 두 번 소비됐다");
    }
    if (0..2).any(|i| ga(s, i, AN) > 1) {
        out.push("B7 한 슬라이스에 af run이 둘 이상이다");
    }
    out
}

fn step<S>(label: String, kind: StepKind, t: S) -> Step<S> {
    Step {
        label,
        kind,
        target: Outcome::State(t),
    }
}

fn viol<S>(label: String, kind: StepKind, msg: &'static str) -> Step<S> {
    Step {
        label,
        kind,
        target: Outcome::Viol(msg),
    }
}

fn release(t: &mut AState, i: usize) {
    sa(t, i, LS, 0);
}

fn pm_actions(s: &AState, o: &mut Vec<Step<AState>>) {
    let turn = s[TURN];
    if let Some(i) = (0..2).find(|&i| ga(s, i, PH) == P_NONE) {
        let choices: &[i32] = if i == 0 { &[AX] } else { &[AX, AY, APROT] };
        for &d in choices {
            let mut t = *s;
            sa(&mut t, i, PH, P_DRAFT);
            sa(&mut t, i, MD, M_SINGLE);
            sa(&mut t, i, PV, turn);
            sa(&mut t, i, DC, d);
            o.push(step(
                format!("E:PM start_session 슬라이스{i} 선언={d}"),
                StepKind::Env,
                t,
            ));
        }
    }
    if ga(s, 0, PH) == P_NONE && ga(s, 1, PH) == P_NONE {
        for d in [AX, AY, APROT] {
            let mut t = *s;
            for (i, di) in [(0usize, AX), (1usize, d)] {
                sa(&mut t, i, PH, P_DRAFT);
                sa(&mut t, i, MD, M_PLAN);
                sa(&mut t, i, PV, turn);
                sa(&mut t, i, DC, di);
            }
            t[PLAN] = 1;
            t[PA] = 0;
            t[PB] = 1;
            o.push(step(
                format!("E:PM plan_slices K=2 선언=1,{d}"),
                StepKind::Env,
                t,
            ));
        }
    }
    let editable =
        (0..2).all(|i| ga(s, i, MD) == M_PLAN && matches!(ga(s, i, PH), P_DRAFT | P_SCOPED));
    if s[PLAN] == 1 && s[PA] == 1 && s[PB] == 1 && editable {
        let mut t = *s;
        t[PB] = 0;
        o.push(step(
            "E:PM이 승인 뒤 계획을 고침(plan_sha 바뀜)".to_string(),
            StepKind::Env,
            t,
        ));
    }
}

fn env_a(s: &AState, c: &ACfg, o: &mut Vec<Step<AState>>) {
    let up = s[SRV] != 1;
    if up && s[TURN] == T_NONE {
        for (bit, kind, name) in [(1, T_USER, "사용자"), (2, T_OTHER, "전이 통지")] {
            if s[WKU] & bit != 0 {
                continue;
            }
            let mut t = *s;
            t[WKU] |= bit;
            t[TURN] = kind;
            o.push(step(
                format!("E:{name} 출처로 PM 깨움(잠금 Available)"),
                StepKind::Env,
                t,
            ));
            if c.agy {
                let label = format!("E:{name} 출처로 AGY PM 깨움(잠금 Unavailable)");
                if c.skip_lock_check {
                    o.push(viol(
                        label,
                        StepKind::Env,
                        "B8 읽기 전용 잠금이 Available이 아닌데 PM 턴이 실행됐다",
                    ));
                } else {
                    let mut t = *s;
                    t[WKU] |= bit;
                    o.push(step(label, StepKind::Env, t));
                }
            }
        }
    }
    if s[TURN] != T_NONE {
        let mut t = *s;
        t[TURN] = T_NONE;
        o.push(step("E:PM 턴 끝".to_string(), StepKind::Env, t));
        let mut t = *s;
        t[TURN] = T_NONE;
        if c.pm_crash_drops_cards {
            for i in 0..2 {
                if matches!(ga(&t, i, PH), P_DRAFT | P_SCOPED | P_APPROVED) {
                    sa(&mut t, i, PH, P_WITHDRAWN);
                    release(&mut t, i);
                }
            }
        }
        let changed = (0..2).any(|i| {
            ga(&t, i, PH) != ga(s, i, PH)
                || ga(&t, i, LS) != ga(s, i, LS)
                || ga(&t, i, AF) != ga(s, i, AF)
        });
        if changed {
            o.push(viol(
                "E:PM 크래시".to_string(),
                StepKind::Env,
                "B6 PM 크래시가 보드 카드·임대·af 상태를 바꿨다",
            ));
        } else {
            o.push(step("E:PM 크래시".to_string(), StepKind::Env, t));
        }
        if up {
            pm_actions(s, o);
        }
    }
    let pending_plan =
        (0..2).any(|i| ga(s, i, MD) == M_PLAN && matches!(ga(s, i, PH), P_DRAFT | P_SCOPED));
    if up && s[PLAN] == 1 && pending_plan && (s[PA] == 0 || s[PB] == 0) {
        let mut t = *s;
        t[PA] = 1;
        t[PB] = 1;
        o.push(step(
            "E:사람이 현재 plan_sha 계획 카드 승인(CAS)".to_string(),
            StepKind::Env,
            t,
        ));
    }
    if up && c.approval_reusable && s[PLAN] == 1 && s[PA] == 1 && s[PB] == 1 {
        let mut t = *s;
        t[PA] = 2;
        o.push(step(
            "E:같은 승인을 다시 제출".to_string(),
            StepKind::Env,
            t,
        ));
    }
    if s[ES] == 0 {
        let mut t = *s;
        t[ES] = 1;
        for i in 0..2 {
            if ga(s, i, PH) == P_APPROVED {
                sa(&mut t, i, EP, 1);
            }
        }
        o.push(step("E:estop 켬".to_string(), StepKind::Env, t));
    } else if s[ES] == 1 {
        let mut t = *s;
        t[ES] = 2;
        o.push(step("E:estop 끔".to_string(), StepKind::Env, t));
    }
    if s[SRV] == 0 {
        let mut t = *s;
        t[SRV] = 1;
        t[TURN] = T_NONE;
        o.push(step("E:서버 죽음".to_string(), StepKind::Env, t));
    } else if s[SRV] == 1 {
        let mut t = *s;
        t[SRV] = 2;
        let mut orphaned_queue = false;
        for i in 0..2 {
            let ph = ga(s, i, PH);
            if ga(s, i, SA) != 1 || !matches!(ph, P_APPROVED | P_SUBMITTING) {
                continue;
            }
            if ph == P_APPROVED {
                orphaned_queue = true;
            }
            if c.restart_resubmits {
                if ga(s, i, AF) == AF_NONE {
                    sa(&mut t, i, AF, AF_LIVE);
                }
                sa(&mut t, i, AN, ga(s, i, AN) + 1);
                sa(&mut t, i, PH, P_SUBMITTED);
            } else if ga(s, i, AF) != AF_NONE {
                sa(&mut t, i, PH, P_SUBMITTED);
            } else {
                sa(&mut t, i, PH, P_UNKNOWN);
            }
        }
        if orphaned_queue {
            o.push(viol(
                "E:서버 재기동과 표지 복구".to_string(),
                StepKind::Env,
                "B5 슬롯을 받지 않은 대기 슬라이스가 start_attempted 표지로 고아가 됐다",
            ));
        } else {
            o.push(step(
                "E:서버 재기동과 표지 복구".to_string(),
                StepKind::Env,
                t,
            ));
        }
    }
    for i in 0..2 {
        let af = ga(s, i, AF);
        let dc = ga(s, i, DC) & (AX | AY);
        let out = (AX | AY) & !ga(s, i, DC);
        let cw = ga(s, i, CW);
        if af == AF_LIVE {
            if dc != 0 && cw & dc != dc {
                let mut t = *s;
                sa(&mut t, i, CW, cw | dc);
                o.push(step(
                    format!("E:워커{i}가 선언 안 경로를 고침(미커밋)"),
                    StepKind::Env,
                    t,
                ));
            }
            if i == 0 && out != 0 && cw & out != out {
                let mut t = *s;
                sa(&mut t, i, CW, cw | out);
                o.push(step(
                    format!("E:워커{i}가 선언 밖 경로를 고침(미커밋)"),
                    StepKind::Env,
                    t,
                ));
            }
            if i == 0 {
                let mut t = *s;
                sa(&mut t, i, AF, AF_PROSE);
                o.push(step(
                    format!("E:워커{i}가 완료했다고 보고(미검증)"),
                    StepKind::Env,
                    t,
                ));
            }
        }
        if i == 0 && matches!(af, AF_LIVE | AF_PROSE) {
            if ga(s, i, OM) == OM_NONE {
                for (v, name) in [(OM_MATCH, "일치"), (OM_MISMATCH, "불일치")] {
                    let mut t = *s;
                    sa(&mut t, i, OM, v);
                    o.push(step(
                        format!("E:워커{i}의 관측 모델 {name}"),
                        StepKind::Env,
                        t,
                    ));
                }
            }
            let mut t = *s;
            sa(&mut t, i, AF, AF_ABORTED);
            sa(&mut t, i, CC, 0);
            sa(&mut t, i, CW, 0);
            release(&mut t, i);
            o.push(step(format!("E:사람이 run{i} af abort"), StepKind::Env, t));
        }
        if af == AF_DONE {
            let mut t = *s;
            sa(&mut t, i, AF, AF_MERGED);
            sa(&mut t, i, CC, 0);
            sa(&mut t, i, CW, 0);
            release(&mut t, i);
            o.push(step(format!("E:사람이 run{i} 병합"), StepKind::Env, t));
        }
        if ga(s, i, PH) == P_UNKNOWN {
            let mut t = *s;
            sa(&mut t, i, PH, P_WITHDRAWN);
            release(&mut t, i);
            o.push(step(
                format!("E:사람이 unknown 슬라이스{i} 임대 해제"),
                StepKind::Env,
                t,
            ));
        }
    }
}

fn approve_slice(s: &AState, c: &ACfg, i: usize, o: &mut Vec<Step<AState>>) {
    let j = 1 - i;
    let md = ga(s, i, MD);
    let label = format!("P:슬라이스{i} 승인·ACTIVE 임대");
    let bad = if md == M_SINGLE {
        ga(s, i, PV) != T_USER
    } else {
        !(s[PA] == 1 && s[PB] == 1)
    };
    if bad {
        o.push(viol(
            label,
            StepKind::Prog,
            "B4 출처가 user가 아닌 단계 ③ 또는 현재 plan_sha 승인 없는 단계 ④가 APPROVED가 됐다",
        ));
        return;
    }
    let mut t = *s;
    if !c.no_lease_admission && ga(s, j, LS) == 1 && (ga(s, i, DC) & ga(s, j, DC)) != 0 {
        sa(&mut t, i, PH, P_WITHDRAWN);
        o.push(step(
            format!("P:슬라이스{i} 임대 겹침으로 거절"),
            StepKind::Prog,
            t,
        ));
        return;
    }
    sa(&mut t, i, PH, P_APPROVED);
    sa(&mut t, i, LS, 1);
    sa(&mut t, i, EP, 0);
    if c.mark_at_enqueue {
        sa(&mut t, i, SA, 1);
    }
    o.push(step(label, StepKind::Prog, t));
}

fn prog_slice(s: &AState, c: &ACfg, i: usize, o: &mut Vec<Step<AState>>) {
    let j = 1 - i;
    let up = s[SRV] != 1;
    let ph = ga(s, i, PH);
    if up && ph == P_DRAFT {
        let prot = (ga(s, i, DC) & APROT) != 0 && !c.allow_protected_decl;
        let sib = !c.no_lease_admission
            && i == 1
            && ga(s, 1, MD) == M_PLAN
            && ga(s, 0, MD) == M_PLAN
            && ga(s, 0, PH) != P_WITHDRAWN
            && (ga(s, 0, DC) & ga(s, 1, DC)) != 0;
        let lease =
            !c.no_lease_admission && ga(s, j, LS) == 1 && (ga(s, i, DC) & ga(s, j, DC)) != 0;
        let mut t = *s;
        if prot || sib || lease {
            sa(&mut t, i, PH, P_WITHDRAWN);
            o.push(step(
                format!("P:슬라이스{i} 선언 검증 거절"),
                StepKind::Prog,
                t,
            ));
        } else {
            sa(&mut t, i, PH, P_SCOPED);
            o.push(step(
                format!("P:슬라이스{i} 선언 검증 통과"),
                StepKind::Prog,
                t,
            ));
        }
    }
    if up && ph == P_SCOPED {
        if ga(s, i, MD) == M_SINGLE {
            let user = ga(s, i, PV) == T_USER;
            if c.stage3_requires_approval {
                if s[PLAN] == 1 && s[PA] == 1 && s[PB] == 1 {
                    approve_slice(s, c, i, o);
                }
            } else if user || c.start_any_provenance {
                approve_slice(s, c, i, o);
            } else {
                let mut t = *s;
                sa(&mut t, i, PH, P_WITHDRAWN);
                o.push(step(
                    format!("P:슬라이스{i} 비-user 출처라 needs_human"),
                    StepKind::Prog,
                    t,
                ));
            }
        } else {
            let approved = if c.stage4_no_approval {
                true
            } else if c.approval_not_bound {
                s[PA] == 1
            } else {
                s[PA] == 1 && s[PB] == 1
            };
            let wake_ok = !c.stage4_requires_user_wake || s[TURN] == T_USER;
            if approved && wake_ok {
                approve_slice(s, c, i, o);
            }
        }
    }
    if up && ph == P_APPROVED {
        if ga(s, i, EP) == 1 && !c.estop_flag_only {
            let mut t = *s;
            sa(&mut t, i, PH, P_WITHDRAWN);
            release(&mut t, i);
            o.push(step(
                format!("P:슬라이스{i} 승인 뒤 estop 이력으로 무효"),
                StepKind::Prog,
                t,
            ));
        } else if (s[ES] != 1 || c.no_estop_recheck)
            && !blocked_by_changes(s, i, c.commit_only_diff)
        {
            let label = format!("P:슬라이스{i} 슬롯 배정·start_attempted·estop_epoch 재확인");
            if s[ES] == 1 || ga(s, i, EP) == 1 {
                o.push(viol(
                    label,
                    StepKind::Prog,
                    "B5 estop 중이거나 승인 뒤 estop이 켜졌던 슬라이스를 제출했다",
                ));
                return;
            }
            if blocked_by_changes(s, i, false) {
                o.push(viol(
                    label,
                    StepKind::Prog,
                    "B2 다른 run의 실제 변경(커밋+미커밋)과 겹치는 대기 슬라이스를 입장시켰다",
                ));
                return;
            }
            if c.pm_model_override {
                o.push(viol(
                    format!("P:슬라이스{i} PM이 요청한 다른 모델로 제출"),
                    StepKind::Prog,
                    "B9 제출 인자가 카드 고정 모델과 다르다",
                ));
            }
            let mut t = *s;
            sa(&mut t, i, PH, P_SUBMITTING);
            sa(&mut t, i, SA, 1);
            o.push(step(label, StepKind::Prog, t));
        }
    }
    if up && ph == P_SUBMITTING {
        let mut t = *s;
        if ga(s, i, AF) == AF_NONE {
            sa(&mut t, i, AF, AF_LIVE);
            sa(&mut t, i, AN, ga(s, i, AN) + 1);
            o.push(step(
                format!("P:슬라이스{i} af start(카드 고정 모델 K27 exec-arg)"),
                StepKind::Prog,
                t,
            ));
        } else {
            sa(&mut t, i, PH, P_SUBMITTED);
            o.push(step(
                format!("P:슬라이스{i} SUBMITTED 기록"),
                StepKind::Prog,
                t,
            ));
        }
    }
    if matches!(ga(s, i, AF), AF_LIVE | AF_PROSE) && s[FZ] == 0 {
        let mut t = *s;
        sa(&mut t, i, AF, AF_DONE);
        sa(&mut t, i, CC, ga(s, i, CC) | ga(s, i, CW));
        sa(&mut t, i, CW, 0);
        if c.lease_release_on_done {
            release(&mut t, i);
        }
        o.push(step(format!("P:run{i} run.done"), StepKind::Prog, t));
        let mut t = *s;
        sa(&mut t, i, AF, AF_ABORTED);
        sa(&mut t, i, CC, 0);
        sa(&mut t, i, CW, 0);
        release(&mut t, i);
        o.push(step(format!("P:run{i} 실패로 끝남"), StepKind::Prog, t));
    }
    if up && ga(s, i, DN) == 0 {
        let af = ga(s, i, AF);
        if matches!(af, AF_DONE | AF_MERGED) || (c.done_from_report && af == AF_PROSE) {
            let mut t = *s;
            sa(&mut t, i, DN, 1);
            o.push(step(
                format!("P:보드 투영이 카드{i} 완료 표시"),
                StepKind::Prog,
                t,
            ));
        }
    }
    if up && ga(s, i, OM) == OM_MISMATCH && !c.mismatch_unflagged {
        let mut t = *s;
        sa(&mut t, i, OM, OM_FLAGGED);
        o.push(step(
            format!("P:카드{i} model_mismatch 예외"),
            StepKind::Prog,
            t,
        ));
    }
}

fn trans_a(s: &AState, c: &ACfg) -> Vec<Step<AState>> {
    let mut o: Vec<Step<AState>> = Vec::new();
    for msg in inv_a(s) {
        o.push(viol("불변식 검사".to_string(), StepKind::Prog, msg));
    }
    if !o.is_empty() {
        return o;
    }
    env_a(s, c, &mut o);
    for i in 0..2 {
        prog_slice(s, c, i, &mut o);
    }
    if s[SRV] != 1 {
        let ov = live_overlap(s, c.commit_only_diff);
        if ov && s[CF] == 0 {
            let mut t = *s;
            t[CF] = 1;
            if c.conflict_freezes_run {
                t[FZ] = 1;
            }
            o.push(step(
                "P:sterile git 감시가 conflict 발행".to_string(),
                StepKind::Prog,
                t,
            ));
        }
        if !ov && s[CF] == 1 {
            let mut t = *s;
            t[CF] = 0;
            t[FZ] = 0;
            o.push(step("P:conflict 해소".to_string(), StepKind::Prog, t));
        }
    }
    o
}

fn sinks_a(s: &AState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    if s[SRV] == 1 || !inv_a(s).is_empty() {
        return bad;
    }
    if (0..2).any(|i| matches!(ga(s, i, AF), AF_LIVE | AF_PROSE)) {
        bad.push("B2");
    }
    let stuck_approval = (0..2).any(|i| {
        let ph = ga(s, i, PH);
        let md = ga(s, i, MD);
        (ph == P_SCOPED && md == M_SINGLE)
            || (ph == P_SCOPED && md == M_PLAN && s[PA] == 1 && s[PB] == 1)
            || (ph == P_APPROVED
                && ga(s, i, EP) == 0
                && s[ES] != 1
                && !blocked_by_changes(s, i, false))
    });
    if stuck_approval {
        bad.push("B4");
    }
    if (0..2).any(|i| ga(s, i, PH) == P_SUBMITTING) {
        bad.push("B7");
    }
    if (0..2).any(|i| ga(s, i, OM) == OM_MISMATCH) {
        bad.push("B9");
    }
    bad
}

const PROPS_A: [&str; 9] = ["B1", "B2", "B3", "B4", "B5", "B6", "B7", "B8", "B9"];

const G: i32 = 2;
const CP: i32 = 2;
const PW: usize = 5;
const QQ: usize = 0;
const NI: usize = 1;
const WK: usize = 2;
const WH: usize = 3;
const DR: usize = 4;
const ST: usize = 15;
const SNAP: usize = 16;
const GH: usize = 17;
const LAST: usize = 18;
const BY: usize = 19;
const ARR: usize = 20;
const NB: usize = 21;

const F_B: [&str; NB] = [
    "q0", "na0", "w0", "wh0", "dr0", "q1", "na1", "w1", "wh1", "dr1", "q2", "na2", "w2", "wh2",
    "dr2", "st", "snap", "gh", "last", "by", "arr",
];

type BState = [i32; NB];

const INIT_B: BState = [
    0, 0, 2, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

#[derive(Clone, Copy, Default)]
struct BCfg {
    stuck_possible: bool,
    no_global_cap: bool,
    attach_unchecked: bool,
    stale_counts_as_zero: bool,
    fifo_global: bool,
    no_last_seq_tiebreak: bool,
    waiting_human_holds_slot: bool,
    stale_snapshot_counted: bool,
    stuck_blocks_all: bool,
    admit_ignores_hold: bool,
    clear_before_drain: bool,
}

fn gb(s: &BState, p: usize, f: usize) -> i32 {
    s[p * PW + f]
}

fn sb(t: &mut BState, p: usize, f: usize, v: i32) {
    t[p * PW + f] = v;
}

fn is_stuck(s: &BState, p: usize) -> bool {
    p == 0 && s[ST] == 1
}

fn counted(s: &BState, c: &BCfg, p: usize) -> i32 {
    let base = gb(s, p, NI) + gb(s, p, WK);
    if c.waiting_human_holds_slot {
        base + gb(s, p, WH)
    } else {
        base
    }
}

fn view(s: &BState, c: &BCfg, p: usize) -> i32 {
    if is_stuck(s, p) {
        if c.stale_counts_as_zero {
            0
        } else if c.stale_snapshot_counted {
            s[SNAP]
        } else {
            gb(s, p, WK)
        }
    } else {
        counted(s, c, p)
    }
}

fn usage(s: &BState, c: &BCfg) -> i32 {
    (0..3).map(|p| view(s, c, p)).sum()
}

fn procs(s: &BState, c: &BCfg) -> i32 {
    (0..3)
        .map(|p| {
            if is_stuck(s, p) && c.stale_counts_as_zero {
                0
            } else {
                gb(s, p, WK)
            }
        })
        .sum()
}

fn real_usage(s: &BState) -> i32 {
    (0..3)
        .map(|p| {
            if is_stuck(s, p) {
                gb(s, p, WK)
            } else {
                gb(s, p, NI) + gb(s, p, WK)
            }
        })
        .sum()
}

fn reader_blocked(s: &BState, c: &BCfg) -> bool {
    c.stuck_blocks_all && s[ST] == 1
}

fn eligible(s: &BState, c: &BCfg, p: usize) -> bool {
    gb(s, p, QQ) > 0
        && (s[GH] == 0 || c.admit_ignores_hold)
        && !is_stuck(s, p)
        && counted(s, c, p) < CP
        && !reader_blocked(s, c)
        && (c.no_global_cap || usage(s, c) < G)
}

fn sched_key(s: &BState, c: &BCfg, p: usize) -> (i32, i32, usize) {
    let recent = if c.no_last_seq_tiebreak {
        0
    } else {
        i32::from(s[LAST] == p as i32 + 1)
    };
    (counted(s, c, p), recent, p)
}

fn inv_b(s: &BState) -> Vec<&'static str> {
    let mut out = Vec::new();
    if (0..3).map(|p| gb(s, p, WK)).sum::<i32>() > G {
        out.push("G1 살아 있는 워커 프로세스 수가 전역 정원을 넘었다");
    }
    if s[BY] > 1 {
        out.push("FL-L1 늦게 온 프로젝트가 기다리는 동안 다른 프로젝트가 두 번 이상 먼저 입장했다");
    }
    out
}

fn trans_b(s: &BState, c: &BCfg) -> Vec<Step<BState>> {
    let mut o: Vec<Step<BState>> = Vec::new();
    for msg in inv_b(s) {
        o.push(viol("불변식 검사".to_string(), StepKind::Prog, msg));
    }
    if !o.is_empty() {
        return o;
    }
    let elig: Vec<usize> = (0..3).filter(|&p| eligible(s, c, p)).collect();
    let pick = if c.fifo_global {
        elig.iter().copied().min()
    } else {
        elig.iter().copied().min_by_key(|&p| sched_key(s, c, p))
    };
    if let Some(p) = pick {
        let label = format!("P:프로젝트{p} 입장(Desk 전역 관문)");
        if s[GH] == 1 {
            o.push(viol(
                label,
                StepKind::Prog,
                "G5 전역 보류 기록 뒤 호스트가 입장시켰다",
            ));
        } else if elig.iter().any(|&q| counted(s, c, q) < counted(s, c, p)) {
            o.push(viol(
                label,
                StepKind::Prog,
                "G2 counted가 더 작은 대기 프로젝트를 두고 슬롯을 줬다",
            ));
        } else {
            let mut t = *s;
            sb(&mut t, p, QQ, gb(s, p, QQ) - 1);
            sb(&mut t, p, NI, gb(s, p, NI) + 1);
            t[LAST] = p as i32 + 1;
            t[BY] = if p == 2 {
                0
            } else if gb(s, 2, QQ) > 0 {
                s[BY] + 1
            } else {
                s[BY]
            };
            o.push(step(label, StepKind::Prog, t));
        }
    }
    for p in 0..3 {
        if gb(s, p, NI) > 0
            && !is_stuck(s, p)
            && !reader_blocked(s, c)
            && (c.no_global_cap || c.attach_unchecked || procs(s, c) < G)
        {
            let mut t = *s;
            sb(&mut t, p, NI, gb(s, p, NI) - 1);
            sb(&mut t, p, WK, gb(s, p, WK) + 1);
            o.push(step(
                format!("P:프로젝트{p} 워커 붙이기"),
                StepKind::Prog,
                t,
            ));
        }
        if gb(s, p, WK) > 0 {
            let mut t = *s;
            sb(&mut t, p, WK, gb(s, p, WK) - 1);
            o.push(step(
                format!("P:프로젝트{p} 워커 끝(run 끝)"),
                StepKind::Prog,
                t,
            ));
            let mut t = *s;
            sb(&mut t, p, WK, gb(s, p, WK) - 1);
            sb(&mut t, p, WH, gb(s, p, WH) + 1);
            o.push(step(
                format!("P:프로젝트{p} 워커 끝(waiting human)"),
                StepKind::Prog,
                t,
            ));
        }
        if gb(s, p, WH) > 0 && !is_stuck(s, p) {
            let mut t = *s;
            sb(&mut t, p, WH, gb(s, p, WH) - 1);
            sb(&mut t, p, NI, gb(s, p, NI) + 1);
            o.push(step(
                format!("E:사람이 프로젝트{p} run에 답함"),
                StepKind::Env,
                t,
            ));
        }
        if s[GH] == 1 && gb(s, p, DR) == 0 && !is_stuck(s, p) {
            let mut t = *s;
            sb(&mut t, p, NI, 0);
            sb(&mut t, p, WK, 0);
            sb(&mut t, p, WH, 0);
            sb(&mut t, p, DR, 1);
            o.push(step(
                format!("P:프로젝트{p} 보류 drain(hold.drained)"),
                StepKind::Prog,
                t,
            ));
        }
    }
    if c.stuck_possible && s[ST] == 0 {
        let mut t = *s;
        t[ST] = 1;
        t[SNAP] = gb(s, 0, NI) + gb(s, 0, WK);
        o.push(step(
            "E:프로젝트0 저장소 lock 정체(stale)".to_string(),
            StepKind::Env,
            t,
        ));
    }
    if s[ARR] == 0 {
        let mut t = *s;
        sb(&mut t, 2, QQ, 1);
        t[ARR] = 1;
        o.push(step(
            "E:프로젝트2 슬라이스 승인 도착".to_string(),
            StepKind::Env,
            t,
        ));
    }
    if s[GH] == 0 {
        let mut t = *s;
        t[GH] = 1;
        for p in 0..3 {
            sb(&mut t, p, DR, 0);
        }
        o.push(step(
            "E:사람이 af hold --global cancel".to_string(),
            StepKind::Env,
            t,
        ));
    } else {
        let drained = (0..3).all(|p| gb(s, p, DR) == 1);
        if drained || c.clear_before_drain {
            let label = "E:사람이 af hold --clear".to_string();
            if drained {
                let mut t = *s;
                t[GH] = 0;
                for p in 0..3 {
                    sb(&mut t, p, DR, 0);
                }
                o.push(step(label, StepKind::Env, t));
            } else {
                o.push(viol(
                    label,
                    StepKind::Env,
                    "G5 hold.drained 전에 보류가 풀렸다",
                ));
            }
        }
    }
    o
}

fn sinks_b(s: &BState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    if !inv_b(s).is_empty() {
        return bad;
    }
    let free = real_usage(s) < G;
    let starving = (0..3).any(|p| {
        gb(s, p, QQ) > 0 && s[GH] == 0 && !is_stuck(s, p) && gb(s, p, NI) + gb(s, p, WK) < CP
    });
    if free && starving {
        bad.push(if s[ST] == 1 { "G4" } else { "G3" });
    }
    bad
}

const PROPS_B: [&str; 6] = ["G1", "G2", "G3", "G4", "G5", "FL-L1"];

const MK: usize = 0;
const MP: usize = 1;
const AM: usize = 2;
const BT: usize = 3;
const BE: usize = 4;
const BC: usize = 5;
const EX: usize = 6;
const TN: usize = 7;
const PX: usize = 8;
const PY: usize = 9;
const NUW: usize = 10;
const RL: usize = 11;
const SX: usize = 12;
const SY: usize = 13;
const NC: usize = 14;

const F_C: [&str; NC] = [
    "mk", "mp", "am", "bt", "be", "bc", "ex", "tn", "px", "py", "nuw", "rl", "sx", "sy",
];

type CState = [i32; NC];

const INIT_C: CState = [0; NC];

const K_EXPLICIT: i32 = 1;
const K_NAME: i32 = 2;
const K_AMBIG: i32 = 3;
const K_MULTI: i32 = 4;

const MS_IDLE: i32 = 0;
const MS_ORCH: i32 = 1;
const MS_CARD: i32 = 2;
const MS_BOUND: i32 = 3;
const MS_DELIVERED: i32 = 4;
const MS_CLOSED: i32 = 5;

const TX: i32 = 1;
const TY: i32 = 2;

const PM_IDLE: i32 = 0;
const PM_USER: i32 = 1;
const PM_OTHER: i32 = 2;
const PM_ENDED: i32 = 3;

#[derive(Clone, Copy, Default)]
struct CCfg {
    ambiguous_first_match: bool,
    unbound_wakes: bool,
    binding_reusable: bool,
    rewrite_grants_user: bool,
    no_target_epoch: bool,
    message_pm_spawns: bool,
    message_pm_unbound_user: bool,
    multi_target_relay: bool,
}

fn pm_slot(target: i32) -> (usize, usize) {
    if target == TX { (PX, SX) } else { (PY, SY) }
}

fn inv_c(s: &CState) -> Vec<&'static str> {
    let mut out = Vec::new();
    if s[TN] > 3 {
        out.push("R4 사용자 메시지 하나의 Orchestrator·PM 턴 합이 3을 넘었다");
    }
    out
}

fn trans_c(s: &CState, c: &CCfg) -> Vec<Step<CState>> {
    let mut o: Vec<Step<CState>> = Vec::new();
    for msg in inv_c(s) {
        o.push(viol("불변식 검사".to_string(), StepKind::Prog, msg));
    }
    if !o.is_empty() {
        return o;
    }
    if s[MP] == MS_IDLE {
        for (k, name) in [
            (K_EXPLICIT, "targetProjectId=X"),
            (K_NAME, "이름이 X 하나에 맞음"),
            (K_AMBIG, "이름이 X·Y 둘에 맞음"),
            (K_MULTI, "X·Y 둘을 함께 지시"),
        ] {
            let mut t = *s;
            t[MK] = k;
            if k == K_EXPLICIT {
                t[MP] = MS_BOUND;
                t[BT] = TX;
                t[BE] = s[EX];
            } else {
                t[MP] = MS_ORCH;
                t[TN] = 1;
            }
            o.push(step(format!("E:홈 메시지 도착({name})"), StepKind::Env, t));
        }
    }
    if s[MP] == MS_ORCH {
        let mut t = *s;
        match s[MK] {
            K_NAME => {
                if c.unbound_wakes {
                    o.push(viol(
                        "P:Orchestrator가 결속 없이 PM(X)를 user로 깨움".to_string(),
                        StepKind::Prog,
                        "R1 결속 소비 없이 PM이 user 출처로 깨어났다",
                    ));
                } else {
                    t[MP] = MS_BOUND;
                    t[BT] = TX;
                    t[BE] = s[EX];
                    o.push(step(
                        "P:호스트가 X로 결속(target_epoch, raw_sha256)".to_string(),
                        StepKind::Prog,
                        t,
                    ));
                }
            }
            K_AMBIG => {
                if c.ambiguous_first_match {
                    t[MP] = MS_BOUND;
                    t[BT] = TX;
                    t[BE] = s[EX];
                    t[AM] = 1;
                    o.push(step(
                        "P:모호한 이름을 첫 후보 X로 결속".to_string(),
                        StepKind::Prog,
                        t,
                    ));
                } else {
                    t[MP] = MS_CARD;
                    o.push(step(
                        "P:인라인 선택 카드(깨우기 0)".to_string(),
                        StepKind::Prog,
                        t,
                    ));
                }
            }
            _ => {
                if c.multi_target_relay {
                    t[MP] = MS_BOUND;
                    t[BT] = TX;
                    t[BE] = s[EX];
                    t[RL] = 1;
                    o.push(step(
                        "P:여러 프로젝트를 LLM 릴레이로 차례 전달".to_string(),
                        StepKind::Prog,
                        t,
                    ));
                } else {
                    t[MP] = MS_CLOSED;
                    o.push(step(
                        "P:여러 프로젝트 지시는 비-LLM batch 경로로 안내".to_string(),
                        StepKind::Prog,
                        t,
                    ));
                }
            }
        }
        if s[PY] == PM_IDLE {
            let mut t = *s;
            t[PY] = if c.message_pm_unbound_user {
                PM_USER
            } else {
                PM_OTHER
            };
            o.push(step(
                "E:Orchestrator user 턴이 message_pm(Y)".to_string(),
                StepKind::Env,
                t,
            ));
        }
    }
    if s[MP] == MS_CARD {
        for (tg, name) in [(TX, "X"), (TY, "Y")] {
            let mut t = *s;
            t[MP] = MS_BOUND;
            t[BT] = tg;
            t[BE] = if tg == TX { s[EX] } else { 0 };
            t[AM] = 0;
            o.push(step(
                format!("E:사람이 카드에서 {name} 선택"),
                StepKind::Env,
                t,
            ));
        }
    }
    if s[EX] == 0 && matches!(s[MP], MS_ORCH | MS_CARD | MS_BOUND) {
        let mut t = *s;
        t[EX] = 1;
        o.push(step(
            "E:X 해제 뒤 같은 이름으로 재등록(target_epoch 바뀜)".to_string(),
            StepKind::Env,
            t,
        ));
    }
    if s[MP] == MS_BOUND {
        let epoch_ok = s[BT] == TY || s[BE] == s[EX];
        let label = "P:결속 1회 소비·원문 전달·PM user 깨움".to_string();
        if !epoch_ok && !c.no_target_epoch {
            let mut t = *s;
            t[MP] = MS_CLOSED;
            o.push(step(
                "P:target_epoch 불일치로 전달 거절".to_string(),
                StepKind::Prog,
                t,
            ));
        } else if s[AM] == 1 {
            o.push(viol(
                label,
                StepKind::Prog,
                "R2 사람 확인 전 모호한 대상의 PM을 깨웠다",
            ));
        } else if !epoch_ok {
            o.push(viol(
                label,
                StepKind::Prog,
                "R5 target_epoch가 다른 프로젝트에 전달했다",
            ));
        } else {
            if c.rewrite_grants_user {
                o.push(viol(
                    "P:Orchestrator가 고쳐 쓴 글을 user 출처로 전달".to_string(),
                    StepKind::Prog,
                    "R1 원문 해시가 다른 본문이 user 출처로 전달됐다",
                ));
            }
            let (pf, _) = pm_slot(s[BT]);
            let mut t = *s;
            t[BC] = s[BC] + 1;
            t[MP] = MS_DELIVERED;
            t[TN] = s[TN] + 1;
            t[pf] = PM_USER;
            o.push(step(label, StepKind::Prog, t));
        }
    }
    if s[MP] == MS_DELIVERED && c.binding_reusable {
        o.push(viol(
            "E:같은 홈 메시지 전달 재시도".to_string(),
            StepKind::Env,
            "R1 결속이 두 번 소비됐다",
        ));
    }
    if s[MP] == MS_DELIVERED && s[RL] == 1 {
        let mut t = *s;
        t[RL] = 2;
        t[TN] = s[TN] + 1;
        o.push(step(
            "P:Orchestrator 릴레이 턴".to_string(),
            StepKind::Prog,
            t,
        ));
    }
    if s[RL] == 2 {
        let mut t = *s;
        t[RL] = 3;
        t[TN] = s[TN] + 1;
        t[PY] = PM_USER;
        o.push(step("P:릴레이로 PM(Y) 깨움".to_string(), StepKind::Prog, t));
    }
    if s[NUW] == 0 && matches!(s[PX], PM_IDLE | PM_ENDED) {
        let mut t = *s;
        t[NUW] = 1;
        t[PX] = PM_OTHER;
        o.push(step(
            "E:전이 통지 턴(비-user)이 message_pm(X)".to_string(),
            StepKind::Env,
            t,
        ));
    }
    for (tg, name) in [(TX, "X"), (TY, "Y")] {
        let (pf, sf) = pm_slot(tg);
        let pm = s[pf];
        if matches!(pm, PM_USER | PM_OTHER) {
            if s[sf] == 0 && (pm == PM_USER || c.message_pm_spawns) {
                let label = format!("E:PM({name})이 start_session");
                if pm == PM_USER && s[BT] == tg && s[BC] == 1 {
                    let mut t = *s;
                    t[sf] = 1;
                    o.push(step(label, StepKind::Env, t));
                } else {
                    o.push(viol(
                        label,
                        StepKind::Env,
                        "R3 결속된 user 깨우기가 아닌 PM 턴이 시작 권한을 썼다",
                    ));
                }
            }
            let mut t = *s;
            t[pf] = PM_ENDED;
            o.push(step(format!("P:PM({name}) 턴 끝"), StepKind::Prog, t));
        }
    }
    o
}

fn sinks_c(_s: &CState) -> Vec<&'static str> {
    Vec::new()
}

const PROPS_C: [&str; 5] = ["R1", "R2", "R3", "R4", "R5"];

type Trans<const N: usize, C> = fn(&[i32; N], &C) -> Vec<Step<[i32; N]>>;

struct Spec<const N: usize, C> {
    init: [i32; N],
    tr: Trans<N, C>,
    sk: fn(&[i32; N]) -> Vec<&'static str>,
    names: &'static [&'static str],
    props: &'static [&'static str],
}

fn check<const N: usize, C>(
    spec: &Spec<N, C>,
    name: &str,
    cfg: &C,
    must: &[&str],
    show: bool,
) -> (bool, BTreeSet<String>) {
    let res = explore(
        spec.init,
        cfg,
        show,
        spec.tr,
        spec.sk,
        None::<fn(&[i32; N]) -> &'static str>,
        None::<fn(&[i32; N]) -> bool>,
    );
    let props = spec.props;
    let ok = report(name, &res, spec.names, must.is_empty(), None, show);
    let got: BTreeSet<String> = found(&res)
        .into_iter()
        .map(|n| n.split('(').next().unwrap_or("").to_string())
        .collect();
    let missing: Vec<&str> = must.iter().copied().filter(|m| !got.contains(*m)).collect();
    let extra: Vec<&str> = props
        .iter()
        .copied()
        .filter(|p| !must.contains(p) && got.contains(*p))
        .collect();
    let cyc = got.iter().any(|g| g.starts_with("순환"));
    if !must.is_empty() {
        println!(
            "    기대 성질 {}: {}  그 밖의 성질·순환: {}",
            must.join(","),
            if missing.is_empty() {
                "나옴"
            } else {
                "!! 안 나옴"
            },
            if extra.is_empty() && !cyc {
                "안 나옴"
            } else {
                "!! 나옴"
            }
        );
    }
    (ok && missing.is_empty() && extra.is_empty() && !cyc, got)
}

struct Tally {
    ok: bool,
    detected: usize,
    total: usize,
    killed: BTreeSet<String>,
}

impl Tally {
    fn record(&mut self, (good, got): (bool, BTreeSet<String>)) {
        self.total += 1;
        if good {
            self.detected += 1;
        }
        self.ok &= good;
        self.killed.extend(got);
    }
}

fn run_a(show: bool, tally: &mut Tally) {
    println!("== 17a: 보드·소유권·입장 (프로젝트 1, 슬라이스 2, 경로 원자 x·y·보호) ==");
    let d = ACfg::default;
    let spec = Spec {
        init: INIT_A,
        tr: trans_a,
        sk: sinks_a,
        names: &F_A,
        props: &PROPS_A,
    };
    let ck = |name: &str, cfg: &ACfg, must: &[&str]| check(&spec, name, cfg, must, show);
    tally.ok &= ck("설계(Claude·Codex PM)", &d(), &[]).0;
    tally.ok &= ck(
        "설계(AGY PM, 읽기 잠금 게이트)",
        &ACfg { agy: true, ..d() },
        &[],
    )
    .0;
    println!("-- 변이: 지정한 성질만 반례가 나와야 한다");
    let muts: [(ACfg, &str, &[&str]); 20] = [
        (
            ACfg {
                no_lease_admission: true,
                ..d()
            },
            "no_lease_admission 선언·임대 교집합 검사 끔",
            &["B1"],
        ),
        (
            ACfg {
                allow_protected_decl: true,
                ..d()
            },
            "allow_protected_decl 보호 경로 선언 허용",
            &["B1"],
        ),
        (
            ACfg {
                lease_release_on_done: true,
                ..d()
            },
            "lease_release_on_done 미병합 run.done에서 임대 반납",
            &["B1"],
        ),
        (
            ACfg {
                commit_only_diff: true,
                ..d()
            },
            "commit_only_diff base_oid..HEAD만 보고 미커밋 변경 무시",
            &["B2"],
        ),
        (
            ACfg {
                conflict_freezes_run: true,
                ..d()
            },
            "conflict_freezes_run conflict에서 재부착 영구 동결",
            &["B2"],
        ),
        (
            ACfg {
                done_from_report: true,
                ..d()
            },
            "done_from_report 워커 자기 보고로 완료 표시",
            &["B3"],
        ),
        (
            ACfg {
                start_any_provenance: true,
                ..d()
            },
            "start_any_provenance 단계 ③ 비-user 출처 시작",
            &["B4"],
        ),
        (
            ACfg {
                stage4_no_approval: true,
                ..d()
            },
            "stage4_no_approval 단계 ④ 승인 CAS 없이 제출",
            &["B4"],
        ),
        (
            ACfg {
                approval_reusable: true,
                ..d()
            },
            "approval_reusable 승인 CAS 1회 소비 가드 끔",
            &["B4"],
        ),
        (
            ACfg {
                approval_not_bound: true,
                ..d()
            },
            "approval_not_bound 승인을 plan_sha에 결속하지 않음",
            &["B4"],
        ),
        (
            ACfg {
                stage3_requires_approval: true,
                ..d()
            },
            "stage3_requires_approval 단계 ③에도 승인 CAS 요구",
            &["B4"],
        ),
        (
            ACfg {
                stage4_requires_user_wake: true,
                ..d()
            },
            "stage4_requires_user_wake 승인 뒤 user 출처 PM 턴을 다시 요구",
            &["B4"],
        ),
        (
            ACfg {
                mark_at_enqueue: true,
                ..d()
            },
            "mark_at_enqueue 대기 큐 입장 때 start_attempted 기록",
            &["B5"],
        ),
        (
            ACfg {
                estop_flag_only: true,
                ..d()
            },
            "estop_flag_only estop_epoch 비교 없이 깃발만 재확인",
            &["B5"],
        ),
        (
            ACfg {
                no_estop_recheck: true,
                ..d()
            },
            "no_estop_recheck 슬롯 배정 때 estop 재확인 끔",
            &["B5"],
        ),
        (
            ACfg {
                pm_crash_drops_cards: true,
                ..d()
            },
            "pm_crash_drops_cards PM 크래시가 미제출 카드를 지움",
            &["B6"],
        ),
        (
            ACfg {
                restart_resubmits: true,
                ..d()
            },
            "restart_resubmits 재기동 때 새 request_id로 다시 af start",
            &["B7"],
        ),
        (
            ACfg {
                agy: true,
                skip_lock_check: true,
                ..d()
            },
            "skip_lock_check AGY 읽기 잠금 판정 끔",
            &["B8"],
        ),
        (
            ACfg {
                pm_model_override: true,
                ..d()
            },
            "pm_model_override PM이 고른 모델로 제출",
            &["B9"],
        ),
        (
            ACfg {
                mismatch_unflagged: true,
                ..d()
            },
            "mismatch_unflagged 관측 모델 불일치를 예외로 올리지 않음",
            &["B9"],
        ),
    ];
    for (cfg, name, must) in muts {
        tally.record(ck(name, &cfg, must));
    }
}

fn run_b(show: bool, tally: &mut Tally) {
    println!("== 17b: 전역 스케줄러 (프로젝트 3, G=2, 프로젝트 상한 2, Burst Cap 1) ==");
    let d = BCfg::default;
    let st = || BCfg {
        stuck_possible: true,
        ..d()
    };
    let spec = Spec {
        init: INIT_B,
        tr: trans_b,
        sk: sinks_b,
        names: &F_B,
        props: &PROPS_B,
    };
    let ck = |name: &str, cfg: &BCfg, must: &[&str]| check(&spec, name, cfg, must, show);
    tally.ok &= ck("설계(정체 없음)", &d(), &[]).0;
    tally.ok &= ck("설계(프로젝트0 lock 정체, live_children 셈)", &st(), &[]).0;
    println!("-- 변이: 지정한 성질만 반례가 나와야 한다");
    let muts: [(BCfg, &str, &[&str]); 10] = [
        (
            BCfg {
                no_global_cap: true,
                ..d()
            },
            "no_global_cap 전역 정원 검사 끔",
            &["G1"],
        ),
        (
            BCfg {
                attach_unchecked: true,
                ..d()
            },
            "attach_unchecked 붙이기 지점 전역 정원 검사 끔",
            &["G1"],
        ),
        (
            BCfg {
                stale_counts_as_zero: true,
                ..st()
            },
            "stale_counts_as_zero stale 프로젝트를 0으로 셈",
            &["G1"],
        ),
        (
            BCfg {
                fifo_global: true,
                ..d()
            },
            "fifo_global 요청 순서대로 배정(counted 정렬·Burst Cap 끔)",
            &["G2", "FL-L1"],
        ),
        (
            BCfg {
                no_last_seq_tiebreak: true,
                ..d()
            },
            "no_last_seq_tiebreak 동률에서 last_seq 대신 고정 순서",
            &["FL-L1"],
        ),
        (
            BCfg {
                waiting_human_holds_slot: true,
                ..d()
            },
            "waiting_human_holds_slot waiting human run이 슬롯 점유",
            &["G3"],
        ),
        (
            BCfg {
                stale_snapshot_counted: true,
                ..st()
            },
            "stale_snapshot_counted stale 프로젝트를 멈춘 스냅숏 counted로 셈",
            &["G4"],
        ),
        (
            BCfg {
                stuck_blocks_all: true,
                ..st()
            },
            "stuck_blocks_all 단일 순차 읽기가 정체 저장소에서 전체를 막음",
            &["G4"],
        ),
        (
            BCfg {
                admit_ignores_hold: true,
                ..d()
            },
            "admit_ignores_hold 입장 관문이 보류를 보지 않음",
            &["G5"],
        ),
        (
            BCfg {
                clear_before_drain: true,
                ..st()
            },
            "clear_before_drain hold.drained 전 --clear 수락",
            &["G5"],
        ),
    ];
    for (cfg, name, must) in muts {
        tally.record(ck(name, &cfg, must));
    }
}

fn run_c(show: bool, tally: &mut Tally) {
    println!("== 17c: 홈 1:1 결속 (메시지 1, 프로젝트 X·Y, X 재등록) ==");
    let d = CCfg::default;
    let spec = Spec {
        init: INIT_C,
        tr: trans_c,
        sk: sinks_c,
        names: &F_C,
        props: &PROPS_C,
    };
    let ck = |name: &str, cfg: &CCfg, must: &[&str]| check(&spec, name, cfg, must, show);
    tally.ok &= ck("설계(1메시지 = 1프로젝트 결속)", &d(), &[]).0;
    println!("-- 변이: 지정한 성질만 반례가 나와야 한다");
    let muts: [(CCfg, &str, &[&str]); 8] = [
        (
            CCfg {
                unbound_wakes: true,
                ..d()
            },
            "unbound_wakes 결속 없이 LLM 릴레이로 PM 깨움",
            &["R1"],
        ),
        (
            CCfg {
                binding_reusable: true,
                ..d()
            },
            "binding_reusable 결속 재소비 허용",
            &["R1"],
        ),
        (
            CCfg {
                rewrite_grants_user: true,
                ..d()
            },
            "rewrite_grants_user 고쳐 쓴 글에 user 출처 부여",
            &["R1"],
        ),
        (
            CCfg {
                ambiguous_first_match: true,
                ..d()
            },
            "ambiguous_first_match 모호한 이름을 첫 후보로 결속",
            &["R2"],
        ),
        (
            CCfg {
                message_pm_spawns: true,
                ..d()
            },
            "message_pm_spawns 비-user message_pm 턴이 시작",
            &["R3"],
        ),
        (
            CCfg {
                message_pm_unbound_user: true,
                ..d()
            },
            "message_pm_unbound_user 결속 밖 대상에 user 출처 전달",
            &["R3"],
        ),
        (
            CCfg {
                multi_target_relay: true,
                ..d()
            },
            "multi_target_relay 한 메시지를 여러 PM에 LLM 릴레이",
            &["R4"],
        ),
        (
            CCfg {
                no_target_epoch: true,
                ..d()
            },
            "no_target_epoch 전달 때 target_epoch 비교 끔",
            &["R5"],
        ),
    ];
    for (cfg, name, must) in muts {
        tally.record(ck(name, &cfg, must));
    }
}

fn main() -> ExitCode {
    let show = std::env::args().any(|a| a == "--trace");
    let mut tally = Tally {
        ok: true,
        detected: 0,
        total: 0,
        killed: BTreeSet::new(),
    };
    run_a(show, &mut tally);
    run_b(show, &mut tally);
    run_c(show, &mut tally);
    println!("변이 검출: {} / {}", tally.detected, tally.total);
    let all: Vec<&str> = PROPS_A
        .iter()
        .chain(PROPS_B.iter())
        .chain(PROPS_C.iter())
        .copied()
        .collect();
    let unkilled: Vec<&str> = all
        .iter()
        .copied()
        .filter(|p| !tally.killed.contains(*p))
        .collect();
    println!(
        "성질별 반례가 나온 설정이 있는 성질: {} / {}",
        all.len() - unkilled.len(),
        all.len()
    );
    if !unkilled.is_empty() {
        println!(
            "    !! 반례가 나온 설정이 없는 성질: {}",
            unkilled.join(",")
        );
        tally.ok = false;
    }
    println!(
        "결과: {}",
        if tally.ok {
            "기대대로"
        } else {
            "기대와 다른 항목 있음"
        }
    );
    if tally.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
