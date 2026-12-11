use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, found, report};

const PROV_CLAUDE: i32 = 0;
const PROV_CODEX: i32 = 1;

const ACC_NONE: i32 = -1;
const ACC_C1: i32 = 0;
const ACC_C2: i32 = 1;
const ACC_C3: i32 = 2;
const ACC_X1: i32 = 3;
const ACC_X2: i32 = 4;
const ACC_C4: i32 = 5;

const CAND_ORDER: [i32; 6] = [ACC_C2, ACC_C3, ACC_C4, ACC_X1, ACC_X2, ACC_C1];
const MAX_TURN_HOPS: i32 = 4;

const POL_OFF_LISTED: i32 = 0;
const POL_ON_EMPTY: i32 = 1;
const POL_ON_LISTED: i32 = 2;
const POL_ON_CLASS_B_OFF: i32 = 3;
const POL_BOT_NO_FAILOVER: i32 = 4;
const POL_NONE: i32 = -1;

const PH_INIT: i32 = 0;
const PH_PROACTIVE: i32 = 1;
const PH_PASS1: i32 = 2;
const PH_PASS2: i32 = 3;
const PH_SUBAGENT: i32 = 4;
const PH_SYNTHESIS: i32 = 5;
const PH_DONE: i32 = 6;
const PH_FAILED: i32 = 7;

const SUB_READY: i32 = 0;
const SUB_FAILOVER: i32 = 1;
const SUB_BACKUP_RUN: i32 = 2;

const I_POL: usize = 0;
const I_DEEP: usize = 1;
const I_PRIM_LIM: usize = 2;
const I_PHASE: usize = 3;
const I_SUBSTEP: usize = 4;
const I_ACTIVE_ACC: usize = 5;
const I_CUR_FROM: usize = 6;
const I_CUR_ACC: usize = 7;
const I_CUR_PROV: usize = 8;
const I_CAND_MASK: usize = 9;
const I_CAND_IDX: usize = 10;
const I_POOL_HIST_ACC: usize = 11;
const I_POOL_HIST_PROV: usize = 12;
const I_TRUE_ACC: usize = 13;
const I_TRUE_PROV: usize = 14;
const I_PREV_ACC: usize = 15;
const I_PREV_PROV: usize = 16;
const I_PROACTIVE_PEND: usize = 17;
const I_RESEEDED: usize = 18;
const I_SUB_ACC: usize = 19;
const I_SUB_POL: usize = 20;
const I_SUB_HIST_ACC: usize = 21;
const I_SUB_HIST_PROV: usize = 22;
const I_SUB_TRUE_ACC: usize = 23;
const I_SUB_TRUE_PROV: usize = 24;
const I_HOPS: usize = 25;
const I_NON_LIMIT: usize = 26;
const I_NOTICE_EMITTED: usize = 27;
const I_TARGET_EXEC_OK: usize = 28;

type FailoverState = [i32; 29];

const FIELD_NAMES: [&str; 29] = [
    "pol",
    "deep",
    "prim_lim",
    "phase",
    "substep",
    "active_acc",
    "cur_from",
    "cur_acc",
    "cur_prov",
    "cand_mask",
    "cand_idx",
    "pool_hist_acc",
    "pool_hist_prov",
    "true_acc",
    "true_prov",
    "prev_acc",
    "prev_prov",
    "proactive_pend",
    "reseeded",
    "sub_acc",
    "sub_pol",
    "sub_hist_acc",
    "sub_hist_prov",
    "sub_true_acc",
    "sub_true_prov",
    "hops",
    "non_limit",
    "notice_emitted",
    "target_exec_ok",
];

const INIT_STATE: FailoverState = [
    POL_OFF_LISTED,
    0,
    0,
    PH_INIT,
    SUB_READY,
    ACC_C1,
    ACC_NONE,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    ACC_NONE,
    POL_NONE,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
];

#[derive(Clone, Copy)]
struct FailoverCfg {
    preserve_hist_proactive_to_pass1: bool,
    preserve_hist_pass1_to_pass2: bool,
    preserve_hist_main_to_subagent: bool,
    preserve_hist_fanout_to_synthesis: bool,
    enforce_opt_in_off: bool,
    enforce_class_b_off: bool,
    block_non_limit_failover: bool,
    claim_records_account: bool,
    enforce_failover_on_limit: bool,
    enforce_allowlist: bool,
    defer_proactive_notice: bool,
    defer_reactive_notice: bool,
    forbid_account_reuse: bool,
    forbid_cross_provider_hop: bool,
    stop_on_exhausted: bool,
    subagent_inherits_policy: bool,
}

impl Default for FailoverCfg {
    fn default() -> Self {
        Self {
            preserve_hist_proactive_to_pass1: true,
            preserve_hist_pass1_to_pass2: true,
            preserve_hist_main_to_subagent: true,
            preserve_hist_fanout_to_synthesis: true,
            enforce_opt_in_off: true,
            enforce_class_b_off: true,
            block_non_limit_failover: true,
            claim_records_account: true,
            enforce_failover_on_limit: true,
            enforce_allowlist: true,
            defer_proactive_notice: true,
            defer_reactive_notice: true,
            forbid_account_reuse: true,
            forbid_cross_provider_hop: true,
            stop_on_exhausted: true,
            subagent_inherits_policy: true,
        }
    }
}

fn bit(id: i32) -> i32 {
    1 << id
}

fn acc_provider(acc: i32) -> i32 {
    if matches!(acc, ACC_C1 | ACC_C2 | ACC_C3 | ACC_C4) {
        PROV_CLAUDE
    } else {
        PROV_CODEX
    }
}

fn pol_failover_on_limit(pol: i32) -> bool {
    pol != POL_BOT_NO_FAILOVER
}

fn pol_opt_in(pol: i32, prov: i32) -> bool {
    if prov == PROV_CLAUDE {
        matches!(
            pol,
            POL_ON_EMPTY | POL_ON_LISTED | POL_ON_CLASS_B_OFF | POL_BOT_NO_FAILOVER
        )
    } else {
        false
    }
}

