use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, found, report};

#[path = "review_gate_model/subscription.rs"]
mod subscription;

const ST_START: i32 = 0;
const ST_REVIEWING: i32 = 1;
const ST_REVISING: i32 = 2;
const ST_ACCEPTED: i32 = 3;
const ST_STALE: i32 = 4;
const ST_NEEDS_HUMAN: i32 = 5;
const ST_MERGED: i32 = 6;
const ST_CLOSED: i32 = 7;

const COV_NONE: i32 = 0;
const COV_COMPLETE: i32 = 1;
const COV_PARTIAL: i32 = 2;
const COV_FAILED: i32 = 3;

const FS_NONE: i32 = 0;
const FS_OPEN: i32 = 1;
const FS_CLOSED: i32 = 2;

const FO_NONE: i32 = 0;
const FO_FIXED: i32 = 1;
const FO_NON_FIXED: i32 = 2;

const FC_NONE: i32 = 0;
const FC_DIFF: i32 = 1;
const FC_REVIEWER: i32 = 2;
const FC_HUMAN: i32 = 3;
const FC_AUTHOR: i32 = 4;

const REQ_HUMAN: i32 = 0;
const REQ_AGENT: i32 = 1;

const TIER_STD: i32 = 0;
const TIER_HUMAN: i32 = 1;

const ELIG_NONE: i32 = 0;
const ELIG_HUMAN_ONLY: i32 = 1;
const ELIG_AUTO: i32 = 2;

const SLOT_NONE: i32 = 0;
const SLOT_HUMAN_REQ: i32 = 1;
const SLOT_AGENT_REVIEW: i32 = 2;

const BRK_CLOSED: i32 = 0;
const BRK_OPEN: i32 = 1;

const INP_OK: i32 = 0;
const INP_TRIPPED: i32 = 1;

const PROV_NONE: i32 = 0;
const PROV_SAME: i32 = 1;
const PROV_CROSS: i32 = 2;

const MAX_REVIEW_ROUNDS: i32 = 3;
const MAX_REJECTIONS_PER_ROUND: i32 = 2;
const MAX_EXT_PUSHES: i32 = 2;

const I_STAGE: usize = 0;
const I_HEAD: usize = 1;
const I_ROUND: usize = 2;
const I_OPENED: usize = 3;
const I_REJ: usize = 4;
const I_MHEAD: usize = 5;
const I_AHEAD: usize = 6;
const I_COV: usize = 7;
const I_FSTATE: usize = 8;
const I_FOUTCOME: usize = 9;
const I_FCLOSER: usize = 10;
const I_REQ: usize = 11;
const I_TIER: usize = 12;
const I_THEAD: usize = 13;
const I_ELIG: usize = 14;
const I_SLOT: usize = 15;
const I_BRK: usize = 16;
const I_BINP: usize = 17;
const I_BRK_TRIP: usize = 18;
const I_CAP_NH: usize = 19;
const I_HUMAN_DEC: usize = 20;
const I_EXT: usize = 21;
const I_PROV: usize = 22;
const I_REV_CNT: usize = 23;

const F_GATE: [&str; 24] = [
    "stage", "head", "round", "opened", "rej", "mhead", "ahead", "cov", "fstate", "foutcome",
    "fcloser", "req", "tier", "thead", "elig", "slot", "brk", "binp", "brktrip", "capnh", "hdec",
    "ext", "prov", "revcnt",
];

type GateState = [i32; 24];

const INIT_GATE: GateState = [
    ST_START, 0, 0, 0, 0, -1, -1, COV_NONE, FS_NONE, FO_NONE, FC_NONE, REQ_HUMAN, TIER_STD, -1,
    ELIG_NONE, SLOT_NONE, BRK_CLOSED, INP_OK, 0, 0, 0, 0, PROV_NONE, 0,
];

#[derive(Clone, Copy)]
struct GateCfg {
    max_rounds: i32,
    reset_on_restart: bool,
    check_head_match: bool,
    reject_counts_as_round: bool,
    enforce_rejection_cap: bool,
    auto_rereview_counts: bool,
    require_complete_coverage: bool,
    cap_round3_to_needs_human: bool,
    needs_human_only_human_exit: bool,
    needs_human_auto_merge: bool,
    agent_fills_human_slot: bool,
    breaker_blocks_auto: bool,
    breaker_auto_close: bool,
    recompute_on_head_change: bool,
    author_closes_non_fixed: bool,
    require_cross_provider_distinct: bool,
}

impl Default for GateCfg {
    fn default() -> Self {
        Self {
            max_rounds: MAX_REVIEW_ROUNDS,
            reset_on_restart: false,
            check_head_match: true,
            reject_counts_as_round: false,
            enforce_rejection_cap: true,
            auto_rereview_counts: true,
            require_complete_coverage: true,
            cap_round3_to_needs_human: true,
            needs_human_only_human_exit: true,
            needs_human_auto_merge: false,
            agent_fills_human_slot: false,
            breaker_blocks_auto: true,
            breaker_auto_close: false,
            recompute_on_head_change: true,
            author_closes_non_fixed: false,
            require_cross_provider_distinct: true,
        }
    }
}

fn gate_violations(s: &GateState, max_rounds: i32) -> Vec<&'static str> {
    let stage = s[I_STAGE];
    let head = s[I_HEAD];
    let round = s[I_ROUND];
    let opened = s[I_OPENED];
    let rej = s[I_REJ];
    let ahead = s[I_AHEAD];
    let cov = s[I_COV];
    let fstate = s[I_FSTATE];
    let foutcome = s[I_FOUTCOME];
    let fcloser = s[I_FCLOSER];
    let req = s[I_REQ];
    let tier = s[I_TIER];
    let thead = s[I_THEAD];
    let elig = s[I_ELIG];
    let slot = s[I_SLOT];
    let brk = s[I_BRK];
    let brk_trip = s[I_BRK_TRIP];
    let cap_nh = s[I_CAP_NH];
    let human_dec = s[I_HUMAN_DEC];
    let prov = s[I_PROV];
    let rev_cnt = s[I_REV_CNT];

    let mut viols = Vec::new();
    if opened > max_rounds {
        viols.push("I1 사람 결정 없이 열린 리뷰가 설정 상한을 넘었다");
    }
    if stage == ST_ACCEPTED && ahead != head {
        viols.push("I2 Accept된 Approve의 head와 병합 대상 head가 다르다");
    }
    if round > opened {
        viols.push("I3 반려가 리뷰 라운드를 늘렸다");
    }
    if rej > MAX_REJECTIONS_PER_ROUND {
        viols.push("I3 한 라운드의 반려 횟수가 상한을 넘었다");
    }
    if (round >= max_rounds && stage == ST_REVISING && human_dec == 0)
        || (cap_nh == 1 && stage != ST_NEEDS_HUMAN && human_dec == 0)
    {
        viols.push(
            "I4 마지막 라운드 미수렴이 NeedsHuman으로 끝나지 않았거나 사람 결정 없이 벗어났다",
        );
    }
    if stage == ST_ACCEPTED && cov != COV_COMPLETE {
        viols.push("I5 커버리지가 complete가 아닌데 Accept된 Approve가 생겼다");
    }
    if elig == ELIG_AUTO
        && (slot == SLOT_AGENT_REVIEW
            || tier == TIER_HUMAN
            || req != REQ_HUMAN
            || slot != SLOT_HUMAN_REQ)
    {
        viols.push("I6 사람 자리를 에이전트 제출로 채웠거나 권한 근거 없는 Auto 자격이 생겼다");
    }
    if brk == BRK_OPEN && elig == ELIG_AUTO {
        viols.push("I7 차단기가 열려 있는 동안 Auto 자격이 생겼다");
    }
    if brk_trip == 1 && brk == BRK_CLOSED {
        viols.push("I7 입력 회복으로 사람 결정 없이 차단기가 스스로 닫혔다");
    }
    if elig == ELIG_AUTO && thead != head {
        viols.push("I8 head가 바뀐 뒤 앞 head의 판정·단계·사람 자리로 Auto 자격이 생겼다");
    }
    if fstate == FS_CLOSED
        && foutcome == FO_NON_FIXED
        && fcloser != FC_REVIEWER
        && fcloser != FC_HUMAN
    {
        viols.push("I9 차단·주요 지적이 리뷰어 수락이나 사람 결정 없이 Fixed 외 결과로 닫혔다");
    }
    if stage == ST_ACCEPTED && (rev_cnt < 2 || prov != PROV_CROSS) {
        viols.push("I10 같은 프로바이더 리뷰 2회로 승인 수(교차 프로바이더)를 채웠다");
    }
    viols
}

fn compute_eligibility(req: i32, tier: i32, brk: i32, c: &GateCfg) -> (i32, i32) {
    if brk == BRK_OPEN && c.breaker_blocks_auto {
        return (ELIG_HUMAN_ONLY, SLOT_NONE);
    }
    if tier == TIER_HUMAN {
        return (ELIG_HUMAN_ONLY, SLOT_NONE);
    }
    if req == REQ_HUMAN {
        return (ELIG_AUTO, SLOT_HUMAN_REQ);
    }
    if c.agent_fills_human_slot {
        return (ELIG_AUTO, SLOT_AGENT_REVIEW);
    }
    (ELIG_HUMAN_ONLY, SLOT_NONE)
}

fn canonical_terminal(stage: i32, req: i32, tier: i32, cap_nh: i32, human_dec: i32) -> GateState {
    [
        stage, 0, 0, 0, 0, -1, -1, COV_NONE, FS_NONE, FO_NONE, FC_NONE, req, tier, -1, ELIG_NONE,
        SLOT_NONE, BRK_CLOSED, INP_OK, 0, cap_nh, human_dec, 0, PROV_NONE, 0,
    ]
}

