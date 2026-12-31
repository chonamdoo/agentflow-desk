#[path = "session_failover_model/limit_resume_policy.rs"]
mod limit_resume_policy;
#[path = "session_failover_model/voice_stt.rs"]
mod voice_stt;

use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, found, report};

const ACC_NONE: i32 = -1;
const ACC_C1: i32 = 0;
const ACC_C2: i32 = 1;
const ACC_C3: i32 = 2;

const CAND_ORDER: [i32; 3] = [ACC_C2, ACC_C3, ACC_C1];
const MAX_TURN_HOPS: i32 = 3;
const MAX_TURNS: i32 = 3;
const MAX_MANUAL_SWITCHES: i32 = 2;

const POL_OFF_EMPTY: i32 = 0;
const POL_OFF_LISTED_C2: i32 = 1;
const POL_ON_EMPTY: i32 = 2;
const POL_ON_LISTED_C2: i32 = 3;
const POL_ON_LISTED_ALL: i32 = 4;
const POL_ON_CLASS_B_OFF: i32 = 5;
const POL_OWNER_OPTIN_LISTED_C2: i32 = 6;
const POL_OWNER_OPTIN_EMPTY: i32 = 7;
const POL_OWNER_OPTIN_CLASS_B_OFF: i32 = 8;
const POL_OWNER_OPTIN_NON_OWNER: i32 = 9;
const POL_OWNER_OPTIN_C3_BILLING_INACTIVE: i32 = 10;

const FAIL_LIMIT: i32 = 0;
const FAIL_AUTH: i32 = 1;
const FAIL_CLIENT_BLOCKED: i32 = 2;
const FAIL_POST_SIDE_EFFECT: i32 = 3;

const PH_INIT: i32 = 0;
const PH_IDLE: i32 = 1;
const PH_PREPARE: i32 = 2;
const PH_RUN: i32 = 3;
const PH_FAILOVER_PLAN: i32 = 4;
const PH_COMMIT: i32 = 5;
const PH_DONE: i32 = 6;
const PH_FAILED: i32 = 7;
const PH_HEADROOM: i32 = 8;

const HR_NONE: i32 = 0;
const HR_READONLY_QUERY: i32 = 1;
const HR_SAME_PROV_MULTI: i32 = 2;
const HR_INELIGIBLE_PROVIDER: i32 = 3;
const HR_UNAPPLIED: i32 = 4;
const HR_CHANGED_SELECTION: i32 = 5;
const HR_COMMITTED_SEEN: i32 = 6;

const HR_SRC_NONE: i32 = 0;
const HR_SRC_USER_START: i32 = 1;
const HR_SRC_AUTH_ERR: i32 = 2;

const I_POL: usize = 0;
const I_PHASE: usize = 1;
const I_TURN_NUM: usize = 2;
const I_MANUAL_SW: usize = 3;
const I_ACTIVE_ACC: usize = 4;
const I_COMMITTED_ACC: usize = 5;
const I_RESUME_OWNER: usize = 6;
const I_SPAWN_RESUME: usize = 7;
const I_RESEED_FLAG: usize = 8;
const I_RESEED_DONE_ACC: usize = 9;
const I_DID_RESEED: usize = 10;
const I_LIM_MASK: usize = 11;
const I_TRUE_LIM_MASK: usize = 12;
const I_ATTEMPTED: usize = 13;
const I_TRUE_ATTEMPTED: usize = 14;
const I_HOPS: usize = 15;
const I_IN_FAILOVER: usize = 16;
const I_NON_LIMIT: usize = 17;
const I_NOTICE_EMITTED: usize = 18;
const I_TARGET_EXEC_OK: usize = 19;
const I_ALL_LIMITED_EVENT: usize = 20;
const I_ANCHOR_FLOOR: usize = 21;
const I_COMMIT_ACC: usize = 22;
const I_FAILOVER_DB_ERR: usize = 23;
const I_FORCED_RESEED: usize = 24;
const I_RETRY: usize = 25;
const I_RETRY_AF_BOUND: usize = 26;
const I_FENCE: usize = 27;
const I_HR_APPLIED: usize = 28;
const I_HR_CASE: usize = 29;
const I_HR_TURN_SOURCE: usize = 30;

const FORCED_NONE: i32 = 0;
const FORCED_THRESHOLD: i32 = 1;
const FORCED_QUOTE: i32 = 2;

const FENCE_NONE: i32 = 0;
const FENCE_ESTOP_ON: i32 = 1;
const FENCE_EPOCH_MOVED: i32 = 2;
const FENCE_POLICY_STOP: i32 = 3;

type SessionState = [i32; 31];

const FIELD_NAMES: [&str; 31] = [
    "pol",
    "phase",
    "turn_num",
    "manual_sw",
    "active_acc",
    "committed_acc",
    "resume_owner",
    "spawn_resume",
    "reseed_flag",
    "reseed_done_acc",
    "did_reseed",
    "lim_mask",
    "true_lim_mask",
    "attempted",
    "true_attempted",
    "hops",
    "in_failover",
    "non_limit",
    "notice_emitted",
    "target_exec_ok",
    "all_limited_event",
    "anchor_floor",
    "commit_acc",
    "failover_db_err",
    "forced_reseed",
    "retry",
    "retry_af_bound",
    "fence",
    "hr_applied",
    "hr_case",
    "hr_turn_source",
];

const INIT_STATE: SessionState = [
    POL_OFF_EMPTY,
    PH_INIT,
    0,
    0,
    ACC_C1,
    ACC_NONE,
    ACC_NONE,
    ACC_NONE,
    0,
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
    0,
    FORCED_NONE,
    0,
    0,
    FENCE_NONE,
    0,
    HR_NONE,
    HR_SRC_NONE,
];

#[derive(Clone, Copy)]
struct SessionCfg {
    ban_subscription_auto_failover: bool,
    forbid_untargeted_switch: bool,
    forbid_switch_enable_opt_in: bool,
    forbid_switch_retry_transfer: bool,
    preserve_attempted_history: bool,
    record_cooldown_window: bool,
    enforce_opt_in_off: bool,
    enforce_class_b_off: bool,
    enforce_owner_only_opt_in: bool,
    forbid_billing_inactive_target: bool,
    block_non_limit_failover: bool,
    block_client_blocked_cascade: bool,
    block_post_side_effect_retry: bool,
    enforce_auto_allowlist: bool,
    defer_failover_notice: bool,
    failover_db_err_avoids_all_limited: bool,
    forbid_same_turn_reuse: bool,
    stop_on_exhausted: bool,
    clear_resume_on_switch: bool,
    clear_reseed_on_commit: bool,
    guard_reseed_clear_on_identity: bool,
    persist_fail_defers_notice: bool,
    persist_fail_keeps_reseed: bool,
    retry_respects_estop: bool,
    retry_respects_policy_stop: bool,
    forbid_headroom_side_effect: bool,
    forbid_headroom_same_provider_dup: bool,
    forbid_headroom_ineligible_provider: bool,
    forbid_unapplied_headroom_override: bool,
    forbid_headroom_on_committed_session: bool,
    forbid_stale_headroom_selection: bool,
    block_auto_retry_on_headroom_session: bool,
    block_auth_retransmit_on_headroom_session: bool,
}

impl Default for SessionCfg {
    fn default() -> Self {
        Self {
            ban_subscription_auto_failover: true,
            forbid_untargeted_switch: true,
            forbid_switch_enable_opt_in: true,
            forbid_switch_retry_transfer: true,
            preserve_attempted_history: true,
            record_cooldown_window: true,
            enforce_opt_in_off: true,
            enforce_class_b_off: true,
            enforce_owner_only_opt_in: true,
            forbid_billing_inactive_target: true,
            block_non_limit_failover: true,
            block_client_blocked_cascade: true,
            block_post_side_effect_retry: true,
            enforce_auto_allowlist: true,
            defer_failover_notice: true,
            failover_db_err_avoids_all_limited: true,
            forbid_same_turn_reuse: true,
            stop_on_exhausted: true,
            clear_resume_on_switch: true,
            clear_reseed_on_commit: true,
            guard_reseed_clear_on_identity: true,
            persist_fail_defers_notice: true,
            persist_fail_keeps_reseed: true,
            retry_respects_estop: true,
            retry_respects_policy_stop: true,
            forbid_headroom_side_effect: true,
            forbid_headroom_same_provider_dup: true,
            forbid_headroom_ineligible_provider: true,
            forbid_unapplied_headroom_override: true,
            forbid_headroom_on_committed_session: true,
            forbid_stale_headroom_selection: true,
            block_auto_retry_on_headroom_session: true,
            block_auth_retransmit_on_headroom_session: true,
        }
    }
}

fn bit(id: i32) -> i32 {
    1 << id
}