fn pol_class_b_off(pol: i32) -> bool {
    pol == POL_ON_CLASS_B_OFF
}

fn pol_in_allowlist(pol: i32, prov: i32, acc: i32) -> bool {
    if prov == PROV_CLAUDE {
        matches!(
            pol,
            POL_OFF_LISTED | POL_ON_LISTED | POL_ON_CLASS_B_OFF | POL_BOT_NO_FAILOVER
        ) && matches!(acc, ACC_C2 | ACC_C4)
    } else {
        false
    }
}

fn pool_has_candidate(prim_lim: i32, acc: i32) -> bool {
    !(prim_lim == 1 && acc == ACC_C1)
}

fn candidate_allowed_impl(
    pol: i32,
    from_acc: i32,
    cur_acc: i32,
    cur_prov: i32,
    cand: i32,
    cfg: &FailoverCfg,
) -> bool {
    let from_prov = acc_provider(from_acc);
    let cand_prov = acc_provider(cand);
    if cfg.forbid_account_reuse {
        if (cur_acc & bit(cand)) != 0 {
            return false;
        }
        if from_prov == cand_prov && cand == from_acc {
            return false;
        }
    }
    if cfg.forbid_cross_provider_hop && from_prov != cand_prov {
        return false;
    }
    let same_provider_hop = from_prov == cand_prov || (cur_prov & bit(cand_prov)) != 0;
    if !same_provider_hop {
        return true;
    }
    if cfg.enforce_class_b_off && pol_class_b_off(pol) {
        return false;
    }
    if cfg.enforce_opt_in_off && !pol_opt_in(pol, cand_prov) {
        return false;
    }
    if cfg.enforce_allowlist && !pol_in_allowlist(pol, cand_prov, cand) {
        return false;
    }
    true
}

fn compute_eligible_mask(
    pol: i32,
    prim_lim: i32,
    from_acc: i32,
    cur_acc: i32,
    cur_prov: i32,
    cfg: &FailoverCfg,
) -> i32 {
    let mut mask = 0;
    for cand in CAND_ORDER {
        if pool_has_candidate(prim_lim, cand)
            && candidate_allowed_impl(pol, from_acc, cur_acc, cur_prov, cand, cfg)
        {
            mask |= bit(cand);
        }
    }
    mask
}

fn clear_cursor(nx: &mut FailoverState) {
    nx[I_SUBSTEP] = SUB_READY;
    nx[I_CUR_FROM] = ACC_NONE;
    nx[I_CUR_ACC] = 0;
    nx[I_CUR_PROV] = 0;
    nx[I_CAND_MASK] = 0;
    nx[I_CAND_IDX] = 0;
    nx[I_NON_LIMIT] = 0;
}

fn clear_subagent(nx: &mut FailoverState) {
    nx[I_SUB_ACC] = ACC_NONE;
    nx[I_SUB_POL] = POL_NONE;
    nx[I_SUB_HIST_ACC] = 0;
    nx[I_SUB_HIST_PROV] = 0;
    nx[I_SUB_TRUE_ACC] = 0;
    nx[I_SUB_TRUE_PROV] = 0;
}

fn clear_notice(nx: &mut FailoverState) {
    nx[I_NOTICE_EMITTED] = 0;
    nx[I_TARGET_EXEC_OK] = 0;
}

fn enter_terminal(s: &FailoverState, phase: i32) -> FailoverState {
    let mut nx = *s;
    nx[I_PHASE] = phase;
    clear_cursor(&mut nx);
    clear_subagent(&mut nx);
    nx[I_PROACTIVE_PEND] = 0;
    nx[I_PREV_ACC] = nx[I_TRUE_ACC];
    nx[I_PREV_PROV] = nx[I_TRUE_PROV];
    clear_notice(&mut nx);
    nx
}

fn is_terminal(s: &FailoverState) -> bool {
    matches!(s[I_PHASE], PH_DONE | PH_FAILED)
}

fn check_claim_violations(
    s: &FailoverState,
    in_subagent: bool,
    from_acc: i32,
    cand: i32,
    next_hops: i32,
) -> Vec<&'static str> {
    let mut viols = Vec::new();
    let true_pol = s[I_POL];
    let eff_pol = if in_subagent { s[I_SUB_POL] } else { true_pol };
    let from_prov = acc_provider(from_acc);
    let cand_prov = acc_provider(cand);
    let true_acc = if in_subagent {
        s[I_SUB_TRUE_ACC]
    } else {
        s[I_TRUE_ACC]
    };
    let true_prov = if in_subagent {
        s[I_SUB_TRUE_PROV]
    } else {
        s[I_TRUE_PROV]
    };
    let prev_acc = s[I_PREV_ACC];
    let prev_prov = s[I_PREV_PROV];
    let cur_acc = s[I_CUR_ACC];
    let cur_prov = s[I_CUR_PROV];

    if s[I_NON_LIMIT] == 1 {
        viols.push("F2 한도 외 오류(인증 오류)에서 페일오버 전환이 발생했다");
    }
    if !pol_failover_on_limit(true_pol) {
        if in_subagent && eff_pol != true_pol {
            viols.push("F7 하위 에이전트가 부모 failover_on_limit=false 정책을 무시했다");
        } else {
            viols.push("F2 failover_on_limit=false인데 페일오버 전환이 발생했다");
        }
    }

    let reused_acc = cand == from_acc || (true_acc & bit(cand)) != 0;
    if reused_acc {
        let dropped_from_prev = (prev_acc & bit(cand)) != 0 && (cur_acc & bit(cand)) == 0;
        if dropped_from_prev {
            viols.push("F1 교차 단계 이력 유실로 이전 단계에서 시도한 계정을 재사용했다");
            if in_subagent {
                viols.push(
                    "F7 하위 에이전트가 부모 TurnFailoverHistory 계정 이력을 상속하지 못했다",
                );
            }
        } else {
            viols.push("F5 한 턴 안에서 이미 시도한 계정을 재사용했다");
        }
    }

    if from_prov != cand_prov {
        viols.push("F8 타 프로바이더로의 자동 전환(교차 프로바이더 페일오버)이 발생했다");
    }

    let true_same_provider = from_prov == cand_prov || (true_prov & bit(cand_prov)) != 0;
    if true_same_provider {
        let opt_in_blocked = !pol_opt_in(true_pol, cand_prov);
        let class_b_blocked = pol_class_b_off(true_pol);
        let allowlist_blocked = !pol_in_allowlist(true_pol, cand_prov, cand);
        let dropped_prov_from_prev = from_prov != cand_prov
            && (prev_prov & bit(cand_prov)) != 0
            && (cur_prov & bit(cand_prov)) == 0;

        if opt_in_blocked || class_b_blocked {
            if dropped_prov_from_prev {
                viols.push(
                    "F1 교차 단계 TurnFailoverHistory 유실로 opt-in OFF 프로바이더에 재진입했다",
                );
                if in_subagent {
                    viols.push(
                        "F7 하위 에이전트가 부모 TurnFailoverHistory 프로바이더 이력을 상속하지 못했다",
                    );
                }
            } else if in_subagent && eff_pol != true_pol {
                viols.push(
                    "F7 하위 에이전트가 부모 accountFailover opt-in/Class B 정책을 상속하지 못했다",
                );
            } else if class_b_blocked {
                viols.push("F2 AFDESK_B_OFF=1 상태에서 동종 프로바이더 전환이 허용됐다");
            } else {
                viols.push("F2 autoSwitchOnLimit=false(opt-in OFF) 관문을 우회해 동종 프로바이더로 전환했다");
            }
        } else if allowlist_blocked {
            if in_subagent && eff_pol != true_pol {
                viols.push(
                    "F7 하위 에이전트가 부모 backupAccountIds 허용 목록 정책을 상속하지 못했다",
                );
            } else if dropped_prov_from_prev {
                viols.push("F1 교차 단계 이력 유실로 backupAccountIds 밖 계정에 재진입했다");
            } else {
                viols.push("F3 backupAccountIds 허용 목록 밖의 동종 프로바이더 계정으로 전환했다");
            }
        }
    }

    if next_hops > MAX_TURN_HOPS {
        viols.push("F6 페일오버 홉 수가 턴 상한을 초과했다");
    }

    viols
}