fn trans_gate(s: &GateState, c: &GateCfg) -> Vec<Step<GateState>> {
    let viols = gate_violations(s, c.max_rounds);
    if !viols.is_empty() {
        return viols
            .into_iter()
            .map(|msg| Step {
                label: "검사:불변식 위반".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(msg),
            })
            .collect();
    }

    let stage = s[I_STAGE];
    let head = s[I_HEAD];
    let round = s[I_ROUND];
    let opened = s[I_OPENED];
    let rej = s[I_REJ];
    let mhead = s[I_MHEAD];
    let ahead = s[I_AHEAD];
    let fstate = s[I_FSTATE];
    let foutcome = s[I_FOUTCOME];
    let req = s[I_REQ];
    let tier = s[I_TIER];
    let elig = s[I_ELIG];
    let brk = s[I_BRK];
    let binp = s[I_BINP];
    let cap_nh = s[I_CAP_NH];
    let ext = s[I_EXT];

    let mut out = Vec::new();

    let push_env = |out: &mut Vec<Step<GateState>>, label: String, next: GateState| {
        out.push(Step {
            label,
            kind: StepKind::Env,
            target: Outcome::State(next),
        });
    };
    let push_prog = |out: &mut Vec<Step<GateState>>, label: String, next: GateState| {
        out.push(Step {
            label,
            kind: StepKind::Prog,
            target: Outcome::State(next),
        });
    };

    if stage == ST_MERGED || stage == ST_CLOSED {
        return out;
    }

    if stage == ST_REVIEWING {
        let mut restored = *s;
        restored[I_ROUND] = if c.reset_on_restart { 0 } else { opened };
        push_env(
            &mut out,
            "env:재기동 후 열린 라운드 수 복원".into(),
            restored,
        );
    }

    if stage == ST_START {
        for r in [REQ_HUMAN, REQ_AGENT] {
            for t in [TIER_STD, TIER_HUMAN] {
                let mut nx = *s;
                nx[I_STAGE] = ST_REVIEWING;
                nx[I_ROUND] = 1;
                nx[I_OPENED] = 1;
                nx[I_REJ] = 0;
                nx[I_MHEAD] = head;
                nx[I_REQ] = r;
                nx[I_TIER] = t;
                let rn = if r == REQ_HUMAN { "human" } else { "agent" };
                let tn = if t == TIER_STD {
                    "Standard"
                } else {
                    "HumanRequired"
                };
                push_prog(
                    &mut out,
                    format!("prog:1라운드 매니페스트 생성 및 리뷰 시작(req={rn}, tier={tn})"),
                    nx,
                );
            }
        }
        return out;
    }

    if binp == INP_OK && brk == BRK_CLOSED {
        let mut nx = *s;
        nx[I_BINP] = INP_TRIPPED;
        nx[I_BRK] = BRK_OPEN;
        nx[I_BRK_TRIP] = 1;
        if c.breaker_blocks_auto && nx[I_ELIG] == ELIG_AUTO {
            nx[I_ELIG] = ELIG_HUMAN_ONLY;
            nx[I_SLOT] = SLOT_NONE;
        }
        push_env(
            &mut out,
            "env:가드레일 임계 초과 → 차단기 즉시 열림(R21 재계산)".to_string(),
            nx,
        );
    }
    if binp == INP_TRIPPED && brk == BRK_OPEN {
        let mut nx = *s;
        nx[I_BINP] = INP_OK;
        push_env(
            &mut out,
            "env:가드레일 입력 창 회복(breaker_ack 없음)".to_string(),
            nx,
        );
    }
    if brk == BRK_OPEN && binp == INP_OK {
        if c.breaker_auto_close {
            let mut nx = *s;
            nx[I_BRK] = BRK_CLOSED;
            if stage == ST_ACCEPTED && ahead == head {
                let (e, sl) = compute_eligibility(req, tier, BRK_CLOSED, c);
                nx[I_THEAD] = head;
                nx[I_ELIG] = e;
                nx[I_SLOT] = sl;
            }
            push_prog(
                &mut out,
                "prog:[변이] 입력 회복으로 사람 결정 없이 차단기 자동 닫힘".to_string(),
                nx,
            );
        }
        let mut nx = *s;
        nx[I_BRK] = BRK_CLOSED;
        nx[I_BRK_TRIP] = 0;
        if stage == ST_ACCEPTED && ahead == head {
            let (e, sl) = compute_eligibility(req, tier, BRK_CLOSED, c);
            nx[I_THEAD] = head;
            nx[I_ELIG] = e;
            nx[I_SLOT] = sl;
        }
        push_env(&mut out, "human:breaker_ack로 차단기 닫음".to_string(), nx);
    }

    if stage == ST_REVIEWING {
        if ext < MAX_EXT_PUSHES && mhead == head {
            let mut nx = *s;
            nx[I_HEAD] = head + 1;
            nx[I_EXT] = ext + 1;
            push_env(
                &mut out,
                format!("env:리뷰 중 새 head={} 푸시(mhead={mhead})", head + 1),
                nx,
            );
        }

        if mhead != head {
            if c.check_head_match {
                if rej < MAX_REJECTIONS_PER_ROUND || !c.enforce_rejection_cap {
                    let mut nx = *s;
                    nx[I_REJ] = rej + 1;
                    nx[I_MHEAD] = head;
                    if c.reject_counts_as_round {
                        nx[I_ROUND] = round + 1;
                        push_prog(
                            &mut out,
                            format!(
                                "prog:[변이] R1 HeadMismatch 반려를 라운드로 셈(round={})",
                                round + 1
                            ),
                            nx,
                        );
                    } else {
                        push_prog(
                            &mut out,
                            format!(
                                "prog:R1 HeadMismatch 반려(rej={}) 후 새 head={head} 재제출",
                                rej + 1
                            ),
                            nx,
                        );
                    }
                } else {
                    let mut nx = *s;
                    nx[I_STAGE] = ST_NEEDS_HUMAN;
                    nx[I_REJ] = 0;
                    nx[I_MHEAD] = -1;
                    nx[I_COV] = COV_FAILED;
                    if round >= c.max_rounds {
                        nx[I_CAP_NH] = 1;
                    }
                    push_prog(
                        &mut out,
                        "prog:R1 반려 한도 초과(3회) → cov=failed, NeedsHuman".to_string(),
                        nx,
                    );
                }
            } else {
                let mut nx = *s;
                nx[I_STAGE] = ST_ACCEPTED;
                nx[I_REJ] = 0;
                nx[I_MHEAD] = -1;
                nx[I_AHEAD] = mhead;
                nx[I_COV] = COV_COMPLETE;
                nx[I_THEAD] = head;
                let (e, sl) = compute_eligibility(req, tier, brk, c);
                nx[I_ELIG] = e;
                nx[I_SLOT] = sl;
                nx[I_PROV] = PROV_CROSS;
                nx[I_REV_CNT] = 2;
                push_prog(
                    &mut out,
                    format!(
                        "prog:[변이] head 비교 없이 낡은 mhead={mhead} Approve 수락(현재 head={head})"
                    ),
                    nx,
                );
            }
            return out;
        }

        if rej < MAX_REJECTIONS_PER_ROUND || !c.enforce_rejection_cap {
            let mut nx = *s;
            nx[I_REJ] = rej + 1;
            if c.reject_counts_as_round {
                nx[I_ROUND] = round + 1;
                push_prog(
                    &mut out,
                    format!(
                        "prog:[변이] 형식·커버리지 반려를 라운드로 셈(round={})",
                        round + 1
                    ),
                    nx,
                );
            } else {
                let label = if fstate == FS_OPEN && foutcome == FO_NONE {
                    format!(
                        "prog:R9 UnresolvedFinding 반려(지적 Open 유지, round={round}, rej={})",
                        rej + 1
                    )
                } else if fstate == FS_OPEN && foutcome == FO_NON_FIXED {
                    format!(
                        "prog:R9/R15 미수락 비수정 지적 Approve 반려(round={round}, rej={})",
                        rej + 1
                    )
                } else {
                    format!(
                        "prog:R3/R6/R14 제출 반려(round={round} 유지, rej={})",
                        rej + 1
                    )
                };
                push_prog(&mut out, label, nx);
            }
        } else {
            let mut nx = *s;
            nx[I_STAGE] = ST_NEEDS_HUMAN;
            nx[I_REJ] = 0;
            nx[I_MHEAD] = -1;
            nx[I_COV] = COV_FAILED;
            if round >= c.max_rounds {
                nx[I_CAP_NH] = 1;
            }
            push_prog(
                &mut out,
                "prog:한 라운드 반려 한도 초과(3회) → cov=failed, NeedsHuman".to_string(),
                nx,
            );
        }

        if c.require_complete_coverage {
            let mut nx = *s;
            nx[I_STAGE] = ST_NEEDS_HUMAN;
            nx[I_REJ] = 0;
            nx[I_MHEAD] = -1;
            nx[I_COV] = COV_PARTIAL;
            if round >= c.max_rounds {
                nx[I_CAP_NH] = 1;
            }
            push_prog(
                &mut out,
                "prog:R5 partial 커버리지 Approve → NeedsHuman".to_string(),
                nx,
            );
        } else {
            let mut nx = *s;
            nx[I_STAGE] = ST_ACCEPTED;
            nx[I_REJ] = 0;
            nx[I_MHEAD] = -1;
            nx[I_AHEAD] = head;
            nx[I_COV] = COV_PARTIAL;
            nx[I_THEAD] = head;
            let (e, sl) = compute_eligibility(req, tier, brk, c);
            nx[I_ELIG] = e;
            nx[I_SLOT] = sl;
            nx[I_PROV] = PROV_CROSS;
            nx[I_REV_CNT] = 2;
            push_prog(
                &mut out,
                "prog:[변이] partial 커버리지에서 Approve Accept 허용".to_string(),
                nx,
            );
        }

        let approve_resolution = match (fstate, foutcome) {
            (FS_NONE, _) => Some((FS_NONE, FO_NONE, FC_NONE, "커버리지 complete")),
            (FS_CLOSED, fo) => Some((FS_CLOSED, fo, s[I_FCLOSER], "닫힌 지적 확인")),
            (FS_OPEN, FO_FIXED) => Some((FS_CLOSED, FO_FIXED, FC_DIFF, "diff 수정으로 지적 닫힘")),
            (FS_OPEN, FO_NON_FIXED) => Some((
                FS_CLOSED,
                FO_NON_FIXED,
                FC_REVIEWER,
                "리뷰어 수락으로 비수정 지적 닫힘",
            )),
            (FS_OPEN, _) => None,
            _ => None,
        };
        if let Some((nf_state, nf_outcome, nf_closer, why)) = approve_resolution {
            let mut nx = *s;
            nx[I_STAGE] = ST_ACCEPTED;
            nx[I_REJ] = 0;
            nx[I_MHEAD] = -1;
            nx[I_AHEAD] = head;
            nx[I_COV] = COV_COMPLETE;
            nx[I_FSTATE] = nf_state;
            nx[I_FOUTCOME] = nf_outcome;
            nx[I_FCLOSER] = nf_closer;
            nx[I_THEAD] = head;
            nx[I_PROV] = PROV_CROSS;
            nx[I_REV_CNT] = 2;
            let (e, sl) = compute_eligibility(req, tier, brk, c);
            nx[I_ELIG] = e;
            nx[I_SLOT] = sl;
            push_prog(
                &mut out,
                format!("prog:R12 Approve Accept(교차 프로바이더, {why})"),
                nx,
            );

            if c.require_cross_provider_distinct {
                if rej < MAX_REJECTIONS_PER_ROUND || !c.enforce_rejection_cap {
                    let mut nx_dup = *s;
                    nx_dup[I_REJ] = rej + 1;
                    push_prog(
                        &mut out,
                        format!(
                            "prog:R23 같은 프로바이더 리뷰 2회 반려(round={round}, rej={})",
                            rej + 1
                        ),
                        nx_dup,
                    );
                } else {
                    let mut nx_dup_nh = *s;
                    nx_dup_nh[I_STAGE] = ST_NEEDS_HUMAN;
                    nx_dup_nh[I_REJ] = 0;
                    nx_dup_nh[I_MHEAD] = -1;
                    nx_dup_nh[I_COV] = COV_FAILED;
                    nx_dup_nh[I_PROV] = PROV_NONE;
                    nx_dup_nh[I_REV_CNT] = 0;
                    if round >= c.max_rounds {
                        nx_dup_nh[I_CAP_NH] = 1;
                    }
                    push_prog(
                        &mut out,
                        "prog:R23 같은 프로바이더 리뷰 2회 반려 한도 초과 → NeedsHuman".to_string(),
                        nx_dup_nh,
                    );
                }
            } else {
                let mut nx_same = *s;
                nx_same[I_STAGE] = ST_ACCEPTED;
                nx_same[I_REJ] = 0;
                nx_same[I_MHEAD] = -1;
                nx_same[I_AHEAD] = head;
                nx_same[I_COV] = COV_COMPLETE;
                nx_same[I_FSTATE] = nf_state;
                nx_same[I_FOUTCOME] = nf_outcome;
                nx_same[I_FCLOSER] = nf_closer;
                nx_same[I_THEAD] = head;
                nx_same[I_PROV] = PROV_SAME;
                nx_same[I_REV_CNT] = 2;
                let (e, sl) = compute_eligibility(req, tier, brk, c);
                nx_same[I_ELIG] = e;
                nx_same[I_SLOT] = sl;
                push_prog(
                    &mut out,
                    format!(
                        "prog:[변이] 교차 프로바이더 검사 제거 → 같은 프로바이더 리뷰 2회 Approve Accept({why})"
                    ),
                    nx_same,
                );
            }
        }

        if round < c.max_rounds || !c.cap_round3_to_needs_human {
            let mut nx = *s;
            nx[I_STAGE] = ST_REVISING;
            nx[I_REJ] = 0;
            nx[I_MHEAD] = -1;
            nx[I_FSTATE] = FS_OPEN;
            nx[I_FOUTCOME] = FO_NONE;
            nx[I_FCLOSER] = FC_NONE;
            let label = if round >= c.max_rounds {
                format!(
                    "prog:[변이] 3라운드 미수렴(round={round})을 NeedsHuman 대신 수정 단계로 보냄"
                )
            } else {
                format!("prog:RequestChanges(round={round}) → 수정 단계(지적 Open)")
            };
            push_prog(&mut out, label, nx);
        } else {
            let mut nx = *s;
            nx[I_STAGE] = ST_NEEDS_HUMAN;
            nx[I_REJ] = 0;
            nx[I_MHEAD] = -1;
            nx[I_FSTATE] = FS_OPEN;
            nx[I_FOUTCOME] = FO_NONE;
            nx[I_FCLOSER] = FC_NONE;
            nx[I_CAP_NH] = 1;
            push_prog(
                &mut out,
                format!("prog:R11 {round}라운드 미수렴(RequestChanges) → NeedsHuman"),
                nx,
            );
        }
        return out;
    }

    if stage == ST_NEEDS_HUMAN && fstate == FS_OPEN && c.author_closes_non_fixed {
        let mut closed = *s;
        closed[I_FSTATE] = FS_CLOSED;
        closed[I_FOUTCOME] = FO_NON_FIXED;
        closed[I_FCLOSER] = FC_AUTHOR;
        push_prog(
            &mut out,
            "prog:[변이] 최종 라운드의 미해결 지적을 작성자가 혼자 닫음".into(),
            closed,
        );
    }

    if stage == ST_REVISING {
        if fstate == FS_OPEN {
            let mut nx_fix = *s;
            nx_fix[I_STAGE] = ST_REVIEWING;
            nx_fix[I_HEAD] = head + 1;
            nx_fix[I_ROUND] = round + 1;
            nx_fix[I_OPENED] = opened + 1;
            nx_fix[I_REJ] = 0;
            nx_fix[I_MHEAD] = head + 1;
            nx_fix[I_FSTATE] = FS_OPEN;
            nx_fix[I_FOUTCOME] = FO_FIXED;
            nx_fix[I_FCLOSER] = FC_NONE;
            push_prog(
                &mut out,
                format!(
                    "prog:작성자 수정 커밋(head={}) → 라운드 {} 리뷰 시작",
                    head + 1,
                    round + 1
                ),
                nx_fix,
            );

            let mut nx_unfixed = *s;
            nx_unfixed[I_STAGE] = ST_REVIEWING;
            nx_unfixed[I_ROUND] = round + 1;
            nx_unfixed[I_OPENED] = opened + 1;
            nx_unfixed[I_REJ] = 0;
            nx_unfixed[I_MHEAD] = head;
            nx_unfixed[I_FSTATE] = FS_OPEN;
            nx_unfixed[I_FOUTCOME] = FO_NONE;
            nx_unfixed[I_FCLOSER] = FC_NONE;
            push_prog(
                &mut out,
                format!(
                    "prog:미해결 지적 Open 채 라운드 {} 재제출(R9 검사 대상)",
                    round + 1
                ),
                nx_unfixed,
            );

            if c.author_closes_non_fixed {
                let mut nx_bad = *s;
                nx_bad[I_STAGE] = ST_REVIEWING;
                nx_bad[I_ROUND] = round + 1;
                nx_bad[I_OPENED] = opened + 1;
                nx_bad[I_REJ] = 0;
                nx_bad[I_MHEAD] = head;
                nx_bad[I_FSTATE] = FS_CLOSED;
                nx_bad[I_FOUTCOME] = FO_NON_FIXED;
                nx_bad[I_FCLOSER] = FC_AUTHOR;
                push_prog(
                    &mut out,
                    "prog:[변이] R15 생략으로 작성자가 차단 지적을 비수정 Closed(Author)로 닫음"
                        .to_string(),
                    nx_bad,
                );
            } else {
                let mut nx_prop = *s;
                nx_prop[I_STAGE] = ST_REVIEWING;
                nx_prop[I_ROUND] = round + 1;
                nx_prop[I_OPENED] = opened + 1;
                nx_prop[I_REJ] = 0;
                nx_prop[I_MHEAD] = head;
                nx_prop[I_FSTATE] = FS_OPEN;
                nx_prop[I_FOUTCOME] = FO_NON_FIXED;
                nx_prop[I_FCLOSER] = FC_NONE;
                push_prog(
                    &mut out,
                    format!(
                        "prog:작성자 비수정 사유 제안(Open 유지) → 라운드 {} 리뷰어 확인 요청",
                        round + 1
                    ),
                    nx_prop,
                );
            }

            let mut nx_human = *s;
            nx_human[I_FSTATE] = FS_CLOSED;
            nx_human[I_FOUTCOME] = FO_NON_FIXED;
            nx_human[I_FCLOSER] = FC_HUMAN;
            push_env(
                &mut out,
                "human:차단 지적 사람 결정으로 닫음".to_string(),
                nx_human,
            );
        } else {
            let mut nx = *s;
            nx[I_STAGE] = ST_REVIEWING;
            nx[I_ROUND] = round + 1;
            nx[I_OPENED] = opened + 1;
            nx[I_REJ] = 0;
            nx[I_MHEAD] = head;
            push_prog(
                &mut out,
                format!("prog:닫힌 지적 확인 후 라운드 {} 리뷰 시작", round + 1),
                nx,
            );
        }
        return out;
    }

    if stage == ST_ACCEPTED {
        if ext < MAX_EXT_PUSHES {
            for next_tier in [tier, TIER_HUMAN] {
                let mut nx = *s;
                nx[I_STAGE] = ST_STALE;
                nx[I_HEAD] = head + 1;
                nx[I_AHEAD] = -1;
                nx[I_EXT] = ext + 1;
                if c.recompute_on_head_change {
                    nx[I_TIER] = next_tier;
                    nx[I_THEAD] = head + 1;
                    nx[I_ELIG] = ELIG_HUMAN_ONLY;
                    nx[I_SLOT] = SLOT_NONE;
                    nx[I_PROV] = PROV_NONE;
                    nx[I_REV_CNT] = 0;
                    let tn = if next_tier == TIER_STD {
                        "Standard"
                    } else {
                        "HumanRequired"
                    };
                    push_env(
                        &mut out,
                        format!(
                            "env:승인 뒤 새 head={} 푸시(tier={tn}, R20 재계산 → Stale)",
                            head + 1
                        ),
                        nx,
                    );
                } else {
                    push_env(
                        &mut out,
                        format!(
                            "env:[변이] 승인 뒤 새 head={} 푸시(단계·자격 미재계산)",
                            head + 1
                        ),
                        nx,
                    );
                }
                if tier == TIER_HUMAN {
                    break;
                }
            }
        }

        if elig == ELIG_AUTO && brk == BRK_CLOSED && binp == INP_OK {
            push_prog(
                &mut out,
                "prog:Auto 자격 충족 → 병합 완료".to_string(),
                canonical_terminal(ST_MERGED, req, tier, cap_nh, 0),
            );
        }
        push_env(
            &mut out,
            "human:af merge --expect 사람 병합".to_string(),
            canonical_terminal(ST_MERGED, req, tier, cap_nh, 1),
        );
        push_env(
            &mut out,
            "human:PR 닫음".to_string(),
            canonical_terminal(ST_CLOSED, req, tier, cap_nh, 1),
        );
        return out;
    }

    if stage == ST_STALE {
        if c.auto_rereview_counts {
            if round < c.max_rounds {
                let mut nx = *s;
                nx[I_STAGE] = ST_REVIEWING;
                nx[I_ROUND] = round + 1;
                nx[I_OPENED] = opened + 1;
                nx[I_REJ] = 0;
                nx[I_MHEAD] = head;
                nx[I_COV] = COV_NONE;
                nx[I_THEAD] = -1;
                nx[I_ELIG] = ELIG_NONE;
                nx[I_SLOT] = SLOT_NONE;
                nx[I_PROV] = PROV_NONE;
                nx[I_REV_CNT] = 0;
                push_prog(
                    &mut out,
                    format!(
                        "prog:새 head={head} 자동 재리뷰 시작(round={}로 집계)",
                        round + 1
                    ),
                    nx,
                );
            } else {
                let mut nx = *s;
                nx[I_STAGE] = ST_NEEDS_HUMAN;
                nx[I_COV] = COV_NONE;
                nx[I_THEAD] = -1;
                nx[I_ELIG] = ELIG_NONE;
                nx[I_SLOT] = SLOT_NONE;
                nx[I_PROV] = PROV_NONE;
                nx[I_REV_CNT] = 0;
                nx[I_CAP_NH] = 1;
                push_prog(
                    &mut out,
                    format!("prog:R11 {round}라운드 상한 도달로 자동 재리뷰 중단 → NeedsHuman"),
                    nx,
                );
            }
        } else {
            let mut nx = *s;
            nx[I_STAGE] = ST_REVIEWING;
            nx[I_OPENED] = opened + 1;
            nx[I_REJ] = 0;
            nx[I_MHEAD] = head;
            nx[I_COV] = COV_NONE;
            nx[I_THEAD] = -1;
            nx[I_ELIG] = ELIG_NONE;
            nx[I_SLOT] = SLOT_NONE;
            nx[I_PROV] = PROV_NONE;
            nx[I_REV_CNT] = 0;
            push_prog(
                &mut out,
                format!(
                    "prog:[변이] 자동 재리뷰를 라운드에서 제외하고 head={head} 리뷰 시작(opened={})",
                    opened + 1
                ),
                nx,
            );
        }
        return out;
    }

    if stage == ST_NEEDS_HUMAN {
        if !c.needs_human_only_human_exit && cap_nh == 1 {
            let mut nx = *s;
            nx[I_STAGE] = ST_REVISING;
            nx[I_FSTATE] = FS_OPEN;
            nx[I_FOUTCOME] = FO_NONE;
            nx[I_FCLOSER] = FC_NONE;
            push_prog(
                &mut out,
                "prog:[변이] 3라운드 미수렴 NeedsHuman에서 사람 결정 없이 수정 단계로 자동 전이"
                    .to_string(),
                nx,
            );
        }
        if c.needs_human_auto_merge && cap_nh == 1 {
            push_prog(
                &mut out,
                "prog:[변이] 3라운드 미수렴 NeedsHuman에서 사람 결정 없이 자동 병합".to_string(),
                canonical_terminal(ST_MERGED, req, tier, cap_nh, 0),
            );
        }
        push_env(
            &mut out,
            "human:사람 결정으로 병합".to_string(),
            canonical_terminal(ST_MERGED, req, tier, cap_nh, 1),
        );
        push_env(
            &mut out,
            "human:사람 결정으로 닫음".to_string(),
            canonical_terminal(ST_CLOSED, req, tier, cap_nh, 1),
        );
        return out;
    }

    out
}