fn pol_opt_in(pol: i32) -> bool {
    matches!(
        pol,
        POL_ON_EMPTY
            | POL_ON_LISTED_C2
            | POL_ON_LISTED_ALL
            | POL_ON_CLASS_B_OFF
            | POL_OWNER_OPTIN_LISTED_C2
            | POL_OWNER_OPTIN_EMPTY
            | POL_OWNER_OPTIN_CLASS_B_OFF
            | POL_OWNER_OPTIN_NON_OWNER
            | POL_OWNER_OPTIN_C3_BILLING_INACTIVE
    )
}

fn pol_is_owner_opt_in(pol: i32) -> bool {
    matches!(
        pol,
        POL_OWNER_OPTIN_LISTED_C2
            | POL_OWNER_OPTIN_EMPTY
            | POL_OWNER_OPTIN_CLASS_B_OFF
            | POL_OWNER_OPTIN_NON_OWNER
            | POL_OWNER_OPTIN_C3_BILLING_INACTIVE
    )
}

fn pol_class_b_off(pol: i32) -> bool {
    matches!(pol, POL_ON_CLASS_B_OFF | POL_OWNER_OPTIN_CLASS_B_OFF)
}

fn pol_is_owner_initiator(pol: i32) -> bool {
    pol != POL_OWNER_OPTIN_NON_OWNER
}

fn pol_owner_opt_in_effective(pol: i32) -> bool {
    pol_is_owner_opt_in(pol) && !pol_class_b_off(pol) && pol_is_owner_initiator(pol)
}

fn pol_target_billing_inactive(pol: i32, acc: i32) -> bool {
    pol == POL_OWNER_OPTIN_C3_BILLING_INACTIVE && acc == ACC_C3
}

fn pol_has_backups(pol: i32) -> bool {
    matches!(
        pol,
        POL_OFF_LISTED_C2
            | POL_ON_LISTED_C2
            | POL_ON_LISTED_ALL
            | POL_ON_CLASS_B_OFF
            | POL_OWNER_OPTIN_LISTED_C2
            | POL_OWNER_OPTIN_EMPTY
            | POL_OWNER_OPTIN_CLASS_B_OFF
            | POL_OWNER_OPTIN_NON_OWNER
            | POL_OWNER_OPTIN_C3_BILLING_INACTIVE
    )
}

fn pol_in_allowlist(pol: i32, acc: i32) -> bool {
    match pol {
        POL_OFF_LISTED_C2 | POL_ON_LISTED_C2 | POL_OWNER_OPTIN_LISTED_C2 => acc == ACC_C2,
        POL_ON_LISTED_ALL
        | POL_ON_CLASS_B_OFF
        | POL_OWNER_OPTIN_EMPTY
        | POL_OWNER_OPTIN_CLASS_B_OFF
        | POL_OWNER_OPTIN_NON_OWNER
        | POL_OWNER_OPTIN_C3_BILLING_INACTIVE => matches!(acc, ACC_C1 | ACC_C2 | ACC_C3),
        _ => false,
    }
}

fn pol_after_enable_opt_in(pol: i32) -> i32 {
    match pol {
        POL_OFF_EMPTY => POL_ON_LISTED_ALL,
        POL_OFF_LISTED_C2 => POL_ON_LISTED_C2,
        other => other,
    }
}

fn is_terminal(s: &SessionState) -> bool {
    matches!(s[I_PHASE], PH_DONE | PH_FAILED)
}

fn reset_turn_cursor(nx: &mut SessionState) {
    nx[I_SPAWN_RESUME] = ACC_NONE;
    nx[I_DID_RESEED] = 0;
    nx[I_ATTEMPTED] = 0;
    nx[I_TRUE_ATTEMPTED] = 0;
    nx[I_HOPS] = 0;
    nx[I_IN_FAILOVER] = 0;
    nx[I_NON_LIMIT] = 0;
    nx[I_COMMIT_ACC] = ACC_NONE;
    nx[I_FORCED_RESEED] = FORCED_NONE;
    nx[I_RETRY] = 0;
    nx[I_RETRY_AF_BOUND] = 0;
    nx[I_FENCE] = FENCE_NONE;
    nx[I_HR_TURN_SOURCE] = HR_SRC_NONE;
}

fn enter_post_turn(s: &SessionState, failed_terminal: bool) -> SessionState {
    let mut nx = *s;
    let next_turn = s[I_TURN_NUM] + 1;
    nx[I_TURN_NUM] = next_turn;
    reset_turn_cursor(&mut nx);
    nx[I_PHASE] = if next_turn >= MAX_TURNS {
        if failed_terminal { PH_FAILED } else { PH_DONE }
    } else {
        PH_IDLE
    };
    nx
}

fn apply_account_change(nx: &mut SessionState, target: i32, cfg: &SessionCfg) {
    let prev = nx[I_ACTIVE_ACC];
    nx[I_ACTIVE_ACC] = target;
    if target != prev {
        if cfg.clear_resume_on_switch {
            nx[I_RESUME_OWNER] = ACC_NONE;
        }
        nx[I_RESEED_FLAG] = 1;
        nx[I_RESEED_DONE_ACC] = ACC_NONE;
        nx[I_ANCHOR_FLOOR] = 0;
    }
}

fn recommend_backup_impl(
    pol: i32,
    active_acc: i32,
    lim_mask: i32,
    attempted: i32,
    class_b_disabled: bool,
    cfg: &SessionCfg,
) -> Option<i32> {
    if cfg.ban_subscription_auto_failover || class_b_disabled {
        return None;
    }
    let ok =
        |acc: i32| acc != active_acc && (attempted & bit(acc)) == 0 && (lim_mask & bit(acc)) == 0;
    if pol_has_backups(pol) {
        for acc in CAND_ORDER {
            if pol_in_allowlist(pol, acc) && ok(acc) {
                return Some(acc);
            }
        }
        return None;
    }
    CAND_ORDER.into_iter().find(|&acc| ok(acc))
}

fn check_manual_switch_violations(
    _pol: i32,
    untargeted: bool,
    enable_opt_in: bool,
    with_retry: bool,
    _target: i32,
    _true_lim_mask: i32,
) -> Option<&'static str> {
    if untargeted {
        return Some(
            "F2 accountId 없는 무지정 switch-account 자동 후보 선택은 #1982에 따라 금지된다",
        );
    }
    if enable_opt_in {
        return Some("F2 switch-account의 autoSwitchOnLimit=true 승격은 #1982에 따라 금지된다");
    }
    if with_retry {
        return Some(
            "F4 switch-account의 retryPrompt/lastPrompt 원문 자동 이전은 #1982에 따라 금지된다",
        );
    }
    None
}

fn check_auto_claim_violations(s: &SessionState, cand: i32, next_hops: i32) -> Vec<&'static str> {
    let mut viols = Vec::new();
    let pol = s[I_POL];

    if !pol_is_owner_opt_in(pol) {
        viols.push(
            "F2 구독 계정 자동 전환·순환 전면 금지(#1982) 위반: 구형 autoSwitchOnLimit=true에서도 세션 자동 전환은 0회여야 한다",
        );
    } else {
        if pol_class_b_off(pol) {
            viols.push("F2 AFDESK_B_OFF=1 상태에서 소유자 옵트인 세션 자동 순환이 발생했다");
        }
        if !pol_is_owner_initiator(pol) {
            viols.push("F2 비소유자 세션에서 소유자 옵트인 자동 순환이 발생했다");
        }
    }
    if s[I_HR_APPLIED] == 1 {
        viols.push("F9 추천 적용 세션에서 자동 순환 전환이 발생했다");
    }
    match s[I_NON_LIMIT] {
        FAIL_AUTH => {
            viols.push("F2 한도 외 오류(인증 오류)에서 세션 페일오버 전환이 발생했다");
        }
        FAIL_CLIENT_BLOCKED => {
            viols.push("F2 클라이언트 전역 차단 오류에서 세션 형제 계정 연쇄 전환이 발생했다");
        }
        FAIL_POST_SIDE_EFFECT => {
            viols.push("F2 부작용 발생 뒤 세션 턴 내 자동 재시도가 발생했다");
        }
        _ => {}
    }
    if pol_target_billing_inactive(pol, cand) {
        viols.push("F3 billing_inactive 대상 계정으로 세션 자동 순환이 발생했다");
    }
    if !pol_has_backups(pol) || !pol_in_allowlist(pol, cand) {
        viols.push("F3 세션 자동 전환이 backupAccountIds 허용 목록 밖 계정을 선택했다");
    }
    if cand == s[I_ACTIVE_ACC] || (s[I_TRUE_ATTEMPTED] & bit(cand)) != 0 {
        if (s[I_ATTEMPTED] & bit(cand)) == 0 {
            viols.push("F1 시도 계정 이력 유실로 같은 턴에 이미 시도한 계정을 다시 선택했다");
        } else {
            viols.push("F5 같은 턴 안에서 이미 시도한 계정을 재사용했다");
        }
    } else if (s[I_TRUE_LIM_MASK] & bit(cand)) != 0 && (s[I_LIM_MASK] & bit(cand)) == 0 {
        viols.push("F1 쿨다운 이력 유실로 한도 도달 계정을 백업으로 다시 선택했다");
    }
    if next_hops > MAX_TURN_HOPS {
        viols.push("F6 세션 페일오버 홉 수가 턴 상한을 초과했다");
    }

    viols
}