struct ClaimTransition<'a> {
    label: String,
    state: &'a FailoverState,
    in_subagent: bool,
    from_acc: i32,
    cand: i32,
    next: FailoverState,
}

fn push_claim_or_state(out: &mut Vec<Step<FailoverState>>, claim: ClaimTransition<'_>) {
    let viols = check_claim_violations(
        claim.state,
        claim.in_subagent,
        claim.from_acc,
        claim.cand,
        claim.next[I_HOPS],
    );
    if viols.is_empty() {
        out.push(Step {
            label: claim.label,
            kind: StepKind::Prog,
            target: Outcome::State(claim.next),
        });
    } else {
        for v in viols {
            out.push(Step {
                label: claim.label.clone(),
                kind: StepKind::Prog,
                target: Outcome::Viol(v),
            });
        }
    }
}

fn transition_after_parent_pass_ok(
    out: &mut Vec<Step<FailoverState>>,
    base: &FailoverState,
    cfg: &FailoverCfg,
) {
    let phase = base[I_PHASE];
    if phase == PH_PASS1 && base[I_DEEP] == 1 {
        let mut nx = *base;
        nx[I_PHASE] = PH_PASS2;
        clear_cursor(&mut nx);
        clear_notice(&mut nx);
        nx[I_PROACTIVE_PEND] = 0;
        nx[I_PREV_ACC] = nx[I_TRUE_ACC];
        nx[I_PREV_PROV] = nx[I_TRUE_PROV];
        if !cfg.preserve_hist_pass1_to_pass2 {
            nx[I_POOL_HIST_ACC] = 0;
            nx[I_POOL_HIST_PROV] = 0;
        }
        out.push(Step {
            label: "prog:Pass1->Pass2".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx),
        });
        return;
    }

    if matches!(phase, PH_PASS1 | PH_PASS2) {
        let done = enter_terminal(base, PH_DONE);
        out.push(Step {
            label: "env:DirectAnswer->Done".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(done),
        });
        for sub_slot in [ACC_C1, ACC_X1] {
            let mut nx = *base;
            nx[I_PHASE] = PH_SUBAGENT;
            clear_cursor(&mut nx);
            clear_notice(&mut nx);
            nx[I_PROACTIVE_PEND] = 0;
            nx[I_PREV_ACC] = nx[I_TRUE_ACC];
            nx[I_PREV_PROV] = nx[I_TRUE_PROV];
            nx[I_SUB_ACC] = sub_slot;
            nx[I_SUB_POL] = if cfg.subagent_inherits_policy {
                nx[I_POL]
            } else {
                POL_ON_LISTED
            };
            if cfg.preserve_hist_main_to_subagent {
                nx[I_SUB_HIST_ACC] = nx[I_POOL_HIST_ACC];
                nx[I_SUB_HIST_PROV] = nx[I_POOL_HIST_PROV];
            } else {
                nx[I_SUB_HIST_ACC] = 0;
                nx[I_SUB_HIST_PROV] = 0;
            }
            nx[I_SUB_TRUE_ACC] = nx[I_TRUE_ACC];
            nx[I_SUB_TRUE_PROV] = nx[I_TRUE_PROV];
            out.push(Step {
                label: format!("env:DelegateSubagent(slot={sub_slot})"),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
        return;
    }

    if phase == PH_SYNTHESIS {
        let done = enter_terminal(base, PH_DONE);
        out.push(Step {
            label: "prog:Synthesis->Done".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(done),
        });
    }
}

fn begin_parent_failover(s: &FailoverState, non_limit: bool, cfg: &FailoverCfg) -> FailoverState {
    let mut nx = *s;
    let from = s[I_ACTIVE_ACC];
    let from_prov = acc_provider(from);
    let mut cur_acc = s[I_POOL_HIST_ACC];
    let mut cur_prov = s[I_POOL_HIST_PROV];
    cur_acc |= bit(from);
    cur_prov |= bit(from_prov);
    nx[I_POOL_HIST_ACC] = cur_acc;
    nx[I_POOL_HIST_PROV] = cur_prov;
    nx[I_TRUE_ACC] |= bit(from);
    nx[I_TRUE_PROV] |= bit(from_prov);
    nx[I_CUR_FROM] = from;
    nx[I_CUR_ACC] = cur_acc;
    nx[I_CUR_PROV] = cur_prov;
    nx[I_CAND_MASK] = compute_eligible_mask(s[I_POL], s[I_PRIM_LIM], from, cur_acc, cur_prov, cfg);
    nx[I_CAND_IDX] = 0;
    nx[I_SUBSTEP] = SUB_FAILOVER;
    nx[I_NON_LIMIT] = i32::from(non_limit);
    nx
}

fn begin_subagent_failover(s: &FailoverState, non_limit: bool, cfg: &FailoverCfg) -> FailoverState {
    let mut nx = *s;
    let from = s[I_SUB_ACC];
    let from_prov = acc_provider(from);
    let mut cur_acc = s[I_SUB_HIST_ACC];
    let mut cur_prov = s[I_SUB_HIST_PROV];
    cur_acc |= bit(from);
    cur_prov |= bit(from_prov);
    nx[I_SUB_HIST_ACC] = cur_acc;
    nx[I_SUB_HIST_PROV] = cur_prov;
    nx[I_SUB_TRUE_ACC] |= bit(from);
    nx[I_SUB_TRUE_PROV] |= bit(from_prov);
    nx[I_CUR_FROM] = from;
    nx[I_CUR_ACC] = cur_acc;
    nx[I_CUR_PROV] = cur_prov;
    nx[I_CAND_MASK] =
        compute_eligible_mask(s[I_SUB_POL], s[I_PRIM_LIM], from, cur_acc, cur_prov, cfg);
    nx[I_CAND_IDX] = 0;
    nx[I_SUBSTEP] = SUB_FAILOVER;
    nx[I_NON_LIMIT] = i32::from(non_limit);
    nx
}

fn enter_synthesis_from_subagent(s: &FailoverState, cfg: &FailoverCfg) -> FailoverState {
    let mut nx = *s;
    nx[I_PHASE] = PH_SYNTHESIS;
    clear_cursor(&mut nx);
    clear_subagent(&mut nx);
    clear_notice(&mut nx);
    nx[I_PREV_ACC] = nx[I_TRUE_ACC];
    nx[I_PREV_PROV] = nx[I_TRUE_PROV];
    if !cfg.preserve_hist_fanout_to_synthesis {
        nx[I_POOL_HIST_ACC] = 0;
        nx[I_POOL_HIST_PROV] = 0;
    }
    nx
}

fn step_failover_loop(
    out: &mut Vec<Step<FailoverState>>,
    s: &FailoverState,
    in_subagent: bool,
    cfg: &FailoverCfg,
) {
    let eff_pol = if in_subagent { s[I_SUB_POL] } else { s[I_POL] };
    let from_acc = s[I_CUR_FROM];
    let mask = s[I_CAND_MASK];
    let mut idx = s[I_CAND_IDX] as usize;

    while idx < CAND_ORDER.len() {
        let cand = CAND_ORDER[idx];
        idx += 1;
        if (mask & bit(cand)) == 0 {
            continue;
        }
        if !candidate_allowed_impl(eff_pol, from_acc, s[I_CUR_ACC], s[I_CUR_PROV], cand, cfg) {
            continue;
        }
        let cand_prov = acc_provider(cand);
        let mut nx = *s;
        nx[I_CAND_IDX] = idx as i32;
        if cfg.claim_records_account {
            nx[I_CUR_ACC] |= bit(cand);
        }
        nx[I_CUR_PROV] |= bit(cand_prov);
        if in_subagent {
            if cfg.claim_records_account {
                nx[I_SUB_HIST_ACC] |= bit(cand);
            }
            nx[I_SUB_HIST_PROV] |= bit(cand_prov);
            nx[I_SUB_TRUE_ACC] |= bit(cand);
            nx[I_SUB_TRUE_PROV] |= bit(cand_prov);
            nx[I_SUB_ACC] = cand;
        } else {
            if cfg.claim_records_account {
                nx[I_POOL_HIST_ACC] |= bit(cand);
            }
            nx[I_POOL_HIST_PROV] |= bit(cand_prov);
            nx[I_TRUE_ACC] |= bit(cand);
            nx[I_TRUE_PROV] |= bit(cand_prov);
            nx[I_ACTIVE_ACC] = cand;
        }
        nx[I_SUBSTEP] = SUB_BACKUP_RUN;
        nx[I_HOPS] = (s[I_HOPS] + 1).min(MAX_TURN_HOPS + 1);
        if !cfg.defer_reactive_notice {
            nx[I_NOTICE_EMITTED] = 1;
            nx[I_TARGET_EXEC_OK] = 0;
        }
        let scope = if in_subagent { "Subagent" } else { "Pass" };
        push_claim_or_state(
            out,
            ClaimTransition {
                label: format!("prog:{scope}ClaimBackup(acc={cand})"),
                state: s,
                in_subagent,
                from_acc,
                cand,
                next: nx,
            },
        );
        return;
    }

    if !cfg.stop_on_exhausted {
        let mut loop_nx = *s;
        loop_nx[I_CAND_IDX] = 0;
        loop_nx[I_HOPS] = (s[I_HOPS] + 1).min(MAX_TURN_HOPS + 1);
        if loop_nx[I_HOPS] > MAX_TURN_HOPS {
            out.push(Step {
                label: "mut:ExhaustedRetryLoop".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol(
                    "F6 백업 소진 뒤 즉시 중단하지 않고 재시도 루프로 홉 상한을 초과했다",
                ),
            });
        } else {
            out.push(Step {
                label: "mut:ExhaustedRetryReset".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(loop_nx),
            });
        }
        return;
    }

    if in_subagent {
        let nx = enter_synthesis_from_subagent(s, cfg);
        out.push(Step {
            label: "prog:SubagentExhausted->Synthesis".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx),
        });
    } else {
        let nx = enter_terminal(s, PH_FAILED);
        out.push(Step {
            label: "prog:AllExhausted->Failed".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx),
        });
    }
}