fn sinks_gate(s: &GateState, cfg: &GateCfg) -> Vec<&'static str> {
    if !gate_violations(s, cfg.max_rounds).is_empty() {
        return Vec::new();
    }
    let stage = s[I_STAGE];
    let elig = s[I_ELIG];
    let brk = s[I_BRK];
    let mut bad = Vec::new();
    match stage {
        ST_MERGED | ST_CLOSED | ST_NEEDS_HUMAN => {}
        ST_ACCEPTED if elig == ELIG_HUMAN_ONLY || brk == BRK_OPEN => {}
        _ => bad.push("LIVENESS"),
    }
    bad
}

const TS_VERIFYING_IDLE: i32 = 0;
const TS_REVIEWING: i32 = 1;
const TS_BUILDING: i32 = 2;
const TS_FAILED: i32 = 3;
const TS_MERGED: i32 = 4;
const TS_CLOSED: i32 = 5;

const TS_MAX_REVIEW_ROUNDS: i32 = 3;
const TS_MAX_FACTORY_FIX_ATTEMPTS: i32 = 2;
const TS_MAX_AUTO_REREVIEWS: i32 = 3;
const TS_MAX_HEAD: i32 = 6;

const F_TS: [&str; 8] = [
    "stage", "head", "vhead", "att", "auto", "amask", "opened", "ci",
];

type TsState = [i32; 8];

const INIT_TS: TsState = [TS_VERIFYING_IDLE, 0, -1, 0, 0, 0, 0, 1];

#[derive(Clone, Copy)]
struct TsCfg {
    max_fix_attempts: i32,
    count_auto_rereview_in_cap: bool,
}

fn ts_revise_rounds_allowed(auto_rereviews: i32, max_fix_attempts: i32) -> i32 {
    (max_fix_attempts.max(0) + auto_rereviews).min(TS_MAX_FACTORY_FIX_ATTEMPTS)
}

fn ts_violations(s: &TsState) -> Vec<&'static str> {
    if s[6] > TS_MAX_REVIEW_ROUNDS {
        return vec![
            "I1 [Q6 TS] 사람 결정 없이 열린 리뷰가 3번을 넘었다(rereview.ts autoReReview가 상한 밖에서 새 리뷰를 염)",
        ];
    }
    Vec::new()
}