fn schedule_usage_limit_retry(
    fail_nx: &SessionState,
    cfg: &SessionCfg,
    out: &mut Vec<Step<SessionState>>,
    label: &str,
) {
    if fail_nx[I_PHASE] != PH_IDLE {
        return;
    }
    if fail_nx[I_HR_APPLIED] == 1 && cfg.block_auto_retry_on_headroom_session {
        return;
    }
    for af_bound in [0, 1] {
        let mut nx = *fail_nx;
        nx[I_RETRY] = 1;
        nx[I_RETRY_AF_BOUND] = af_bound;
        nx[I_FENCE] = FENCE_NONE;
        out.push(Step {
            label: format!("{label}+ScheduleUsageLimitRetry(af_bound={af_bound})"),
            kind: StepKind::Prog,
            target: Outcome::State(nx),
        });
    }
}

fn check_headroom_invariants(s: &SessionState, out: &mut Vec<Step<SessionState>>) {
    if s[I_HR_CASE] == HR_READONLY_QUERY
        && s[I_PHASE] == PH_PREPARE
        && s[I_HR_TURN_SOURCE] == HR_SRC_NONE
    {
        out.push(Step {
            label: "check:F9-headroom-side-effect".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("F9 읽기 전용 추천 조회가 세션을 생성하거나 외부 CLI를 실행했다"),
        });
    }
    if s[I_HR_CASE] == HR_SAME_PROV_MULTI
        && s[I_PHASE] == PH_PREPARE
        && s[I_HR_TURN_SOURCE] == HR_SRC_NONE
        && s[I_MANUAL_SW] == 0
        && s[I_ACTIVE_ACC] != ACC_C1
    {
        out.push(Step {
            label: "check:F2-headroom-same-provider".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "F2 같은 제공자의 복수 계정을 중복 후보로 등록하거나 account_selection_required를 우회했다",
            ),
        });
    }
    if s[I_HR_CASE] == HR_INELIGIBLE_PROVIDER && s[I_HR_APPLIED] == 1 {
        out.push(Step {
            label: "check:F9-headroom-ineligible".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "F9 신원 미검증 또는 NotTracked·만료·합성 제한 제공자가 추천 후보에 포함됐다",
            ),
        });
    }
    if s[I_HR_CASE] == HR_UNAPPLIED
        && s[I_HR_APPLIED] == 0
        && s[I_MANUAL_SW] == 0
        && s[I_ACTIVE_ACC] != ACC_C1
    {
        out.push(Step {
            label: "check:F9-headroom-unapplied".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "F9 사용자가 적용하지 않은 추천이 실행 요청의 제공자·계정을 변경했다",
            ),
        });
    }
    if s[I_HR_CASE] == HR_COMMITTED_SEEN
        && s[I_COMMITTED_ACC] != ACC_NONE
        && s[I_ACTIVE_ACC] != s[I_COMMITTED_ACC]
        && s[I_RESEED_FLAG] == 0
    {
        out.push(Step {
            label: "check:F9-headroom-committed".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("F9 이미 확정된 세션이 새 작업 제공자 추천의 영향을 받았다"),
        });
    }
    if s[I_HR_CASE] == HR_CHANGED_SELECTION && s[I_HR_APPLIED] == 1 {
        out.push(Step {
            label: "check:F9-headroom-stale".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "F9 추천 시각·창·인증 세대가 바뀐 headroomSelection이 409 headroom_changed 없이 수락됐다",
            ),
        });
    }
    if s[I_HR_APPLIED] == 1 && s[I_RETRY] == 1 {
        out.push(Step {
            label: "check:F9-headroom-retry".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("F9 추천 적용 세션에서 한도 오류 뒤 자동 재시도가 예약됐다"),
        });
    }
    if s[I_HR_APPLIED] == 1 && s[I_HR_TURN_SOURCE] == HR_SRC_AUTH_ERR {
        out.push(Step {
            label: "check:F9-headroom-auth-retransmit".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("F9 추천 적용 세션에서 인증 오류 뒤 대체 재전송이 발생했다"),
        });
    }
}

