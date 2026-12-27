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
const POL_OWNER_OPTIN_LISTED: i32 = 5;
const POL_OWNER_OPTIN_EMPTY: i32 = 6;
const POL_OWNER_OPTIN_CLASS_B_OFF: i32 = 7;
const POL_OWNER_OPTIN_NON_OWNER: i32 = 8;
const POL_OWNER_OPTIN_UNVERIFIED: i32 = 9;
const POL_NONE: i32 = -1;

const FAIL_LIMIT: i32 = 0;
const FAIL_AUTH: i32 = 1;
const FAIL_CLIENT_BLOCKED: i32 = 2;
const FAIL_POST_SIDE_EFFECT: i32 = 3;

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
const I_HEADROOM_REC: usize = 29;

const HR_REC_NONE: i32 = 0;
const HR_REC_CODEX: i32 = 1;
const HR_REC_CLAUDE_BACKUP: i32 = 2;

type FailoverState = [i32; 30];

const FIELD_NAMES: [&str; 30] = [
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
    "headroom_rec",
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
    HR_REC_NONE,
];

#[derive(Clone, Copy)]
struct FailoverCfg {
    ban_subscription_auto_failover: bool,
    enforce_opt_in_off: bool,
    enforce_class_b_off: bool,
    enforce_owner_only_opt_in: bool,
    enforce_isolated_verified_provider: bool,
    forbid_billing_inactive_target: bool,
    block_non_limit_failover: bool,
    block_client_blocked_cascade: bool,
    block_post_side_effect_retry: bool,
    enforce_failover_on_limit: bool,
    enforce_allowlist: bool,
    defer_proactive_notice: bool,
    defer_reactive_notice: bool,
    forbid_account_reuse: bool,
    forbid_cross_provider_hop: bool,
    forbid_headroom_runtime_switch: bool,
    forbid_headroom_same_provider_fallback: bool,
    stop_on_exhausted: bool,
    subagent_inherits_policy: bool,
}

impl Default for FailoverCfg {
    fn default() -> Self {
        Self {
            ban_subscription_auto_failover: true,
            enforce_opt_in_off: true,
            enforce_class_b_off: true,
            enforce_owner_only_opt_in: true,
            enforce_isolated_verified_provider: true,
            forbid_billing_inactive_target: true,
            block_non_limit_failover: true,
            block_client_blocked_cascade: true,
            block_post_side_effect_retry: true,
            enforce_failover_on_limit: true,
            enforce_allowlist: true,
            defer_proactive_notice: true,
            defer_reactive_notice: true,
            forbid_account_reuse: true,
            forbid_cross_provider_hop: true,
            forbid_headroom_runtime_switch: true,
            forbid_headroom_same_provider_fallback: true,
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
            POL_ON_EMPTY
                | POL_ON_LISTED
                | POL_ON_CLASS_B_OFF
                | POL_BOT_NO_FAILOVER
                | POL_OWNER_OPTIN_LISTED
                | POL_OWNER_OPTIN_EMPTY
                | POL_OWNER_OPTIN_CLASS_B_OFF
                | POL_OWNER_OPTIN_NON_OWNER
                | POL_OWNER_OPTIN_UNVERIFIED
        )
    } else {
        false
    }
}

fn pol_is_owner_opt_in(pol: i32, prov: i32) -> bool {
    prov == PROV_CLAUDE
        && matches!(
            pol,
            POL_OWNER_OPTIN_LISTED
                | POL_OWNER_OPTIN_EMPTY
                | POL_OWNER_OPTIN_CLASS_B_OFF
                | POL_OWNER_OPTIN_NON_OWNER
                | POL_OWNER_OPTIN_UNVERIFIED
        )
}

fn pol_is_owner_initiator(pol: i32) -> bool {
    pol != POL_OWNER_OPTIN_NON_OWNER
}

fn pol_is_provider_isolated_verified(pol: i32) -> bool {
    pol != POL_OWNER_OPTIN_UNVERIFIED
}