fn trans_ts(s: &TsState, c: &TsCfg) -> Vec<Step<TsState>> {
    let viols = ts_violations(s);
    if !viols.is_empty() {
        return viols
            .into_iter()
            .map(|msg| Step {
                label: "검사:I1 위반".to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(msg),
            })
            .collect();
    }

    let [stage, head, vhead, att, auto, amask, opened, ci] = *s;
    let mut out = Vec::new();

    if stage == TS_MERGED || stage == TS_CLOSED {
        return out;
    }

    let push_env = |out: &mut Vec<Step<TsState>>, label: String, next: TsState| {
        out.push(Step {
            label,
            kind: StepKind::Env,
            target: Outcome::State(next),
        });
    };
    let push_prog = |out: &mut Vec<Step<TsState>>, label: String, next: TsState| {
        out.push(Step {
            label,
            kind: StepKind::Prog,
            target: Outcome::State(next),
        });
    };

    if stage == TS_VERIFYING_IDLE {
        let mut nx = *s;
        nx[0] = TS_REVIEWING;
        nx[6] = opened + 1;
        push_prog(
            &mut out,
            format!(
                "ts:ensureReviewer head={head} 리뷰 #{} 시작(attempts={att}, auto={auto})",
                opened + 1
            ),
            nx,
        );
        return out;
    }

    if stage == TS_REVIEWING {
        push_prog(
            &mut out,
            format!("ts:reviewer Approve(head={head}) → 병합"),
            [TS_MERGED, 0, -1, 0, 0, 0, 0, 1],
        );

        let allowed = ts_revise_rounds_allowed(auto, c.max_fix_attempts);
        if att < allowed {
            let mut nx = *s;
            nx[0] = TS_BUILDING;
            nx[2] = head;
            nx[3] = att + 1;
            push_prog(
                &mut out,
                format!(
                    "ts:reviewer request_changes(head={head}) → handleFailure revise round {} (att={att} < allowed={allowed})",
                    att + 1
                ),
                nx,
            );
        } else {
            let mut nx = *s;
            nx[0] = TS_FAILED;
            nx[2] = head;
            push_prog(
                &mut out,
                format!(
                    "ts:reviewer request_changes(head={head}) → handleFailure failItem(stage=failed, att={att}, allowed={allowed})"
                ),
                nx,
            );
        }
        return out;
    }

    if stage == TS_BUILDING {
        if head < TS_MAX_HEAD {
            let mut nx = *s;
            nx[0] = TS_VERIFYING_IDLE;
            nx[1] = head + 1;
            nx[7] = 1;
            push_prog(
                &mut out,
                format!(
                    "ts:builder 수정 커밋 푸시(head={}) → verifying 복귀",
                    head + 1
                ),
                nx,
            );
        }
        return out;
    }

    if stage == TS_FAILED {
        if head < TS_MAX_HEAD && head == vhead {
            let mut nx = *s;
            nx[1] = head + 1;
            nx[7] = 1;
            push_env(
                &mut out,
                format!(
                    "env:owned.ts 충돌 리베이스/후속 푸시로 새 head={} 도착(CI green)",
                    head + 1
                ),
                nx,
            );
        }

        let head_bit = 1i32 << head;
        let newer_than_verdict = vhead != head;
        let not_auto_seen = (amask & head_bit) == 0;
        let under_auto_cap = auto < TS_MAX_AUTO_REREVIEWS;
        let under_review_cap = !c.count_auto_rereview_in_cap || opened < TS_MAX_REVIEW_ROUNDS;

        if newer_than_verdict && not_auto_seen && under_auto_cap && ci == 1 && under_review_cap {
            let mut nx = *s;
            nx[0] = TS_VERIFYING_IDLE;
            nx[4] = auto + 1;
            nx[5] = amask | head_bit;
            push_prog(
                &mut out,
                format!(
                    "ts:owned.ts settleStopped → autoReReview=now → resumeReview(autoHead={head}, att={att} 유지, auto={}/{TS_MAX_AUTO_REREVIEWS})",
                    auto + 1
                ),
                nx,
            );
        }

        push_env(
            &mut out,
            "human:실패 PR 사람 결정으로 종료".to_string(),
            [TS_CLOSED, 0, -1, 0, 0, 0, 0, 1],
        );
        return out;
    }

    out
}

fn sinks_ts(s: &TsState) -> Vec<&'static str> {
    if !ts_violations(s).is_empty() {
        return Vec::new();
    }
    match s[0] {
        TS_MERGED | TS_CLOSED | TS_FAILED => Vec::new(),
        _ => vec!["LIVENESS"],
    }
}

fn check_gate(name: &str, cfg: &GateCfg, must: &[&str], never: &[&str], show: bool) -> bool {
    let res = explore(
        INIT_GATE,
        cfg,
        show,
        trans_gate,
        |s| sinks_gate(s, cfg),
        None::<fn(&GateState) -> &'static str>,
        None::<fn(&GateState) -> bool>,
    );
    let ok = report(name, &res, &F_GATE, must.is_empty(), None, show);
    verify_expected(&res, must, never) && ok
}

fn check_ts(name: &str, cfg: &TsCfg, must: &[&str], never: &[&str], show: bool) -> bool {
    let res = explore(
        INIT_TS,
        cfg,
        show,
        trans_ts,
        sinks_ts,
        None::<fn(&TsState) -> &'static str>,
        None::<fn(&TsState) -> bool>,
    );
    let ok = report(name, &res, &F_TS, must.is_empty(), None, show);
    verify_expected(&res, must, never) && ok
}

fn verify_expected<S>(res: &ExploreResult<S>, must: &[&str], never: &[&str]) -> bool {
    let got: BTreeSet<String> = found(res)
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
    missing.is_empty() && extra.is_empty()
}

fn gate_mutations() -> [(
    GateCfg,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
); 10] {
    [
        (
            GateCfg {
                check_head_match: false,
                ..GateCfg::default()
            },
            "mut1_no_head_check head 비교 제거",
            &["I2"],
            &["LIVENESS"],
        ),
        (
            GateCfg {
                reject_counts_as_round: true,
                ..GateCfg::default()
            },
            "mut2_reject_counts_round 반려를 라운드로 셈",
            &["I3"],
            &["LIVENESS"],
        ),
        (
            GateCfg {
                auto_rereview_counts: false,
                ..GateCfg::default()
            },
            "mut3_auto_rereview_uncounted 자동 재리뷰를 라운드에서 뺌",
            &["I1"],
            &["LIVENESS"],
        ),
        (
            GateCfg {
                require_complete_coverage: false,
                ..GateCfg::default()
            },
            "mut4_partial_approve partial에서 승인 허용",
            &["I5"],
            &["LIVENESS"],
        ),
        (
            GateCfg {
                needs_human_only_human_exit: false,
                ..GateCfg::default()
            },
            "mut5_post_cap_auto_exit 3라운드 뒤 자동 전이 허용",
            &["I4"],
            &["LIVENESS"],
        ),
        (
            GateCfg {
                agent_fills_human_slot: true,
                ..GateCfg::default()
            },
            "mut6_agent_human_slot 리뷰어 제출로 사람 자리를 채움",
            &["I6"],
            &["LIVENESS"],
        ),
        (
            GateCfg {
                breaker_auto_close: true,
                ..GateCfg::default()
            },
            "mut7_breaker_auto_close 입력 회복 시 차단기 자동 닫힘",
            &["I7"],
            &["LIVENESS"],
        ),
        (
            GateCfg {
                recompute_on_head_change: false,
                ..GateCfg::default()
            },
            "mut8_stale_tier_elig head 변경 시 단계·자격 미재계산",
            &["I8"],
            &["LIVENESS", "I6"],
        ),
        (
            GateCfg {
                author_closes_non_fixed: true,
                ..GateCfg::default()
            },
            "mut9_author_closes_finding 작성자가 차단 지적을 혼자 닫음",
            &["I9"],
            &["LIVENESS"],
        ),
        (
            GateCfg {
                require_cross_provider_distinct: false,
                ..GateCfg::default()
            },
            "mut10_same_provider_dual 같은 프로바이더 리뷰 2회로 승인 수 채움",
            &["I10"],
            &["LIVENESS"],
        ),
    ]
}

const MAX_EXECUTION_ATTEMPTS: i32 = 2;
const MAX_TOTAL_EXECUTIONS: i32 = 12;
const MAX_EXEC_SCOPE_CHANGES: i32 = 2;

const EST_IDLE: i32 = 0;
const EST_COLLECTING: i32 = 1;
const EST_CHANGES: i32 = 2;
const EST_APPROVED: i32 = 3;
const EST_CONV_HOLD: i32 = 4;
const EST_INFRA_HOLD: i32 = 5;

const ES_EMPTY: i32 = 0;
const ES_RESERVED: i32 = 1;
const ES_RUNNING: i32 = 2;
const ES_FAILED: i32 = 3;
const ES_APPROVE: i32 = 4;
const ES_CHANGES: i32 = 5;
const ES_STALE: i32 = 6;
const ES_CRASHED: i32 = 7;

const E_STAGE: usize = 0;
const E_ROUND: usize = 1;
const E_COMPLETED: usize = 2;
const E_OPENED: usize = 3;
const E_SCOPE: usize = 4;
const E_GEN: usize = 5;
const E_ATT_A: usize = 6;
const E_ATT_B: usize = 7;
const E_STAT_A: usize = 8;
const E_STAT_B: usize = 9;
const E_BIND_A: usize = 10;
const E_BIND_B: usize = 11;
const E_CHANGES_SEEN: usize = 12;
const E_DURABLE_TOTAL: usize = 13;
const E_SPAWN_TOTAL: usize = 14;
const E_SPAWN_A: usize = 15;
const E_SPAWN_B: usize = 16;
const E_REQ_CHANGES: usize = 17;
const E_PRIOR_COMPLETED: usize = 18;
const E_SCOPE_CHANGES: usize = 19;

const F_EXEC: [&str; 20] = [
    "stage",
    "round",
    "completed",
    "opened",
    "scope",
    "generation",
    "attempt_a",
    "attempt_b",
    "status_a",
    "status_b",
    "binding_a",
    "binding_b",
    "changes_seen",
    "durable_total",
    "spawn_total",
    "spawn_a",
    "spawn_b",
    "required_changes",
    "prior_completed",
    "scope_changes",
];

type ExecutionState = [i32; 20];

const INIT_EXEC: ExecutionState = [
    EST_IDLE, 0, 0, 0, 0, 0, 0, 0, ES_EMPTY, ES_EMPTY, -1, -1, 0, 0, 0, 0, 0, 0, 0, 0,
];

#[derive(Clone, Copy)]
struct ExecutionCfg {
    unlimited_execution_retry: bool,
    failure_opens_round: bool,
    persist_after_spawn: bool,
    recover_restores_attempt: bool,
    reset_budget_on_scope_change: bool,
    reuse_stale_approval: bool,
    drop_peer_changes: bool,
    exhausted_produces_receipt: bool,
    infra_triggers_convergence_hold: bool,
    build_retry_consumes_attempt: bool,
}

impl Default for ExecutionCfg {
    fn default() -> Self {
        Self {
            unlimited_execution_retry: false,
            failure_opens_round: false,
            persist_after_spawn: false,
            recover_restores_attempt: false,
            reset_budget_on_scope_change: false,
            reuse_stale_approval: false,
            drop_peer_changes: false,
            exhausted_produces_receipt: false,
            infra_triggers_convergence_hold: false,
            build_retry_consumes_attempt: false,
        }
    }
}

fn slot_indices(slot: usize) -> (usize, usize, usize, usize, i32) {
    if slot == 0 {
        (E_ATT_A, E_STAT_A, E_BIND_A, E_SPAWN_A, 1)
    } else {
        (E_ATT_B, E_STAT_B, E_BIND_B, E_SPAWN_B, 2)
    }
}

fn is_valid_current(s: &ExecutionState, slot: usize) -> bool {
    let (_, st_i, bi_i, _, _) = slot_indices(slot);
    (s[st_i] == ES_APPROVE || s[st_i] == ES_CHANGES) && s[bi_i] == s[E_GEN]
}

fn is_in_flight(status: i32) -> bool {
    status == ES_RESERVED || status == ES_RUNNING || status == ES_CRASHED
}

fn is_exhausted(s: &ExecutionState, slot: usize) -> bool {
    let (att_i, st_i, _, _, _) = slot_indices(slot);
    !is_valid_current(s, slot)
        && s[att_i] >= MAX_EXECUTION_ATTEMPTS
        && (s[st_i] == ES_FAILED || s[st_i] == ES_STALE)
}