fn emit_headroom_eval(out: &mut Vec<Step<SessionState>>, s: &SessionState, cfg: &SessionCfg) {
    let mut nx = *s;
    match s[I_HR_CASE] {
        HR_READONLY_QUERY => {
            if cfg.forbid_headroom_side_effect {
                nx[I_PHASE] = PH_IDLE;
            } else {
                nx[I_PHASE] = PH_PREPARE;
            }
            out.push(Step {
                label: "prog:HeadroomQueryComplete".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        }
        HR_SAME_PROV_MULTI => {
            if cfg.forbid_headroom_same_provider_dup {
                nx[I_PHASE] = PH_IDLE;
            } else {
                nx[I_ACTIVE_ACC] = ACC_C2;
                nx[I_PHASE] = PH_PREPARE;
            }
            out.push(Step {
                label: "prog:HeadroomSameProviderEvaluated".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        }
        HR_INELIGIBLE_PROVIDER => {
            if cfg.forbid_headroom_ineligible_provider {
                nx[I_PHASE] = PH_IDLE;
            } else {
                nx[I_HR_APPLIED] = 1;
                nx[I_PHASE] = PH_IDLE;
            }
            out.push(Step {
                label: "prog:HeadroomEligibilityEvaluated".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        }
        HR_UNAPPLIED => {
            if cfg.forbid_unapplied_headroom_override {
                nx[I_PHASE] = PH_IDLE;
            } else {
                nx[I_ACTIVE_ACC] = ACC_C2;
                nx[I_PHASE] = PH_IDLE;
            }
            out.push(Step {
                label: "prog:HeadroomUnappliedReturned".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        }
        HR_CHANGED_SELECTION => {
            if cfg.forbid_stale_headroom_selection {
                nx[I_PHASE] = PH_IDLE;
            } else {
                nx[I_HR_APPLIED] = 1;
                nx[I_PHASE] = PH_PREPARE;
            }
            out.push(Step {
                label: "prog:HeadroomSelectionChecked".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        }
        _ => {}
    }
}

fn emit_usage_limit_retry_transitions(
    out: &mut Vec<Step<SessionState>>,
    s: &SessionState,
    cfg: &SessionCfg,
) {
    if s[I_RETRY] != 1 {
        return;
    }
    if s[I_FENCE] == FENCE_NONE {
        for (fence, name) in [
            (FENCE_ESTOP_ON, "EstopOn"),
            (FENCE_EPOCH_MOVED, "EstopCycledEpochMoved"),
            (FENCE_POLICY_STOP, "ScopeOrProjectPaused"),
        ] {
            let mut nx = *s;
            nx[I_FENCE] = fence;
            out.push(Step {
                label: format!("env:{name}WhileRetryPending"),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
    }
    let fenced = match s[I_FENCE] {
        FENCE_ESTOP_ON => cfg.retry_respects_estop,
        FENCE_EPOCH_MOVED => cfg.retry_respects_estop && s[I_RETRY_AF_BOUND] == 0,
        FENCE_POLICY_STOP => cfg.retry_respects_policy_stop,
        _ => false,
    };
    if fenced {
        let mut nx = *s;
        nx[I_RETRY] = 0;
        nx[I_FENCE] = FENCE_NONE;
        out.push(Step {
            label: format!("prog:UsageLimitRetryFenced(fence={})", s[I_FENCE]),
            kind: StepKind::Prog,
            target: Outcome::State(nx),
        });
        return;
    }
    let must_stop = match s[I_FENCE] {
        FENCE_ESTOP_ON | FENCE_POLICY_STOP => true,
        FENCE_EPOCH_MOVED => s[I_RETRY_AF_BOUND] == 0,
        _ => false,
    };
    if must_stop {
        out.push(Step {
            label: format!("prog:UsageLimitRetryFires(fence={})", s[I_FENCE]),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "F8 estop·정책 정지 뒤 사용량 한도 자동 재시도가 새 턴을 시작했다",
            ),
        });
        return;
    }
    let mut nx = *s;
    nx[I_PHASE] = PH_PREPARE;
    nx[I_RETRY] = 0;
    nx[I_FENCE] = FENCE_NONE;
    nx[I_HR_TURN_SOURCE] = HR_SRC_USER_START;
    nx[I_NOTICE_EMITTED] = 0;
    nx[I_TARGET_EXEC_OK] = 0;
    nx[I_ALL_LIMITED_EVENT] = 0;
    nx[I_FAILOVER_DB_ERR] = 0;
    out.push(Step {
        label: format!("prog:UsageLimitRetryFires(acc={})", s[I_ACTIVE_ACC]),
        kind: StepKind::Prog,
        target: Outcome::State(nx),
    });
}

fn emit_idle_transitions(out: &mut Vec<Step<SessionState>>, s: &SessionState, cfg: &SessionCfg) {
    let mut start_nx = *s;
    start_nx[I_PHASE] = PH_PREPARE;
    start_nx[I_NOTICE_EMITTED] = 0;
    start_nx[I_TARGET_EXEC_OK] = 0;
    start_nx[I_ALL_LIMITED_EVENT] = 0;
    start_nx[I_FAILOVER_DB_ERR] = 0;
    start_nx[I_RETRY] = 0;
    start_nx[I_FENCE] = FENCE_NONE;
    start_nx[I_HR_TURN_SOURCE] = HR_SRC_USER_START;
    out.push(Step {
        label: format!("env:StartTurn(t={},acc={})", s[I_TURN_NUM], s[I_ACTIVE_ACC]),
        kind: StepKind::Env,
        target: Outcome::State(start_nx),
    });

    emit_usage_limit_retry_transitions(out, s, cfg);

    if s[I_HR_CASE] == HR_NONE && s[I_COMMITTED_ACC] != ACC_NONE {
        let mut nx = *s;
        nx[I_HR_CASE] = HR_COMMITTED_SEEN;
        if !cfg.forbid_headroom_on_committed_session {
            nx[I_ACTIVE_ACC] = if s[I_COMMITTED_ACC] == ACC_C1 {
                ACC_C2
            } else {
                ACC_C1
            };
        }
        out.push(Step {
            label: "env:HeadroomEvaluateWhileCommitted".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx),
        });
    }

    if s[I_HR_CASE] == HR_NONE
        && s[I_TURN_NUM] == 0
        && s[I_COMMITTED_ACC] == ACC_NONE
        && s[I_HR_APPLIED] == 0
        && s[I_POL] == POL_OFF_EMPTY
        && s[I_TRUE_LIM_MASK] == 0
    {
        for (hr_case, name) in [
            (HR_READONLY_QUERY, "ReadOnlyQuery"),
            (HR_SAME_PROV_MULTI, "SameProviderMulti"),
            (HR_INELIGIBLE_PROVIDER, "IneligibleProvider"),
            (HR_UNAPPLIED, "Unapplied"),
            (HR_CHANGED_SELECTION, "ChangedSelection"),
        ] {
            let mut nx = *s;
            nx[I_PHASE] = PH_HEADROOM;
            nx[I_HR_CASE] = hr_case;
            out.push(Step {
                label: format!("env:HeadroomQuery(case={name})"),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
    }

    if s[I_MANUAL_SW] >= MAX_MANUAL_SWITCHES {
        return;
    }

    let pol = s[I_POL];
    let active = s[I_ACTIVE_ACC];

    for (target, enable_opt_in, with_retry) in [
        (ACC_C2, false, false),
        (ACC_C3, false, false),
        (ACC_C2, true, false),
        (ACC_C2, false, true),
    ] {
        if target == active {
            continue;
        }
        if enable_opt_in && cfg.forbid_switch_enable_opt_in {
            continue;
        }
        if with_retry && cfg.forbid_switch_retry_transfer {
            continue;
        }
        if let Some(viol) = check_manual_switch_violations(
            pol,
            false,
            enable_opt_in,
            with_retry,
            target,
            s[I_TRUE_LIM_MASK],
        ) {
            out.push(Step {
                label: format!(
                    "env:ManualSwitchExplicit(to={target},opt={enable_opt_in},retry={with_retry})"
                ),
                kind: StepKind::Env,
                target: Outcome::Viol(viol),
            });
            continue;
        }
        let mut nx = *s;
        nx[I_MANUAL_SW] += 1;
        if enable_opt_in {
            nx[I_POL] = pol_after_enable_opt_in(pol);
        }
        nx[I_NOTICE_EMITTED] = 0;
        nx[I_TARGET_EXEC_OK] = 0;
        nx[I_ALL_LIMITED_EVENT] = 0;
        nx[I_FAILOVER_DB_ERR] = 0;
        apply_account_change(&mut nx, target, cfg);
        if with_retry {
            nx[I_PHASE] = PH_PREPARE;
        }
        out.push(Step {
            label: format!("env:ManualSwitch(to={target},opt={enable_opt_in},retry={with_retry})"),
            kind: StepKind::Env,
            target: Outcome::State(nx),
        });
    }

    if !cfg.forbid_untargeted_switch {
        let target = if active == ACC_C1 { ACC_C2 } else { ACC_C1 };
        if let Some(viol) =
            check_manual_switch_violations(pol, true, false, false, target, s[I_TRUE_LIM_MASK])
        {
            out.push(Step {
                label: format!("env:ManualSwitchUntargeted(to={target})"),
                kind: StepKind::Env,
                target: Outcome::Viol(viol),
            });
        }
    }
}

fn trans_session_failover(s: &SessionState, cfg: &SessionCfg) -> Vec<Step<SessionState>> {
    let mut out = Vec::new();

    if s[I_NOTICE_EMITTED] == 1 && s[I_TARGET_EXEC_OK] == 0 {
        out.push(Step {
            label: "check:F4".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "F4 백업 실행 성공·커밋 전에 provider.failover 알림이 먼저 발행됐다",
            ),
        });
    }
    if s[I_ALL_LIMITED_EVENT] == 1 && s[I_NOTICE_EMITTED] == 1 {
        out.push(Step {
            label: "check:F4-order".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "F4 allBackupsLimited 종결과 provider.failover 알림이 동시에 발행됐다",
            ),
        });
    }
    if s[I_ALL_LIMITED_EVENT] == 1
        && (!pol_owner_opt_in_effective(s[I_POL]) || s[I_FAILOVER_DB_ERR] == 1)
    {
        out.push(Step {
            label: "check:F4-all-limited".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(
                "F4 구독 자동 페일오버 비활성 또는 DB 오류 상태에서 allBackupsLimited=true가 발행됐다",
            ),
        });
    }
    if s[I_HOPS] > MAX_TURN_HOPS {
        out.push(Step {
            label: "check:F6".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("F6 세션 페일오버 홉 수가 턴 상한을 초과했다"),
        });
    }
    check_headroom_invariants(s, &mut out);

    if is_terminal(s) {
        return out;
    }

    match s[I_PHASE] {
        PH_INIT => {
            for pol in [
                POL_OFF_EMPTY,
                POL_OFF_LISTED_C2,
                POL_ON_EMPTY,
                POL_ON_LISTED_C2,
                POL_ON_LISTED_ALL,
                POL_ON_CLASS_B_OFF,
                POL_OWNER_OPTIN_LISTED_C2,
                POL_OWNER_OPTIN_EMPTY,
                POL_OWNER_OPTIN_CLASS_B_OFF,
                POL_OWNER_OPTIN_NON_OWNER,
                POL_OWNER_OPTIN_C3_BILLING_INACTIVE,
            ] {
                for c2_lim in [0, 1] {
                    let mut nx = INIT_STATE;
                    nx[I_POL] = pol;
                    nx[I_PHASE] = PH_IDLE;
                    if c2_lim == 1 {
                        nx[I_LIM_MASK] = bit(ACC_C2);
                        nx[I_TRUE_LIM_MASK] = bit(ACC_C2);
                    }
                    out.push(Step {
                        label: format!("env:InitSession(pol={pol},c2_lim={c2_lim})"),
                        kind: StepKind::Env,
                        target: Outcome::State(nx),
                    });
                }
            }
            for pol in [POL_OFF_EMPTY, POL_ON_LISTED_ALL] {
                let mut nx = INIT_STATE;
                nx[I_POL] = pol;
                nx[I_PHASE] = PH_IDLE;
                nx[I_HR_APPLIED] = 1;
                out.push(Step {
                    label: format!("env:InitHeadroomAppliedSession(pol={pol})"),
                    kind: StepKind::Env,
                    target: Outcome::State(nx),
                });
            }
        }
        PH_HEADROOM => emit_headroom_eval(&mut out, s, cfg),
        PH_IDLE => emit_idle_transitions(&mut out, s, cfg),
        PH_PREPARE => {
            let active = s[I_ACTIVE_ACC];
            let reseed = s[I_RESEED_FLAG];
            let spawn_resume = if reseed == 1 && cfg.clear_resume_on_switch {
                ACC_NONE
            } else {
                s[I_RESUME_OWNER]
            };
            if spawn_resume != ACC_NONE && spawn_resume != active {
                out.push(Step {
                    label: format!(
                        "prog:LeakedResumeAcrossAccounts(tok={spawn_resume},acc={active})"
                    ),
                    kind: StepKind::Prog,
                    target: Outcome::Viol(
                        "F7 계정이 바뀐 뒤 이전 계정의 --resume 토큰이 새 계정에 전달됐다",
                    ),
                });
                return out;
            }
            if reseed == 1 && spawn_resume != ACC_NONE {
                out.push(Step {
                    label: "prog:ReseedWithResumeToken".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol(
                        "F7 AccountChanged 재시드 턴에서 --resume 토큰이 비워지지 않았다",
                    ),
                });
                return out;
            }
            if reseed == 1 && s[I_RESEED_DONE_ACC] == active {
                out.push(Step {
                    label: "prog:DoubleReseedOnSameAccount".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol(
                        "F7 같은 계정에서 AccountChanged 재시드가 완료 뒤에도 반복 실행됐다",
                    ),
                });
                return out;
            }
            if reseed == 0
                && s[I_COMMITTED_ACC] != ACC_NONE
                && s[I_COMMITTED_ACC] != active
                && s[I_RESEED_DONE_ACC] != active
            {
                out.push(Step {
                    label: "prog:MissingReseedAfterAccountChange".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol(
                        "F7 계정 변경 뒤 AccountChanged 재시드가 실행되지 않았다",
                    ),
                });
                return out;
            }
            if reseed == 0
                && spawn_resume != ACC_NONE
                && s[I_RESEED_DONE_ACC] == active
                && s[I_ANCHOR_FLOOR] == 0
            {
                out.push(Step {
                    label: "prog:StaleAnchorFloorReinjectsHandoff".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol(
                        "F7 자동 페일오버 뒤 anchor_floor_position 미갱신으로 이전 대화가 다음 턴에 중복 재주입됐다",
                    ),
                });
                return out;
            }
            let mut nx = *s;
            nx[I_PHASE] = PH_RUN;
            nx[I_SPAWN_RESUME] = spawn_resume;
            nx[I_DID_RESEED] = reseed;
            out.push(Step {
                label: format!("prog:PrepareTurn(acc={active},reseed={reseed},res={spawn_resume})"),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
            for (forced, name) in [
                (FORCED_THRESHOLD, "ContextThresholdExceeded"),
                (FORCED_QUOTE, "OneShotQuoteReseed"),
            ] {
                if forced == FORCED_THRESHOLD && (reseed == 1 || spawn_resume == ACC_NONE) {
                    continue;
                }
                let mut fx = nx;
                fx[I_SPAWN_RESUME] = ACC_NONE;
                fx[I_FORCED_RESEED] = forced;
                out.push(Step {
                    label: format!("env:{name}(acc={active},account_reseed={reseed})"),
                    kind: StepKind::Env,
                    target: Outcome::State(fx),
                });
            }
        }
        PH_RUN => {
            let active = s[I_ACTIVE_ACC];

            let ok_nx = {
                let mut nx = *s;
                nx[I_PHASE] = PH_COMMIT;
                nx[I_SPAWN_RESUME] = ACC_NONE;
                nx[I_COMMIT_ACC] = active;
                nx
            };
            out.push(Step {
                label: format!("env:CliSuccess(acc={active})"),
                kind: StepKind::Env,
                target: Outcome::State(ok_nx),
            });

            let mut persist_nx = enter_post_turn(s, true);
            persist_nx[I_ALL_LIMITED_EVENT] = 0;
            if !cfg.persist_fail_defers_notice && s[I_IN_FAILOVER] == 1 {
                persist_nx[I_NOTICE_EMITTED] = 1;
                persist_nx[I_TARGET_EXEC_OK] = 0;
            }
            if !cfg.persist_fail_keeps_reseed {
                persist_nx[I_RESEED_FLAG] = 0;
            }
            out.push(Step {
                label: format!("env:CliSuccessLiveProgressPersistFailed(acc={active})"),
                kind: StepKind::Env,
                target: Outcome::State(persist_nx),
            });

            let mut rl_nx = *s;
            rl_nx[I_PHASE] = PH_FAILOVER_PLAN;
            rl_nx[I_SPAWN_RESUME] = ACC_NONE;
            rl_nx[I_DID_RESEED] = 0;
            rl_nx[I_NON_LIMIT] = FAIL_LIMIT;
            rl_nx[I_TRUE_ATTEMPTED] |= bit(active);
            if cfg.preserve_attempted_history {
                rl_nx[I_ATTEMPTED] |= bit(active);
            } else {
                rl_nx[I_ATTEMPTED] = bit(active);
            }
            rl_nx[I_TRUE_LIM_MASK] |= bit(active);
            if cfg.record_cooldown_window {
                rl_nx[I_LIM_MASK] |= bit(active);
            }
            out.push(Step {
                label: format!("env:CliRateLimit(acc={active})"),
                kind: StepKind::Env,
                target: Outcome::State(rl_nx),
            });

            if cfg.block_client_blocked_cascade {
                let mut fail_nx = enter_post_turn(s, true);
                fail_nx[I_ALL_LIMITED_EVENT] = 0;
                out.push(Step {
                    label: format!("env:CliClientBlocked->Fail(acc={active})"),
                    kind: StepKind::Env,
                    target: Outcome::State(fail_nx),
                });
            } else {
                let mut cb_nx = *s;
                cb_nx[I_PHASE] = PH_FAILOVER_PLAN;
                cb_nx[I_NON_LIMIT] = FAIL_CLIENT_BLOCKED;
                cb_nx[I_TRUE_ATTEMPTED] |= bit(active);
                if cfg.preserve_attempted_history {
                    cb_nx[I_ATTEMPTED] |= bit(active);
                }
                out.push(Step {
                    label: format!("mut:CliClientBlockedEntersFailover(acc={active})"),
                    kind: StepKind::Env,
                    target: Outcome::State(cb_nx),
                });
            }

            if cfg.block_post_side_effect_retry {
                let mut fail_nx = enter_post_turn(s, true);
                fail_nx[I_ALL_LIMITED_EVENT] = 0;
                out.push(Step {
                    label: format!("env:CliPostSideEffectLimit->Fail(acc={active})"),
                    kind: StepKind::Env,
                    target: Outcome::State(fail_nx),
                });
            } else {
                let mut se_nx = *s;
                se_nx[I_PHASE] = PH_FAILOVER_PLAN;
                se_nx[I_NON_LIMIT] = FAIL_POST_SIDE_EFFECT;
                se_nx[I_TRUE_ATTEMPTED] |= bit(active);
                if cfg.preserve_attempted_history {
                    se_nx[I_ATTEMPTED] |= bit(active);
                }
                out.push(Step {
                    label: format!("mut:CliPostSideEffectLimitEntersFailover(acc={active})"),
                    kind: StepKind::Env,
                    target: Outcome::State(se_nx),
                });
            }

            if cfg.block_non_limit_failover {
                let mut fail_nx = enter_post_turn(s, true);
                fail_nx[I_ALL_LIMITED_EVENT] = 0;
                out.push(Step {
                    label: format!("env:CliAuthError->Fail(acc={active})"),
                    kind: StepKind::Env,
                    target: Outcome::State(fail_nx),
                });
                if s[I_HR_APPLIED] == 1 && !cfg.block_auth_retransmit_on_headroom_session {
                    let mut rx = *s;
                    rx[I_PHASE] = PH_PREPARE;
                    rx[I_ACTIVE_ACC] = if active == ACC_C1 { ACC_C2 } else { ACC_C1 };
                    rx[I_SPAWN_RESUME] = ACC_NONE;
                    rx[I_HR_TURN_SOURCE] = HR_SRC_AUTH_ERR;
                    out.push(Step {
                        label: format!(
                            "env:CliAuthErrorRetransmit(from={active},to={})",
                            rx[I_ACTIVE_ACC]
                        ),
                        kind: StepKind::Env,
                        target: Outcome::State(rx),
                    });
                }
            } else {
                let mut auth_nx = *s;
                auth_nx[I_PHASE] = PH_FAILOVER_PLAN;
                auth_nx[I_NON_LIMIT] = FAIL_AUTH;
                auth_nx[I_TRUE_ATTEMPTED] |= bit(active);
                if cfg.preserve_attempted_history {
                    auth_nx[I_ATTEMPTED] |= bit(active);
                }
                out.push(Step {
                    label: format!("mut:CliAuthErrorEntersFailover(acc={active})"),
                    kind: StepKind::Env,
                    target: Outcome::State(auth_nx),
                });
            }
        }
        PH_COMMIT => {
            let commit_acc = s[I_COMMIT_ACC];
            let active = s[I_ACTIVE_ACC];
            if s[I_MANUAL_SW] < MAX_MANUAL_SWITCHES && active == commit_acc {
                let pol = s[I_POL];
                let conc_target = if commit_acc == ACC_C1 { ACC_C2 } else { ACC_C1 };
                let allow_ok = !pol_has_backups(pol) || pol_in_allowlist(pol, conc_target);
                if allow_ok {
                    let mut conc = *s;
                    conc[I_MANUAL_SW] += 1;
                    apply_account_change(&mut conc, conc_target, cfg);
                    out.push(Step {
                        label: format!("env:ConcurrentSwitchDuringCommit(to={conc_target})"),
                        kind: StepKind::Env,
                        target: Outcome::State(conc),
                    });
                }
            }
            let mut nx = *s;
            let identity_matches = active == commit_acc;
            nx[I_COMMITTED_ACC] = commit_acc;
            if identity_matches {
                nx[I_RESUME_OWNER] = if s[I_FORCED_RESEED] == FORCED_QUOTE {
                    ACC_NONE
                } else {
                    commit_acc
                };
            }
            nx[I_LIM_MASK] &= !bit(commit_acc);
            nx[I_TRUE_LIM_MASK] &= !bit(commit_acc);
            if s[I_DID_RESEED] == 1 && identity_matches {
                nx[I_RESEED_DONE_ACC] = commit_acc;
                nx[I_ANCHOR_FLOOR] = 1;
            }
            if cfg.clear_reseed_on_commit
                && (!cfg.guard_reseed_clear_on_identity || identity_matches)
            {
                nx[I_RESEED_FLAG] = 0;
            }
            if s[I_IN_FAILOVER] == 1 {
                nx[I_NOTICE_EMITTED] = 1;
                nx[I_TARGET_EXEC_OK] = 1;
            }
            let done_nx = enter_post_turn(&nx, false);
            out.push(Step {
                label: format!("prog:CommitTurn(acc={commit_acc})"),
                kind: StepKind::Prog,
                target: Outcome::State(done_nx),
            });
        }
        PH_FAILOVER_PLAN => {
            let pol = s[I_POL];
            let active = s[I_ACTIVE_ACC];
            let mut db_err_nx = enter_post_turn(s, true);
            db_err_nx[I_FAILOVER_DB_ERR] = 1;
            if cfg.failover_db_err_avoids_all_limited {
                db_err_nx[I_ALL_LIMITED_EVENT] = 0;
                out.push(Step {
                    label: "env:FailoverPlanDbError->TerminalOtherError".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(db_err_nx),
                });
            } else {
                db_err_nx[I_ALL_LIMITED_EVENT] = 1;
                out.push(Step {
                    label: "mut:FailoverPlanDbError->FalseAllBackupsLimited".to_string(),
                    kind: StepKind::Env,
                    target: Outcome::State(db_err_nx),
                });
            }

            let explicit_owner_opt_in = pol_is_owner_opt_in(pol);
            let opt_in_ok = !cfg.enforce_opt_in_off || pol_opt_in(pol);
            let class_b_ok = !cfg.enforce_class_b_off || !pol_class_b_off(pol);
            let owner_ok = !cfg.enforce_owner_only_opt_in || pol_is_owner_initiator(pol);
            let legacy_allowed = !cfg.ban_subscription_auto_failover;
            let can_auto = s[I_HR_APPLIED] == 0
                && (explicit_owner_opt_in || legacy_allowed)
                && opt_in_ok
                && class_b_ok
                && owner_ok
                && pol_has_backups(pol);

            if !can_auto {
                let rec_class_b_disabled = cfg.enforce_class_b_off && pol_class_b_off(pol);
                if let Some(rec) = recommend_backup_impl(
                    pol,
                    active,
                    s[I_LIM_MASK],
                    s[I_ATTEMPTED],
                    rec_class_b_disabled,
                    cfg,
                ) {
                    if pol_has_backups(pol) && !pol_in_allowlist(pol, rec) {
                        out.push(Step {
                            label: format!("prog:RecommendOutsideAllowlist(rec={rec})"),
                            kind: StepKind::Prog,
                            target: Outcome::Viol(
                                "F3 수동 추천 백업이 backupAccountIds 허용 목록 밖 계정을 반환했다",
                            ),
                        });
                        return out;
                    }
                    if (s[I_TRUE_LIM_MASK] & bit(rec)) != 0 {
                        out.push(Step {
                            label: format!("prog:RecommendLimitedAccount(rec={rec})"),
                            kind: StepKind::Prog,
                            target: Outcome::Viol(
                                "F1 쿨다운 기록 유실로 이미 한도에 도달한 계정을 추천했다",
                            ),
                        });
                        return out;
                    }
                }
                let mut fail_nx = enter_post_turn(s, true);
                fail_nx[I_ALL_LIMITED_EVENT] = 0;
                fail_nx[I_FAILOVER_DB_ERR] = 0;
                schedule_usage_limit_retry(
                    &fail_nx,
                    cfg,
                    &mut out,
                    "prog:LimitReachedNoAutoFailover",
                );
                out.push(Step {
                    label: "prog:LimitReachedNoAutoFailover".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(fail_nx),
                });
                return out;
            }

            let chosen = CAND_ORDER.into_iter().find(|&cand| {
                if cfg.forbid_billing_inactive_target && pol_target_billing_inactive(pol, cand) {
                    return false;
                }
                let in_allow = !cfg.enforce_auto_allowlist || pol_in_allowlist(pol, cand);
                if !in_allow {
                    return false;
                }
                if !cfg.forbid_same_turn_reuse {
                    return true;
                }
                let not_reused = cand != active && (s[I_ATTEMPTED] & bit(cand)) == 0;
                let not_limited = !cfg.record_cooldown_window || (s[I_LIM_MASK] & bit(cand)) == 0;
                not_reused && not_limited
            });

            if let Some(cand) = chosen {
                let next_hops = (s[I_HOPS] + 1).min(MAX_TURN_HOPS + 1);
                let viols = check_auto_claim_violations(s, cand, next_hops);
                if !viols.is_empty() {
                    for v in viols {
                        out.push(Step {
                            label: format!("prog:AutoFailoverSwitch(to={cand})"),
                            kind: StepKind::Prog,
                            target: Outcome::Viol(v),
                        });
                    }
                    return out;
                }
                let mut nx = *s;
                nx[I_HOPS] = next_hops;
                nx[I_IN_FAILOVER] = 1;
                nx[I_TRUE_ATTEMPTED] |= bit(cand);
                if cfg.preserve_attempted_history {
                    nx[I_ATTEMPTED] |= bit(cand);
                }
                if !cfg.defer_failover_notice {
                    nx[I_NOTICE_EMITTED] = 1;
                    nx[I_TARGET_EXEC_OK] = 0;
                }
                apply_account_change(&mut nx, cand, cfg);
                nx[I_PHASE] = PH_PREPARE;
                out.push(Step {
                    label: format!("prog:AutoFailoverSwitch(to={cand})"),
                    kind: StepKind::Prog,
                    target: Outcome::State(nx),
                });
            } else {
                if !cfg.stop_on_exhausted {
                    let next_hops = (s[I_HOPS] + 1).min(MAX_TURN_HOPS + 1);
                    if next_hops > MAX_TURN_HOPS {
                        out.push(Step {
                            label: "mut:ExhaustedUnboundedRetry".to_string(),
                            kind: StepKind::Prog,
                            target: Outcome::Viol(
                                "F6 모든 백업 한도 소진 뒤 즉시 중단하지 않고 홉 상한을 초과했다",
                            ),
                        });
                    } else {
                        let mut loop_nx = *s;
                        loop_nx[I_HOPS] = next_hops;
                        loop_nx[I_ATTEMPTED] = 0;
                        out.push(Step {
                            label: "mut:ExhaustedRetryReset".to_string(),
                            kind: StepKind::Prog,
                            target: Outcome::State(loop_nx),
                        });
                    }
                    return out;
                }
                if s[I_ATTEMPTED] != s[I_TRUE_ATTEMPTED] {
                    out.push(Step {
                        label: "prog:AllBackupsLimitedLostAttemptedHistory".to_string(),
                        kind: StepKind::Prog,
                        target: Outcome::Viol(
                            "F1 allBackupsLimited 종료 이벤트의 attemptedAccountIds 이력이 유실됐다",
                        ),
                    });
                    return out;
                }
                let mut fail_nx = enter_post_turn(s, true);
                fail_nx[I_ALL_LIMITED_EVENT] = 1;
                schedule_usage_limit_retry(&fail_nx, cfg, &mut out, "prog:AllBackupsLimited->Stop");
                out.push(Step {
                    label: "prog:AllBackupsLimited->Stop".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(fail_nx),
                });
            }
        }
        _ => {}
    }

    out
}

fn sinks_session_failover(_s: &SessionState) -> Vec<&'static str> {
    Vec::new()
}

fn run_model(cfg: &SessionCfg, show: bool) -> ExploreResult<SessionState> {
    explore(
        INIT_STATE,
        cfg,
        show,
        trans_session_failover,
        sinks_session_failover,
        Some(|_: &SessionState| "F6"),
        Some(is_terminal),
    )
}

fn session_failover_mutations() -> Vec<(SessionCfg, &'static str, &'static [&'static str])> {
    vec![
        (
            SessionCfg {
                ban_subscription_auto_failover: false,
                ..SessionCfg::default()
            },
            "mut_f2_legacy_opt_in_auto_switch 구형 autoSwitchOnLimit=true로 세션 자동 전환 허용 (#1982 위반)",
            &["F2"],
        ),
        (
            SessionCfg {
                forbid_untargeted_switch: false,
                ..SessionCfg::default()
            },
            "mut_f2_allow_untargeted_switch accountId 없는 자동 후보 선택 switch-account 허용",
            &["F2"],
        ),
        (
            SessionCfg {
                forbid_switch_enable_opt_in: false,
                ..SessionCfg::default()
            },
            "mut_f2_allow_switch_enable_opt_in switch-account autoSwitchOnLimit=true 승격 허용",
            &["F2"],
        ),
        (
            SessionCfg {
                forbid_switch_retry_transfer: false,
                ..SessionCfg::default()
            },
            "mut_f4_allow_switch_retry_transfer switch-account retryPrompt 원문 자동 이전 허용",
            &["F4"],
        ),
        (
            SessionCfg {
                ban_subscription_auto_failover: false,
                block_non_limit_failover: false,
                ..SessionCfg::default()
            },
            "mut_f2_failover_on_auth_error 인증 오류에서 페일오버 허용",
            &["F2"],
        ),
        (
            SessionCfg {
                ban_subscription_auto_failover: false,
                enforce_auto_allowlist: false,
                ..SessionCfg::default()
            },
            "mut_f3_auto_ignore_allowlist 자동 페일오버 backupAccountIds 허용 목록 생략",
            &["F2", "F3"],
        ),
        (
            SessionCfg {
                failover_db_err_avoids_all_limited: false,
                ..SessionCfg::default()
            },
            "mut_f4_db_error_emits_false_all_limited DB 오류 시 거짓 allBackupsLimited=true 발행",
            &["F4"],
        ),
        (
            SessionCfg {
                clear_resume_on_switch: false,
                ..SessionCfg::default()
            },
            "mut_f7_omit_clear_resume_on_switch 계정 전환 시 --resume 미초기화",
            &["F7"],
        ),
        (
            SessionCfg {
                clear_reseed_on_commit: false,
                ..SessionCfg::default()
            },
            "mut_f7_omit_clear_reseed_on_commit 커밋 후 session_account_reseed 미소비",
            &["F7"],
        ),
        (
            SessionCfg {
                guard_reseed_clear_on_identity: false,
                ..SessionCfg::default()
            },
            "mut_f7_unconditional_reseed_clear 동시 전환 시 identity 미확인 재시드 표지 삭제",
            &["F7"],
        ),
        (
            SessionCfg {
                persist_fail_keeps_reseed: false,
                ..SessionCfg::default()
            },
            "mut_f7_persist_failure_consumes_reseed 커밋 실패 턴이 session_account_reseed 표지를 소비",
            &["F7"],
        ),
        (
            SessionCfg {
                retry_respects_estop: false,
                ..SessionCfg::default()
            },
            "mut_f8_retry_ignores_estop 자동 재시도가 estop·estop_epoch 변화를 무시",
            &["F8"],
        ),
        (
            SessionCfg {
                retry_respects_policy_stop: false,
                ..SessionCfg::default()
            },
            "mut_f8_retry_ignores_policy_stop 자동 재시도가 scope·project 정지를 무시",
            &["F8"],
        ),
        (
            SessionCfg {
                forbid_headroom_side_effect: false,
                ..SessionCfg::default()
            },
            "mut_f9_headroom_query_has_side_effect 읽기 전용 추천 조회가 세션 생성·CLI 실행 수행",
            &["F9"],
        ),
        (
            SessionCfg {
                forbid_headroom_same_provider_dup: false,
                ..SessionCfg::default()
            },
            "mut_f2_headroom_same_provider_dup 같은 제공자 복수 계정 중복 후보 등록·선택 오류 우회",
            &["F2"],
        ),
        (
            SessionCfg {
                forbid_headroom_ineligible_provider: false,
                ..SessionCfg::default()
            },
            "mut_f9_headroom_includes_ineligible_provider 신원 미검증·NotTracked·만료 제공자 추천 포함",
            &["F9"],
        ),
        (
            SessionCfg {
                forbid_unapplied_headroom_override: false,
                ..SessionCfg::default()
            },
            "mut_f9_unapplied_headroom_overrides_request 미적용 추천이 실행 요청 변경",
            &["F9"],
        ),
        (
            SessionCfg {
                forbid_headroom_on_committed_session: false,
                ..SessionCfg::default()
            },
            "mut_f9_headroom_mutates_committed_session 확정된 세션이 제공자 추천의 영향 받음",
            &["F9"],
        ),
        (
            SessionCfg {
                forbid_stale_headroom_selection: false,
                ..SessionCfg::default()
            },
            "mut_f9_accepts_stale_headroom_selection 변경된 추천 근거를 409 없이 수락",
            &["F9"],
        ),
        (
            SessionCfg {
                block_auto_retry_on_headroom_session: false,
                ..SessionCfg::default()
            },
            "mut_f9_headroom_session_auto_retry 추천 적용 세션 한도 오류 뒤 자동 재시도 예약",
            &["F9"],
        ),
        (
            SessionCfg {
                enforce_class_b_off: false,
                ..SessionCfg::default()
            },
            "mut_f2_owner_optin_ignores_class_b_off AFDESK_B_OFF=1 상태에서 ownerAutoRotate 허용",
            &["F2"],
        ),
        (
            SessionCfg {
                enforce_owner_only_opt_in: false,
                ..SessionCfg::default()
            },
            "mut_f2_owner_optin_allows_non_owner 비소유자 세션에서 ownerAutoRotate 허용",
            &["F2"],
        ),
        (
            SessionCfg {
                forbid_billing_inactive_target: false,
                ..SessionCfg::default()
            },
            "mut_f3_owner_optin_allows_billing_inactive billing_inactive 대상 계정 자동 순환 허용",
            &["F3"],
        ),
        (
            SessionCfg {
                block_client_blocked_cascade: false,
                ..SessionCfg::default()
            },
            "mut_f2_client_blocked_cascade 클라이언트 전역 차단 오류에서 세션 형제 계정 연쇄 전환 허용",
            &["F2"],
        ),
        (
            SessionCfg {
                block_post_side_effect_retry: false,
                ..SessionCfg::default()
            },
            "mut_f2_post_side_effect_in_turn_retry 부작용 발생 뒤 세션 턴 내 자동 재시도 허용",
            &["F2"],
        ),
        (
            SessionCfg {
                block_auth_retransmit_on_headroom_session: false,
                ..SessionCfg::default()
            },
            "mut_f9_headroom_session_auth_retransmit 추천 적용 세션 인증 오류 뒤 대체 재전송",
            &["F9"],
        ),
    ]
}

fn check_case(name: &str, cfg: &SessionCfg, must: &[&str], show: bool) -> bool {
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
        "== 모델: 세션 복수 계정 페일오버 및 새 작업 추천 격리 상태 기계 (F1~F9, s26-7 PR 2b + #2408) =="
    );
    ok &= check_case("설계(모든 불변식 활성)", &SessionCfg::default(), &[], show);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    for (cfg, name, must) in session_failover_mutations() {
        ok &= check_case(name, &cfg, must, show);
    }
    ok &= voice_stt::run_all(show);
    ok &= limit_resume_policy::run_all(show);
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
    fn clean_session_failover_model_has_zero_counterexamples_and_covers_all_paths() {
        let res = run_model(&SessionCfg::default(), false);
        assert!(
            found(&res).is_empty(),
            "expected 0 counterexamples, got {:?}",
            found(&res)
        );
        assert!(res.cycle.is_none());
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_IDLE));
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_PREPARE));
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_HEADROOM));
        assert!(
            res.state_table
                .iter()
                .any(|s| s[I_HR_CASE] == HR_READONLY_QUERY)
        );
        assert!(
            res.state_table
                .iter()
                .any(|s| s[I_HR_CASE] == HR_SAME_PROV_MULTI)
        );
        assert!(
            res.state_table
                .iter()
                .any(|s| s[I_HR_CASE] == HR_INELIGIBLE_PROVIDER)
        );
        assert!(res.state_table.iter().any(|s| s[I_HR_CASE] == HR_UNAPPLIED));
        assert!(
            res.state_table
                .iter()
                .any(|s| s[I_HR_CASE] == HR_CHANGED_SELECTION)
        );
        assert!(
            res.state_table
                .iter()
                .any(|s| s[I_HR_CASE] == HR_COMMITTED_SEEN)
        );
        assert!(res.state_table.iter().any(|s| s[I_HR_APPLIED] == 1));
        assert!(
            res.state_table
                .iter()
                .all(|s| !(s[I_HR_APPLIED] == 1 && s[I_RETRY] == 1))
        );
        assert!(
            res.state_table
                .iter()
                .all(|s| !(s[I_HR_CASE] == HR_INELIGIBLE_PROVIDER && s[I_HR_APPLIED] == 1))
        );
        assert!(
            res.state_table
                .iter()
                .all(|s| !(s[I_HR_CASE] == HR_CHANGED_SELECTION && s[I_HR_APPLIED] == 1))
        );
        assert!(
            res.state_table
                .iter()
                .all(|s| s[I_HR_TURN_SOURCE] != HR_SRC_AUTH_ERR)
        );
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_RUN));
        assert!(
            res.state_table
                .iter()
                .any(|s| s[I_PHASE] == PH_FAILOVER_PLAN)
        );
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_COMMIT));
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_DONE));
        assert!(res.state_table.iter().any(|s| s[I_PHASE] == PH_FAILED));
        assert!(
            res.state_table
                .iter()
                .all(|s| pol_owner_opt_in_effective(s[I_POL]) || s[I_HOPS] == 0)
        );
        assert!(
            res.state_table
                .iter()
                .all(|s| pol_owner_opt_in_effective(s[I_POL]) || s[I_IN_FAILOVER] == 0)
        );
        assert!(
            res.state_table
                .iter()
                .all(|s| pol_owner_opt_in_effective(s[I_POL]) || s[I_ALL_LIMITED_EVENT] == 0)
        );
        assert!(res.state_table.iter().any(|s| {
            pol_owner_opt_in_effective(s[I_POL]) && s[I_IN_FAILOVER] == 1 && s[I_HOPS] >= 1
        }));
        assert!(
            res.state_table
                .iter()
                .any(|s| { pol_owner_opt_in_effective(s[I_POL]) && s[I_ALL_LIMITED_EVENT] == 1 })
        );
        assert!(res.state_table.iter().all(|s| {
            !(s[I_POL] == POL_OWNER_OPTIN_C3_BILLING_INACTIVE
                && s[I_IN_FAILOVER] == 1
                && s[I_ACTIVE_ACC] == ACC_C3)
        }));
        assert!(res.state_table.iter().any(|s| s[I_DID_RESEED] == 1));
        assert!(
            res.state_table
                .iter()
                .any(|s| s[I_FAILOVER_DB_ERR] == 1 && s[I_ALL_LIMITED_EVENT] == 0)
        );
        assert!(
            res.state_table.iter().all(|s| {
                !(s[I_SPAWN_RESUME] != ACC_NONE && s[I_SPAWN_RESUME] != s[I_ACTIVE_ACC])
            })
        );
    }

    #[test]
    fn ban_auto_failover_and_untargeted_switch_mutations_reproduce_f2_and_f4_counterexamples() {
        let auto_res = run_model(
            &SessionCfg {
                ban_subscription_auto_failover: false,
                ..SessionCfg::default()
            },
            false,
        );
        let (msg_auto, _, _) = auto_res
            .viol
            .get("F2")
            .expect("legacy autoSwitchOnLimit=true mutation must violate F2");
        assert!(msg_auto.contains("#1982"));

        let untargeted_res = run_model(
            &SessionCfg {
                forbid_untargeted_switch: false,
                ..SessionCfg::default()
            },
            false,
        );
        assert!(untargeted_res.viol.contains_key("F2"));

        let opt_in_res = run_model(
            &SessionCfg {
                forbid_switch_enable_opt_in: false,
                ..SessionCfg::default()
            },
            false,
        );
        assert!(opt_in_res.viol.contains_key("F2"));

        let retry_res = run_model(
            &SessionCfg {
                forbid_switch_retry_transfer: false,
                ..SessionCfg::default()
            },
            false,
        );
        assert!(retry_res.viol.contains_key("F4"));
    }

    #[test]
    fn db_error_false_all_limited_mutation_trips_state_invariant_across_policies() {
        let db_cfg = SessionCfg {
            failover_db_err_avoids_all_limited: false,
            ..SessionCfg::default()
        };
        let db_res = run_model(&db_cfg, false);
        let (msg_db, sid_db, lab_db) = db_res
            .viol
            .get("F4")
            .expect("db error emitting allBackupsLimited=true must violate F4");
        assert!(msg_db.contains("allBackupsLimited=true"));
        assert_eq!(lab_db, "check:F4-all-limited");
        let bad_state = &db_res.state_table[*sid_db];
        assert_eq!(bad_state[I_ALL_LIMITED_EVENT], 1);
        assert_eq!(bad_state[I_FAILOVER_DB_ERR], 1);
        let mut db_trace = af_design_model::trace(&db_res.parent, *sid_db);
        db_trace.push(lab_db.clone());
        assert!(
            db_trace
                .iter()
                .any(|step| step == "mut:FailoverPlanDbError->FalseAllBackupsLimited")
        );

        for (pol, lim_mask) in [
            (POL_OFF_EMPTY, bit(ACC_C1)),
            (POL_ON_CLASS_B_OFF, bit(ACC_C1)),
            (POL_ON_LISTED_C2, bit(ACC_C1)),
            (POL_ON_LISTED_C2, bit(ACC_C1) | bit(ACC_C2)),
        ] {
            let mut plan_state = INIT_STATE;
            plan_state[I_POL] = pol;
            plan_state[I_PHASE] = PH_FAILOVER_PLAN;
            plan_state[I_TRUE_LIM_MASK] = lim_mask;
            plan_state[I_LIM_MASK] = lim_mask;
            plan_state[I_TRUE_ATTEMPTED] = bit(ACC_C1);
            plan_state[I_ATTEMPTED] = bit(ACC_C1);
            let steps = trans_session_failover(&plan_state, &db_cfg);
            let mut err_state = None;
            for step in steps {
                if step.label == "mut:FailoverPlanDbError->FalseAllBackupsLimited"
                    && let Outcome::State(nx) = step.target
                {
                    err_state = Some(nx);
                }
            }
            let err_state = err_state.expect("db error state transition must exist");
            assert_eq!(err_state[I_ALL_LIMITED_EVENT], 1);
            assert_eq!(err_state[I_FAILOVER_DB_ERR], 1);
            let check_steps = trans_session_failover(&err_state, &db_cfg);
            assert!(check_steps.iter().any(|st| {
                st.label == "check:F4-all-limited"
                    && matches!(st.target, Outcome::Viol(msg) if msg.contains("F4"))
            }));
        }
    }

    #[test]
    fn reseed_and_resume_mutations_reproduce_f7_traces() {
        let resume_res = run_model(
            &SessionCfg {
                clear_resume_on_switch: false,
                ..SessionCfg::default()
            },
            false,
        );
        let (msg_res, _sid_res, lab_res) = resume_res
            .viol
            .get("F7")
            .expect("omit clear_resume must violate F7");
        assert!(msg_res.contains("--resume"));
        assert!(lab_res.starts_with("prog:LeakedResumeAcrossAccounts"));

        let reseed_res = run_model(
            &SessionCfg {
                clear_reseed_on_commit: false,
                ..SessionCfg::default()
            },
            false,
        );
        let (msg_reseed, _sid_reseed, lab_reseed) = reseed_res
            .viol
            .get("F7")
            .expect("omit clear_reseed must violate F7");
        assert!(msg_reseed.contains("AccountChanged"));
        assert_eq!(lab_reseed, "prog:DoubleReseedOnSameAccount");

        let conc_res = run_model(
            &SessionCfg {
                guard_reseed_clear_on_identity: false,
                ..SessionCfg::default()
            },
            false,
        );
        let (_msg_conc, _sid_conc, lab_conc) = conc_res
            .viol
            .get("F7")
            .expect("unconditional reseed clear must violate F7");
        assert_eq!(lab_conc, "prog:MissingReseedAfterAccountChange");
    }

    #[test]
    fn every_mutation_produces_expected_counterexample() {
        for (cfg, name, must) in session_failover_mutations() {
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

    #[test]
    fn voice_stt_submodel_passes_all_invariants_and_mutations() {
        voice_stt::assert_all_clean();
    }

    #[test]
    fn limit_resume_policy_submodel_passes_all_invariants_and_mutations() {
        limit_resume_policy::assert_all_clean();
    }
}