fn trans_failover(s: &FailoverState, cfg: &FailoverCfg) -> Vec<Step<FailoverState>> {
    let mut out = Vec::new();
    let phase = s[I_PHASE];

    if s[I_NOTICE_EMITTED] == 1 && s[I_TARGET_EXEC_OK] == 0 {
        out.push(Step {
            label: "check:F4".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(
                "F4 백업 실행 성공 전에 페일오버 알림 또는 tool_event가 먼저 발행됐다",
            ),
        });
    }
    if s[I_HOPS] > MAX_TURN_HOPS {
        out.push(Step {
            label: "check:F6".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("F6 페일오버 홉 수가 턴 상한을 초과했다"),
        });
    }

    if is_terminal(s) {
        return out;
    }

    if phase == PH_INIT {
        for pol in [
            POL_OFF_LISTED,
            POL_ON_EMPTY,
            POL_ON_LISTED,
            POL_ON_CLASS_B_OFF,
            POL_BOT_NO_FAILOVER,
        ] {
            for deep in [0, 1] {
                for prim_lim in [0, 1] {
                    let mut nx = INIT_STATE;
                    nx[I_POL] = pol;
                    nx[I_DEEP] = deep;
                    nx[I_PRIM_LIM] = prim_lim;
                    nx[I_ACTIVE_ACC] = ACC_C1;
                    if prim_lim == 1 {
                        nx[I_PHASE] = PH_PROACTIVE;
                        nx[I_POOL_HIST_ACC] = bit(ACC_C1);
                        nx[I_POOL_HIST_PROV] = bit(PROV_CLAUDE);
                        nx[I_TRUE_ACC] = bit(ACC_C1);
                        nx[I_TRUE_PROV] = bit(PROV_CLAUDE);
                    } else {
                        nx[I_PHASE] = PH_PASS1;
                    }
                    out.push(Step {
                        label: format!("env:StartTurn(pol={pol},deep={deep},prim_lim={prim_lim})"),
                        kind: StepKind::Env,
                        target: Outcome::State(nx),
                    });
                }
            }
        }
        return out;
    }

    if phase == PH_PROACTIVE {
        let can_failover = !cfg.enforce_failover_on_limit || pol_failover_on_limit(s[I_POL]);
        let mut cursor_state = *s;
        let cur_acc = s[I_POOL_HIST_ACC] | bit(ACC_C1);
        let cur_prov = s[I_POOL_HIST_PROV] | bit(PROV_CLAUDE);
        cursor_state[I_POOL_HIST_ACC] = cur_acc;
        cursor_state[I_POOL_HIST_PROV] = cur_prov;
        cursor_state[I_TRUE_ACC] |= bit(ACC_C1);
        cursor_state[I_TRUE_PROV] |= bit(PROV_CLAUDE);
        cursor_state[I_CUR_FROM] = ACC_C1;
        cursor_state[I_CUR_ACC] = cur_acc;
        cursor_state[I_CUR_PROV] = cur_prov;

        let chosen = if can_failover {
            CAND_ORDER.into_iter().find(|&cand| {
                pool_has_candidate(s[I_PRIM_LIM], cand)
                    && candidate_allowed_impl(s[I_POL], ACC_C1, cur_acc, cur_prov, cand, cfg)
            })
        } else {
            None
        };

        if let Some(cand) = chosen {
            let cand_prov = acc_provider(cand);
            let mut nx = cursor_state;
            nx[I_PHASE] = PH_PASS1;
            nx[I_ACTIVE_ACC] = cand;
            nx[I_PROACTIVE_PEND] = 1;
            if cfg.claim_records_account {
                nx[I_POOL_HIST_ACC] |= bit(cand);
            }
            nx[I_POOL_HIST_PROV] |= bit(cand_prov);
            nx[I_TRUE_ACC] |= bit(cand);
            nx[I_TRUE_PROV] |= bit(cand_prov);
            nx[I_PREV_ACC] = nx[I_TRUE_ACC];
            nx[I_PREV_PROV] = nx[I_TRUE_PROV];
            if !cfg.preserve_hist_proactive_to_pass1 {
                nx[I_POOL_HIST_ACC] = 0;
                nx[I_POOL_HIST_PROV] = 0;
            }
            clear_cursor(&mut nx);
            nx[I_HOPS] = (s[I_HOPS] + 1).min(MAX_TURN_HOPS + 1);
            if !cfg.defer_proactive_notice {
                nx[I_NOTICE_EMITTED] = 1;
                nx[I_TARGET_EXEC_OK] = 0;
            }
            push_claim_or_state(
                out.as_mut(),
                ClaimTransition {
                    label: format!("prog:ProactiveSwitch(to={cand})->Pass1"),
                    state: &cursor_state,
                    in_subagent: false,
                    from_acc: ACC_C1,
                    cand,
                    next: nx,
                },
            );
        } else {
            let mut nx = *s;
            nx[I_PHASE] = PH_PASS1;
            nx[I_PROACTIVE_PEND] = 0;
            nx[I_PREV_ACC] = nx[I_TRUE_ACC];
            nx[I_PREV_PROV] = nx[I_TRUE_PROV];
            if !cfg.preserve_hist_proactive_to_pass1 {
                nx[I_POOL_HIST_ACC] = 0;
                nx[I_POOL_HIST_PROV] = 0;
            }
            clear_cursor(&mut nx);
            out.push(Step {
                label: "prog:ProactiveNone->Pass1".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        }
        return out;
    }

    if matches!(phase, PH_PASS1 | PH_PASS2 | PH_SYNTHESIS) {
        match s[I_SUBSTEP] {
            SUB_READY => {
                transition_after_parent_pass_ok(&mut out, s, cfg);

                if phase == PH_PASS1 && s[I_DEEP] == 0 && s[I_RESEEDED] == 0 {
                    let mut reseed = *s;
                    reseed[I_RESEEDED] = 1;
                    out.push(Step {
                        label: "env:SessionNotFound->SingleReseed".to_string(),
                        kind: StepKind::Env,
                        target: Outcome::State(reseed),
                    });
                }

                let can_failover =
                    !cfg.enforce_failover_on_limit || pol_failover_on_limit(s[I_POL]);
                if can_failover {
                    let rl = begin_parent_failover(s, false, cfg);
                    out.push(Step {
                        label: format!("env:PassRateLimit(phase={phase},acc={})", s[I_ACTIVE_ACC]),
                        kind: StepKind::Env,
                        target: Outcome::State(rl),
                    });
                } else {
                    let fail = enter_terminal(s, PH_FAILED);
                    out.push(Step {
                        label: format!("env:PassRateLimitNoFailover(phase={phase})"),
                        kind: StepKind::Env,
                        target: Outcome::State(fail),
                    });
                }

                if cfg.block_non_limit_failover {
                    let fail = enter_terminal(s, PH_FAILED);
                    out.push(Step {
                        label: format!("env:PassAuthError->Failed(phase={phase})"),
                        kind: StepKind::Env,
                        target: Outcome::State(fail),
                    });
                } else {
                    let auth_fo = begin_parent_failover(s, true, cfg);
                    out.push(Step {
                        label: format!("mut:PassAuthErrorTriggersFailover(phase={phase})"),
                        kind: StepKind::Env,
                        target: Outcome::State(auth_fo),
                    });
                }
            }
            SUB_FAILOVER => {
                step_failover_loop(&mut out, s, false, cfg);
            }
            SUB_BACKUP_RUN => {
                transition_after_parent_pass_ok(&mut out, s, cfg);

                let mut rl = *s;
                rl[I_SUBSTEP] = SUB_FAILOVER;
                clear_notice(&mut rl);
                out.push(Step {
                    label: format!("env:BackupRateLimit(acc={})", s[I_ACTIVE_ACC]),
                    kind: StepKind::Env,
                    target: Outcome::State(rl),
                });

                let fail = enter_terminal(s, PH_FAILED);
                out.push(Step {
                    label: format!("env:BackupAuthError->Failed(acc={})", s[I_ACTIVE_ACC]),
                    kind: StepKind::Env,
                    target: Outcome::State(fail),
                });
            }
            _ => {}
        }
        return out;
    }

    if phase == PH_SUBAGENT {
        match s[I_SUBSTEP] {
            SUB_READY => {
                let ok_syn = enter_synthesis_from_subagent(s, cfg);
                out.push(Step {
                    label: format!("env:SubagentOk(acc={})->Synthesis", s[I_SUB_ACC]),
                    kind: StepKind::Env,
                    target: Outcome::State(ok_syn),
                });

                let can_failover =
                    !cfg.enforce_failover_on_limit || pol_failover_on_limit(s[I_SUB_POL]);
                if can_failover {
                    let rl = begin_subagent_failover(s, false, cfg);
                    out.push(Step {
                        label: format!("env:SubagentRateLimit(acc={})", s[I_SUB_ACC]),
                        kind: StepKind::Env,
                        target: Outcome::State(rl),
                    });
                } else {
                    let err_syn = enter_synthesis_from_subagent(s, cfg);
                    out.push(Step {
                        label: "env:SubagentRateLimitNoFailover->Synthesis".to_string(),
                        kind: StepKind::Env,
                        target: Outcome::State(err_syn),
                    });
                }

                if cfg.block_non_limit_failover {
                    let err_syn = enter_synthesis_from_subagent(s, cfg);
                    out.push(Step {
                        label: format!("env:SubagentAuthError(acc={})->Synthesis", s[I_SUB_ACC]),
                        kind: StepKind::Env,
                        target: Outcome::State(err_syn),
                    });
                } else {
                    let auth_fo = begin_subagent_failover(s, true, cfg);
                    out.push(Step {
                        label: format!(
                            "mut:SubagentAuthErrorTriggersFailover(acc={})",
                            s[I_SUB_ACC]
                        ),
                        kind: StepKind::Env,
                        target: Outcome::State(auth_fo),
                    });
                }
            }
            SUB_FAILOVER => {
                step_failover_loop(&mut out, s, true, cfg);
            }
            SUB_BACKUP_RUN => {
                let ok_syn = enter_synthesis_from_subagent(s, cfg);
                out.push(Step {
                    label: format!("env:SubagentBackupOk(acc={})->Synthesis", s[I_SUB_ACC]),
                    kind: StepKind::Env,
                    target: Outcome::State(ok_syn),
                });

                let mut rl = *s;
                rl[I_SUBSTEP] = SUB_FAILOVER;
                clear_notice(&mut rl);
                out.push(Step {
                    label: format!("env:SubagentBackupRateLimit(acc={})", s[I_SUB_ACC]),
                    kind: StepKind::Env,
                    target: Outcome::State(rl),
                });

                let err_syn = enter_synthesis_from_subagent(s, cfg);
                out.push(Step {
                    label: format!(
                        "env:SubagentBackupAuthError(acc={})->Synthesis",
                        s[I_SUB_ACC]
                    ),
                    kind: StepKind::Env,
                    target: Outcome::State(err_syn),
                });
            }
            _ => {}
        }
    }

    out
}

fn sinks_failover(_s: &FailoverState) -> Vec<&'static str> {
    Vec::new()
}

fn run_model(cfg: &FailoverCfg, show: bool) -> ExploreResult<FailoverState> {
    explore(
        INIT_STATE,
        cfg,
        show,
        trans_failover,
        sinks_failover,
        Some(|_: &FailoverState| "F6"),
        Some(is_terminal),
    )
}

fn failover_mutations() -> Vec<(FailoverCfg, &'static str, &'static [&'static str])> {
    vec![
        (
            FailoverCfg {
                preserve_hist_proactive_to_pass1: false,
                ..FailoverCfg::default()
            },
            "mut_r1_b1_drop_hist_proactive_to_pass1 사전전환->1단계 이력 유실 (#322 R1 B1)",
            &["F1"],
        ),
        (
            FailoverCfg {
                preserve_hist_pass1_to_pass2: false,
                ..FailoverCfg::default()
            },
            "mut_r1_b1_drop_hist_pass1_to_pass2 심화 1단계->2단계 이력 유실 (#322 R1 B1)",
            &["F1"],
        ),
        (
            FailoverCfg {
                preserve_hist_main_to_subagent: false,
                ..FailoverCfg::default()
            },
            "mut_drop_hist_main_to_subagent 메인->하위 에이전트 이력 유실",
            &["F1", "F7"],
        ),
        (
            FailoverCfg {
                preserve_hist_fanout_to_synthesis: false,
                ..FailoverCfg::default()
            },
            "mut_drop_hist_fanout_to_synthesis 팬아웃->종합 단계 이력 유실",
            &["F1"],
        ),
        (
            FailoverCfg {
                enforce_opt_in_off: false,
                ..FailoverCfg::default()
            },
            "mut_ignore_opt_in_off autoSwitchOnLimit=false 관문 생략",
            &["F2"],
        ),
        (
            FailoverCfg {
                enforce_class_b_off: false,
                ..FailoverCfg::default()
            },
            "mut_ignore_class_b_off AFDESK_B_OFF=1 차단 생략",
            &["F2"],
        ),
        (
            FailoverCfg {
                block_non_limit_failover: false,
                ..FailoverCfg::default()
            },
            "mut_failover_on_auth_error 인증 오류에서 페일오버 허용",
            &["F2"],
        ),
        (
            FailoverCfg {
                claim_records_account: false,
                ..FailoverCfg::default()
            },
            "mut_claim_no_account_record claim_candidate 계정 이력 기록 누락",
            &["F1"],
        ),
        (
            FailoverCfg {
                enforce_failover_on_limit: false,
                ..FailoverCfg::default()
            },
            "mut_ignore_failover_on_limit failover_on_limit=false 무시",
            &["F2"],
        ),
        (
            FailoverCfg {
                enforce_allowlist: false,
                ..FailoverCfg::default()
            },
            "mut_ignore_backup_allowlist backupAccountIds 허용 목록 검증 생략",
            &["F3"],
        ),
        (
            FailoverCfg {
                defer_proactive_notice: false,
                ..FailoverCfg::default()
            },
            "mut_proactive_premature_notice 사전 전환 실행 전 알림/tool_event 선발행 (#322 R1)",
            &["F4"],
        ),
        (
            FailoverCfg {
                defer_reactive_notice: false,
                ..FailoverCfg::default()
            },
            "mut_reactive_premature_notice 반응 전환 실행 전 알림/tool_event 선발행",
            &["F4"],
        ),
        (
            FailoverCfg {
                forbid_account_reuse: false,
                ..FailoverCfg::default()
            },
            "mut_allow_account_reuse 동일 턴 내 계정 재사용 허용",
            &["F5"],
        ),
        (
            FailoverCfg {
                stop_on_exhausted: false,
                ..FailoverCfg::default()
            },
            "mut_unbounded_retry_on_exhausted 백업 소진 뒤 무한 재시도",
            &["F6"],
        ),
        (
            FailoverCfg {
                subagent_inherits_policy: false,
                ..FailoverCfg::default()
            },
            "mut_subagent_ignores_policy 하위 에이전트가 부모 페일오버 정책 미상속",
            &["F7"],
        ),
        (
            FailoverCfg {
                forbid_cross_provider_hop: false,
                ..FailoverCfg::default()
            },
            "mut_allow_cross_provider_hop 교차 프로바이더 전환 허용 (ADR-0035 P3/P5 위반)",
            &["F8"],
        ),
    ]
}

fn check_case(name: &str, cfg: &FailoverCfg, must: &[&str], show: bool) -> bool {
    let res = run_model(cfg, show);
    let ok = report(name, &res, &FIELD_NAMES, must.is_empty(), None, show);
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

fn main() -> ExitCode {
    let show = std::env::args().any(|a| a == "--trace");
    let mut ok = true;
    println!("== 모델: 복수 계정 페일오버 안 B 상태 기계 (F1~F8, #322 + ADR-0035 P3/P5) ==");
    ok &= check_case("설계(모든 불변식 활성)", &FailoverCfg::default(), &[], show);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    for (cfg, name, must) in failover_mutations() {
        ok &= check_case(name, &cfg, must, show);
    }
    if ok {
        println!("결과: 기대대로");
        ExitCode::SUCCESS
    } else {
        println!("결과: 실패");
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_failover_model_has_zero_counterexamples_and_reaches_all_phases() {
        let res = run_model(&FailoverCfg::default(), false);
        assert!(
            found(&res).is_empty(),
            "expected 0 counterexamples, got {:?}",
            found(&res)
        );
        assert!(res.cycle.is_none());
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_PROACTIVE));
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_PASS1));
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_PASS2));
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_SUBAGENT));
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_SYNTHESIS));
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_DONE));
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_FAILED));
        assert!(res.state_table.iter().any(|s| s[I_RESEEDED] == 1));
        let max_hops = res.state_table.iter().map(|s| s[I_HOPS]).max().unwrap_or(0);
        assert!((2..=MAX_TURN_HOPS).contains(&max_hops));

        assert!(res.state_table.iter().all(|s| s[I_ACTIVE_ACC] != ACC_C3));
        assert!(
            res.state_table
                .iter()
                .all(|s| { !matches!(s[I_ACTIVE_ACC], ACC_X1 | ACC_X2) })
        );
        assert!(res.state_table.iter().all(|s| {
            !(matches!(s[I_POL], POL_OFF_LISTED | POL_ON_EMPTY | POL_ON_CLASS_B_OFF)
                && matches!(s[I_ACTIVE_ACC], ACC_C2 | ACC_C3 | ACC_C4 | ACC_X2))
        }));
        assert!(res.state_table.iter().all(|s| {
            !(s[I_POL] == POL_BOT_NO_FAILOVER && (s[I_HOPS] > 0 || s[I_ACTIVE_ACC] != ACC_C1))
        }));
        assert!(res.state_table.iter().any(|s| {
            s[I_POL] == POL_ON_LISTED
                && s[I_ACTIVE_ACC] == ACC_C2
                && (s[I_TRUE_ACC] & bit(ACC_C1)) != 0
                && (s[I_TRUE_ACC] & bit(ACC_C2)) != 0
        }));
        assert!(res.state_table.iter().any(|s| {
            s[I_POL] == POL_ON_LISTED
                && s[I_ACTIVE_ACC] == ACC_C4
                && (s[I_TRUE_ACC] & bit(ACC_C1)) != 0
                && (s[I_TRUE_ACC] & bit(ACC_C2)) != 0
                && (s[I_TRUE_ACC] & bit(ACC_C4)) != 0
        }));
        assert!(res.state_table.iter().all(|s| {
            let claimed = if s[I_PHASE] == PH_SUBAGENT {
                s[I_SUB_ACC]
            } else {
                s[I_ACTIVE_ACC]
            };
            s[I_SUBSTEP] != SUB_BACKUP_RUN || matches!(claimed, ACC_C2 | ACC_C4)
        }));
        assert!(
            res.state_table.iter().all(|s| {
                s[I_PROACTIVE_PEND] != 1 || matches!(s[I_ACTIVE_ACC], ACC_C2 | ACC_C4)
            })
        );
        assert!(res.state_table.iter().any(|s| {
            s[I_POL] == POL_ON_LISTED && s[I_PHASE] == PH_SUBAGENT && s[I_SUB_ACC] == ACC_C2
        }));
        assert!(res.state_table.iter().all(|s| {
            !(s[I_POL] == POL_OFF_LISTED
                && s[I_PHASE] == PH_SUBAGENT
                && (s[I_TRUE_PROV] & bit(PROV_CLAUDE)) != 0
                && matches!(s[I_SUB_ACC], ACC_C2 | ACC_C3 | ACC_C4))
        }));
        assert!(res.state_table.iter().all(|s| {
            !(s[I_POL] == POL_OFF_LISTED
                && s[I_PHASE] == PH_SUBAGENT
                && s[I_CUR_FROM] == ACC_C1
                && matches!(s[I_SUB_ACC], ACC_C2 | ACC_C3 | ACC_C4))
        }));
        assert!(
            res.state_table.iter().all(|s| {
                !(s[I_PHASE] == PH_SUBAGENT && matches!(s[I_SUB_ACC], ACC_C3 | ACC_X2))
            })
        );
    }

    #[test]
    fn r1_b1_proactive_to_pass1_mutation_reproduces_exact_cross_phase_bounce_trace() {
        let res = run_model(
            &FailoverCfg {
                preserve_hist_proactive_to_pass1: false,
                ..FailoverCfg::default()
            },
            false,
        );
        let (msg, sid, lab) = res.viol.get("F1").expect("R1 B1 mutation must violate F1");
        assert_eq!(
            msg,
            "F1 교차 단계 이력 유실로 이전 단계에서 시도한 계정을 재사용했다"
        );
        let mut steps = af_design_model::trace(&res.parent, *sid);
        steps.push(lab.clone());
        assert_eq!(
            steps,
            vec![
                "env:StartTurn(pol=2,deep=0,prim_lim=1)",
                "prog:ProactiveSwitch(to=1)->Pass1",
                "env:DelegateSubagent(slot=0)",
                "env:SubagentRateLimit(acc=0)",
                "prog:SubagentClaimBackup(acc=1)",
            ]
        );
    }

    #[test]
    fn fanout_to_synthesis_mutation_reproduces_exact_second_backup_bounce_trace() {
        let res = run_model(
            &FailoverCfg {
                preserve_hist_fanout_to_synthesis: false,
                ..FailoverCfg::default()
            },
            false,
        );
        let (msg, sid, lab) = res
            .viol
            .get("F1")
            .expect("fanout to synthesis mutation must violate F1");
        assert_eq!(
            msg,
            "F1 교차 단계 이력 유실로 이전 단계에서 시도한 계정을 재사용했다"
        );
        let mut steps = af_design_model::trace(&res.parent, *sid);
        steps.push(lab.clone());
        assert_eq!(
            steps,
            vec![
                "env:StartTurn(pol=2,deep=0,prim_lim=1)",
                "prog:ProactiveSwitch(to=1)->Pass1",
                "env:PassRateLimit(phase=2,acc=1)",
                "prog:PassClaimBackup(acc=5)",
                "env:DelegateSubagent(slot=0)",
                "env:SubagentOk(acc=0)->Synthesis",
                "env:PassRateLimit(phase=5,acc=5)",
                "prog:PassClaimBackup(acc=1)",
            ]
        );
    }

    #[test]
    fn claim_no_account_record_mutation_reproduces_exact_reuse_trace() {
        let res = run_model(
            &FailoverCfg {
                claim_records_account: false,
                ..FailoverCfg::default()
            },
            false,
        );
        let (msg, sid, lab) = res
            .viol
            .get("F1")
            .expect("claim without account record must violate F1");
        assert_eq!(
            msg,
            "F1 교차 단계 이력 유실로 이전 단계에서 시도한 계정을 재사용했다"
        );
        let mut steps = af_design_model::trace(&res.parent, *sid);
        steps.push(lab.clone());
        assert_eq!(
            steps,
            vec![
                "env:StartTurn(pol=2,deep=0,prim_lim=1)",
                "prog:ProactiveSwitch(to=1)->Pass1",
                "env:DelegateSubagent(slot=0)",
                "env:SubagentRateLimit(acc=0)",
                "prog:SubagentClaimBackup(acc=1)",
            ]
        );
    }

    #[test]
    fn every_mutation_produces_expected_counterexample() {
        for (cfg, name, must) in failover_mutations() {
            let res = run_model(&cfg, false);
            let got: BTreeSet<String> = found(&res)
                .into_iter()
                .map(|n| n.split('(').next().unwrap_or("").to_string())
                .collect();
            for expected in must {
                assert!(
                    got.contains(*expected),
                    "mutation {name} missed expected {expected}, got {:?}",
                    got
                );
            }
        }
    }
}