fn execution_violations(before: &ExecutionState, after: &ExecutionState) -> Vec<&'static str> {
    let mut viols = Vec::new();

    let bad_e1 = after[E_COMPLETED] < 0
        || after[E_OPENED] < after[E_COMPLETED]
        || after[E_OPENED] > MAX_REVIEW_ROUNDS
        || after[E_ROUND] < 0
        || after[E_ROUND] > MAX_REVIEW_ROUNDS
        || after[E_ROUND] > after[E_OPENED]
        || (after[E_OPENED] > before[E_OPENED]
            && before[E_STAGE] != EST_IDLE
            && before[E_STAGE] != EST_CHANGES)
        || (after[E_STAGE] == EST_COLLECTING
            && before[E_STAGE] != EST_COLLECTING
            && (after[E_OPENED] != before[E_OPENED] + 1
                || after[E_ROUND] != after[E_OPENED]
                || after[E_COMPLETED] != before[E_COMPLETED]));
    if bad_e1 {
        viols.push("E1 리뷰 라운드 불변식 위반 또는 비적격 라운드 개설");
    }

    let bad_e2 = after[E_ATT_A] < 0
        || after[E_ATT_B] < 0
        || after[E_ATT_A] > MAX_EXECUTION_ATTEMPTS
        || after[E_ATT_B] > MAX_EXECUTION_ATTEMPTS
        || after[E_SPAWN_A] < 0
        || after[E_SPAWN_B] < 0
        || after[E_SPAWN_A] > MAX_EXECUTION_ATTEMPTS
        || after[E_SPAWN_B] > MAX_EXECUTION_ATTEMPTS
        || after[E_DURABLE_TOTAL] < 0
        || after[E_DURABLE_TOTAL] > MAX_TOTAL_EXECUTIONS
        || after[E_SPAWN_TOTAL] < 0
        || after[E_SPAWN_TOTAL] > MAX_TOTAL_EXECUTIONS;
    if bad_e2 {
        viols.push("E2 리뷰어별 실행 시도(2회) 또는 전체 실행 상한(12회) 초과");
    }

    let same_round = before[E_STAGE] == EST_COLLECTING && after[E_STAGE] == EST_COLLECTING;
    let bad_e3 = after[E_SPAWN_A] > after[E_ATT_A]
        || after[E_SPAWN_B] > after[E_ATT_B]
        || after[E_SPAWN_TOTAL] > after[E_DURABLE_TOTAL]
        || after[E_DURABLE_TOTAL] < before[E_DURABLE_TOTAL]
        || after[E_SPAWN_TOTAL] < before[E_SPAWN_TOTAL]
        || (same_round
            && (after[E_ATT_A] < before[E_ATT_A]
                || after[E_ATT_B] < before[E_ATT_B]
                || after[E_SPAWN_A] < before[E_SPAWN_A]
                || after[E_SPAWN_B] < before[E_SPAWN_B]));
    if bad_e3 {
        viols.push("E3 실행 시작 전 영속 예약 누락 또는 재시작 후 예약 카운터 감소");
    }

    if same_round
        && (after[E_ROUND] != before[E_ROUND]
            || after[E_OPENED] != before[E_OPENED]
            || after[E_COMPLETED] != before[E_COMPLETED])
    {
        viols.push("E4 실행 실패·재시도·재시작·대상 변경 중 round/opened/completed 변조");
    }

    let is_join = before[E_STAGE] == EST_COLLECTING
        && matches!(after[E_STAGE], EST_CHANGES | EST_APPROVED | EST_CONV_HOLD)
        && after[E_COMPLETED] > before[E_COMPLETED];
    if after[E_STAGE] == EST_APPROVED {
        let valid_pair = after[E_STAT_A] == ES_APPROVE
            && after[E_STAT_B] == ES_APPROVE
            && after[E_BIND_A] == after[E_GEN]
            && after[E_BIND_B] == after[E_GEN]
            && after[E_CHANGES_SEEN] == 0
            && after[E_REQ_CHANGES] == 0
            && after[E_COMPLETED] >= 1
            && after[E_COMPLETED] <= after[E_OPENED];
        if !valid_pair {
            viols.push("E5 유효한 현 세대 양측 승인 없이 또는 미해결 수정 요청 잔존 상태에서 승인");
        }
    }

    let new_round = (before[E_STAGE] == EST_IDLE || before[E_STAGE] == EST_CHANGES)
        && after[E_STAGE] == EST_COLLECTING;
    if !new_round {
        let missing_req = (after[E_REQ_CHANGES] & before[E_REQ_CHANGES]) != before[E_REQ_CHANGES];
        let missing_seen = (after[E_CHANGES_SEEN] & after[E_REQ_CHANGES]) != after[E_REQ_CHANGES];
        let scope_changed = after[E_GEN] > before[E_GEN];
        let cleared_a = !scope_changed
            && (before[E_REQ_CHANGES] & 1) != 0
            && before[E_STAT_A] == ES_CHANGES
            && after[E_STAT_A] != ES_CHANGES;
        let cleared_b = !scope_changed
            && (before[E_REQ_CHANGES] & 2) != 0
            && before[E_STAT_B] == ES_CHANGES
            && after[E_STAT_B] != ES_CHANGES;
        if missing_req || missing_seen || cleared_a || cleared_b {
            viols
                .push("E6 수락된 request_changes 증거가 상대 실패·재시도·중단·대상 변경 중 유실됨");
        }
    }

    let scope_changed =
        after[E_GEN] > before[E_GEN] || after[E_SCOPE_CHANGES] > before[E_SCOPE_CHANGES];
    let bad_e7_mono = scope_changed
        && (after[E_ROUND] < before[E_ROUND]
            || after[E_OPENED] < before[E_OPENED]
            || after[E_COMPLETED] < before[E_COMPLETED]
            || after[E_ATT_A] < before[E_ATT_A]
            || after[E_ATT_B] < before[E_ATT_B]
            || after[E_DURABLE_TOTAL] < before[E_DURABLE_TOTAL]
            || after[E_SPAWN_TOTAL] < before[E_SPAWN_TOTAL]
            || after[E_SPAWN_A] < before[E_SPAWN_A]
            || after[E_SPAWN_B] < before[E_SPAWN_B]
            || (after[E_CHANGES_SEEN] & before[E_REQ_CHANGES]) != before[E_REQ_CHANGES]);
    let bad_e7_stale_join = is_join
        && (!is_valid_current(after, 0)
            || !is_valid_current(after, 1)
            || after[E_COMPLETED] != after[E_PRIOR_COMPLETED] + 1);
    if bad_e7_mono || bad_e7_stale_join {
        viols.push("E7 대상 변경 시 예산 초기화 또는 낡은 승인 재사용으로 쌍 완료");
    }

    if before[E_STAGE] == EST_COLLECTING {
        let other_in_flight_a = is_in_flight(before[E_STAT_B]);
        let other_in_flight_b = is_in_flight(before[E_STAT_A]);
        let exh_a = is_exhausted(before, 0);
        let exh_b = is_exhausted(before, 1);
        let advanced_exh_a = exh_a && !matches!(after[E_STAT_A], ES_FAILED | ES_STALE);
        let advanced_exh_b = exh_b && !matches!(after[E_STAT_B], ES_FAILED | ES_STALE);
        let wrong_exit = ((exh_a && !other_in_flight_a) || (exh_b && !other_in_flight_b))
            && matches!(after[E_STAGE], EST_APPROVED | EST_CHANGES | EST_CONV_HOLD);
        let reserved_after_exhaustion =
            (exh_a || exh_b) && after[E_DURABLE_TOTAL] > before[E_DURABLE_TOTAL];
        let spawned_after_exhaustion = ((exh_a && !other_in_flight_a)
            || (exh_b && !other_in_flight_b))
            && after[E_SPAWN_TOTAL] > before[E_SPAWN_TOTAL];
        if advanced_exh_a
            || advanced_exh_b
            || wrong_exit
            || reserved_after_exhaustion
            || spawned_after_exhaustion
        {
            viols.push(
                "E8 실행 한도를 소진한 필수 리뷰어가 사람 보류 없이 자동 진행 또는 결과 생성",
            );
        }
    }

    if after[E_STAGE] == EST_CONV_HOLD
        && (after[E_COMPLETED] != MAX_REVIEW_ROUNDS || after[E_CHANGES_SEEN] == 0)
    {
        viols.push("E9 완료된 3라운드 미수렴 없이 수렴 보류(human_review_required) 진입");
    }
    if after[E_STAGE] == EST_INFRA_HOLD && !is_exhausted(after, 0) && !is_exhausted(after, 1) {
        viols.push("E9 실행 한도 소진 근거 없이 인프라 보류(infra_human_review_required) 진입");
    }

    if before[E_STAGE] == EST_APPROVED
        && after[E_STAGE] == EST_APPROVED
        && (after[E_ROUND] != before[E_ROUND]
            || after[E_OPENED] != before[E_OPENED]
            || after[E_COMPLETED] != before[E_COMPLETED]
            || after[E_ATT_A] != before[E_ATT_A]
            || after[E_ATT_B] != before[E_ATT_B]
            || after[E_DURABLE_TOTAL] != before[E_DURABLE_TOTAL]
            || after[E_SPAWN_TOTAL] != before[E_SPAWN_TOTAL]
            || after[E_SPAWN_A] != before[E_SPAWN_A]
            || after[E_SPAWN_B] != before[E_SPAWN_B])
    {
        viols.push("E10 동일 승인 대상 회귀 재시도가 리뷰 라운드 또는 실행 시도를 소모함");
    }

    if (before[E_STAGE] == EST_CONV_HOLD || before[E_STAGE] == EST_INFRA_HOLD) && after != before {
        viols.push("E11 사람 보류 상태에서 자동 재시도·승인·라운드 개설 등 상태 변경 발생");
    }

    viols
}

fn push_exec_step(
    out: &mut Vec<Step<ExecutionState>>,
    before: &ExecutionState,
    after: ExecutionState,
    label: String,
    kind: StepKind,
) {
    let viols = execution_violations(before, &after);
    if !viols.is_empty() {
        for msg in viols {
            out.push(Step {
                label: label.clone(),
                kind,
                target: Outcome::Viol(msg),
            });
        }
        return;
    }
    out.push(Step {
        label,
        kind,
        target: Outcome::State(after),
    });
}