fn pol_class_b_off(pol: i32) -> bool {
    matches!(pol, POL_ON_CLASS_B_OFF | POL_OWNER_OPTIN_CLASS_B_OFF)
}

fn pol_has_explicit_allowlist(pol: i32, prov: i32) -> bool {
    prov == PROV_CLAUDE
        && matches!(
            pol,
            POL_OFF_LISTED
                | POL_ON_LISTED
                | POL_ON_CLASS_B_OFF
                | POL_BOT_NO_FAILOVER
                | POL_OWNER_OPTIN_LISTED
                | POL_OWNER_OPTIN_CLASS_B_OFF
                | POL_OWNER_OPTIN_NON_OWNER
                | POL_OWNER_OPTIN_UNVERIFIED
        )
}

fn is_target_billing_inactive_or_unverified(acc: i32) -> bool {
    acc == ACC_C3
}

#[cfg(test)]
fn pol_owner_opt_in_effective(pol: i32, prov: i32) -> bool {
    pol_is_owner_opt_in(pol, prov)
        && !pol_class_b_off(pol)
        && pol_is_owner_initiator(pol)
        && pol_is_provider_isolated_verified(pol)
}

fn pol_in_allowlist(pol: i32, prov: i32, acc: i32) -> bool {
    if prov != PROV_CLAUDE {
        return false;
    }
    if pol == POL_OWNER_OPTIN_EMPTY {
        return acc_provider(acc) == PROV_CLAUDE;
    }
    pol_has_explicit_allowlist(pol, prov) && matches!(acc, ACC_C2 | ACC_C4)
}

fn pool_has_candidate(prim_lim: i32, acc: i32) -> bool {
    !(prim_lim == 1 && acc == ACC_C1)
}

