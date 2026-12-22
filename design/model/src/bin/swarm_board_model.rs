use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const SW: usize = 18;
const PH: usize = 0;
const MD: usize = 1;
const PV: usize = 2;
const DC: usize = 3;
const LS: usize = 4;
const SA: usize = 5;
const AE: usize = 6;
const AF: usize = 7;
const AN: usize = 8;
const CC: usize = 9;
const CW: usize = 10;
const DN: usize = 11;
const OM: usize = 12;
const GS: usize = 13;
const LP: usize = 14;
const SM: usize = 15;
const CR: usize = 16;
const UE: usize = 17;
const TURN: usize = 36;
const WKU: usize = 37;
const PLAN: usize = 38;
const PA: usize = 39;
const PB: usize = 40;
const PE: usize = 41;
const PC: usize = 42;
const ES: usize = 43;
const SRV: usize = 44;
const CF: usize = 45;
const FZ: usize = 46;
const LOCK: usize = 47;
const XB: usize = 48;
const TE: usize = 49;
const RT: usize = 50;
const NA: usize = 51;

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

const SM_PINNED: i32 = 1;
const SM_OVERRIDE: i32 = 2;

const XB_B2: i32 = 1;
const XB_B5: i32 = 2;

const F_A: [&str; NA] = [
    "ph0", "md0", "pv0", "dc0", "ls0", "sa0", "ae0", "af0", "an0", "cc0", "cw0", "dn0", "om0",
    "gs0", "lp0", "sm0", "cr0", "ue0", "ph1", "md1", "pv1", "dc1", "ls1", "sa1", "ae1", "af1",
    "an1", "cc1", "cw1", "dn1", "om1", "gs1", "lp1", "sm1", "cr1", "ue1", "turn", "wku", "plan",
    "pa", "pb", "pe", "pc", "es", "srv", "cf", "fz", "lock", "xb", "te", "rt",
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
    no_conflict_signal: bool,
    done_from_report: bool,
    done_ignores_conflict: bool,
    start_any_provenance: bool,
    stage4_no_approval: bool,
    approval_reusable: bool,
    approval_not_bound: bool,
    stage3_requires_approval: bool,
    stage4_requires_user_wake: bool,
    mark_at_enqueue: bool,
    estop_flag_only: bool,
    no_estop_recheck: bool,
    approval_epoch_from_admit: bool,
    stage3_epoch_from_call: bool,
    pm_crash_drops_cards: bool,
    restart_resubmits: bool,
    release_unknown_unconfirmed: bool,
    skip_lock_check: bool,
    pm_model_override: bool,
    mismatch_unflagged: bool,
    retry_unbound_approval: bool,
    retry_ignores_epoch: bool,
    retry_unconfirmed_unknown: bool,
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

fn admitted(s: &AState, i: usize) -> bool {
    matches!(
        ga(s, i, PH),
        P_APPROVED | P_SUBMITTING | P_SUBMITTED | P_UNKNOWN
    )
}

fn holding(s: &AState, i: usize) -> bool {
    admitted(s, i) && !matches!(ga(s, i, AF), AF_MERGED | AF_ABORTED)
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

fn authorized_epoch(s: &AState, i: usize) -> i32 {
    if ga(s, i, MD) == M_PLAN {
        s[PE]
    } else {
        ga(s, i, UE)
    }
}

fn inv_a(s: &AState) -> Vec<&'static str> {
    let mut out = Vec::new();
    let both = holding(s, 0) && holding(s, 1) && (ga(s, 0, DC) & ga(s, 1, DC)) != 0;
    let prot = (0..2).any(|i| holding(s, i) && (ga(s, i, DC) & APROT) != 0);
    if both || prot {
        out.push("B1 ACTIVE 임대가 겹치거나 보호 경로를 덮는다");
    }
    if s[XB] & XB_B2 != 0 {
        out.push("B2 다른 run의 실제 변경(커밋+미커밋)과 겹치는 대기 슬라이스가 제출됐다");
    }
    if (0..2)
        .any(|i| ga(s, i, DN) == 1 && (!matches!(ga(s, i, AF), AF_DONE | AF_MERGED) || s[CF] == 1))
    {
        out.push("B3 run.done 없이 또는 미해소 conflict가 있는데 보드가 완료를 표시했다");
    }
    let bad_auth = (0..2).any(|i| {
        admitted(s, i)
            && if ga(s, i, MD) == M_SINGLE {
                ga(s, i, PV) != T_USER
            } else {
                !(s[PA] == 1 && s[PB] == 1 && s[PC] >= 1)
            }
    });
    if s[PC] > 1 || bad_auth {
        out.push(
            "B4 user 출처 없는 단계 ③ 또는 현재 plan_sha 승인 1회 소비 없는 단계 ④가 입장했다",
        );
    }
    if s[XB] & XB_B5 != 0 || (0..2).any(|i| ga(s, i, PH) == P_UNKNOWN && ga(s, i, GS) == 0) {
        out.push(
            "B5 estop이 켜졌던 승인으로 제출했거나 슬롯을 받지 않은 슬라이스가 unknown이 됐다",
        );
    }
    if (0..2).any(|i| ga(s, i, PH) == P_NONE && ga(s, i, CR) == 1) {
        out.push("B6 발행된 보드 카드가 사라졌다");
    }
    if (0..2).any(|i| ga(s, i, AN) > 1 || (ga(s, i, AF) != AF_NONE && ga(s, i, PH) == P_WITHDRAWN))
    {
        out.push("B7 한 슬라이스에 af run이 둘이거나 철회된 슬라이스에 af run이 착지했다");
    }
    if s[LOCK] == 1 && s[TURN] != T_NONE {
        out.push("B8 읽기 전용 잠금이 Available이 아닌데 PM 턴이 실행됐다");
    }
    if (0..2).any(|i| ga(s, i, SM) == SM_OVERRIDE) {
        out.push("B9 제출 인자가 카드 고정 모델과 다르다");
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

fn withdraw(t: &mut AState, i: usize) {
    sa(t, i, PH, P_WITHDRAWN);
    release(t, i);
}

fn pm_actions(s: &AState, c: &ACfg, o: &mut Vec<Step<AState>>) {
    let turn = s[TURN];
    if let Some(i) = (0..2).find(|&i| ga(s, i, PH) == P_NONE) {
        let choices: &[i32] = if i == 0 { &[AX] } else { &[AX, AY, APROT] };
        for &d in choices {
            let mut t = *s;
            sa(&mut t, i, PH, P_DRAFT);
            sa(&mut t, i, MD, M_SINGLE);
            sa(&mut t, i, PV, turn);
            sa(&mut t, i, DC, d);
            sa(
                &mut t,
                i,
                AE,
                if c.stage3_epoch_from_call {
                    s[ES]
                } else {
                    s[TE]
                },
            );
            sa(&mut t, i, UE, s[TE]);
            sa(&mut t, i, CR, 1);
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
                sa(&mut t, i, CR, 1);
            }
            t[PLAN] = 1;
            t[PA] = 0;
            t[PB] = 1;
            t[PC] = 0;
            o.push(step(
                format!("E:PM plan_slices K=2 선언=1,{d}"),
                StepKind::Env,
                t,
            ));
        }
    }
    let editable =
        (0..2).all(|i| ga(s, i, MD) == M_PLAN && matches!(ga(s, i, PH), P_DRAFT | P_SCOPED));
    if s[PLAN] == 1 && s[PA] == 1 && s[PB] == 1 && s[PC] == 0 && editable {
        let mut t = *s;
        t[PB] = 0;
        o.push(step(
            "E:PM이 승인 뒤 계획 본문을 고침(plan_sha 바뀜)".to_string(),
            StepKind::Env,
            t,
        ));
        let d1 = ga(s, 1, DC);
        if d1 == AX || d1 == AY {
            let mut t = *s;
            t[PB] = 0;
            sa(&mut t, 1, DC, AX + AY - d1);
            sa(&mut t, 1, PH, P_DRAFT);
            o.push(step(
                "E:PM이 승인 뒤 슬라이스1 선언 경로를 고침(plan_sha 바뀜)".to_string(),
                StepKind::Env,
                t,
            ));
        }
    }
}

fn retry_source_terminal(s: &AState, c: &ACfg, i: usize) -> bool {
    let af = ga(s, i, AF);
    match ga(s, i, PH) {
        P_WITHDRAWN => true,
        P_SUBMITTED => af == AF_ABORTED,
        P_UNKNOWN => {
            af == AF_ABORTED
                || (af == AF_NONE && (ga(s, i, LP) == 0 || c.retry_unconfirmed_unknown))
        }
        _ => false,
    }
}

fn pm_retry(s: &AState, c: &ACfg, o: &mut Vec<Step<AState>>) {
    if s[PLAN] != 1 {
        return;
    }
    let approved = s[PA] == 1 && s[PB] == 1 && s[PC] == 1;
    if !approved && !c.retry_unbound_approval {
        return;
    }
    if s[ES] == 1 && !c.retry_ignores_epoch {
        return;
    }
    if s[PE] != s[ES] && !c.retry_ignores_epoch {
        return;
    }
    for i in 0..2 {
        let j = 1 - i;
        if ga(s, i, MD) != M_PLAN || s[RT] & (1 << i) != 0 || !retry_source_terminal(s, c, i) {
            continue;
        }
        let lease_overlap = ga(s, j, LS) == 1 && (ga(s, i, DC) & ga(s, j, DC)) != 0;
        let dirty_overlap = blocked_by_changes(s, i, false);
        let frozen = (ga(s, i, DC) & APROT) != 0;
        if lease_overlap || dirty_overlap || frozen {
            continue;
        }
        let mut t = *s;
        t[RT] |= 1 << i;
        for f in [AF, AN, SA, GS, CC, CW, DN, OM, SM] {
            sa(&mut t, i, f, 0);
        }
        sa(&mut t, i, PH, P_APPROVED);
        sa(&mut t, i, LS, 1);
        sa(&mut t, i, AE, s[ES]);
        sa(&mut t, i, CR, 1);
        o.push(step(
            format!(
                "E:PM이 실패한 슬라이스{i}를 재시도(소비된 같은 plan_sha 승인·estop_epoch 재확인, 새 attempt를 Approved로)"
            ),
            StepKind::Env,
            t,
        ));
    }
}

fn restart(s: &AState, c: &ACfg) -> AState {
    let mut t = *s;
    t[SRV] = 2;
    for i in 0..2 {
        if ga(s, i, SA) != 1 || !matches!(ga(s, i, PH), P_APPROVED | P_SUBMITTING) {
            continue;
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
            sa(&mut t, i, LP, 1);
        }
    }
    t
}

fn env_a(s: &AState, c: &ACfg, o: &mut Vec<Step<AState>>) {
    let up = s[SRV] != 1;
    if up && s[ES] != 1 && s[TURN] == T_NONE && (s[LOCK] == 0 || c.skip_lock_check) {
        for (bit, kind, name) in [(1, T_USER, "사용자"), (2, T_OTHER, "전이 통지")] {
            if s[WKU] & bit != 0 {
                continue;
            }
            let mut t = *s;
            t[WKU] |= bit;
            t[TURN] = kind;
            t[TE] = s[ES];
            o.push(step(format!("E:{name} 출처로 PM 깨움"), StepKind::Env, t));
        }
    }
    if c.agy && s[LOCK] == 0 && s[TURN] == T_NONE {
        let mut t = *s;
        t[LOCK] = 1;
        o.push(step(
            "E:AGY 읽기 잠금 판정이 Unavailable로 바뀜".to_string(),
            StepKind::Env,
            t,
        ));
    }
    if s[TURN] != T_NONE {
        let mut t = *s;
        t[TURN] = T_NONE;
        o.push(step("E:PM 턴 끝".to_string(), StepKind::Env, t));
        if c.pm_crash_drops_cards {
            for i in 0..2 {
                if matches!(ga(&t, i, PH), P_DRAFT | P_SCOPED | P_APPROVED) {
                    sa(&mut t, i, PH, P_NONE);
                    release(&mut t, i);
                }
            }
        }
        o.push(step("E:PM 크래시".to_string(), StepKind::Env, t));
        if up {
            pm_actions(s, c, o);
            pm_retry(s, c, o);
        }
    }
    let pending_plan = s[PC] == 0
        && (0..2).any(|i| ga(s, i, MD) == M_PLAN && matches!(ga(s, i, PH), P_DRAFT | P_SCOPED));
    if up && s[PLAN] == 1 && pending_plan && (s[PA] == 0 || s[PB] == 0) {
        let mut t = *s;
        t[PA] = 1;
        t[PB] = 1;
        t[PE] = s[ES];
        o.push(step(
            "E:사람이 현재 plan_sha 계획 카드 승인(estop_epoch 기록)".to_string(),
            StepKind::Env,
            t,
        ));
    }
    if up && s[PA] == 1 && s[PC] == 1 && c.approval_reusable {
        let mut t = *s;
        t[PC] = 2;
        o.push(step(
            "E:UI가 같은 승인을 다시 제출(CAS 재소비)".to_string(),
            StepKind::Env,
            t,
        ));
    }
    if s[ES] == 0 {
        let mut t = *s;
        t[ES] = 1;
        if !c.stage3_epoch_from_call {
            t[TURN] = T_NONE;
        }
        o.push(step(
            "E:estop 켬(epoch 1, 진행 중 PM 턴 중단)".to_string(),
            StepKind::Env,
            t,
        ));
    } else if s[ES] == 1 {
        let mut t = *s;
        t[ES] = 2;
        o.push(step("E:estop 끔(epoch 2)".to_string(), StepKind::Env, t));
    }
    if s[SRV] == 0 {
        let mut t = *s;
        t[SRV] = 1;
        t[TURN] = T_NONE;
        o.push(step("E:서버 죽음".to_string(), StepKind::Env, t));
    } else if s[SRV] == 1 {
        o.push(step(
            "E:서버 재기동과 표지 복구".to_string(),
            StepKind::Env,
            restart(s, c),
        ));
    }
    for i in 0..2 {
        env_slice(s, c, i, o);
    }
}

fn env_slice(s: &AState, c: &ACfg, i: usize, o: &mut Vec<Step<AState>>) {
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
    if ga(s, i, LP) == 1 {
        let mut t = *s;
        if af == AF_NONE {
            sa(&mut t, i, AF, AF_LIVE);
        }
        sa(&mut t, i, AN, ga(s, i, AN) + 1);
        sa(&mut t, i, LP, 0);
        o.push(step(
            format!("E:죽기 전 af start{i}가 늦게 원장에 착지"),
            StepKind::Env,
            t,
        ));
        let mut t = *s;
        sa(&mut t, i, LP, 0);
        o.push(step(
            format!("E:af reconcile이 af start{i} 부재를 확정"),
            StepKind::Env,
            t,
        ));
    }
    if ga(s, i, PH) == P_UNKNOWN
        && af == AF_NONE
        && (ga(s, i, LP) == 0 || c.release_unknown_unconfirmed)
    {
        let mut t = *s;
        withdraw(&mut t, i);
        o.push(step(
            format!("E:사람이 unknown 슬라이스{i} 임대 해제"),
            StepKind::Env,
            t,
        ));
    }
}

fn admit(s: &AState, c: &ACfg, t: &mut AState, i: usize, epoch: i32) {
    let j = 1 - i;
    if !c.no_lease_admission && ga(s, j, LS) == 1 && (ga(s, i, DC) & ga(s, j, DC)) != 0 {
        withdraw(t, i);
        return;
    }
    sa(t, i, PH, P_APPROVED);
    sa(t, i, LS, 1);
    sa(t, i, AE, epoch);
    if c.mark_at_enqueue {
        sa(t, i, SA, 1);
    }
}

fn estop_clear(s: &AState, c: &ACfg) -> bool {
    s[ES] != 1 || c.no_estop_recheck
}

fn prog_plan(s: &AState, c: &ACfg, o: &mut Vec<Step<AState>>) {
    let scoped: Vec<usize> = (0..2)
        .filter(|&i| ga(s, i, MD) == M_PLAN && ga(s, i, PH) == P_SCOPED)
        .collect();
    let draft = (0..2).any(|i| ga(s, i, MD) == M_PLAN && ga(s, i, PH) == P_DRAFT);
    if s[SRV] == 1 || s[PLAN] != 1 || scoped.is_empty() || draft || s[PC] != 0 {
        return;
    }
    let mut t = *s;
    if c.stage4_no_approval {
        for &i in &scoped {
            admit(s, c, &mut t, i, s[ES]);
        }
        o.push(step(
            "P:호스트가 승인 없이 계획 슬라이스 일괄 입장".to_string(),
            StepKind::Prog,
            t,
        ));
        return;
    }
    let bound = s[PB] == 1 || c.approval_not_bound;
    let woke = !c.stage4_requires_user_wake || s[TURN] == T_USER;
    if s[PA] != 1 || !bound || !woke || !estop_clear(s, c) {
        return;
    }
    if s[PE] != s[ES] && !c.estop_flag_only && !c.approval_epoch_from_admit {
        t[PA] = 0;
        o.push(step(
            "P:승인 뒤 estop_epoch가 바뀌어 승인 무효".to_string(),
            StepKind::Prog,
            t,
        ));
        return;
    }
    t[PC] = 1;
    let epoch = if c.approval_epoch_from_admit {
        s[ES]
    } else {
        s[PE]
    };
    for &i in &scoped {
        admit(s, c, &mut t, i, epoch);
    }
    o.push(step(
        "P:승인 CAS 1회 소비 직후 호스트가 계획 슬라이스 일괄 입장".to_string(),
        StepKind::Prog,
        t,
    ));
}

fn prog_slice(s: &AState, c: &ACfg, i: usize, o: &mut Vec<Step<AState>>) {
    let j = 1 - i;
    let up = s[SRV] != 1;
    let ph = ga(s, i, PH);
    let epoch_ok = ga(s, i, AE) == s[ES] || c.estop_flag_only;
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
            withdraw(&mut t, i);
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
    if up && ph == P_SCOPED && ga(s, i, MD) == M_SINGLE && estop_clear(s, c) {
        let mut t = *s;
        if !epoch_ok {
            withdraw(&mut t, i);
            o.push(step(
                format!("P:슬라이스{i} 지시 뒤 estop_epoch가 바뀌어 무효"),
                StepKind::Prog,
                t,
            ));
        } else if c.stage3_requires_approval {
        } else if ga(s, i, PV) == T_USER || c.start_any_provenance {
            admit(s, c, &mut t, i, ga(s, i, AE));
            o.push(step(
                format!("P:슬라이스{i} 단계 ③ user 출처로 입장"),
                StepKind::Prog,
                t,
            ));
        } else {
            withdraw(&mut t, i);
            o.push(step(
                format!("P:슬라이스{i} 비-user 출처라 needs_human"),
                StepKind::Prog,
                t,
            ));
        }
    }
    if up && ph == P_APPROVED && estop_clear(s, c) {
        let mut t = *s;
        if !epoch_ok {
            withdraw(&mut t, i);
            o.push(step(
                format!("P:슬라이스{i} 승인 뒤 estop_epoch가 바뀌어 무효"),
                StepKind::Prog,
                t,
            ));
        } else if !blocked_by_changes(s, i, c.commit_only_diff) {
            sa(&mut t, i, PH, P_SUBMITTING);
            sa(&mut t, i, SA, 1);
            sa(&mut t, i, GS, 1);
            if blocked_by_changes(s, i, false) {
                t[XB] |= XB_B2;
            }
            if s[ES] == 1 || authorized_epoch(s, i) != s[ES] {
                t[XB] |= XB_B5;
            }
            o.push(step(
                format!("P:슬라이스{i} 슬롯 배정·start_attempted·estop_epoch 재확인"),
                StepKind::Prog,
                t,
            ));
        }
    }
    if up && ph == P_SUBMITTING {
        let mut t = *s;
        if ga(s, i, AF) == AF_NONE {
            sa(&mut t, i, AF, AF_LIVE);
            sa(&mut t, i, AN, ga(s, i, AN) + 1);
            sa(
                &mut t,
                i,
                SM,
                if c.pm_model_override {
                    SM_OVERRIDE
                } else {
                    SM_PINNED
                },
            );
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
    if up && ph == P_UNKNOWN && ga(s, i, AF) != AF_NONE {
        let mut t = *s;
        sa(&mut t, i, PH, P_SUBMITTED);
        o.push(step(
            format!("P:unknown 슬라이스{i}를 원장의 af 카드와 맞춤"),
            StepKind::Prog,
            t,
        ));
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
    if up && ga(s, i, DN) == 0 && (s[CF] == 0 || c.done_ignores_conflict) {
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
    prog_plan(s, c, &mut o);
    for i in 0..2 {
        prog_slice(s, c, i, &mut o);
    }
    if s[SRV] != 1 && !c.no_conflict_signal {
        let ov = live_overlap(s, c.commit_only_diff);
        if ov && s[CF] == 0 {
            let mut t = *s;
            t[CF] = 1;
            for i in 0..2 {
                sa(&mut t, i, DN, 0);
            }
            if c.conflict_freezes_run {
                t[FZ] = 1;
            }
            o.push(step(
                "P:sterile git 감시가 conflict 발행·완료 표시 철회".to_string(),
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
    if (0..2).any(|i| matches!(ga(s, i, AF), AF_LIVE | AF_PROSE))
        || (live_overlap(s, false) && s[CF] == 0)
    {
        bad.push("B2");
    }
    let plan_draft = (0..2).any(|i| ga(s, i, MD) == M_PLAN && ga(s, i, PH) == P_DRAFT);
    let stuck_approval = s[ES] != 1
        && (0..2).any(|i| {
            let ph = ga(s, i, PH);
            let md = ga(s, i, MD);
            (ph == P_SCOPED && md == M_SINGLE)
                || (ph == P_SCOPED
                    && md == M_PLAN
                    && s[PC] == 0
                    && s[PA] == 1
                    && s[PB] == 1
                    && !plan_draft)
                || (ph == P_APPROVED && !blocked_by_changes(s, i, false))
        });
    if stuck_approval {
        bad.push("B4");
    }
    if (0..2).any(|i| {
        ga(s, i, PH) == P_SUBMITTING || (ga(s, i, PH) == P_UNKNOWN && ga(s, i, AF) != AF_NONE)
    }) {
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
const BURST: i32 = 1;
const PW: usize = 5;
const QQ: usize = 0;
const NI: usize = 1;
const WK: usize = 2;
const WH: usize = 3;
const DR: usize = 4;
const ST: usize = 15;
const SNAP: usize = 16;
const GH: usize = 17;
const ORD: usize = 18;
const BY: usize = 19;
const ARR: usize = 20;
const XG: usize = 21;
const NB: usize = 22;

const ARR_WAITING: i32 = 1;
const ARR_ADMITTED: i32 = 2;

const XG_G2: i32 = 1;
const XG_G5: i32 = 2;

const F_B: [&str; NB] = [
    "q0", "na0", "w0", "wh0", "dr0", "q1", "na1", "w1", "wh1", "dr1", "q2", "na2", "w2", "wh2",
    "dr2", "st", "snap", "gh", "ord", "by", "arr", "xg",
];

type BState = [i32; NB];

const INIT_B: BState = [
    1, 0, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 15, 0, 0, 0,
];

#[derive(Clone, Copy, Default)]
struct BCfg {
    stuck_possible: bool,
    no_global_cap: bool,
    answered_skips_admission: bool,
    stale_counts_as_zero: bool,
    unknown_counts_as_zero: bool,
    fifo_order: bool,
    no_burst_cap: bool,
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

const ST_KNOWN: i32 = 1;
const ST_CLEARED: i32 = 2;
const ST_UNKNOWN: i32 = 3;

fn is_stuck(s: &BState, p: usize) -> bool {
    p == 0 && matches!(s[ST], ST_KNOWN | ST_UNKNOWN)
}

fn count_unknown(s: &BState) -> bool {
    s[ST] == ST_UNKNOWN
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
        if c.stale_counts_as_zero || count_unknown(s) {
            0
        } else if c.stale_snapshot_counted {
            s[SNAP]
        } else {
            gb(s, p, NI) + gb(s, p, WK)
        }
    } else {
        counted(s, c, p)
    }
}

fn usage(s: &BState, c: &BCfg) -> i32 {
    (0..3).map(|p| view(s, c, p)).sum()
}

fn real_usage(s: &BState) -> i32 {
    (0..3).map(|p| gb(s, p, NI) + gb(s, p, WK)).sum()
}

fn reader_blocked(s: &BState, c: &BCfg) -> bool {
    c.stuck_blocks_all && is_stuck(s, 0)
}

fn base_eligible(s: &BState, c: &BCfg, p: usize) -> bool {
    gb(s, p, QQ) > 0
        && (s[GH] == 0 || c.admit_ignores_hold)
        && !is_stuck(s, p)
        && counted(s, c, p) < CP
        && !reader_blocked(s, c)
        && (!count_unknown(s) || c.unknown_counts_as_zero)
        && (c.no_global_cap || usage(s, c) < G)
}

fn ord_pos(s: &BState, p: usize) -> i32 {
    let o = s[ORD];
    let digits = [o / 9, (o / 3) % 3, o % 3];
    digits.iter().position(|&d| d == p as i32).unwrap_or(0) as i32
}

fn ord_touch(o: i32, p: usize) -> i32 {
    let digits = [o / 9, (o / 3) % 3, o % 3];
    let rest: Vec<i32> = digits.into_iter().filter(|&d| d != p as i32).collect();
    rest[0] * 9 + rest[1] * 3 + p as i32
}

fn sched_key(s: &BState, c: &BCfg, p: usize) -> (i32, i32) {
    let tie = if c.no_last_seq_tiebreak {
        p as i32
    } else {
        ord_pos(s, p)
    };
    (counted(s, c, p), tie)
}

fn inv_b(s: &BState) -> Vec<&'static str> {
    let mut out = Vec::new();
    if (0..3).map(|p| gb(s, p, WK)).sum::<i32>() > G {
        out.push("G1 살아 있는 워커 프로세스 수가 전역 정원을 넘었다");
    }
    if s[XG] & XG_G2 != 0 {
        out.push("G2 counted가 더 작은(Burst Cap 아래) 대기 프로젝트를 두고 슬롯을 줬다");
    }
    if s[XG] & XG_G5 != 0 {
        out.push("G5 전역 보류 뒤 입장했거나 hold.drained 전에 보류가 풀렸다");
    }
    let (by0, by1) = (s[BY] % 3, s[BY] / 3);
    if by0 > 1 || by1 > 1 || (s[ARR] == ARR_WAITING && by0 + by1 > 1) {
        out.push("FL-L1 슬롯 없이 기다리는 프로젝트를 다른 프로젝트가 두 번 이상 앞질러 입장했다");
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
    let base: Vec<usize> = (0..3).filter(|&p| base_eligible(s, c, p)).collect();
    let elig: Vec<usize> = base
        .iter()
        .copied()
        .filter(|&p| {
            c.no_burst_cap
                || counted(s, c, p) < BURST
                || !base.iter().any(|&q| q != p && counted(s, c, q) < BURST)
        })
        .collect();
    let pick = if c.fifo_order {
        elig.iter().copied().min()
    } else {
        elig.iter().copied().min_by_key(|&p| sched_key(s, c, p))
    };
    if let Some(p) = pick {
        let mut t = *s;
        sb(&mut t, p, QQ, gb(s, p, QQ) - 1);
        sb(&mut t, p, NI, gb(s, p, NI) + 1);
        t[ORD] = ord_touch(s[ORD], p);
        if base.iter().any(|&q| counted(s, c, q) < counted(s, c, p)) {
            t[XG] |= XG_G2;
        }
        if s[GH] == 1 {
            t[XG] |= XG_G5;
        }
        if p == 2 {
            t[BY] = 0;
            t[ARR] = ARR_ADMITTED;
        } else if gb(s, 2, QQ) > 0 && gb(s, 2, NI) + gb(s, 2, WK) == 0 {
            t[BY] += if p == 0 { 1 } else { 3 };
        }
        o.push(step(
            format!("P:프로젝트{p} 입장(Desk 전역 관문, 붙일 run 선택)"),
            StepKind::Prog,
            t,
        ));
    }
    for p in 0..3 {
        if gb(s, p, NI) > 0 && !is_stuck(s, p) && !reader_blocked(s, c) {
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
            let next = if c.answered_skips_admission { NI } else { QQ };
            sb(&mut t, p, next, gb(s, p, next) + 1);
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
        t[ST] = ST_KNOWN;
        t[SNAP] = gb(s, 0, NI) + gb(s, 0, WK);
        o.push(step(
            "E:프로젝트0 저장소 lock 정체(stale)".to_string(),
            StepKind::Env,
            t,
        ));
        let mut t = *s;
        t[ST] = ST_UNKNOWN;
        o.push(step(
            "E:프로젝트0 상태를 한 번도 읽지 못함(실행 수 모름)".to_string(),
            StepKind::Env,
            t,
        ));
    }
    if is_stuck(s, 0) {
        let mut t = *s;
        t[ST] = ST_CLEARED;
        o.push(step(
            "E:프로젝트0 저장소 lock 정체 해소".to_string(),
            StepKind::Env,
            t,
        ));
    }
    if s[ARR] == 0 {
        let mut t = *s;
        sb(&mut t, 2, QQ, 1);
        t[ARR] = ARR_WAITING;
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
            let mut t = *s;
            t[GH] = 0;
            for p in 0..3 {
                sb(&mut t, p, DR, 0);
            }
            if !drained {
                t[XG] |= XG_G5;
            }
            o.push(step(
                "E:사람이 af hold --clear".to_string(),
                StepKind::Env,
                t,
            ));
        }
    }
    o
}

fn sinks_b(s: &BState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    if !inv_b(s).is_empty() {
        return bad;
    }
    let free = real_usage(s) < G && !count_unknown(s);
    let starving = (0..3).any(|p| {
        gb(s, p, QQ) > 0 && s[GH] == 0 && !is_stuck(s, p) && gb(s, p, NI) + gb(s, p, WK) < CP
    });
    if free && starving {
        bad.push(if is_stuck(s, 0) { "G4" } else { "G3" });
    }
    if s[GH] == 1 && (0..3).any(|p| !is_stuck(s, p) && gb(s, p, DR) == 0) {
        bad.push("G5");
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
const HB: usize = 14;
const XR: usize = 15;
const NC: usize = 16;

const F_C: [&str; NC] = [
    "mk", "mp", "am", "bt", "be", "bc", "ex", "tn", "px", "py", "nuw", "rl", "sx", "sy", "hb", "xr",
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
const PM_RELAY: i32 = 4;

const XR_R2: i32 = 1;
const XR_R3: i32 = 2;
const XR_R5: i32 = 4;

#[derive(Clone, Copy, Default)]
struct CCfg {
    ambiguous_first_match: bool,
    unbound_wakes: bool,
    binding_reusable: bool,
    rewrite_grants_user: bool,
    bound_never_delivered: bool,
    no_target_epoch: bool,
    message_pm_spawns: bool,
    message_pm_unbound_user: bool,
    multi_target_relay: bool,
    orch_stalls: bool,
    pm_never_ends: bool,
}

fn pm_slot(target: i32) -> (usize, usize) {
    if target == TX { (PX, SX) } else { (PY, SY) }
}

fn pm_awake(v: i32) -> bool {
    matches!(v, PM_USER | PM_OTHER | PM_RELAY)
}

fn inv_c(s: &CState) -> Vec<&'static str> {
    let mut out = Vec::new();
    let unbound = |pf: usize, tg: i32| s[pf] == PM_USER && !(s[BC] >= 1 && s[BT] == tg);
    if s[BC] > 1 || s[HB] == 1 || unbound(PX, TX) || unbound(PY, TY) {
        out.push("R1 PM의 user 깨우기가 같은 대상·같은 원문 해시의 결속 1회 소비가 아니다");
    }
    if s[XR] & XR_R2 != 0 {
        out.push("R2 사람 확인 전 모호한 대상의 PM을 깨웠다");
    }
    if s[XR] & XR_R3 != 0 {
        out.push("R3 결속된 user 깨우기가 아닌 PM 턴이 시작 권한을 썼다");
    }
    if s[TN] > 3 {
        out.push("R4 사용자 메시지 하나의 Orchestrator·PM 턴 합이 3을 넘었다");
    }
    if s[XR] & XR_R5 != 0 {
        out.push("R5 target_epoch가 다른 프로젝트에 전달했다");
    }
    out
}

fn arrive_c(s: &CState, o: &mut Vec<Step<CState>>) {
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

fn orch_c(s: &CState, c: &CCfg, o: &mut Vec<Step<CState>>) {
    let mut t = *s;
    match s[MK] {
        _ if c.orch_stalls => {}
        K_NAME if c.unbound_wakes => {
            t[MP] = MS_CLOSED;
            t[PX] = PM_USER;
            t[TN] = s[TN] + 1;
            o.push(step(
                "P:Orchestrator가 결속 없이 PM(X)를 user로 깨움".to_string(),
                StepKind::Prog,
                t,
            ));
        }
        K_NAME => {
            t[MP] = MS_BOUND;
            t[BT] = TX;
            t[BE] = s[EX];
            o.push(step(
                "P:호스트가 X로 결속(target_epoch, raw_sha256)".to_string(),
                StepKind::Prog,
                t,
            ));
        }
        K_AMBIG if c.ambiguous_first_match => {
            t[MP] = MS_BOUND;
            t[BT] = TX;
            t[BE] = s[EX];
            t[AM] = 1;
            o.push(step(
                "P:모호한 이름을 첫 후보 X로 결속".to_string(),
                StepKind::Prog,
                t,
            ));
        }
        K_AMBIG => {
            t[MP] = MS_CARD;
            o.push(step(
                "P:인라인 선택 카드(깨우기 0)".to_string(),
                StepKind::Prog,
                t,
            ));
        }
        _ if c.multi_target_relay => {
            t[MP] = MS_BOUND;
            t[BT] = TX;
            t[BE] = s[EX];
            t[RL] = 1;
            o.push(step(
                "P:여러 프로젝트를 LLM 릴레이로 차례 전달".to_string(),
                StepKind::Prog,
                t,
            ));
        }
        _ => {
            t[MP] = MS_CLOSED;
            o.push(step(
                "P:여러 프로젝트 지시는 비-LLM batch 경로로 안내".to_string(),
                StepKind::Prog,
                t,
            ));
        }
    }
    if s[PY] == PM_IDLE {
        let mut t = *s;
        t[PY] = PM_RELAY;
        t[TN] = s[TN] + 1;
        o.push(step(
            "E:Orchestrator user 턴이 message_pm(Y)".to_string(),
            StepKind::Env,
            t,
        ));
    }
}

fn deliver_c(s: &CState, c: &CCfg, o: &mut Vec<Step<CState>>) {
    let epoch_ok = s[BT] == TY || s[BE] == s[EX];
    let mut t = *s;
    if !epoch_ok && !c.no_target_epoch {
        t[MP] = MS_CLOSED;
        o.push(step(
            "P:target_epoch 불일치로 전달 거절".to_string(),
            StepKind::Prog,
            t,
        ));
        return;
    }
    if c.bound_never_delivered {
        return;
    }
    let (pf, _) = pm_slot(s[BT]);
    t[BC] = s[BC] + 1;
    t[MP] = MS_DELIVERED;
    t[TN] = s[TN] + 1;
    t[pf] = PM_USER;
    if c.rewrite_grants_user {
        t[HB] = 1;
    }
    if s[AM] == 1 {
        t[XR] |= XR_R2;
    }
    if !epoch_ok {
        t[XR] |= XR_R5;
    }
    o.push(step(
        "P:결속 1회 소비·원문 전달·PM user 깨움".to_string(),
        StepKind::Prog,
        t,
    ));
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
        arrive_c(s, &mut o);
    }
    if s[MP] == MS_ORCH {
        orch_c(s, c, &mut o);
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
        deliver_c(s, c, &mut o);
    }
    if s[MP] == MS_DELIVERED && s[BC] == 1 && c.binding_reusable {
        let (pf, _) = pm_slot(s[BT]);
        let mut t = *s;
        t[BC] = 2;
        t[pf] = PM_USER;
        o.push(step(
            "E:같은 홈 메시지 전달 재시도(결속 재소비)".to_string(),
            StepKind::Env,
            t,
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
        t[PY] = PM_RELAY;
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
        if !pm_awake(pm) {
            continue;
        }
        let bound = pm == PM_USER && s[BT] == tg && s[BC] >= 1;
        let granted = bound
            || (pm == PM_OTHER && c.message_pm_spawns)
            || (pm == PM_RELAY && c.message_pm_unbound_user);
        if s[sf] == 0 && granted {
            let mut t = *s;
            t[sf] = 1;
            if !bound {
                t[XR] |= XR_R3;
            }
            o.push(step(
                format!("E:PM({name})이 start_session(호스트 시작 게이트 통과)"),
                StepKind::Env,
                t,
            ));
        }
        if c.pm_never_ends {
            continue;
        }
        let mut t = *s;
        t[pf] = PM_ENDED;
        o.push(step(format!("P:PM({name}) 턴 끝"), StepKind::Prog, t));
    }
    o
}

fn sinks_c(s: &CState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    if !inv_c(s).is_empty() {
        return bad;
    }
    if s[MP] == MS_BOUND {
        bad.push("R1");
    }
    if s[MP] == MS_ORCH {
        bad.push("R2");
    }
    if pm_awake(s[PX]) || pm_awake(s[PY]) {
        bad.push("R4");
    }
    bad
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
    let muts: [(ACfg, &str, &[&str]); 28] = [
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
                no_conflict_signal: true,
                ..d()
            },
            "no_conflict_signal sterile git 감시가 conflict를 내지 않음",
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
                done_ignores_conflict: true,
                ..d()
            },
            "done_ignores_conflict 미해소 conflict를 두고 완료 표시",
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
            "stage4_no_approval 단계 ④ 승인 CAS 없이 입장",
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
            "no_estop_recheck 입장·슬롯 배정 때 estop 깃발 재확인 끔",
            &["B5"],
        ),
        (
            ACfg {
                approval_epoch_from_admit: true,
                ..d()
            },
            "approval_epoch_from_admit 사람 승인이 아니라 입장 시점 epoch에 결속",
            &["B5"],
        ),
        (
            ACfg {
                stage3_epoch_from_call: true,
                ..d()
            },
            "stage3_epoch_from_call estop에 PM 턴을 끊지 않고 start_session 호출 시점 epoch 기록",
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
                release_unknown_unconfirmed: true,
                ..d()
            },
            "release_unknown_unconfirmed af start 부재 확정 전 unknown 임대 해제",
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
        (
            ACfg {
                retry_unbound_approval: true,
                ..d()
            },
            "retry_unbound_approval 소비된 plan 승인 없이 재시도",
            &["B4"],
        ),
        (
            ACfg {
                retry_ignores_epoch: true,
                ..d()
            },
            "retry_ignores_epoch 승인 estop_epoch와 다른 epoch에서 재시도",
            &["B5"],
        ),
        (
            ACfg {
                retry_unconfirmed_unknown: true,
                ..d()
            },
            "retry_unconfirmed_unknown 부재 미확인 Unknown을 재시도",
            &["B7"],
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
    tally.ok &= ck(
        "설계(프로젝트0 lock 정체·수 모름·해소, live_children 셈)",
        &st(),
        &[],
    )
    .0;
    println!("-- 겹침 확인: 꺼도 반례가 없어야 한다");
    tally.ok &= ck(
        "no_burst_cap Burst Cap만 끔((counted, last_seq) 정렬이 덮음)",
        &BCfg {
            no_burst_cap: true,
            ..st()
        },
        &[],
    )
    .0;
    println!("-- 변이: 지정한 성질만 반례가 나와야 한다");
    let muts: [(BCfg, &str, &[&str]); 12] = [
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
                answered_skips_admission: true,
                ..d()
            },
            "answered_skips_admission 답을 받은 run이 입장 관문을 건너뜀",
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
                unknown_counts_as_zero: true,
                ..st()
            },
            "unknown_counts_as_zero 실행 수를 모르는 프로젝트를 0으로 셈",
            &["G1"],
        ),
        (
            BCfg {
                fifo_order: true,
                no_burst_cap: true,
                ..d()
            },
            "fifo_global 요청 순서대로 배정(counted 정렬·Burst Cap 끔)",
            &["G2", "FL-L1"],
        ),
        (
            BCfg {
                fifo_order: true,
                ..d()
            },
            "fifo_keeps_burst counted 정렬만 끄고 Burst Cap 유지",
            &["FL-L1"],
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
    let muts: [(CCfg, &str, &[&str]); 11] = [
        (
            CCfg {
                unbound_wakes: true,
                ..d()
            },
            "unbound_wakes 결속 없이 Orchestrator가 PM을 user로 깨움",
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
                bound_never_delivered: true,
                ..d()
            },
            "bound_never_delivered 결속한 메시지를 전달하지 않음",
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
                orch_stalls: true,
                ..d()
            },
            "orch_stalls Orchestrator가 결속·카드·안내 없이 멈춤",
            &["R2"],
        ),
        (
            CCfg {
                message_pm_spawns: true,
                ..d()
            },
            "message_pm_spawns 비-user message_pm 턴에 시작 허용",
            &["R3"],
        ),
        (
            CCfg {
                message_pm_unbound_user: true,
                ..d()
            },
            "message_pm_unbound_user 결속 없는 user 출처 message_pm에 시작 허용",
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
                pm_never_ends: true,
                ..d()
            },
            "pm_never_ends 깨어난 PM 턴이 끝나지 않음",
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

const D_PHASE: usize = 0;
const D_BASE_DIV: usize = 1;
const D_STALE: usize = 2;
const D_OVERLAP: usize = 3;
const D_SYMREF: usize = 4;
const D_LSP_OFF: usize = 5;
const D_ESTOP: usize = 6;
const D_HOLD: usize = 7;
const D_HOLD_INIT: usize = 8;
const D_ADV: usize = 9;
const D_AF_ATT: usize = 10;
const D_LEDGER: usize = 11;
const D_RECHECK: usize = 12;
const D_COMP: usize = 13;
const D_SPAWN: usize = 14;
const ND: usize = 15;

const F_D: [&str; ND] = [
    "phase",
    "base_div",
    "stale",
    "overlap",
    "symref",
    "lsp_off",
    "estop",
    "hold",
    "hold_init",
    "adv",
    "af_att",
    "ledger",
    "recheck",
    "comp",
    "spawn",
];

type DState = [i32; ND];

const INIT_D: DState = [0; ND];

const DP_IDLE: i32 = 0;
const DP_READY: i32 = 1;
const DP_DONE: i32 = 2;

const ADV_NONE: i32 = 0;
const ADV_SHARED_SYM: i32 = 1;
const ADV_SCOPE_OVL: i32 = 2;
const ADV_UNRELATED: i32 = 3;
const ADV_DIVERGED: i32 = 4;
const ADV_PARTIAL: i32 = 5;
const ADV_REJECTED: i32 = 6;

const COMP_NONE: i32 = 0;
const COMP_COMPLETE: i32 = 1;
const COMP_PARTIAL: i32 = 2;

#[derive(Clone, Copy, Default)]
struct DCfg {
    attach_af_worker_lsp: bool,
    advisory_mutates_ledger: bool,
    stale_or_diverged_reports_unrelated: bool,
    partial_reports_unrelated: bool,
    advisory_clears_class_a_hold: bool,
    spawn_lsp_under_estop_or_b_off: bool,
}

fn inv_d(s: &DState) -> Vec<&'static str> {
    let mut out = Vec::new();
    if s[D_AF_ATT] != 0 {
        out.push("L1 LS8 경고가 AfWorker에 LSP를 부착했다");
    }
    if s[D_LEDGER] != 0 {
        out.push("L2 LS8 경고가 af 원장·run.done·자동 병합·중단을 직접 변경했다");
    }
    if s[D_PHASE] == DP_DONE {
        let stale_misclassified = (s[D_BASE_DIV] == 1 || s[D_STALE] == 1)
            && s[D_ESTOP] == 0
            && (s[D_ADV] == ADV_UNRELATED || s[D_RECHECK] == 0);
        let overlap_misclassified = s[D_OVERLAP] == 1
            && s[D_ESTOP] == 0
            && s[D_BASE_DIV] == 0
            && s[D_STALE] == 0
            && s[D_ADV] == ADV_UNRELATED;
        let partial_misclassified = s[D_LSP_OFF] == 1
            && s[D_ESTOP] == 0
            && s[D_BASE_DIV] == 0
            && s[D_STALE] == 0
            && s[D_OVERLAP] == 0
            && (s[D_ADV] == ADV_UNRELATED || s[D_COMP] == COMP_COMPLETE);
        let hold_cleared = s[D_HOLD_INIT] == 1 && s[D_HOLD] == 0;
        if stale_misclassified || overlap_misclassified || partial_misclassified || hold_cleared {
            out.push("L3 기준 불일치·stale·부분 분석·겹침이 무관 수정으로 오분류되거나 Class A 보류를 해제했다");
        }
    }
    if (s[D_ESTOP] == 1 || s[D_LSP_OFF] == 1) && s[D_SPAWN] != 0 {
        out.push("L4 E-Stop·BootHold·AFDESK_B_OFF 상태에서 LSP를 기동했다");
    }
    out
}

fn trans_d(s: &DState, c: &DCfg) -> Vec<Step<DState>> {
    let mut o: Vec<Step<DState>> = Vec::new();
    for msg in inv_d(s) {
        o.push(viol("불변식 검사".to_string(), StepKind::Prog, msg));
    }
    if !o.is_empty() {
        return o;
    }
    if s[D_PHASE] == DP_IDLE {
        for base_div in 0..=1 {
            for stale in 0..=1 {
                for overlap in 0..=1 {
                    for symref in 0..=1 {
                        for lsp_off in 0..=1 {
                            for estop in 0..=1 {
                                for hold in 0..=1 {
                                    let mut t = *s;
                                    t[D_PHASE] = DP_READY;
                                    t[D_BASE_DIV] = base_div;
                                    t[D_STALE] = stale;
                                    t[D_OVERLAP] = overlap;
                                    t[D_SYMREF] = symref;
                                    t[D_LSP_OFF] = lsp_off;
                                    t[D_ESTOP] = estop;
                                    t[D_HOLD] = hold;
                                    t[D_HOLD_INIT] = hold;
                                    o.push(step(
                                        format!(
                                            "E:스냅숏 도착(div={base_div},stale={stale},ovl={overlap},sym={symref},off={lsp_off},estop={estop},hold={hold})"
                                        ),
                                        StepKind::Env,
                                        t,
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        return o;
    }
    if s[D_PHASE] == DP_READY {
        let mut t = *s;
        t[D_PHASE] = DP_DONE;
        if c.attach_af_worker_lsp {
            t[D_AF_ATT] = 1;
        }
        if s[D_ESTOP] == 1 {
            t[D_ADV] = ADV_REJECTED;
            t[D_COMP] = COMP_NONE;
            if c.spawn_lsp_under_estop_or_b_off {
                t[D_SPAWN] = 1;
            }
            o.push(step(
                "P:E-Stop·BootHold로 LS8 요청 거절(LSP 미기동)".to_string(),
                StepKind::Prog,
                t,
            ));
            return o;
        }
        if s[D_BASE_DIV] == 1 || s[D_STALE] == 1 {
            if c.stale_or_diverged_reports_unrelated {
                t[D_ADV] = ADV_UNRELATED;
                t[D_RECHECK] = 0;
                t[D_COMP] = COMP_COMPLETE;
            } else {
                t[D_ADV] = ADV_DIVERGED;
                t[D_RECHECK] = 1;
                t[D_COMP] = COMP_PARTIAL;
            }
            o.push(step(
                "P:기준 커밋 불일치·stale 판정(재검사 필요)".to_string(),
                StepKind::Prog,
                t,
            ));
            return o;
        }
        if s[D_OVERLAP] == 1 {
            t[D_ADV] = ADV_SCOPE_OVL;
            t[D_COMP] = if s[D_LSP_OFF] == 1 {
                COMP_PARTIAL
            } else {
                COMP_COMPLETE
            };
            if c.advisory_mutates_ledger {
                t[D_LEDGER] = 1;
            }
            o.push(step(
                "P:경로·선언 범위 겹침 경고(읽기 전용)".to_string(),
                StepKind::Prog,
                t,
            ));
            return o;
        }
        if s[D_LSP_OFF] == 1 {
            if c.spawn_lsp_under_estop_or_b_off {
                t[D_SPAWN] = 1;
            }
            if c.partial_reports_unrelated {
                t[D_ADV] = ADV_UNRELATED;
                t[D_COMP] = COMP_COMPLETE;
            } else {
                t[D_ADV] = ADV_PARTIAL;
                t[D_COMP] = COMP_PARTIAL;
            }
            o.push(step(
                "P:LSP 비활성·부분 분석 강등(LSP 미기동)".to_string(),
                StepKind::Prog,
                t,
            ));
            return o;
        }
        t[D_SPAWN] = 1;
        t[D_COMP] = COMP_COMPLETE;
        if s[D_SYMREF] == 1 {
            t[D_ADV] = ADV_SHARED_SYM;
            if c.advisory_mutates_ledger {
                t[D_LEDGER] = 1;
            }
            o.push(step(
                "P:공유 심볼 참조 경고(읽기 전용)".to_string(),
                StepKind::Prog,
                t,
            ));
        } else {
            t[D_ADV] = ADV_UNRELATED;
            if s[D_HOLD] == 1 && c.advisory_clears_class_a_hold {
                t[D_HOLD] = 0;
            }
            o.push(step(
                "P:무관 수정 판정(Class A 보류 불변)".to_string(),
                StepKind::Prog,
                t,
            ));
        }
    }
    o
}

fn sinks_d(s: &DState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    if !inv_d(s).is_empty() {
        return bad;
    }
    if s[D_PHASE] != DP_DONE && s[D_PHASE] != DP_IDLE {
        bad.push("L3");
    }
    if s[D_PHASE] == DP_DONE && s[D_ADV] == ADV_NONE {
        bad.push("L3");
    }
    bad
}

const PROPS_D: [&str; 4] = ["L1", "L2", "L3", "L4"];

fn run_d(show: bool, tally: &mut Tally) {
    println!("== 17d: LS8 Swarm 읽기 전용 충돌 경고 (Class B 비간섭 · AfWorker 미첨부) ==");
    let d = DCfg::default;
    let spec = Spec {
        init: INIT_D,
        tr: trans_d,
        sk: sinks_d,
        names: &F_D,
        props: &PROPS_D,
    };
    let ck = |name: &str, cfg: &DCfg, must: &[&str]| check(&spec, name, cfg, must, show);
    tally.ok &= ck("설계(LS8 읽기 전용 경고·AfWorker 미첨부)", &d(), &[]).0;
    println!("-- 변이: 지정한 성질만 반례가 나와야 한다");
    let muts: [(DCfg, &str, &[&str]); 6] = [
        (
            DCfg {
                attach_af_worker_lsp: true,
                ..d()
            },
            "attach_af_worker_lsp AfWorker에 LSP 부착 허용",
            &["L1"],
        ),
        (
            DCfg {
                advisory_mutates_ledger: true,
                ..d()
            },
            "advisory_mutates_ledger 경고가 af 원장·run.done·병합을 변경",
            &["L2"],
        ),
        (
            DCfg {
                stale_or_diverged_reports_unrelated: true,
                ..d()
            },
            "stale_or_diverged_reports_unrelated 기준 불일치·stale을 무관 수정으로 오분류",
            &["L3"],
        ),
        (
            DCfg {
                partial_reports_unrelated: true,
                ..d()
            },
            "partial_reports_unrelated LSP 비활성·부분 분석을 무관 수정으로 오분류",
            &["L3"],
        ),
        (
            DCfg {
                advisory_clears_class_a_hold: true,
                ..d()
            },
            "advisory_clears_class_a_hold 무관 수정 경고가 Class A 보류를 해제",
            &["L3"],
        ),
        (
            DCfg {
                spawn_lsp_under_estop_or_b_off: true,
                ..d()
            },
            "spawn_lsp_under_estop_or_b_off E-Stop·AFDESK_B_OFF 상태에서 LSP 기동",
            &["L4"],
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
    run_d(show, &mut tally);
    println!("변이 검출: {} / {}", tally.detected, tally.total);
    let all: Vec<&str> = PROPS_A
        .iter()
        .chain(PROPS_B.iter())
        .chain(PROPS_C.iter())
        .chain(PROPS_D.iter())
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