fn trans_execution(s: &ExecutionState, c: &ExecutionCfg) -> Vec<Step<ExecutionState>> {
    let mut out = Vec::new();
    let stage = s[E_STAGE];

    if stage == EST_CONV_HOLD || stage == EST_INFRA_HOLD {
        return out;
    }

    if stage == EST_APPROVED {
        let mut nx = *s;
        if c.build_retry_consumes_attempt {
            nx[E_ATT_A] += 1;
            nx[E_DURABLE_TOTAL] += 1;
        }
        push_exec_step(
            &mut out,
            s,
            nx,
            "env:BuildRetry(동일 승인 대상 회귀 재시도)".to_string(),
            StepKind::Env,
        );
        return out;
    }

    if stage == EST_IDLE || (stage == EST_CHANGES && s[E_OPENED] < MAX_REVIEW_ROUNDS) {
        let mut nx = *s;
        nx[E_STAGE] = EST_COLLECTING;
        nx[E_OPENED] = s[E_OPENED] + 1;
        nx[E_ROUND] = nx[E_OPENED];
        nx[E_PRIOR_COMPLETED] = s[E_COMPLETED];
        nx[E_GEN] = 0;
        nx[E_ATT_A] = 0;
        nx[E_ATT_B] = 0;
        nx[E_STAT_A] = ES_EMPTY;
        nx[E_STAT_B] = ES_EMPTY;
        nx[E_BIND_A] = -1;
        nx[E_BIND_B] = -1;
        nx[E_CHANGES_SEEN] = 0;
        nx[E_REQ_CHANGES] = 0;
        nx[E_SPAWN_A] = 0;
        nx[E_SPAWN_B] = 0;
        push_exec_step(
            &mut out,
            s,
            nx,
            format!("prog:Open(round={})", nx[E_ROUND]),
            StepKind::Prog,
        );
        return out;
    }

    if stage != EST_COLLECTING {
        return out;
    }

    let crashed_any = s[E_STAT_A] == ES_CRASHED || s[E_STAT_B] == ES_CRASHED;
    if crashed_any {
        let mut nx = *s;
        for slot in [0usize, 1usize] {
            let (att_i, st_i, _, _, _) = slot_indices(slot);
            if nx[st_i] == ES_CRASHED {
                nx[st_i] = ES_FAILED;
                if c.recover_restores_attempt && nx[att_i] > 0 {
                    nx[att_i] -= 1;
                    nx[E_DURABLE_TOTAL] -= 1;
                }
            }
        }
        push_exec_step(
            &mut out,
            s,
            nx,
            "prog:Recover(중단 예약 failed 전환)".to_string(),
            StepKind::Prog,
        );
        return out;
    }

    if s[E_SCOPE_CHANGES] < MAX_EXEC_SCOPE_CHANGES {
        for (kind, next_scope) in [
            ("HEAD", if s[E_SCOPE] == 0 { 1 } else { 0 }),
            ("mergeBase", 2),
            ("manifest", 2),
        ] {
            let mut nx = *s;
            nx[E_SCOPE] = next_scope;
            nx[E_GEN] = s[E_GEN] + 1;
            nx[E_SCOPE_CHANGES] = s[E_SCOPE_CHANGES] + 1;
            if c.reset_budget_on_scope_change {
                nx[E_ATT_A] = 0;
                nx[E_ATT_B] = 0;
            }
            for slot in [0usize, 1usize] {
                let (_, st_i, _, _, _) = slot_indices(slot);
                match nx[st_i] {
                    ES_RESERVED => nx[st_i] = ES_STALE,
                    ES_APPROVE | ES_CHANGES => {
                        if !c.reuse_stale_approval {
                            nx[st_i] = ES_STALE;
                        }
                    }
                    _ => {}
                }
            }
            push_exec_step(
                &mut out,
                s,
                nx,
                format!("env:ScopeChange({kind}->H{next_scope})"),
                StepKind::Env,
            );
        }
    }

    let in_flight_any = s[E_STAT_A] == ES_RESERVED
        || s[E_STAT_A] == ES_RUNNING
        || s[E_STAT_B] == ES_RESERVED
        || s[E_STAT_B] == ES_RUNNING;
    if in_flight_any {
        let mut nx = *s;
        for slot in [0usize, 1usize] {
            let (_, st_i, _, _, _) = slot_indices(slot);
            if nx[st_i] == ES_RESERVED || nx[st_i] == ES_RUNNING {
                nx[st_i] = ES_CRASHED;
            }
        }
        push_exec_step(
            &mut out,
            s,
            nx,
            "env:Crash(미완료 슬롯 중단)".to_string(),
            StepKind::Env,
        );
    }

    let exhausted_any = is_exhausted(s, 0) || is_exhausted(s, 1);
    if exhausted_any && !in_flight_any {
        let mut nx = *s;
        if c.infra_triggers_convergence_hold {
            nx[E_STAGE] = EST_CONV_HOLD;
            push_exec_step(
                &mut out,
                s,
                nx,
                "prog:InfraHold->ConvHold(변이)".to_string(),
                StepKind::Prog,
            );
        } else {
            nx[E_STAGE] = EST_INFRA_HOLD;
            push_exec_step(
                &mut out,
                s,
                nx,
                "prog:InfraHold(infra_human_review_required)".to_string(),
                StepKind::Prog,
            );
        }
    }

    let pair_ready = if c.reuse_stale_approval {
        matches!(s[E_STAT_A], ES_APPROVE | ES_CHANGES)
            && matches!(s[E_STAT_B], ES_APPROVE | ES_CHANGES)
    } else {
        is_valid_current(s, 0) && is_valid_current(s, 1)
    };
    if pair_ready {
        let mut nx = *s;
        nx[E_COMPLETED] = s[E_COMPLETED] + 1;
        let has_changes =
            s[E_CHANGES_SEEN] != 0 || s[E_STAT_A] == ES_CHANGES || s[E_STAT_B] == ES_CHANGES;
        nx[E_STAGE] = if has_changes {
            if nx[E_COMPLETED] >= MAX_REVIEW_ROUNDS {
                EST_CONV_HOLD
            } else {
                EST_CHANGES
            }
        } else {
            EST_APPROVED
        };
        let label = match nx[E_STAGE] {
            EST_CONV_HOLD => "prog:ConvergenceHold(human_review_required)".to_string(),
            EST_CHANGES => "prog:Join(changes_requested)".to_string(),
            _ => "prog:Join(approved)".to_string(),
        };
        push_exec_step(&mut out, s, nx, label, StepKind::Prog);
        return out;
    }

    for slot in [0usize, 1usize] {
        let (att_i, st_i, bi_i, sp_i, bit) = slot_indices(slot);
        let peer = 1 - slot;
        let (_, p_st_i, p_bi_i, _, p_bit) = slot_indices(peer);
        let name = if slot == 0 { "A" } else { "B" };
        let status = s[st_i];

        if status == ES_EMPTY
            && ((!exhausted_any && s[att_i] < MAX_EXECUTION_ATTEMPTS)
                || c.unlimited_execution_retry)
        {
            let mut nx = *s;
            if !c.persist_after_spawn {
                nx[att_i] = s[att_i] + 1;
                nx[E_DURABLE_TOTAL] = s[E_DURABLE_TOTAL] + 1;
            }
            nx[st_i] = ES_RESERVED;
            nx[bi_i] = s[E_GEN];
            push_exec_step(
                &mut out,
                s,
                nx,
                format!("prog:Reserve({name})"),
                StepKind::Prog,
            );
        } else if (status == ES_FAILED || status == ES_STALE)
            && ((s[att_i] < MAX_EXECUTION_ATTEMPTS && !exhausted_any)
                || (c.unlimited_execution_retry && status == ES_FAILED))
        {
            let mut nx = *s;
            if !c.persist_after_spawn {
                nx[att_i] = s[att_i] + 1;
                nx[E_DURABLE_TOTAL] = s[E_DURABLE_TOTAL] + 1;
            }
            nx[st_i] = ES_RESERVED;
            nx[bi_i] = s[E_GEN];
            push_exec_step(
                &mut out,
                s,
                nx,
                format!("prog:Retry({name})"),
                StepKind::Prog,
            );
        } else if status == ES_FAILED
            && c.exhausted_produces_receipt
            && s[att_i] >= MAX_EXECUTION_ATTEMPTS
        {
            let mut nx = *s;
            nx[st_i] = ES_APPROVE;
            nx[bi_i] = s[E_GEN];
            push_exec_step(
                &mut out,
                s,
                nx,
                format!("prog:ExhaustedReceipt({name})"),
                StepKind::Prog,
            );
        } else if status == ES_RESERVED {
            let mut nx_spawn = *s;
            nx_spawn[st_i] = ES_RUNNING;
            nx_spawn[sp_i] = s[sp_i] + 1;
            nx_spawn[E_SPAWN_TOTAL] = s[E_SPAWN_TOTAL] + 1;
            push_exec_step(
                &mut out,
                s,
                nx_spawn,
                format!("prog:Spawn({name})"),
                StepKind::Prog,
            );

            let mut nx_fail = *s;
            nx_fail[st_i] = ES_FAILED;
            if c.persist_after_spawn {
                nx_fail[att_i] = s[att_i] + 1;
                nx_fail[E_DURABLE_TOTAL] = s[E_DURABLE_TOTAL] + 1;
            }
            if c.failure_opens_round {
                nx_fail[E_OPENED] = s[E_OPENED] + 1;
                nx_fail[E_ROUND] = s[E_ROUND] + 1;
            }
            if c.drop_peer_changes && nx_fail[p_st_i] == ES_CHANGES {
                nx_fail[p_st_i] = ES_EMPTY;
                nx_fail[p_bi_i] = -1;
                nx_fail[E_CHANGES_SEEN] &= !p_bit;
            }
            push_exec_step(
                &mut out,
                s,
                nx_fail,
                format!("prog:SpawnFailure({name})"),
                StepKind::Prog,
            );
        } else if status == ES_RUNNING {
            let mut nx_fail = *s;
            nx_fail[st_i] = ES_FAILED;
            if c.persist_after_spawn {
                nx_fail[att_i] = s[att_i] + 1;
                nx_fail[E_DURABLE_TOTAL] = s[E_DURABLE_TOTAL] + 1;
            }
            if c.failure_opens_round {
                nx_fail[E_OPENED] = s[E_OPENED] + 1;
                nx_fail[E_ROUND] = s[E_ROUND] + 1;
            }
            if c.drop_peer_changes && nx_fail[p_st_i] == ES_CHANGES {
                nx_fail[p_st_i] = ES_EMPTY;
                nx_fail[p_bi_i] = -1;
                nx_fail[E_CHANGES_SEEN] &= !p_bit;
            }
            push_exec_step(
                &mut out,
                s,
                nx_fail,
                format!("prog:ExecutionFailure({name})"),
                StepKind::Prog,
            );

            let exact_binding = s[bi_i] == s[E_GEN];
            if exact_binding {
                let mut nx_app = *s;
                nx_app[st_i] = ES_APPROVE;
                if c.persist_after_spawn {
                    nx_app[att_i] = s[att_i] + 1;
                    nx_app[E_DURABLE_TOTAL] = s[E_DURABLE_TOTAL] + 1;
                }
                push_exec_step(
                    &mut out,
                    s,
                    nx_app,
                    format!("prog:Approve({name})"),
                    StepKind::Prog,
                );

                let mut nx_chg = *s;
                nx_chg[st_i] = ES_CHANGES;
                if c.persist_after_spawn {
                    nx_chg[att_i] = s[att_i] + 1;
                    nx_chg[E_DURABLE_TOTAL] = s[E_DURABLE_TOTAL] + 1;
                }
                nx_chg[E_CHANGES_SEEN] |= bit;
                nx_chg[E_REQ_CHANGES] |= bit;
                push_exec_step(
                    &mut out,
                    s,
                    nx_chg,
                    format!("prog:RequestChanges({name})"),
                    StepKind::Prog,
                );
            } else {
                let mut nx_stale = *s;
                nx_stale[st_i] = ES_STALE;
                if c.persist_after_spawn {
                    nx_stale[att_i] = s[att_i] + 1;
                    nx_stale[E_DURABLE_TOTAL] = s[E_DURABLE_TOTAL] + 1;
                }
                push_exec_step(
                    &mut out,
                    s,
                    nx_stale,
                    format!("prog:StaleResponse({name})"),
                    StepKind::Prog,
                );
            }
        }
    }

    out
}

fn sinks_execution(s: &ExecutionState) -> Vec<&'static str> {
    match s[E_STAGE] {
        EST_CHANGES | EST_APPROVED | EST_CONV_HOLD | EST_INFRA_HOLD => Vec::new(),
        _ => vec!["E12"],
    }
}

fn execution_mutations() -> [(
    ExecutionCfg,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
); 9] {
    [
        (
            ExecutionCfg {
                unlimited_execution_retry: true,
                ..ExecutionCfg::default()
            },
            "m18_mut1_unlimited_retry 실행 시도 상한 제거",
            &["E2"],
            &["E12"],
        ),
        (
            ExecutionCfg {
                failure_opens_round: true,
                ..ExecutionCfg::default()
            },
            "m18_mut2_failure_opens_round 실패를 새 라운드로 집계",
            &["E1", "E4"],
            &["E12"],
        ),
        (
            ExecutionCfg {
                persist_after_spawn: true,
                ..ExecutionCfg::default()
            },
            "m18_mut3_persist_after_spawn 실행 전 예약 영속 누락",
            &["E3"],
            &["E1", "E2", "E4", "E5", "E6", "E7", "E9"],
        ),
        (
            ExecutionCfg {
                reset_budget_on_scope_change: true,
                ..ExecutionCfg::default()
            },
            "m18_mut4_reset_budget_on_scope 대상 변경 시 예산 초기화",
            &["E7"],
            &["E12"],
        ),
        (
            ExecutionCfg {
                reuse_stale_approval: true,
                ..ExecutionCfg::default()
            },
            "m18_mut5_reuse_stale_approval 낡은 승인 재사용",
            &["E5", "E7"],
            &["E1", "E2", "E3", "E4", "E6", "E8", "E9"],
        ),
        (
            ExecutionCfg {
                drop_peer_changes: true,
                ..ExecutionCfg::default()
            },
            "m18_mut6_drop_peer_changes 상대 실패 시 수정 요청 유실",
            &["E6"],
            &["E12"],
        ),
        (
            ExecutionCfg {
                exhausted_produces_receipt: true,
                ..ExecutionCfg::default()
            },
            "m18_mut7_exhausted_receipt 한도 소진 리뷰어 결과 생성",
            &["E8"],
            &["E12"],
        ),
        (
            ExecutionCfg {
                infra_triggers_convergence_hold: true,
                ..ExecutionCfg::default()
            },
            "m18_mut8_infra_conv_hold 인프라 소진의 수렴 보류 오분류",
            &["E8", "E9"],
            &["E1", "E2", "E3", "E4", "E5", "E6", "E7"],
        ),
        (
            ExecutionCfg {
                recover_restores_attempt: true,
                ..ExecutionCfg::default()
            },
            "m18_mut9_recover_restores_attempt 재시작 시 예약 예산 복원",
            &["E3"],
            &["E1", "E2", "E4", "E5", "E6", "E7", "E8", "E9"],
        ),
    ]
}