fn candidate_allowed_impl(
    pol: i32,
    from_acc: i32,
    cur_acc: i32,
    cur_prov: i32,
    headroom_rec: i32,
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
    if from_prov != cand_prov {
        let headroom_runtime_bypass = !cfg.forbid_headroom_runtime_switch
            && headroom_rec == HR_REC_CODEX
            && cand_prov == PROV_CODEX;
        if cfg.forbid_cross_provider_hop && !headroom_runtime_bypass {
            return false;
        }
    }
    let same_provider_hop = from_prov == cand_prov || (cur_prov & bit(cand_prov)) != 0;
    if !same_provider_hop {
        return true;
    }
    let headroom_same_prov_bypass = !cfg.forbid_headroom_same_provider_fallback
        && headroom_rec == HR_REC_CLAUDE_BACKUP
        && from_prov == cand_prov;
    if headroom_same_prov_bypass {
        return true;
    }
    let explicit_owner_opt_in = pol_is_owner_opt_in(pol, cand_prov);
    if !explicit_owner_opt_in && cfg.ban_subscription_auto_failover {
        return false;
    }
    if cfg.enforce_class_b_off && pol_class_b_off(pol) {
        return false;
    }
    if cfg.enforce_opt_in_off && !pol_opt_in(pol, cand_prov) {
        return false;
    }
    if explicit_owner_opt_in && cfg.enforce_owner_only_opt_in && !pol_is_owner_initiator(pol) {
        return false;
    }
    if explicit_owner_opt_in
        && cfg.enforce_isolated_verified_provider
        && !pol_is_provider_isolated_verified(pol)
    {
        return false;
    }
    if cfg.forbid_billing_inactive_target && is_target_billing_inactive_or_unverified(cand) {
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
    headroom_rec: i32,
    cfg: &FailoverCfg,
) -> i32 {
    let mut mask = 0;
    for cand in CAND_ORDER {
        if pool_has_candidate(prim_lim, cand)
            && candidate_allowed_impl(pol, from_acc, cur_acc, cur_prov, headroom_rec, cand, cfg)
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
    let cur_acc = s[I_CUR_ACC];

    match s[I_NON_LIMIT] {
        FAIL_AUTH => {
            viols.push("F2 한도 외 오류(인증 오류)에서 페일오버 전환이 발생했다");
        }
        FAIL_CLIENT_BLOCKED => {
            viols.push(
                "F2 클라이언트 전역 차단 서킷 브레이커 위반으로 형제 계정 연쇄 전환이 발생했다",
            );
        }
        FAIL_POST_SIDE_EFFECT => {
            viols.push("F2 부작용 발생 뒤 턴 내 자동 재시도가 발생했다");
        }
        _ => {}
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
        if !pol_is_owner_opt_in(true_pol, cand_prov) {
            viols.push("F2 구독 계정 자동 전환·순환 전면 금지(#1982) 위반: 구형 autoSwitchOnLimit=true에서도 자동 전환은 0회여야 한다");
            if in_subagent && eff_pol != true_pol {
                viols.push("F7 하위 에이전트가 부모 구독 자동 전환 금지 정책을 상속하지 못했다");
            }
        } else {
            if pol_class_b_off(true_pol) {
                viols.push("F2 AFDESK_B_OFF=1 상태에서 소유자 옵트인 자동 순환이 발생했다");
            }
            if !pol_is_owner_initiator(true_pol) {
                viols.push("F2 비소유자 시작 턴에서 소유자 옵트인 자동 순환이 발생했다");
            }
            if !pol_is_provider_isolated_verified(true_pol) {
                viols.push("F2 미검증·비격리 제공자에서 소유자 옵트인 자동 순환이 발생했다");
            }
        }
        if is_target_billing_inactive_or_unverified(cand) {
            viols.push("F3 billing_inactive 또는 미검증 대상 계정으로 자동 순환이 발생했다");
        }
        if !pol_in_allowlist(true_pol, cand_prov, cand) {
            viols.push("F3 backupAccountIds 허용 목록 밖의 동종 프로바이더 계정으로 전환했다");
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
    let mut viols = check_claim_violations(
        claim.state,
        claim.in_subagent,
        claim.from_acc,
        claim.cand,
        claim.next[I_HOPS],
    );
    if claim.next[I_NOTICE_EMITTED] == 1 && claim.next[I_TARGET_EXEC_OK] == 0 {
        viols.push("F4 백업 실행 성공 전에 페일오버 알림 또는 tool_event가 먼저 발행됐다");
    }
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
            nx[I_SUB_HIST_ACC] = nx[I_POOL_HIST_ACC];
            nx[I_SUB_HIST_PROV] = nx[I_POOL_HIST_PROV];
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

fn begin_parent_failover(s: &FailoverState, fail_kind: i32, cfg: &FailoverCfg) -> FailoverState {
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
    nx[I_CAND_MASK] = compute_eligible_mask(
        s[I_POL],
        s[I_PRIM_LIM],
        from,
        cur_acc,
        cur_prov,
        s[I_HEADROOM_REC],
        cfg,
    );
    nx[I_CAND_IDX] = 0;
    nx[I_SUBSTEP] = SUB_FAILOVER;
    nx[I_NON_LIMIT] = fail_kind;
    nx
}

fn begin_subagent_failover(s: &FailoverState, fail_kind: i32, cfg: &FailoverCfg) -> FailoverState {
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
    nx[I_CAND_MASK] = compute_eligible_mask(
        s[I_SUB_POL],
        s[I_PRIM_LIM],
        from,
        cur_acc,
        cur_prov,
        s[I_HEADROOM_REC],
        cfg,
    );
    nx[I_CAND_IDX] = 0;
    nx[I_SUBSTEP] = SUB_FAILOVER;
    nx[I_NON_LIMIT] = fail_kind;
    nx
}

fn enter_synthesis_from_subagent(s: &FailoverState, _cfg: &FailoverCfg) -> FailoverState {
    let mut nx = *s;
    nx[I_PHASE] = PH_SYNTHESIS;
    clear_cursor(&mut nx);
    clear_subagent(&mut nx);
    clear_notice(&mut nx);
    nx[I_PREV_ACC] = nx[I_TRUE_ACC];
    nx[I_PREV_PROV] = nx[I_TRUE_PROV];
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

    if !cfg.forbid_account_reuse && idx == 0 && (mask & bit(from_acc)) != 0 {
        let mut nx = *s;
        nx[I_HOPS] = (s[I_HOPS] + 1).min(MAX_TURN_HOPS + 1);
        push_claim_or_state(
            out,
            ClaimTransition {
                label: format!("mut:ReuseActiveAccount(acc={from_acc})"),
                state: s,
                in_subagent,
                from_acc,
                cand: from_acc,
                next: nx,
            },
        );
    }

    while idx < CAND_ORDER.len() {
        let cand = CAND_ORDER[idx];
        idx += 1;
        if (mask & bit(cand)) == 0 {
            continue;
        }
        if !candidate_allowed_impl(
            eff_pol,
            from_acc,
            s[I_CUR_ACC],
            s[I_CUR_PROV],
            s[I_HEADROOM_REC],
            cand,
            cfg,
        ) {
            continue;
        }
        let cand_prov = acc_provider(cand);
        let mut nx = *s;
        nx[I_CAND_IDX] = idx as i32;
        nx[I_CUR_ACC] |= bit(cand);
        nx[I_CUR_PROV] |= bit(cand_prov);
        if in_subagent {
            nx[I_SUB_HIST_ACC] |= bit(cand);
            nx[I_SUB_HIST_PROV] |= bit(cand_prov);
            nx[I_SUB_TRUE_ACC] |= bit(cand);
            nx[I_SUB_TRUE_PROV] |= bit(cand_prov);
            nx[I_SUB_ACC] = cand;
        } else {
            nx[I_POOL_HIST_ACC] |= bit(cand);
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
            POL_OWNER_OPTIN_LISTED,
            POL_OWNER_OPTIN_EMPTY,
            POL_OWNER_OPTIN_CLASS_B_OFF,
            POL_OWNER_OPTIN_NON_OWNER,
            POL_OWNER_OPTIN_UNVERIFIED,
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
                    && candidate_allowed_impl(
                        s[I_POL],
                        ACC_C1,
                        cur_acc,
                        cur_prov,
                        s[I_HEADROOM_REC],
                        cand,
                        cfg,
                    )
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
            nx[I_POOL_HIST_ACC] |= bit(cand);
            nx[I_POOL_HIST_PROV] |= bit(cand_prov);
            nx[I_TRUE_ACC] |= bit(cand);
            nx[I_TRUE_PROV] |= bit(cand_prov);
            nx[I_PREV_ACC] = nx[I_TRUE_ACC];
            nx[I_PREV_PROV] = nx[I_TRUE_PROV];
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

                if s[I_HEADROOM_REC] == HR_REC_NONE && phase == PH_PASS1 {
                    for (rec, name) in [
                        (HR_REC_CODEX, "codex"),
                        (HR_REC_CLAUDE_BACKUP, "claude_backup"),
                    ] {
                        let mut rx = *s;
                        rx[I_HEADROOM_REC] = rec;
                        out.push(Step {
                            label: format!("env:HeadroomSignalArrives(rec={name})"),
                            kind: StepKind::Env,
                            target: Outcome::State(rx),
                        });
                    }
                }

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
                    let rl = begin_parent_failover(s, FAIL_LIMIT, cfg);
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
                    let auth_fo = begin_parent_failover(s, FAIL_AUTH, cfg);
                    out.push(Step {
                        label: format!("mut:PassAuthErrorTriggersFailover(phase={phase})"),
                        kind: StepKind::Env,
                        target: Outcome::State(auth_fo),
                    });
                }

                if cfg.block_client_blocked_cascade {
                    let fail = enter_terminal(s, PH_FAILED);
                    out.push(Step {
                        label: format!("env:PassClientBlocked->Failed(phase={phase})"),
                        kind: StepKind::Env,
                        target: Outcome::State(fail),
                    });
                } else {
                    let cb_fo = begin_parent_failover(s, FAIL_CLIENT_BLOCKED, cfg);
                    out.push(Step {
                        label: format!("mut:PassClientBlockedCascades(phase={phase})"),
                        kind: StepKind::Env,
                        target: Outcome::State(cb_fo),
                    });
                }

                if cfg.block_post_side_effect_retry {
                    let fail = enter_terminal(s, PH_FAILED);
                    out.push(Step {
                        label: format!("env:PassPostSideEffectLimit->Failed(phase={phase})"),
                        kind: StepKind::Env,
                        target: Outcome::State(fail),
                    });
                } else {
                    let se_fo = begin_parent_failover(s, FAIL_POST_SIDE_EFFECT, cfg);
                    out.push(Step {
                        label: format!("mut:PassPostSideEffectRetriesInTurn(phase={phase})"),
                        kind: StepKind::Env,
                        target: Outcome::State(se_fo),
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
                    let rl = begin_subagent_failover(s, FAIL_LIMIT, cfg);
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
                    let auth_fo = begin_subagent_failover(s, FAIL_AUTH, cfg);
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
                ban_subscription_auto_failover: false,
                ..FailoverCfg::default()
            },
            "mut_legacy_opt_in_auto_switch 구형 autoSwitchOnLimit=true로 구독 자동 전환 허용 (#1982 위반)",
            &["F2"],
        ),
        (
            FailoverCfg {
                ban_subscription_auto_failover: false,
                enforce_opt_in_off: false,
                ..FailoverCfg::default()
            },
            "mut_ignore_opt_in_off autoSwitchOnLimit=false 관문 생략",
            &["F2"],
        ),
        (
            FailoverCfg {
                ban_subscription_auto_failover: false,
                enforce_class_b_off: false,
                ..FailoverCfg::default()
            },
            "mut_ignore_class_b_off AFDESK_B_OFF=1 차단 생략",
            &["F2"],
        ),
        (
            FailoverCfg {
                ban_subscription_auto_failover: false,
                block_non_limit_failover: false,
                ..FailoverCfg::default()
            },
            "mut_failover_on_auth_error 인증 오류에서 페일오버 허용",
            &["F2"],
        ),
        (
            FailoverCfg {
                ban_subscription_auto_failover: false,
                enforce_failover_on_limit: false,
                ..FailoverCfg::default()
            },
            "mut_ignore_failover_on_limit failover_on_limit=false 무시",
            &["F2"],
        ),
        (
            FailoverCfg {
                ban_subscription_auto_failover: false,
                enforce_allowlist: false,
                ..FailoverCfg::default()
            },
            "mut_ignore_backup_allowlist backupAccountIds 허용 목록 검증 생략",
            &["F2", "F3"],
        ),
        (
            FailoverCfg {
                ban_subscription_auto_failover: false,
                defer_proactive_notice: false,
                ..FailoverCfg::default()
            },
            "mut_proactive_premature_notice 사전 전환 실행 전 알림/tool_event 선발행",
            &["F2", "F4"],
        ),
        (
            FailoverCfg {
                ban_subscription_auto_failover: false,
                defer_reactive_notice: false,
                ..FailoverCfg::default()
            },
            "mut_reactive_premature_notice 반응 전환 실행 전 알림/tool_event 선발행",
            &["F2", "F4"],
        ),
        (
            FailoverCfg {
                ban_subscription_auto_failover: false,
                enforce_allowlist: false,
                forbid_account_reuse: false,
                ..FailoverCfg::default()
            },
            "mut_allow_account_reuse 동일 턴 내 계정 재사용 허용",
            &["F2", "F5"],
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
                ban_subscription_auto_failover: false,
                subagent_inherits_policy: false,
                ..FailoverCfg::default()
            },
            "mut_subagent_ignores_policy 하위 에이전트가 부모 페일오버 정책 미상속",
            &["F2", "F7"],
        ),
        (
            FailoverCfg {
                forbid_cross_provider_hop: false,
                ..FailoverCfg::default()
            },
            "mut_allow_cross_provider_hop 교차 프로바이더 전환 허용 (ADR-0035 P3/P5 위반)",
            &["F8"],
        ),
        (
            FailoverCfg {
                forbid_headroom_runtime_switch: false,
                ..FailoverCfg::default()
            },
            "mut_headroom_triggers_runtime_switch 제공자 추천이 실행 중 교차 프로바이더 자동 전환 유발 (#2408)",
            &["F8"],
        ),
        (
            FailoverCfg {
                enforce_owner_only_opt_in: false,
                ..FailoverCfg::default()
            },
            "mut_owner_optin_non_owner 비소유자 시작 턴에서 ownerAutoRotate 자동 순환 허용",
            &["F2"],
        ),
        (
            FailoverCfg {
                enforce_isolated_verified_provider: false,
                ..FailoverCfg::default()
            },
            "mut_owner_optin_unverified_provider 미검증·비격리 제공자에서 ownerAutoRotate 허용",
            &["F2"],
        ),
        (
            FailoverCfg {
                forbid_billing_inactive_target: false,
                ..FailoverCfg::default()
            },
            "mut_owner_optin_billing_inactive_target billing_inactive·미검증 대상 계정 선택 허용",
            &["F3"],
        ),
        (
            FailoverCfg {
                block_client_blocked_cascade: false,
                ..FailoverCfg::default()
            },
            "mut_client_blocked_cascade 클라이언트 전역 차단 오류에서 형제 계정 연쇄 전환 허용",
            &["F2"],
        ),
        (
            FailoverCfg {
                block_post_side_effect_retry: false,
                ..FailoverCfg::default()
            },
            "mut_post_side_effect_in_turn_retry 부작용 발생 뒤 턴 내 자동 재시도 허용",
            &["F2"],
        ),
        (
            FailoverCfg {
                forbid_headroom_same_provider_fallback: false,
                ..FailoverCfg::default()
            },
            "mut_headroom_triggers_same_provider_switch 제공자 추천이 같은 제공자 계정 자동 선택 유발 (#2408)",
            &["F2"],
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
    println!(
        "== 모델: 복수 계정 페일오버 안 B 및 추천 비전환 상태 기계 (F1~F8, #322 + ADR-0035 + #2408) =="
    );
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
        assert!(
            res.state_table
                .iter()
                .all(|s| { pol_owner_opt_in_effective(s[I_POL], PROV_CLAUDE) || s[I_HOPS] == 0 })
        );
        assert!(res.state_table.iter().all(|s| {
            pol_owner_opt_in_effective(s[I_POL], PROV_CLAUDE) || s[I_ACTIVE_ACC] == ACC_C1
        }));
        assert!(res.state_table.iter().all(|s| {
            pol_owner_opt_in_effective(s[I_POL], PROV_CLAUDE) || s[I_PROACTIVE_PEND] == 0
        }));
        assert!(res.state_table.iter().all(|s| {
            pol_owner_opt_in_effective(s[I_POL], PROV_CLAUDE) || s[I_SUBSTEP] != SUB_BACKUP_RUN
        }));
        assert!(res.state_table.iter().any(|s| {
            pol_owner_opt_in_effective(s[I_POL], PROV_CLAUDE)
                && s[I_SUBSTEP] == SUB_BACKUP_RUN
                && matches!(s[I_ACTIVE_ACC], ACC_C2 | ACC_C4)
        }));
        assert!(res.state_table.iter().all(|s| s[I_ACTIVE_ACC] != ACC_C3));
        assert!(
            res.state_table.iter().all(|s| {
                !(s[I_PHASE] == PH_SUBAGENT && matches!(s[I_SUB_ACC], ACC_C3 | ACC_X2))
            })
        );
    }

    #[test]
    fn legacy_opt_in_auto_switch_mutation_reproduces_f2_ban_violation() {
        let res = run_model(
            &FailoverCfg {
                ban_subscription_auto_failover: false,
                ..FailoverCfg::default()
            },
            false,
        );
        let (msg, sid, lab) = res
            .viol
            .get("F2")
            .expect("legacy autoSwitchOnLimit=true mutation must violate F2");
        assert!(msg.contains("#1982"));
        let mut steps = af_design_model::trace(&res.parent, *sid);
        steps.push(lab.clone());
        assert!(!steps.is_empty());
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