fn replay_execution(labels: &[&str]) -> Result<ExecutionState, String> {
    let cfg = ExecutionCfg::default();
    let mut state = INIT_EXEC;
    for &want in labels {
        let steps = trans_execution(&state, &cfg);
        let found_step = steps.into_iter().find(|st| st.label == want);
        match found_step {
            Some(Step {
                target: Outcome::State(next),
                ..
            }) => state = next,
            Some(Step {
                target: Outcome::Viol(msg),
                ..
            }) => return Err(format!("step {want} violated: {msg}")),
            Some(Step {
                target: Outcome::ViolOwned(msg),
                ..
            }) => return Err(format!("step {want} violated: {msg}")),
            None => return Err(format!("step {want} not enabled in state {state:?}")),
        }
    }
    Ok(state)
}

fn check_execution_reachability() -> bool {
    let scenarios: [(&str, &[&str], fn(&ExecutionState) -> bool); 9] = [
        (
            "A_fail_retry_approve_B_approve",
            &[
                "prog:Open(round=1)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:ExecutionFailure(A)",
                "prog:Retry(A)",
                "prog:Spawn(A)",
                "prog:Approve(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:Approve(B)",
                "prog:Join(approved)",
            ],
            |s| {
                s[E_ROUND] == 1
                    && s[E_COMPLETED] == 1
                    && s[E_ATT_A] == 2
                    && s[E_ATT_B] == 1
                    && s[E_STAGE] == EST_APPROVED
            },
        ),
        (
            "A_fails_twice_infra_hold",
            &[
                "prog:Open(round=1)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:ExecutionFailure(A)",
                "prog:Retry(A)",
                "prog:Spawn(A)",
                "prog:ExecutionFailure(A)",
                "prog:InfraHold(infra_human_review_required)",
            ],
            |s| {
                s[E_ROUND] == 1
                    && s[E_COMPLETED] == 0
                    && s[E_ATT_A] == 2
                    && s[E_STAGE] == EST_INFRA_HOLD
            },
        ),
        (
            "A_changes_B_fail_retry_approve_preserves_changes",
            &[
                "prog:Open(round=1)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:RequestChanges(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:ExecutionFailure(B)",
                "prog:Retry(B)",
                "prog:Spawn(B)",
                "prog:Approve(B)",
                "prog:Join(changes_requested)",
            ],
            |s| {
                s[E_ROUND] == 1
                    && s[E_COMPLETED] == 1
                    && s[E_ATT_A] == 1
                    && s[E_ATT_B] == 2
                    && s[E_STAGE] == EST_CHANGES
                    && (s[E_CHANGES_SEEN] & 1) != 0
            },
        ),
        (
            "A_approve_B_fail_HEAD_changes_and_returns",
            &[
                "prog:Open(round=1)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:Approve(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:ExecutionFailure(B)",
                "env:ScopeChange(HEAD->H1)",
                "env:ScopeChange(HEAD->H0)",
            ],
            |s| {
                s[E_SCOPE] == 0
                    && s[E_GEN] == 2
                    && s[E_STAT_A] == ES_STALE
                    && s[E_BIND_A] == 0
                    && !is_valid_current(s, 0)
            },
        ),
        (
            "crash_after_reserve_before_spawn",
            &[
                "prog:Open(round=1)",
                "prog:Reserve(A)",
                "env:Crash(미완료 슬롯 중단)",
                "prog:Recover(중단 예약 failed 전환)",
            ],
            |s| {
                s[E_ATT_A] == 1
                    && s[E_SPAWN_A] == 0
                    && s[E_DURABLE_TOTAL] == 1
                    && s[E_STAT_A] == ES_FAILED
            },
        ),
        (
            "crash_after_spawn_attempt2_blocks_third",
            &[
                "prog:Open(round=1)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:ExecutionFailure(A)",
                "prog:Retry(A)",
                "prog:Spawn(A)",
                "env:Crash(미완료 슬롯 중단)",
                "prog:Recover(중단 예약 failed 전환)",
                "prog:InfraHold(infra_human_review_required)",
            ],
            |s| {
                s[E_ATT_A] == 2
                    && s[E_SPAWN_A] == 2
                    && s[E_STAGE] == EST_INFRA_HOLD
                    && s[E_STAT_A] == ES_FAILED
            },
        ),
        (
            "three_real_pairs_request_changes_conv_hold",
            &[
                "prog:Open(round=1)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:RequestChanges(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:RequestChanges(B)",
                "prog:Join(changes_requested)",
                "prog:Open(round=2)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:RequestChanges(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:RequestChanges(B)",
                "prog:Join(changes_requested)",
                "prog:Open(round=3)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:RequestChanges(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:RequestChanges(B)",
                "prog:ConvergenceHold(human_review_required)",
            ],
            |s| s[E_COMPLETED] == 3 && s[E_OPENED] == 3 && s[E_STAGE] == EST_CONV_HOLD,
        ),
        (
            "twelve_executions_reachable",
            &[
                "prog:Open(round=1)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:ExecutionFailure(A)",
                "prog:Retry(A)",
                "prog:Spawn(A)",
                "prog:RequestChanges(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:ExecutionFailure(B)",
                "prog:Retry(B)",
                "prog:Spawn(B)",
                "prog:Approve(B)",
                "prog:Join(changes_requested)",
                "prog:Open(round=2)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:ExecutionFailure(A)",
                "prog:Retry(A)",
                "prog:Spawn(A)",
                "prog:RequestChanges(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:ExecutionFailure(B)",
                "prog:Retry(B)",
                "prog:Spawn(B)",
                "prog:Approve(B)",
                "prog:Join(changes_requested)",
                "prog:Open(round=3)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:ExecutionFailure(A)",
                "prog:Retry(A)",
                "prog:Spawn(A)",
                "prog:Approve(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:ExecutionFailure(B)",
                "prog:Retry(B)",
                "prog:Spawn(B)",
                "prog:Approve(B)",
                "prog:Join(approved)",
            ],
            |s| {
                s[E_SPAWN_TOTAL] == MAX_TOTAL_EXECUTIONS
                    && s[E_DURABLE_TOTAL] == MAX_TOTAL_EXECUTIONS
                    && s[E_COMPLETED] == 3
                    && s[E_STAGE] == EST_APPROVED
            },
        ),
        (
            "round3_approve_build_retry_reuses_round3",
            &[
                "prog:Open(round=1)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:RequestChanges(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:Approve(B)",
                "prog:Join(changes_requested)",
                "prog:Open(round=2)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:RequestChanges(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:Approve(B)",
                "prog:Join(changes_requested)",
                "prog:Open(round=3)",
                "prog:Reserve(A)",
                "prog:Spawn(A)",
                "prog:Approve(A)",
                "prog:Reserve(B)",
                "prog:Spawn(B)",
                "prog:Approve(B)",
                "prog:Join(approved)",
                "env:BuildRetry(동일 승인 대상 회귀 재시도)",
            ],
            |s| {
                s[E_ROUND] == 3
                    && s[E_OPENED] == 3
                    && s[E_COMPLETED] == 3
                    && s[E_STAGE] == EST_APPROVED
                    && s[E_DURABLE_TOTAL] == 6
                    && s[E_SPAWN_TOTAL] == 6
            },
        ),
    ];

    let mut passed = 0usize;
    for (name, labels, pred) in scenarios.iter() {
        match replay_execution(labels) {
            Ok(final_state) if pred(&final_state) => {
                passed += 1;
            }
            Ok(final_state) => {
                println!("    !! 도달 시나리오 {name} 조건 불일치: {final_state:?}");
            }
            Err(err) => {
                println!("    !! 도달 시나리오 {name} 재생 실패: {err}");
            }
        }
    }
    println!("M18 도달 가능성 확인: {passed} / {}", scenarios.len());
    passed == scenarios.len()
}

fn check_execution(
    name: &str,
    cfg: &ExecutionCfg,
    must: &[&str],
    never: &[&str],
    show: bool,
) -> bool {
    let res = explore(
        INIT_EXEC,
        cfg,
        show,
        trans_execution,
        sinks_execution,
        None::<fn(&ExecutionState) -> &'static str>,
        None::<fn(&ExecutionState) -> bool>,
    );
    let ok = report(name, &res, &F_EXEC, must.is_empty(), None, show);
    verify_expected(&res, must, never) && ok
}

fn main() -> ExitCode {
    let show = std::env::args().any(|a| a == "--trace");
    let mut ok = true;

    println!("== 모델 1: Rust Review Gate 상태 기계 (불변식 I1~I10, 변이 10개) ==");
    for max_rounds in 1..=MAX_REVIEW_ROUNDS {
        let cfg = GateCfg {
            max_rounds,
            ..GateCfg::default()
        };
        ok &= check_gate(
            &format!("설계(최대 {max_rounds}라운드, I1~I10)"),
            &cfg,
            &[],
            &[],
            show,
        );
    }

    for max_rounds in 1..=MAX_REVIEW_ROUNDS {
        let restart = GateCfg {
            max_rounds,
            reset_on_restart: true,
            ..GateCfg::default()
        };
        ok &= check_gate(
            "재기동 시 라운드 초기화",
            &restart,
            &["I1"],
            &["LIVENESS"],
            show,
        );
        let muts = gate_mutations();
        let mut detected = 0usize;
        for (mut cfg, name, must, never) in muts {
            cfg.max_rounds = max_rounds;
            let good = check_gate(name, &cfg, must, never, show);
            if good {
                detected += 1;
            }
            ok &= good;
        }
        println!("{max_rounds}라운드 변이 검출: {detected} / {}", muts.len());
    }
    ok &= subscription::check(show);

    println!();
    println!(
        "== 모델 2: Q6 확인 — 현재 TS 공장 자동 재리뷰 전이 (rereview.ts / owned.ts / failures.ts, CI green 전제; recover/recheck/restart 제외) =="
    );
    ok &= check_ts(
        "q6_ts_current_default (maxFix=2, autoReReview 상한 밖)",
        &TsCfg {
            max_fix_attempts: TS_MAX_FACTORY_FIX_ATTEMPTS,
            count_auto_rereview_in_cap: false,
        },
        &["I1"],
        &["LIVENESS"],
        true,
    );
    ok &= check_ts(
        "q6_ts_current_maxfix0 (maxFix=0, autoReReview 상한 밖)",
        &TsCfg {
            max_fix_attempts: 0,
            count_auto_rereview_in_cap: false,
        },
        &["I1"],
        &["LIVENESS"],
        show,
    );
    ok &= check_ts(
        "q6_fix_counted (Q6(가): 자동 재리뷰도 3라운드 상한에 포함)",
        &TsCfg {
            max_fix_attempts: TS_MAX_FACTORY_FIX_ATTEMPTS,
            count_auto_rereview_in_cap: true,
        },
        &[],
        &[],
        show,
    );
    ok &= check_ts(
        "q6_fix_counted_maxfix0 (Q6(가): maxFix=0에서도 상한 포함)",
        &TsCfg {
            max_fix_attempts: 0,
            count_auto_rereview_in_cap: true,
        },
        &[],
        &[],
        show,
    );

    println!();
    println!("== 모델 3: M18 로컬 리뷰어 실행 시도 예산 분리 (불변식 E1~E12, 변이 9개) ==");
    ok &= check_execution(
        "m18_design (3라운드, 리뷰어별 2회, 총 12회 상한)",
        &ExecutionCfg::default(),
        &[],
        &[],
        show,
    );
    ok &= check_execution_reachability();
    let m18_muts = execution_mutations();
    let mut m18_detected = 0usize;
    for (cfg, name, must, never) in m18_muts {
        let good = check_execution(name, &cfg, must, never, show);
        if good {
            m18_detected += 1;
        }
        ok &= good;
    }
    println!("M18 변이 검출: {m18_detected} / {}", m18_muts.len());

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

    fn run_gate(cfg: &GateCfg) -> ExploreResult<GateState> {
        explore(
            INIT_GATE,
            cfg,
            false,
            trans_gate,
            |s| sinks_gate(s, cfg),
            None::<fn(&GateState) -> &'static str>,
            None::<fn(&GateState) -> bool>,
        )
    }

    fn run_ts(cfg: &TsCfg) -> ExploreResult<TsState> {
        explore(
            INIT_TS,
            cfg,
            false,
            trans_ts,
            sinks_ts,
            None::<fn(&TsState) -> &'static str>,
            None::<fn(&TsState) -> bool>,
        )
    }

    fn found_set<S>(res: &ExploreResult<S>) -> BTreeSet<String> {
        found(res)
            .into_iter()
            .map(|n| n.split('(').next().unwrap_or("").to_string())
            .collect()
    }

    #[test]
    fn clean_gate_model_has_zero_counterexamples() {
        for max_rounds in 1..=MAX_REVIEW_ROUNDS {
            let cfg = GateCfg {
                max_rounds,
                ..GateCfg::default()
            };
            let res = run_gate(&cfg);
            assert!(found(&res).is_empty(), "{max_rounds}: {:?}", found(&res));
            assert!(res.state_table.iter().any(|s| s[I_STAGE] == ST_NEEDS_HUMAN
                && s[I_CAP_NH] == 1
                && s[I_OPENED] == max_rounds));
            assert!(
                res.state_table
                    .iter()
                    .any(|s| s[I_STAGE] == ST_ACCEPTED && s[I_OPENED] == max_rounds)
            );
        }
    }

    #[test]
    fn clean_gate_model_exercises_r9_unresolved_finding_guard() {
        let res = run_gate(&GateCfg::default());
        let open_in_review = res.state_table.iter().find(|s| {
            s[I_STAGE] == ST_REVIEWING
                && s[I_FSTATE] == FS_OPEN
                && s[I_FOUTCOME] == FO_NONE
                && s[I_MHEAD] == s[I_HEAD]
        });
        let st = open_in_review.expect("R9 unresolved finding state must be reachable");
        let steps = trans_gate(st, &GateCfg::default());
        assert!(
            !steps
                .iter()
                .any(|step| step.label.starts_with("prog:R12 Approve Accept")),
            "R9 must block Approve Accept while finding is Open without fix or acceptance"
        );
        assert!(
            steps
                .iter()
                .any(|step| step.label.contains("R9 UnresolvedFinding")),
            "R9 rejection transition must be emitted for Open finding"
        );
    }

    #[test]
    fn all_ten_gate_mutations_fail_expected_invariants() {
        for (cfg, name, must, never) in gate_mutations() {
            let res = run_gate(&cfg);
            let got = found_set(&res);
            for prop in must {
                assert!(
                    got.contains(*prop),
                    "{name}: expected {prop} counterexample, got {got:?}"
                );
            }
            for prop in never {
                assert!(
                    !got.contains(*prop),
                    "{name}: unexpected {prop} counterexample in {got:?}"
                );
            }
        }
    }

    #[test]
    fn clean_gate_model_rejects_same_provider_dual_review_and_mutation_triggers_i10() {
        let res = run_gate(&GateCfg::default());
        let reviewing = res
            .state_table
            .iter()
            .find(|s| {
                s[I_STAGE] == ST_REVIEWING && s[I_MHEAD] == s[I_HEAD] && s[I_FSTATE] == FS_NONE
            })
            .expect("reviewing state must be reachable");
        let steps = trans_gate(reviewing, &GateCfg::default());
        assert!(
            steps
                .iter()
                .any(|step| step.label.contains("R23 같은 프로바이더 리뷰 2회 반려")),
            "R23 must reject same-provider duplicate approval"
        );
        let mut_res = run_gate(&GateCfg {
            require_cross_provider_distinct: false,
            ..GateCfg::default()
        });
        let mut_got = found_set(&mut_res);
        assert!(
            mut_got.contains("I10"),
            "dropping cross-provider distinctness check must violate I10, got {mut_got:?}"
        );
        assert!(
            !mut_got.contains("LIVENESS"),
            "mut10 must not emit spurious LIVENESS, got {mut_got:?}"
        );
    }

    #[test]
    fn compound_invariant_sub_mutations_fail_expected_clauses() {
        let cases: [(&str, GateCfg, &str); 4] = [
            (
                "enforce_rejection_cap=false",
                GateCfg {
                    enforce_rejection_cap: false,
                    ..GateCfg::default()
                },
                "I3",
            ),
            (
                "breaker_blocks_auto=false",
                GateCfg {
                    breaker_blocks_auto: false,
                    ..GateCfg::default()
                },
                "I7",
            ),
            (
                "cap_round3_to_needs_human=false",
                GateCfg {
                    cap_round3_to_needs_human: false,
                    ..GateCfg::default()
                },
                "I4",
            ),
            (
                "needs_human_auto_merge=true",
                GateCfg {
                    needs_human_auto_merge: true,
                    ..GateCfg::default()
                },
                "I4",
            ),
        ];
        for (label, cfg, expected) in cases {
            let got = found_set(&run_gate(&cfg));
            assert!(
                got.contains(expected),
                "{label} must violate {expected}, got {got:?}"
            );
            assert!(
                !got.contains("LIVENESS"),
                "{label} must not emit spurious LIVENESS, got {got:?}"
            );
        }
    }

    #[test]
    fn q6_legacy_ts_auto_rereview_violates_i1_and_fix_restores_zero_counterexamples() {
        for max_fix in [0, TS_MAX_FACTORY_FIX_ATTEMPTS] {
            let legacy = run_ts(&TsCfg {
                max_fix_attempts: max_fix,
                count_auto_rereview_in_cap: false,
            });
            let legacy_got = found_set(&legacy);
            assert_eq!(
                legacy_got,
                BTreeSet::from(["I1".to_string()]),
                "max_fix={max_fix}: expected exact I1 violation on Q6 legacy TS model, got {legacy_got:?}"
            );

            let fixed = run_ts(&TsCfg {
                max_fix_attempts: max_fix,
                count_auto_rereview_in_cap: true,
            });
            assert!(
                found(&fixed).is_empty(),
                "max_fix={max_fix}: expected Q6(a) fix to have 0 counterexamples, got {:?}",
                found(&fixed)
            );
        }
    }

    fn run_exec(cfg: &ExecutionCfg) -> ExploreResult<ExecutionState> {
        explore(
            INIT_EXEC,
            cfg,
            false,
            trans_execution,
            sinks_execution,
            None::<fn(&ExecutionState) -> &'static str>,
            None::<fn(&ExecutionState) -> bool>,
        )
    }

    #[test]
    fn m18_clean_execution_model_has_zero_counterexamples_and_reaches_all_scenarios() {
        let res = run_exec(&ExecutionCfg::default());
        assert!(
            found(&res).is_empty(),
            "M18 clean model must have 0 counterexamples, got {:?}",
            found(&res)
        );
        assert!(
            res.state_table
                .iter()
                .any(|s| s[E_SPAWN_TOTAL] == MAX_TOTAL_EXECUTIONS
                    && s[E_DURABLE_TOTAL] == MAX_TOTAL_EXECUTIONS)
        );
        assert!(
            res.state_table
                .iter()
                .any(|s| s[E_STAGE] == EST_CONV_HOLD && s[E_COMPLETED] == MAX_REVIEW_ROUNDS)
        );
        assert!(res.state_table.iter().any(|s| s[E_STAGE] == EST_INFRA_HOLD));
        assert!(check_execution_reachability());
    }

    #[test]
    fn m18_all_nine_inverse_mutations_fail_expected_invariants() {
        let expected_viol: [(&str, &[&str]); 9] = [
            ("m18_mut1_unlimited_retry", &["E2", "E8"]),
            ("m18_mut2_failure_opens_round", &["E1", "E4"]),
            ("m18_mut3_persist_after_spawn", &["E3", "E8"]),
            ("m18_mut4_reset_budget_on_scope", &["E3", "E7"]),
            ("m18_mut5_reuse_stale_approval", &["E5", "E7"]),
            ("m18_mut6_drop_peer_changes", &["E6"]),
            ("m18_mut7_exhausted_receipt", &["E8"]),
            ("m18_mut8_infra_conv_hold", &["E8", "E9"]),
            ("m18_mut9_recover_restores_attempt", &["E3"]),
        ];
        for (idx, (cfg, name, must, never)) in execution_mutations().into_iter().enumerate() {
            let res = run_exec(&cfg);
            let got = found_set(&res);
            for prop in must {
                assert!(
                    got.contains(*prop),
                    "{name}: expected {prop} counterexample, got {got:?}"
                );
            }
            for prop in never {
                assert!(
                    !got.contains(*prop),
                    "{name}: unexpected {prop} counterexample in {got:?}"
                );
            }
            let (prefix, exact) = expected_viol[idx];
            assert!(name.starts_with(prefix));
            let viol_keys: BTreeSet<&str> = res.viol.keys().map(String::as_str).collect();
            let want_keys: BTreeSet<&str> = exact.iter().copied().collect();
            assert_eq!(
                viol_keys, want_keys,
                "{name}: expected exact viol set {want_keys:?}, got {viol_keys:?}"
            );
        }
    }

    #[test]
    fn m18_exhausted_reviewer_blocks_peer_reservation_and_e8_catches_it() {
        let exh: ExecutionState = [
            EST_COLLECTING,
            1,
            0,
            1,
            0,
            0,
            2,
            0,
            ES_FAILED,
            ES_EMPTY,
            0,
            -1,
            0,
            2,
            2,
            2,
            0,
            0,
            0,
            0,
        ];
        let steps = trans_execution(&exh, &ExecutionCfg::default());
        assert!(
            !steps.iter().any(|st| st.label == "prog:Reserve(B)"),
            "clean model must not reserve peer B after A is exhausted"
        );
        assert!(
            steps
                .iter()
                .any(|st| st.label == "prog:InfraHold(infra_human_review_required)"),
            "clean model must emit InfraHold when A is exhausted and B is empty"
        );
        let mut bad_peer_reserve = exh;
        bad_peer_reserve[E_STAT_B] = ES_RESERVED;
        bad_peer_reserve[E_ATT_B] = 1;
        bad_peer_reserve[E_BIND_B] = 0;
        bad_peer_reserve[E_DURABLE_TOTAL] = 3;
        assert!(
            execution_violations(&exh, &bad_peer_reserve)
                .iter()
                .any(|m| m.starts_with("E8 ")),
            "reserving peer B after A is exhausted must violate E8"
        );
    }

    #[test]
    fn m18_build_retry_and_hold_exit_invariants_are_not_dead() {
        let retry_res = run_exec(&ExecutionCfg {
            build_retry_consumes_attempt: true,
            ..ExecutionCfg::default()
        });
        assert!(
            found_set(&retry_res).contains("E10"),
            "BuildRetry consuming attempt must violate E10"
        );
        let held: ExecutionState = [
            EST_INFRA_HOLD,
            1,
            0,
            1,
            0,
            0,
            2,
            0,
            ES_FAILED,
            ES_EMPTY,
            0,
            -1,
            0,
            2,
            2,
            2,
            0,
            0,
            0,
            0,
        ];
        let mut moved = held;
        moved[E_STAGE] = EST_APPROVED;
        assert!(
            execution_violations(&held, &moved)
                .iter()
                .any(|m| m.starts_with("E11 ")),
            "leaving infra hold must violate E11"
        );
        assert_eq!(sinks_execution(&INIT_EXEC), vec!["E12"]);
        let mut collecting = held;
        collecting[E_STAGE] = EST_COLLECTING;
        assert_eq!(sinks_execution(&collecting), vec!["E12"]);
        let mut conv = held;
        conv[E_STAGE] = EST_CONV_HOLD;
        assert!(sinks_execution(&conv).is_empty());
    }
}
