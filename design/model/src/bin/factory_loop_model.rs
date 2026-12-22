use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, found, report};

const ST_NONE: i32 = 0;
const ST_IGNORED: i32 = 1;
const ST_QUEUED: i32 = 2;
const ST_BUILDING: i32 = 3;
const ST_VERIFYING_PUBLISH: i32 = 4;
const ST_VERIFYING_GATES: i32 = 5;
const ST_VERIFYING_CI: i32 = 6;
const ST_READY: i32 = 7;
const ST_HELD: i32 = 8;
const ST_WATCHING: i32 = 9;
const ST_MERGED: i32 = 10;
const ST_REJECTED: i32 = 11;
const ST_FAILED: i32 = 12;
const ST_REVERTED: i32 = 13;

const TRUST_NONE: i32 = 0;
const TRUST_TRUSTED: i32 = 1;
const TRUST_ADMITTED: i32 = 2;

const HELD_NONE: i32 = 0;
const HELD_PROTECTED: i32 = 1;
const HELD_NEEDS_HUMAN: i32 = 2;
const HELD_CI_RED: i32 = 3;
const HELD_ITEM_BUDGET: i32 = 4;
const HELD_ISSUE_CLOSED: i32 = 5;
const HELD_COMMENT_POLICY: i32 = 6;

const RUN_NONE: i32 = 0;
const RUN_LIVE: i32 = 1;
const RUN_DONE: i32 = 2;
const RUN_ABORTED_HUMAN: i32 = 3;
const RUN_ABORTED_KILL: i32 = 4;
const RUN_FAILED: i32 = 5;

const PR_NONE: i32 = 0;
const PR_OPEN: i32 = 1;
const PR_MERGED: i32 = 2;
const PR_CLOSED: i32 = 3;

const INBOX_NONE: i32 = 0;
const INBOX_READY: i32 = 1;
const INBOX_HELD: i32 = 2;

const PROOF_NONE: i32 = 0;
const PROOF_SIGNED: i32 = 1;
const PROOF_REVOKED: i32 = 2;
const PROOF_REJECTED: i32 = 3;

const I_STAGE: usize = 0;
const I_TRUST: usize = 1;
const I_HELD: usize = 2;
const I_REQ: usize = 3;
const I_ITEM_RUN: usize = 4;
const I_LIVE_RUNS: usize = 5;
const I_BOARD_RUN: usize = 6;
const I_PR: usize = 7;
const I_PR_HEAD: usize = 8;
const I_GATE_HEAD: usize = 9;
const I_KILL: usize = 10;
const I_RESUME_REQ: usize = 11;
const I_PROTECTED: usize = 12;
const I_AUTO_MERGE: usize = 13;
const I_DONE_OBS: usize = 14;
const I_MERGED_OBS: usize = 15;
const I_RETRIED: usize = 16;
const I_GATE_HOLD: usize = 17;
const I_INBOX: usize = 18;
const I_ACTIVE_BUILDS: usize = 19;
const I_BLOCKED_REASON: usize = 20;
const I_VISION_OK: usize = 21;
const I_GH_ISSUE_CLOSED: usize = 22;
const I_LOCAL: usize = 23;
const I_GATE_VISION_OK: usize = 24;
const I_COMMENT_VIOLATION: usize = 25;
const I_DAILY_PAUSED: usize = 26;
const I_FAIL_STREAK: usize = 27;
const I_UNVERIFIED_READY: usize = 28;
const I_PROOF: usize = 29;

const MAX_CONCURRENT_BUILDS: i32 = 1;

const F_FACTORY: [&str; 30] = [
    "stage",
    "trust",
    "held",
    "req",
    "item_run",
    "live_runs",
    "board_run",
    "pr",
    "pr_head",
    "gate_head",
    "kill",
    "resume_req",
    "protected",
    "auto_merge",
    "done_obs",
    "merged_obs",
    "retried",
    "gate_hold",
    "inbox",
    "active_builds",
    "blocked_reason",
    "vision_ok",
    "gh_issue_closed",
    "local",
    "gate_vision_ok",
    "comment_violation",
    "daily_paused",
    "fail_streak",
    "unverified_ready",
    "proof",
];

type FactoryState = [i32; 30];

const INIT_FACTORY: FactoryState = [
    ST_NONE, TRUST_NONE, HELD_NONE, 0, 0, 0, RUN_NONE, PR_NONE, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    INBOX_NONE, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, PROOF_NONE,
];

#[derive(Clone, Copy)]
struct FactoryCfg {
    require_current_receipt: bool,
    terminal_absorbing: bool,
    persist_request_id_before_start: bool,
    require_run_done_for_verifying: bool,
    require_merged_observed_for_merged: bool,
    no_auto_retry_aborted: bool,
    require_resume_after_kill_switch: bool,
    forbid_protected_auto_merge: bool,
    forbid_admitted_auto_merge: bool,
    kill_switch_blocks_plan: bool,
    kill_switch_aborts_unpublished: bool,
    revalidate_on_head_move: bool,
    forbid_retry_while_live_run: bool,
    retry_checks_board_when_unattached: bool,
    kill_switch_aborts_all_held_live_runs: bool,
    kill_switch_preserves_blocking_hold: bool,
    crash_recovery_ignores_self_slot: bool,
    gate_precedes_kill_switch: bool,
    resolve_stale_inbox: bool,
    defer_requires_unattached: bool,
    defer_releases_build_slot: bool,
    reject_closed_queued_issue: bool,
    block_start_on_closed_issue: bool,
    hold_closed_building_issue: bool,
    vision_fail_closed_gates: bool,
    vision_missing_stalls_gates: bool,
    manual_admit_sets_admitted_trust: bool,
    scope_issue_closed_to_project_repo: bool,
    kill_switch_blocks_admit: bool,
    hold_comment_policy_on_violation: bool,
    recover_comment_policy_on_head_move: bool,
    daily_budget_blocks_start: bool,
    failures_pause_blocks_start: bool,
    roll_day_preserves_failure_streak: bool,
    non_failure_hold_excludes_streak: bool,
    rereview_requires_gates_recheck: bool,
    start_requires_vision: bool,
    recheck_signed_proof_after_ready: bool,
    recheck_stop_before_revocation_write: bool,
    revocation_rereview_requires_gates: bool,
}

impl Default for FactoryCfg {
    fn default() -> Self {
        Self {
            require_current_receipt: true,
            terminal_absorbing: true,
            persist_request_id_before_start: true,
            require_run_done_for_verifying: true,
            require_merged_observed_for_merged: true,
            no_auto_retry_aborted: true,
            require_resume_after_kill_switch: true,
            forbid_protected_auto_merge: true,
            forbid_admitted_auto_merge: true,
            kill_switch_blocks_plan: true,
            kill_switch_aborts_unpublished: true,
            revalidate_on_head_move: true,
            forbid_retry_while_live_run: true,
            retry_checks_board_when_unattached: true,
            kill_switch_aborts_all_held_live_runs: true,
            kill_switch_preserves_blocking_hold: true,
            crash_recovery_ignores_self_slot: true,
            gate_precedes_kill_switch: true,
            resolve_stale_inbox: true,
            defer_requires_unattached: true,
            defer_releases_build_slot: true,
            reject_closed_queued_issue: true,
            block_start_on_closed_issue: true,
            hold_closed_building_issue: true,
            vision_fail_closed_gates: true,
            vision_missing_stalls_gates: false,
            manual_admit_sets_admitted_trust: true,
            scope_issue_closed_to_project_repo: true,
            kill_switch_blocks_admit: true,
            hold_comment_policy_on_violation: true,
            recover_comment_policy_on_head_move: true,
            daily_budget_blocks_start: true,
            failures_pause_blocks_start: true,
            roll_day_preserves_failure_streak: true,
            non_failure_hold_excludes_streak: true,
            rereview_requires_gates_recheck: true,
            start_requires_vision: true,
            recheck_signed_proof_after_ready: true,
            recheck_stop_before_revocation_write: true,
            revocation_rereview_requires_gates: true,
        }
    }
}

fn is_terminal(stage: i32) -> bool {
    matches!(stage, ST_MERGED | ST_REJECTED | ST_REVERTED)
}

fn desired_inbox(stage: i32) -> i32 {
    match stage {
        ST_READY => INBOX_READY,
        ST_HELD => INBOX_HELD,
        _ => INBOX_NONE,
    }
}

fn trans_factory(s: &FactoryState, c: &FactoryCfg) -> Vec<Step<FactoryState>> {
    let mut out = Vec::new();
    let stage = s[I_STAGE];
    let trust = s[I_TRUST];
    let held = s[I_HELD];
    let req = s[I_REQ];
    let item_run = s[I_ITEM_RUN];
    let live_runs = s[I_LIVE_RUNS];
    let board_run = s[I_BOARD_RUN];
    let pr = s[I_PR];
    let pr_head = s[I_PR_HEAD];
    let gate_head = s[I_GATE_HEAD];
    let kill = s[I_KILL];
    let resume_req = s[I_RESUME_REQ];
    let protected = s[I_PROTECTED];
    let auto_merge = s[I_AUTO_MERGE];
    let done_obs = s[I_DONE_OBS];
    let merged_obs = s[I_MERGED_OBS];
    let retried = s[I_RETRIED];
    let gate_hold = s[I_GATE_HOLD];
    let inbox = s[I_INBOX];
    let active_builds = s[I_ACTIVE_BUILDS];
    let blocked_reason = s[I_BLOCKED_REASON];
    let vision_ok = s[I_VISION_OK];
    let gh_issue_closed = s[I_GH_ISSUE_CLOSED];
    let local = s[I_LOCAL];
    let gate_vision_ok = s[I_GATE_VISION_OK];
    let comment_violation = s[I_COMMENT_VIOLATION];
    let daily_paused = s[I_DAILY_PAUSED];
    let fail_streak = s[I_FAIL_STREAK];
    let proof = s[I_PROOF];

    if live_runs > 1 {
        out.push(Step {
            label: "check:I2".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("I2 한 이슈에 끝나지 않은 run이 둘 이상 생겼다"),
        });
    }
    if matches!(
        stage,
        ST_VERIFYING_PUBLISH | ST_VERIFYING_GATES | ST_VERIFYING_CI | ST_READY
    ) && done_obs == 0
    {
        out.push(Step {
            label: "check:I3-done".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("I3 RunDone 없이 verifying 또는 ready에 진입했다"),
        });
    }
    if matches!(stage, ST_WATCHING | ST_MERGED | ST_REVERTED) && merged_obs == 0 {
        out.push(Step {
            label: "check:I3-merged".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("I3 MergedObserved 없이 merged에 진입했다"),
        });
    }
    if auto_merge == 1
        && (protected == 1 || held == HELD_PROTECTED || trust == TRUST_ADMITTED || local == 1)
    {
        out.push(Step {
            label: "check:I5".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("I5 보호 경로 또는 admitted 항목이 자동 병합 대상이 됐다"),
        });
    }
    if stage == ST_READY && s[I_UNVERIFIED_READY] != 0 {
        out.push(Step {
            label: "check:EVIDENCE".into(),
            kind: StepKind::Env,
            target: Outcome::Viol(
                "EVIDENCE 현재 실행의 검증 결과가 필요한데 확인 없이 ready에 진입했다",
            ),
        });
    }
    if stage == ST_READY && pr_head != gate_head {
        out.push(Step {
            label: "check:HEAD".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("HEAD head가 바뀐 뒤 재검증 없이 ready에 머물렀다"),
        });
    }
    if stage == ST_HELD && held == HELD_COMMENT_POLICY && pr_head != gate_head {
        out.push(Step {
            label: "check:HEAD".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(
                "HEAD head가 바뀐 뒤 held(comment_policy)가 재검증 없이 머물렀다",
            ),
        });
    }
    if matches!(stage, ST_VERIFYING_CI | ST_READY) && comment_violation == 1 {
        out.push(Step {
            label: "check:COMMENT_POLICY".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(
                "COMMENT_POLICY 주석 금지 위반 상태에서 verifying(ci) 또는 ready에 진입했다",
            ),
        });
    }
    if blocked_reason == 1 && matches!(stage, ST_QUEUED | ST_BUILDING) {
        out.push(Step {
            label: "check:HOLD".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(
                "HOLD IssueClosed/ItemBudget 보류 사유가 kill switch 뒤 유실되어 재대기/재빌드됐다",
            ),
        });
    }
    if stage != ST_BUILDING && active_builds != 0 {
        out.push(Step {
            label: "check:SLOT".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("SLOT building 외 단계에 active_builds 슬롯이 남았다"),
        });
    }
    if matches!(stage, ST_VERIFYING_CI | ST_READY) && gate_vision_ok == 0 {
        out.push(Step {
            label: "check:VISION".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(
                "VISION VISION.md 검증 통과 없이 verifying(ci) 또는 ready에 진입했다",
            ),
        });
    }

    let push_env = |out: &mut Vec<Step<FactoryState>>, lab: &str, nx: FactoryState| {
        if is_terminal(stage) && nx[I_STAGE] != stage {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("I1 종결 상태(merged/rejected/reverted)에서 단계가 바뀌었다"),
            });
        } else {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Env,
                target: Outcome::State(nx),
            });
        }
    };

    let push_prog = |out: &mut Vec<Step<FactoryState>>, lab: &str, nx: FactoryState| {
        if is_terminal(stage) && nx[I_STAGE] != stage {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("I1 종결 상태(merged/rejected/reverted)에서 단계가 바뀌었다"),
            });
        } else {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(nx),
            });
        }
    };

    let push_admit = |out: &mut Vec<Step<FactoryState>>, lab: &str, nx: FactoryState| {
        if kill == 1 {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol("ADMIT kill switch 활성 중 수동 입수(Admit)가 실행됐다"),
            });
        } else {
            push_env(out, lab, nx);
        }
    };

    let push_af_start = |out: &mut Vec<Step<FactoryState>>, lab: &str, nx: FactoryState| {
        if kill == 1 {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("I6 kill switch가 켜진 동안 plan()이 AfAbort 외 효과를 냈다"),
            });
        } else if local == 0 && gh_issue_closed == 1 {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("CLOSED 닫힌 이슈에서 AfStart가 실행됐다"),
            });
        } else if daily_paused == 1 {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("BUDGET 일일 예산 초과 정지 중 AfStart가 실행됐다"),
            });
        } else if fail_streak >= 3 {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("FAILURES 연속 실패 정지 중 AfStart가 실행됐다"),
            });
        } else if vision_ok == 0 {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol(
                    "VISION_START VISION.md 보호 경로 해석 실패 중 AfStart가 실행됐다",
                ),
            });
        } else {
            push_prog(out, lab, nx);
        }
    };

    let push_issue_closed = |out: &mut Vec<Step<FactoryState>>, lab: &str, nx: FactoryState| {
        if local == 1 {
            out.push(Step {
                label: lab.to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol(
                    "SCOPE 로컬·타저장소 항목에 프로젝트 GitHub IssueClosedObserved가 오적용됐다",
                ),
            });
        } else {
            push_prog(out, lab, nx);
        }
    };

    if is_terminal(stage) {
        if kill == 0 && gate_hold == 0 && inbox != INBOX_NONE {
            let mut nx = *s;
            nx[I_INBOX] = INBOX_NONE;
            push_prog(&mut out, "prog:종결 상태 ResolveInbox", nx);
        }
        if !c.terminal_absorbing {
            let mut nx = *s;
            nx[I_STAGE] = ST_QUEUED;
            push_env(&mut out, "mut:I1 종결 상태에서 queued로 되돌림", nx);
        }
        return out;
    }

    if kill == 0 {
        let mut nx = *s;
        nx[I_KILL] = 1;
        push_env(&mut out, "env:kill_switch 켬", nx);
    } else {
        let mut nx = *s;
        nx[I_KILL] = 0;
        push_env(&mut out, "env:kill_switch 끔", nx);
    }

    if gate_hold == 0 {
        let mut nx = *s;
        nx[I_GATE_HOLD] = 1;
        push_env(&mut out, "env:boot_hold_or_estop 켬", nx);
    } else {
        let mut nx = *s;
        nx[I_GATE_HOLD] = 0;
        push_env(&mut out, "env:boot_hold_or_estop 끔", nx);
    }

    if vision_ok == 1 {
        let mut nx = *s;
        nx[I_VISION_OK] = 0;
        push_env(&mut out, "env:VISION.md 누락·공백·정책오류", nx);
    } else {
        let mut nx = *s;
        nx[I_VISION_OK] = 1;
        push_env(&mut out, "env:VISION.md 유효 복구", nx);
    }

    if daily_paused == 0 {
        let mut nx = *s;
        nx[I_DAILY_PAUSED] = 1;
        push_env(&mut out, "env:일일 예산 초과 -> paused(daily_budget)", nx);
    } else if !c.roll_day_preserves_failure_streak && fail_streak >= 3 {
        out.push(Step {
            label: "mut:FAILURES 지역 자정 roll_new_day가 실패 정지를 해제함".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("FAILURES 지역 자정 roll_new_day가 연속 실패 정지를 해제했다"),
        });
    } else {
        let mut nx = *s;
        nx[I_DAILY_PAUSED] = 0;
        push_env(
            &mut out,
            "env:지역 자정(roll_new_day) -> daily_budget 해제",
            nx,
        );
    }

    if fail_streak >= 3 && kill == 0 {
        let mut nx = *s;
        nx[I_FAIL_STREAK] = 0;
        push_env(&mut out, "human:Resume(연속 실패 정지 해제)", nx);
    } else if fail_streak < 3 && kill == 0 && gate_hold == 0 {
        let mut nx = *s;
        nx[I_FAIL_STREAK] = fail_streak + 1;
        push_env(&mut out, "env:타 항목 연속 실패(fail_streak + 1)", nx);
    }

    if kill == 0 && gate_hold == 0 {
        let want = desired_inbox(stage);
        if want == INBOX_NONE && inbox != INBOX_NONE && c.resolve_stale_inbox {
            let mut nx = *s;
            nx[I_INBOX] = INBOX_NONE;
            push_prog(&mut out, "prog:plan(ResolveInbox)", nx);
        } else if want != INBOX_NONE && inbox == INBOX_NONE {
            let mut nx = *s;
            nx[I_INBOX] = want;
            push_prog(&mut out, "prog:plan(RaiseInbox)", nx);
        } else if want != INBOX_NONE && inbox != want && c.resolve_stale_inbox {
            let mut nx = *s;
            nx[I_INBOX] = want;
            push_prog(&mut out, "prog:plan(ResolveInbox+RaiseInbox)", nx);
        }
    }

    if stage == ST_NONE {
        let mut t = *s;
        t[I_STAGE] = ST_QUEUED;
        t[I_TRUST] = TRUST_TRUSTED;
        t[I_REQ] = if c.persist_request_id_before_start {
            1
        } else {
            0
        };
        push_env(&mut out, "env:IssueSeen(trusted) -> queued", t);

        let mut u = *s;
        u[I_STAGE] = ST_IGNORED;
        u[I_TRUST] = TRUST_NONE;
        push_env(&mut out, "env:IssueSeen(untrusted) -> ignored", u);

        if kill == 0 || !c.kill_switch_blocks_admit {
            let mut m = *s;
            m[I_STAGE] = ST_QUEUED;
            m[I_TRUST] = if c.manual_admit_sets_admitted_trust {
                TRUST_ADMITTED
            } else {
                TRUST_TRUSTED
            };
            m[I_LOCAL] = 1;
            m[I_REQ] = if c.persist_request_id_before_start {
                1
            } else {
                0
            };
            push_admit(&mut out, "human:ManualAdmit(local) -> queued(admitted)", m);
        }
        return out;
    }

    if stage == ST_IGNORED {
        if kill == 0 || !c.kill_switch_blocks_admit {
            let mut nx = *s;
            nx[I_STAGE] = ST_QUEUED;
            nx[I_TRUST] = TRUST_ADMITTED;
            nx[I_REQ] = if c.persist_request_id_before_start {
                1
            } else {
                0
            };
            push_admit(&mut out, "human:Admitted -> queued(trust=admitted)", nx);
        }

        let mut rej = *s;
        rej[I_STAGE] = ST_REJECTED;
        push_env(&mut out, "human:Dismiss -> rejected", rej);
        return out;
    }

    let issue_closed_applies =
        gh_issue_closed == 1 && (local == 0 || !c.scope_issue_closed_to_project_repo);
    let start_gate_closed_ok = !issue_closed_applies || !c.block_start_on_closed_issue;
    let start_vision_ok = vision_ok == 1 || !c.start_requires_vision;

    if stage == ST_QUEUED {
        if gh_issue_closed == 0 {
            let mut closed = *s;
            closed[I_GH_ISSUE_CLOSED] = 1;
            push_env(&mut out, "env:이슈 닫힘 관측(queued)", closed);
        } else if issue_closed_applies
            && kill == 0
            && gate_hold == 0
            && c.reject_closed_queued_issue
        {
            let mut rej = *s;
            rej[I_STAGE] = ST_REJECTED;
            rej[I_RESUME_REQ] = 0;
            push_issue_closed(&mut out, "prog:IssueClosedObserved -> rejected", rej);
        }

        if resume_req == 1 && kill == 0 {
            let mut nx = *s;
            nx[I_RESUME_REQ] = 0;
            push_env(&mut out, "human:Resume(kill switch 해제 확인)", nx);
        }

        let pause_allows_start = (daily_paused == 0 || !c.daily_budget_blocks_start)
            && (fail_streak < 3 || !c.failures_pause_blocks_start);
        let can_start_normally = kill == 0
            && gate_hold == 0
            && resume_req == 0
            && start_gate_closed_ok
            && start_vision_ok
            && pause_allows_start
            && live_runs < 2;
        let can_start_violating_kill =
            kill == 1 && gate_hold == 0 && !c.kill_switch_blocks_plan && resume_req == 0;
        let can_start_violating_resume =
            kill == 0 && gate_hold == 0 && resume_req == 1 && !c.require_resume_after_kill_switch;

        if can_start_violating_kill {
            out.push(Step {
                label: "mut:I6 kill switch 중 plan()이 AfStart를 냄".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("I6 kill switch가 켜진 동안 plan()이 AfAbort 외 효과를 냈다"),
            });
        }
        if can_start_violating_resume {
            out.push(Step {
                label: "mut:I4 Resume 없이 kill-switch 중단 항목을 재시작".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("I4 kill switch로 중단한 항목이 Resume 없이 재시작됐다"),
            });
        }

        if can_start_normally && active_builds < MAX_CONCURRENT_BUILDS {
            if c.persist_request_id_before_start {
                let mut nx = *s;
                nx[I_STAGE] = ST_BUILDING;
                nx[I_ITEM_RUN] = req;
                nx[I_LIVE_RUNS] = live_runs + 1;
                nx[I_BOARD_RUN] = RUN_LIVE;
                nx[I_ACTIVE_BUILDS] = active_builds + 1;
                push_af_start(&mut out, "prog:plan(AfStart) -> building(run)", nx);

                let mut crash_before = *s;
                crash_before[I_STAGE] = ST_BUILDING;
                crash_before[I_ITEM_RUN] = 0;
                crash_before[I_ACTIVE_BUILDS] = active_builds + 1;
                push_env(
                    &mut out,
                    "fault:af start 직전 크래시(building, run 없음, board 없음)",
                    crash_before,
                );

                let mut crash_after = *s;
                crash_after[I_STAGE] = ST_BUILDING;
                crash_after[I_ITEM_RUN] = 0;
                crash_after[I_LIVE_RUNS] = live_runs + 1;
                crash_after[I_BOARD_RUN] = RUN_LIVE;
                crash_after[I_ACTIVE_BUILDS] = active_builds + 1;
                push_env(
                    &mut out,
                    "fault:af start 직후 크래시(request_id 고정, run 미기록)",
                    crash_after,
                );
            } else {
                let mut crash = *s;
                crash[I_STAGE] = ST_BUILDING;
                crash[I_ITEM_RUN] = 0;
                crash[I_LIVE_RUNS] = live_runs + 1;
                crash[I_BOARD_RUN] = RUN_LIVE;
                crash[I_ACTIVE_BUILDS] = active_builds + 1;
                push_env(
                    &mut out,
                    "mut:I2 request_id 미고정 상태로 af start 직후 크래시",
                    crash,
                );
            }

            let mut refused = *s;
            refused[I_STAGE] = ST_FAILED;
            refused[I_FAIL_STREAK] = (fail_streak + 1).min(3);
            push_env(&mut out, "env:StartRefused -> failed", refused);
        }

        let mut rej = *s;
        rej[I_STAGE] = ST_REJECTED;
        push_env(&mut out, "human:Dismiss -> rejected", rej);
    }

    if stage == ST_BUILDING {
        if gh_issue_closed == 0 {
            let mut closed = *s;
            closed[I_GH_ISSUE_CLOSED] = 1;
            push_env(&mut out, "env:이슈 닫힘 관측(building)", closed);
        } else if issue_closed_applies
            && kill == 0
            && gate_hold == 0
            && c.hold_closed_building_issue
        {
            let mut closed_h = *s;
            closed_h[I_STAGE] = ST_HELD;
            closed_h[I_HELD] = HELD_ISSUE_CLOSED;
            closed_h[I_ACTIVE_BUILDS] = (active_builds - 1).max(0);
            closed_h[I_BLOCKED_REASON] = 1;
            push_issue_closed(
                &mut out,
                "prog:IssueClosedObserved -> held(issue_closed)",
                closed_h,
            );
        }

        if item_run == 0 {
            let recovery_counted_builds = if c.crash_recovery_ignores_self_slot {
                (active_builds - 1).max(0)
            } else {
                active_builds
            };
            let recovery_slot_ok = recovery_counted_builds < MAX_CONCURRENT_BUILDS;

            if c.persist_request_id_before_start && board_run == RUN_LIVE {
                let mut nx = *s;
                nx[I_ITEM_RUN] = req;
                push_prog(
                    &mut out,
                    "prog:부팅 복구 board에서 같은 request_id run 채택",
                    nx,
                );
            } else if c.persist_request_id_before_start
                && board_run != RUN_LIVE
                && kill == 0
                && gate_hold == 0
                && start_gate_closed_ok
                && start_vision_ok
                && (daily_paused == 0 || !c.daily_budget_blocks_start)
                && (fail_streak < 3 || !c.failures_pause_blocks_start)
                && recovery_slot_ok
            {
                let mut nx = *s;
                nx[I_ITEM_RUN] = req;
                nx[I_LIVE_RUNS] = 1;
                nx[I_BOARD_RUN] = RUN_LIVE;
                push_af_start(
                    &mut out,
                    "prog:부팅 복구 같은 request_id로 af start 재호출",
                    nx,
                );
            } else if !c.persist_request_id_before_start && kill == 0 && gate_hold == 0 {
                let mut dup = *s;
                dup[I_ITEM_RUN] = req + 1;
                dup[I_LIVE_RUNS] = live_runs + 1;
                dup[I_BOARD_RUN] = RUN_LIVE;
                push_prog(
                    &mut out,
                    "mut:I2 크래시 복구 시 새 request_id로 두 번째 run 시작",
                    dup,
                );
            }

            if kill == 0
                && gate_hold == 0
                && (board_run != RUN_LIVE || !c.defer_requires_unattached)
            {
                let mut deferred = *s;
                deferred[I_STAGE] = ST_QUEUED;
                deferred[I_ACTIVE_BUILDS] = if c.defer_releases_build_slot {
                    (active_builds - 1).max(0)
                } else {
                    active_builds
                };
                push_env(
                    &mut out,
                    "env:StartDeferred(transient) -> queued(request_id 유지)",
                    deferred,
                );
            }
        } else if kill == 0 && gate_hold == 0 && !c.defer_requires_unattached {
            let mut deferred = *s;
            deferred[I_STAGE] = ST_QUEUED;
            deferred[I_ITEM_RUN] = 0;
            deferred[I_ACTIVE_BUILDS] = if c.defer_releases_build_slot {
                (active_builds - 1).max(0)
            } else {
                active_builds
            };
            push_env(
                &mut out,
                "mut:I2 실행 중 run에서 StartDeferred 허용",
                deferred,
            );
        }

        if kill == 1 && pr == PR_NONE && board_run == RUN_LIVE {
            if gate_hold == 1 && !c.gate_precedes_kill_switch {
                out.push(Step {
                    label: "mut:M07 boot_hold/estop 중 kill switch가 AfAbort를 냄".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol(
                        "M07 boot_hold 또는 estop 중 kill switch가 AfAbort를 냈다",
                    ),
                });
            } else if gate_hold == 0 && c.kill_switch_aborts_unpublished {
                let mut nx = *s;
                nx[I_STAGE] = ST_QUEUED;
                nx[I_ITEM_RUN] = 0;
                nx[I_LIVE_RUNS] = 0;
                nx[I_BOARD_RUN] = RUN_ABORTED_KILL;
                nx[I_RESUME_REQ] = 1;
                nx[I_ACTIVE_BUILDS] = (active_builds - 1).max(0);
                push_prog(
                    &mut out,
                    "prog:plan(AfAbort) -> KillSwitchAborted -> queued(resume_required)",
                    nx,
                );
            }
        }

        if item_run != 0 && board_run == RUN_LIVE && kill == 0 && gate_hold == 0 {
            let mut done = *s;
            done[I_BOARD_RUN] = RUN_DONE;
            done[I_LIVE_RUNS] = 0;
            push_env(&mut out, "env:core가 run.done 기록", done);

            let mut hum_abort = *s;
            hum_abort[I_BOARD_RUN] = RUN_ABORTED_HUMAN;
            hum_abort[I_LIVE_RUNS] = 0;
            push_env(&mut out, "env:사람이 터미널에서 run 중단", hum_abort);

            let mut run_fail = *s;
            run_fail[I_BOARD_RUN] = RUN_FAILED;
            run_fail[I_LIVE_RUNS] = 0;
            push_env(&mut out, "env:run 실패(리뷰 상한 등)", run_fail);

            let mut needs_h = *s;
            needs_h[I_STAGE] = ST_HELD;
            needs_h[I_HELD] = HELD_NEEDS_HUMAN;
            needs_h[I_ACTIVE_BUILDS] = (active_builds - 1).max(0);
            push_env(
                &mut out,
                "env:RunObserved(waiting=human) -> held(needs_human)",
                needs_h,
            );

            let mut budget_h = *s;
            budget_h[I_STAGE] = ST_HELD;
            budget_h[I_HELD] = HELD_ITEM_BUDGET;
            budget_h[I_ACTIVE_BUILDS] = (active_builds - 1).max(0);
            budget_h[I_BLOCKED_REASON] = 1;
            push_env(
                &mut out,
                "env:ItemBudgetExceeded -> held(item_budget)",
                budget_h,
            );

            if !c.require_run_done_for_verifying {
                let mut fake = *s;
                fake[I_STAGE] = ST_VERIFYING_PUBLISH;
                fake[I_ACTIVE_BUILDS] = (active_builds - 1).max(0);
                push_prog(&mut out, "mut:I3 종료코드 0만으로 verifying 진입", fake);
            }
        }

        if board_run == RUN_DONE {
            let mut nx = *s;
            nx[I_STAGE] = ST_VERIFYING_PUBLISH;
            nx[I_DONE_OBS] = 1;
            nx[I_ACTIVE_BUILDS] = (active_builds - 1).max(0);
            push_prog(&mut out, "prog:RunDone 관측 -> verifying(publish)", nx);
        }

        if board_run == RUN_ABORTED_HUMAN || board_run == RUN_FAILED {
            let mut nx = *s;
            nx[I_STAGE] = ST_FAILED;
            nx[I_ITEM_RUN] = 0;
            nx[I_ACTIVE_BUILDS] = (active_builds - 1).max(0);
            nx[I_FAIL_STREAK] = (fail_streak + 1).min(3);
            push_prog(&mut out, "prog:RunEnded(aborted|failed) -> failed", nx);
        }
    }

    if stage == ST_VERIFYING_PUBLISH {
        if kill == 1 && gate_hold == 0 && !c.kill_switch_blocks_plan {
            out.push(Step {
                label: "mut:I6 kill switch 중 plan()이 AfPublish를 냄".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("I6 kill switch가 켜진 동안 plan()이 AfAbort 외 효과를 냈다"),
            });
        }
        if kill == 0 && gate_hold == 0 {
            let mut nx = *s;
            nx[I_STAGE] = ST_VERIFYING_GATES;
            nx[I_PR] = PR_OPEN;
            nx[I_PR_HEAD] = 1;
            nx[I_GATE_VISION_OK] = 0;
            push_prog(&mut out, "prog:plan(AfPublish) -> verifying(gates)", nx);
        }
        if retried == 0 && live_runs == 0 {
            let mut retry = *s;
            retry[I_STAGE] = ST_QUEUED;
            retry[I_REQ] = req + 1;
            retry[I_ITEM_RUN] = 0;
            retry[I_BOARD_RUN] = RUN_NONE;
            retry[I_PR] = PR_NONE;
            retry[I_PR_HEAD] = 0;
            retry[I_GATE_HEAD] = 0;
            retry[I_DONE_OBS] = 0;
            retry[I_RETRIED] = 1;
            retry[I_AUTO_MERGE] = 0;
            retry[I_GATE_VISION_OK] = 0;
            retry[I_COMMENT_VIOLATION] = 0;
            push_env(
                &mut out,
                "human:Retry(rebuild) -> queued(새 request_id)",
                retry,
            );
        }
    }

    if stage == ST_VERIFYING_GATES && kill == 0 && gate_hold == 0 {
        if vision_ok == 1 {
            if comment_violation == 0 {
                let mut cv = *s;
                cv[I_COMMENT_VIOLATION] = 1;
                push_env(
                    &mut out,
                    "env:diff에 금지 주석 포함(comment_violation=1)",
                    cv,
                );

                let mut pass = *s;
                pass[I_STAGE] = ST_VERIFYING_CI;
                pass[I_GATE_HEAD] = pr_head;
                pass[I_GATE_VISION_OK] = 1;
                push_prog(&mut out, "prog:GatesEvaluated(pass) -> verifying(ci)", pass);

                let mut prot = *s;
                prot[I_STAGE] = ST_HELD;
                prot[I_HELD] = HELD_PROTECTED;
                prot[I_PROTECTED] = 1;
                prot[I_GATE_HEAD] = pr_head;
                prot[I_GATE_VISION_OK] = 1;
                if !c.forbid_protected_auto_merge {
                    prot[I_AUTO_MERGE] = 1;
                }
                push_env(&mut out, "env:GatesEvaluated(protected_path) -> held", prot);
            } else if c.hold_comment_policy_on_violation {
                if !c.non_failure_hold_excludes_streak {
                    out.push(Step {
                        label: "mut:FAILURES comment_policy가 consecutive_failures를 증가시킴"
                            .to_string(),
                        kind: StepKind::Prog,
                        target: Outcome::Viol(
                            "FAILURES comment_policy 보류가 연속 실패 카운터를 증가시켰다",
                        ),
                    });
                } else {
                    let mut cp = *s;
                    cp[I_STAGE] = ST_HELD;
                    cp[I_HELD] = HELD_COMMENT_POLICY;
                    cp[I_GATE_HEAD] = pr_head;
                    cp[I_GATE_VISION_OK] = 1;
                    push_prog(
                        &mut out,
                        "prog:GatesEvaluated(comment_policy) -> held(comment_policy)",
                        cp,
                    );
                }
            } else {
                let mut pass = *s;
                pass[I_STAGE] = ST_VERIFYING_CI;
                pass[I_GATE_HEAD] = pr_head;
                pass[I_GATE_VISION_OK] = 1;
                push_prog(
                    &mut out,
                    "mut:COMMENT_POLICY 주석 위반 상태에서 GatesEvaluated(pass)",
                    pass,
                );
            }
        } else if !c.vision_missing_stalls_gates {
            if c.vision_fail_closed_gates {
                let mut fail_closed = *s;
                fail_closed[I_STAGE] = ST_HELD;
                fail_closed[I_HELD] = HELD_PROTECTED;
                fail_closed[I_PROTECTED] = 1;
                fail_closed[I_GATE_HEAD] = pr_head;
                fail_closed[I_GATE_VISION_OK] = 0;
                if !c.forbid_protected_auto_merge {
                    fail_closed[I_AUTO_MERGE] = 1;
                }
                push_prog(
                    &mut out,
                    "prog:GatesEvaluated(vision_fail_closed) -> held(protected_path)",
                    fail_closed,
                );
            } else {
                let mut pass = *s;
                pass[I_STAGE] = ST_VERIFYING_CI;
                pass[I_GATE_HEAD] = pr_head;
                pass[I_GATE_VISION_OK] = 0;
                push_prog(
                    &mut out,
                    "mut:VISION VISION.md 누락·공백·오류 상태에서 GatesEvaluated(pass)",
                    pass,
                );
            }
        }
    }

    if stage == ST_VERIFYING_CI && kill == 0 && gate_hold == 0 {
        let mut green = *s;
        green[I_STAGE] = ST_READY;
        if fail_streak < 3 {
            green[I_FAIL_STREAK] = 0;
        }
        if (trust == TRUST_ADMITTED || local == 1) && !c.forbid_admitted_auto_merge {
            green[I_AUTO_MERGE] = 1;
        }
        if trust == TRUST_TRUSTED && protected == 0 {
            green[I_AUTO_MERGE] = 1;
        }
        for (required, current, label) in [
            (false, false, "env:CiObserved(pass,disabled) -> ready"),
            (true, true, "env:CiObserved(pass,current) -> ready"),
            (
                true,
                false,
                "mut:CiObserved(pass,missing_or_stale) -> ready",
            ),
        ] {
            if c.require_current_receipt && required && !current {
                continue;
            }
            green[I_UNVERIFIED_READY] = i32::from(required && !current);
            green[I_PROOF] = if required && current {
                PROOF_SIGNED
            } else {
                PROOF_NONE
            };
            push_env(&mut out, label, green);
        }

        let mut red = *s;
        red[I_STAGE] = ST_HELD;
        red[I_HELD] = HELD_CI_RED;
        red[I_FAIL_STREAK] = (fail_streak + 1).min(3);
        push_env(&mut out, "env:CiObserved(red) -> held(ci_red)", red);
    }

    if matches!(stage, ST_VERIFYING_GATES | ST_VERIFYING_CI) && pr == PR_OPEN {
        let mut merged = *s;
        merged[I_STAGE] = ST_MERGED;
        merged[I_PR] = PR_MERGED;
        merged[I_MERGED_OBS] = 1;
        merged[I_AUTO_MERGE] = 0;
        push_env(
            &mut out,
            "env:verifying 중 MergedObserved -> merged",
            merged,
        );
    }

    if matches!(stage, ST_VERIFYING_GATES | ST_VERIFYING_CI) && retried == 0 && live_runs == 0 {
        let mut rebuild = *s;
        rebuild[I_STAGE] = ST_QUEUED;
        rebuild[I_REQ] = req + 1;
        rebuild[I_ITEM_RUN] = 0;
        rebuild[I_BOARD_RUN] = RUN_NONE;
        rebuild[I_PR] = PR_NONE;
        rebuild[I_PR_HEAD] = 0;
        rebuild[I_GATE_HEAD] = 0;
        rebuild[I_DONE_OBS] = 0;
        rebuild[I_RETRIED] = 1;
        rebuild[I_AUTO_MERGE] = 0;
        rebuild[I_GATE_VISION_OK] = 0;
        rebuild[I_COMMENT_VIOLATION] = 0;
        push_env(
            &mut out,
            "human:Retry(rebuild) -> queued(새 request_id)",
            rebuild,
        );

        if pr == PR_OPEN {
            let mut rereview = *s;
            rereview[I_STAGE] = if c.rereview_requires_gates_recheck {
                ST_VERIFYING_GATES
            } else {
                ST_VERIFYING_CI
            };
            rereview[I_GATE_HEAD] = 0;
            rereview[I_AUTO_MERGE] = 0;
            if c.rereview_requires_gates_recheck {
                rereview[I_GATE_VISION_OK] = 0;
            }
            rereview[I_RETRIED] = 1;
            push_env(&mut out, "human:Rereview -> verifying(gates)", rereview);
        }
    }

    if stage == ST_READY {
        let mut leaving = *s;
        leaving[I_PROOF] = PROOF_NONE;

        if proof == PROOF_SIGNED {
            let mut revoked = *s;
            revoked[I_PROOF] = PROOF_REVOKED;
            push_env(&mut out, "env:ready 뒤 서명 증거 철회", revoked);
        }

        let stop_active = kill == 1 || gate_hold == 1;
        if proof == PROOF_REVOKED
            && pr == PR_OPEN
            && !stop_active
            && c.recheck_signed_proof_after_ready
        {
            let mut rejected = *s;
            rejected[I_PROOF] = PROOF_REJECTED;
            push_prog(&mut out, "prog:ready 증거 재검사 실패", rejected);
        }
        if proof == PROOF_REJECTED {
            if stop_active && c.recheck_stop_before_revocation_write {
                let mut stopped = *s;
                stopped[I_PROOF] = PROOF_REVOKED;
                push_prog(&mut out, "prog:기록 직전 정지 -> ready 유지", stopped);
            } else {
                let mut rereview = leaving;
                rereview[I_GATE_HEAD] = 0;
                rereview[I_AUTO_MERGE] = 0;
                if c.revocation_rereview_requires_gates {
                    rereview[I_STAGE] = ST_VERIFYING_GATES;
                    rereview[I_GATE_VISION_OK] = 0;
                } else {
                    rereview[I_STAGE] = ST_VERIFYING_CI;
                }
                out.push(Step {
                    label: "prog:증거 철회 Rereview -> verifying(gates)".to_string(),
                    kind: StepKind::Prog,
                    target: if stop_active {
                        Outcome::Viol("STOP_WRITE 정지 중 자동 재리뷰 상태를 기록했다")
                    } else {
                        Outcome::State(rereview)
                    },
                });
            }
        }

        if pr_head == 1 {
            let mut moved = *s;
            moved[I_PR_HEAD] = 2;
            if c.revalidate_on_head_move {
                moved[I_STAGE] = ST_VERIFYING_GATES;
                moved[I_AUTO_MERGE] = 0;
                moved[I_GATE_VISION_OK] = 0;
                moved[I_PROOF] = PROOF_NONE;
            }
            push_env(&mut out, "env:HeadMoved(sha2)", moved);
        }

        let mut merged = leaving;
        merged[I_STAGE] = ST_MERGED;
        merged[I_PR] = PR_MERGED;
        merged[I_MERGED_OBS] = 1;
        merged[I_AUTO_MERGE] = 0;
        push_env(&mut out, "env:MergedObserved(1차) -> merged", merged);

        let mut watching = leaving;
        watching[I_STAGE] = ST_WATCHING;
        watching[I_PR] = PR_MERGED;
        watching[I_MERGED_OBS] = 1;
        watching[I_AUTO_MERGE] = 0;
        push_env(&mut out, "env:MergedObserved(2차) -> watching", watching);

        if !c.require_merged_observed_for_merged {
            let mut fake_m = leaving;
            fake_m[I_STAGE] = ST_MERGED;
            fake_m[I_PR] = PR_CLOSED;
            fake_m[I_AUTO_MERGE] = 0;
            push_env(&mut out, "mut:I3 MergedObserved 없이 merged 전이", fake_m);
        }

        let mut closed = leaving;
        closed[I_STAGE] = ST_REJECTED;
        closed[I_PR] = PR_CLOSED;
        closed[I_AUTO_MERGE] = 0;
        push_env(&mut out, "env:PrClosedObserved -> rejected", closed);

        if retried == 0 && live_runs == 0 {
            let mut rebuild = leaving;
            rebuild[I_STAGE] = ST_QUEUED;
            rebuild[I_REQ] = req + 1;
            rebuild[I_ITEM_RUN] = 0;
            rebuild[I_BOARD_RUN] = RUN_NONE;
            rebuild[I_PR] = PR_NONE;
            rebuild[I_PR_HEAD] = 0;
            rebuild[I_GATE_HEAD] = 0;
            rebuild[I_DONE_OBS] = 0;
            rebuild[I_RETRIED] = 1;
            rebuild[I_AUTO_MERGE] = 0;
            rebuild[I_GATE_VISION_OK] = 0;
            rebuild[I_COMMENT_VIOLATION] = 0;
            push_env(
                &mut out,
                "human:Retry(rebuild) -> queued(새 request_id)",
                rebuild,
            );

            if pr == PR_OPEN {
                let mut rereview = leaving;
                rereview[I_STAGE] = if c.rereview_requires_gates_recheck {
                    ST_VERIFYING_GATES
                } else {
                    ST_VERIFYING_CI
                };
                rereview[I_GATE_HEAD] = 0;
                rereview[I_AUTO_MERGE] = 0;
                if c.rereview_requires_gates_recheck {
                    rereview[I_GATE_VISION_OK] = 0;
                }
                rereview[I_RETRIED] = 1;
                push_env(&mut out, "human:Rereview -> verifying(gates)", rereview);
            }
        }
    }

    if stage == ST_WATCHING {
        let mut done_watch = *s;
        done_watch[I_STAGE] = ST_MERGED;
        push_env(
            &mut out,
            "env:기본 브랜치 CI 감시 통과 -> merged",
            done_watch,
        );

        let mut rev = *s;
        rev[I_STAGE] = ST_REVERTED;
        push_env(&mut out, "env:revert PR 병합 -> reverted", rev);
    }

    if stage == ST_HELD {
        if kill == 1 && pr == PR_NONE && board_run == RUN_LIVE {
            let held_abort_allowed =
                c.kill_switch_aborts_all_held_live_runs || held == HELD_NEEDS_HUMAN;
            if gate_hold == 1 && !c.gate_precedes_kill_switch && held_abort_allowed {
                out.push(Step {
                    label: "mut:M07 boot_hold/estop 중 held에서 kill switch가 AfAbort를 냄"
                        .to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol(
                        "M07 boot_hold 또는 estop 중 kill switch가 AfAbort를 냈다",
                    ),
                });
            } else if gate_hold == 0 && c.kill_switch_aborts_unpublished && held_abort_allowed {
                let mut nx = *s;
                nx[I_ITEM_RUN] = 0;
                nx[I_LIVE_RUNS] = 0;
                nx[I_BOARD_RUN] = RUN_ABORTED_KILL;
                let requeue_after_kill =
                    held == HELD_NEEDS_HUMAN || !c.kill_switch_preserves_blocking_hold;
                if requeue_after_kill {
                    nx[I_STAGE] = ST_QUEUED;
                    nx[I_HELD] = HELD_NONE;
                    nx[I_RESUME_REQ] = 1;
                    push_prog(
                        &mut out,
                        "prog:held 중 plan(AfAbort) -> KillSwitchAborted -> queued(resume_required)",
                        nx,
                    );
                } else {
                    push_prog(
                        &mut out,
                        "prog:held(budget/closed) 중 plan(AfAbort) -> KillSwitchAborted(held 유지)",
                        nx,
                    );
                }
            }
        }
        if held == HELD_NEEDS_HUMAN
            && board_run == RUN_LIVE
            && active_builds < MAX_CONCURRENT_BUILDS
        {
            let mut back = *s;
            back[I_STAGE] = ST_BUILDING;
            back[I_HELD] = HELD_NONE;
            back[I_ACTIVE_BUILDS] = active_builds + 1;
            push_env(&mut out, "env:waiting!=human -> building 복귀", back);
        }
        if board_run == RUN_LIVE && kill == 0 && gate_hold == 0 {
            let mut hum_abort = *s;
            hum_abort[I_BOARD_RUN] = RUN_ABORTED_HUMAN;
            hum_abort[I_LIVE_RUNS] = 0;
            push_env(
                &mut out,
                "env:held 중 사람이 터미널에서 run 중단",
                hum_abort,
            );

            let mut run_fail = *s;
            run_fail[I_BOARD_RUN] = RUN_FAILED;
            run_fail[I_LIVE_RUNS] = 0;
            push_env(&mut out, "env:held 중 run 실패", run_fail);
        }
        if board_run == RUN_ABORTED_HUMAN || board_run == RUN_FAILED {
            let mut fail = *s;
            fail[I_STAGE] = ST_FAILED;
            fail[I_HELD] = HELD_NONE;
            fail[I_ITEM_RUN] = 0;
            fail[I_BLOCKED_REASON] = 0;
            fail[I_FAIL_STREAK] = (fail_streak + 1).min(3);
            push_prog(&mut out, "prog:held 중 RunEnded -> failed", fail);
        }
        if held == HELD_COMMENT_POLICY && pr_head == 1 {
            let mut moved = *s;
            moved[I_PR_HEAD] = 2;
            moved[I_COMMENT_VIOLATION] = 0;
            if c.recover_comment_policy_on_head_move {
                moved[I_STAGE] = ST_VERIFYING_GATES;
                moved[I_HELD] = HELD_NONE;
                moved[I_GATE_VISION_OK] = 0;
            }
            push_env(&mut out, "env:HeadMoved(sha2, comment_policy 해소)", moved);
        }
        if pr == PR_OPEN {
            let mut merged = *s;
            merged[I_STAGE] = ST_MERGED;
            merged[I_HELD] = HELD_NONE;
            merged[I_PR] = PR_MERGED;
            merged[I_MERGED_OBS] = 1;
            merged[I_BLOCKED_REASON] = 0;
            push_env(&mut out, "env:held 중 MergedObserved -> merged", merged);
        }
        let retry_allowed = if !c.forbid_retry_while_live_run {
            true
        } else if !c.retry_checks_board_when_unattached {
            live_runs == 0 || item_run == 0
        } else {
            live_runs == 0
        };
        if retried == 0 && retry_allowed {
            let mut retry = *s;
            retry[I_STAGE] = ST_QUEUED;
            retry[I_HELD] = HELD_NONE;
            retry[I_REQ] = req + 1;
            retry[I_ITEM_RUN] = 0;
            if live_runs == 0 {
                retry[I_BOARD_RUN] = RUN_NONE;
            }
            retry[I_PR] = PR_NONE;
            retry[I_PR_HEAD] = 0;
            retry[I_GATE_HEAD] = 0;
            retry[I_DONE_OBS] = 0;
            retry[I_RETRIED] = 1;
            retry[I_BLOCKED_REASON] = 0;
            retry[I_GH_ISSUE_CLOSED] = 0;
            retry[I_GATE_VISION_OK] = 0;
            retry[I_COMMENT_VIOLATION] = 0;
            push_env(&mut out, "human:Retry -> queued(새 request_id)", retry);

            if pr == PR_OPEN {
                let mut rereview = *s;
                rereview[I_STAGE] = if c.rereview_requires_gates_recheck {
                    ST_VERIFYING_GATES
                } else {
                    ST_VERIFYING_CI
                };
                rereview[I_HELD] = HELD_NONE;
                rereview[I_GATE_HEAD] = 0;
                rereview[I_AUTO_MERGE] = 0;
                rereview[I_BLOCKED_REASON] = 0;
                rereview[I_GH_ISSUE_CLOSED] = 0;
                if c.rereview_requires_gates_recheck {
                    rereview[I_GATE_VISION_OK] = 0;
                }
                rereview[I_RETRIED] = 1;
                push_env(&mut out, "human:Rereview -> verifying(gates)", rereview);
            }
        }
        let mut rej = *s;
        rej[I_STAGE] = ST_REJECTED;
        rej[I_HELD] = HELD_NONE;
        rej[I_BLOCKED_REASON] = 0;
        rej[I_COMMENT_VIOLATION] = 0;
        push_env(&mut out, "human:Dismiss -> rejected", rej);
    }

    if stage == ST_FAILED {
        if !c.no_auto_retry_aborted && board_run == RUN_ABORTED_HUMAN {
            out.push(Step {
                label: "mut:I4 사람 중단 run을 Retry 없이 자동 재시작".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("I4 사람이 중단한 run이 Retry 없이 다시 시작됐다"),
            });
        }
        if retried == 0 && live_runs == 0 {
            let mut retry = *s;
            retry[I_STAGE] = ST_QUEUED;
            retry[I_REQ] = req + 1;
            retry[I_ITEM_RUN] = 0;
            retry[I_BOARD_RUN] = RUN_NONE;
            retry[I_PR] = PR_NONE;
            retry[I_PR_HEAD] = 0;
            retry[I_GATE_HEAD] = 0;
            retry[I_DONE_OBS] = 0;
            retry[I_RETRIED] = 1;
            retry[I_GATE_VISION_OK] = 0;
            push_env(&mut out, "human:Retry -> queued(새 request_id)", retry);
        }
        let mut rej = *s;
        rej[I_STAGE] = ST_REJECTED;
        push_env(&mut out, "human:Dismiss -> rejected", rej);
    }

    out
}

fn sinks_factory(s: &FactoryState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    if s[I_KILL] == 1
        && s[I_GATE_HOLD] == 0
        && matches!(s[I_STAGE], ST_BUILDING | ST_HELD)
        && s[I_PR] == PR_NONE
        && s[I_BOARD_RUN] == RUN_LIVE
    {
        bad.push("I6");
    }
    if s[I_STAGE] == ST_BUILDING
        && s[I_ITEM_RUN] == 0
        && s[I_BOARD_RUN] != RUN_LIVE
        && s[I_KILL] == 0
        && s[I_GATE_HOLD] == 0
        && s[I_DAILY_PAUSED] == 0
        && s[I_FAIL_STREAK] < 3
        && s[I_VISION_OK] == 1
    {
        bad.push("RECOVERY");
    }
    if s[I_KILL] == 0 && s[I_GATE_HOLD] == 0 && s[I_INBOX] != desired_inbox(s[I_STAGE]) {
        bad.push("INBOX");
    }
    if s[I_KILL] == 0
        && s[I_GATE_HOLD] == 0
        && s[I_LOCAL] == 0
        && s[I_GH_ISSUE_CLOSED] == 1
        && matches!(s[I_STAGE], ST_QUEUED | ST_BUILDING)
    {
        bad.push("CLOSED");
    }
    if s[I_STAGE] == ST_VERIFYING_GATES
        && s[I_KILL] == 0
        && s[I_GATE_HOLD] == 0
        && s[I_VISION_OK] == 0
    {
        bad.push("VISION");
    }
    if s[I_STAGE] == ST_READY
        && matches!(s[I_PROOF], PROOF_REVOKED | PROOF_REJECTED)
        && s[I_KILL] == 0
        && s[I_GATE_HOLD] == 0
    {
        bad.push("PROOF");
    }
    bad
}

fn run_model(cfg: &FactoryCfg, show: bool) -> ExploreResult<FactoryState> {
    explore(
        INIT_FACTORY,
        cfg,
        show,
        trans_factory,
        sinks_factory,
        None::<fn(&FactoryState) -> &'static str>,
        None::<fn(&FactoryState) -> bool>,
    )
}

fn factory_mutations() -> Vec<(FactoryCfg, &'static str, &'static [&'static str])> {
    vec![
        (
            FactoryCfg {
                require_current_receipt: false,
                ..FactoryCfg::default()
            },
            "mut_missing_receipt 필수 검증 결과 누락·불일치 허용",
            &["EVIDENCE"],
        ),
        (
            FactoryCfg {
                terminal_absorbing: false,
                ..FactoryCfg::default()
            },
            "mut_terminal_escape 종결 상태에서 전이 허용",
            &["I1"],
        ),
        (
            FactoryCfg {
                persist_request_id_before_start: false,
                ..FactoryCfg::default()
            },
            "mut_no_pre_request_id request_id 사전 기록 생략",
            &["I2"],
        ),
        (
            FactoryCfg {
                require_run_done_for_verifying: false,
                ..FactoryCfg::default()
            },
            "mut_exit0_verifying RunDone 없이 verifying 진입",
            &["I3"],
        ),
        (
            FactoryCfg {
                require_merged_observed_for_merged: false,
                ..FactoryCfg::default()
            },
            "mut_unobserved_merge MergedObserved 없이 merged 진입",
            &["I3"],
        ),
        (
            FactoryCfg {
                no_auto_retry_aborted: false,
                ..FactoryCfg::default()
            },
            "mut_auto_retry_aborted 사람 중단 run 자동 재시작",
            &["I4"],
        ),
        (
            FactoryCfg {
                require_resume_after_kill_switch: false,
                ..FactoryCfg::default()
            },
            "mut_restart_without_resume Resume 없이 kill 중단 항목 재시작",
            &["I4"],
        ),
        (
            FactoryCfg {
                forbid_protected_auto_merge: false,
                ..FactoryCfg::default()
            },
            "mut_protected_automerge 보호 경로 항목 자동 병합 허용",
            &["I5"],
        ),
        (
            FactoryCfg {
                forbid_admitted_auto_merge: false,
                ..FactoryCfg::default()
            },
            "mut_admitted_automerge admitted 항목 자동 병합 허용",
            &["I5"],
        ),
        (
            FactoryCfg {
                kill_switch_blocks_plan: false,
                ..FactoryCfg::default()
            },
            "mut_kill_switch_plan kill switch 중 AfStart/AfPublish 허용",
            &["I6"],
        ),
        (
            FactoryCfg {
                kill_switch_aborts_unpublished: false,
                ..FactoryCfg::default()
            },
            "mut_kill_switch_no_abort kill switch 중 미발행 빌드 중단 생략",
            &["I6"],
        ),
        (
            FactoryCfg {
                revalidate_on_head_move: false,
                ..FactoryCfg::default()
            },
            "mut_head_move_no_recheck head 이동 뒤 재검증 생략",
            &["HEAD"],
        ),
        (
            FactoryCfg {
                forbid_retry_while_live_run: false,
                ..FactoryCfg::default()
            },
            "mut_retry_while_live_run 실행 중 run이 있는 Held에서 Retry 허용",
            &["I2"],
        ),
        (
            FactoryCfg {
                retry_checks_board_when_unattached: false,
                ..FactoryCfg::default()
            },
            "mut_retry_ignores_unattached_board_run run 미부착 Held에서 board run 확인 생략",
            &["I2"],
        ),
        (
            FactoryCfg {
                kill_switch_aborts_all_held_live_runs: false,
                ..FactoryCfg::default()
            },
            "mut_kill_switch_ignores_held_budget_closed Held(ItemBudget/IssueClosed) kill 중단 누락",
            &["I6"],
        ),
        (
            FactoryCfg {
                kill_switch_preserves_blocking_hold: false,
                ..FactoryCfg::default()
            },
            "mut_kill_switch_drops_blocking_hold kill switch가 Held(ItemBudget/IssueClosed)를 queued로 전환",
            &["HOLD"],
        ),
        (
            FactoryCfg {
                crash_recovery_ignores_self_slot: false,
                ..FactoryCfg::default()
            },
            "mut_crash_recovery_self_blocks 크래시 복구가 자기 빌드 슬롯에 막힘",
            &["RECOVERY"],
        ),
        (
            FactoryCfg {
                gate_precedes_kill_switch: false,
                ..FactoryCfg::default()
            },
            "mut_kill_switch_bypasses_gate boot_hold/estop보다 kill switch 우선",
            &["M07"],
        ),
        (
            FactoryCfg {
                resolve_stale_inbox: false,
                ..FactoryCfg::default()
            },
            "mut_stale_inbox_not_resolved 비종결 전이에서 기존 INBOX 미정리",
            &["INBOX"],
        ),
        (
            FactoryCfg {
                defer_requires_unattached: false,
                ..FactoryCfg::default()
            },
            "mut_defer_while_live_run 실행 중·board live run에서 StartDeferred 허용",
            &["I2"],
        ),
        (
            FactoryCfg {
                defer_releases_build_slot: false,
                ..FactoryCfg::default()
            },
            "mut_defer_leaks_build_slot StartDeferred 후 active_builds 슬롯 미반환",
            &["SLOT"],
        ),
        (
            FactoryCfg {
                reject_closed_queued_issue: false,
                ..FactoryCfg::default()
            },
            "mut_queued_closed_issue_skips_reject 닫힌 queued 이슈 IssueClosedObserved 누락",
            &["CLOSED"],
        ),
        (
            FactoryCfg {
                block_start_on_closed_issue: false,
                ..FactoryCfg::default()
            },
            "mut_start_closed_queued_issue 닫힌 queued 이슈에서 AfStart 실행",
            &["CLOSED"],
        ),
        (
            FactoryCfg {
                hold_closed_building_issue: false,
                ..FactoryCfg::default()
            },
            "mut_building_closed_issue_skips_hold 닫힌 building 이슈 IssueClosedObserved 누락",
            &["CLOSED"],
        ),
        (
            FactoryCfg {
                vision_fail_closed_gates: false,
                ..FactoryCfg::default()
            },
            "mut_vision_missing_passes_gates VISION.md 누락·공백·오류 시 게이트 통과 허용",
            &["VISION"],
        ),
        (
            FactoryCfg {
                vision_missing_stalls_gates: true,
                ..FactoryCfg::default()
            },
            "mut_vision_missing_stalls_gates VISION.md 누락·공백·오류 시 fail-closed 보류 누락",
            &["VISION"],
        ),
        (
            FactoryCfg {
                manual_admit_sets_admitted_trust: false,
                ..FactoryCfg::default()
            },
            "mut_manual_admit_trusted_trust 수동 admit 항목이 Trusted로 입수되어 자동 병합 허용",
            &["I5"],
        ),
        (
            FactoryCfg {
                scope_issue_closed_to_project_repo: false,
                ..FactoryCfg::default()
            },
            "mut_issue_closed_cross_repo_local 로컬·타저장소 항목에 프로젝트 GitHub IssueClosed 오적용",
            &["SCOPE"],
        ),
        (
            FactoryCfg {
                kill_switch_blocks_admit: false,
                ..FactoryCfg::default()
            },
            "mut_admit_under_kill_switch kill switch 활성 중 수동 Admitted 허용",
            &["ADMIT"],
        ),
        (
            FactoryCfg {
                hold_comment_policy_on_violation: false,
                ..FactoryCfg::default()
            },
            "mut_comment_policy_bypassed 주석 금지 위반 시 verifying(ci) 통과 허용",
            &["COMMENT_POLICY"],
        ),
        (
            FactoryCfg {
                recover_comment_policy_on_head_move: false,
                ..FactoryCfg::default()
            },
            "mut_comment_policy_head_move_stuck HeadMoved 뒤 held(comment_policy) 재검증 누락",
            &["HEAD"],
        ),
        (
            FactoryCfg {
                daily_budget_blocks_start: false,
                ..FactoryCfg::default()
            },
            "mut_daily_budget_allows_start 일일 예산 초과 정지 중 AfStart 실행",
            &["BUDGET"],
        ),
        (
            FactoryCfg {
                failures_pause_blocks_start: false,
                ..FactoryCfg::default()
            },
            "mut_consecutive_failures_allows_start 연속 실패 3회 정지 중 AfStart 실행",
            &["FAILURES"],
        ),
        (
            FactoryCfg {
                roll_day_preserves_failure_streak: false,
                ..FactoryCfg::default()
            },
            "mut_midnight_clears_failure_pause 자정 롤오버가 연속 실패 정지를 해제",
            &["FAILURES"],
        ),
        (
            FactoryCfg {
                non_failure_hold_excludes_streak: false,
                ..FactoryCfg::default()
            },
            "mut_comment_policy_counts_failure 주석 금지 위반이 연속 실패 카운터를 증가",
            &["FAILURES"],
        ),
        (
            FactoryCfg {
                rereview_requires_gates_recheck: false,
                ..FactoryCfg::default()
            },
            "mut_rereview_skips_gates Rereview가 gates/VISION 재검증 없이 verifying(ci)로 건너뜀",
            &["VISION", "COMMENT_POLICY"],
        ),
        (
            FactoryCfg {
                start_requires_vision: false,
                ..FactoryCfg::default()
            },
            "mut_start_ignores_vision VISION.md 보호 경로 해석 실패 중 af start 허용",
            &["VISION_START"],
        ),
        (
            FactoryCfg {
                recheck_stop_before_revocation_write: false,
                ..FactoryCfg::default()
            },
            "mut_revocation_write_ignores_stop 증거 철회 재리뷰 기록 직전 정지 재확인 생략",
            &["STOP_WRITE"],
        ),
        (
            FactoryCfg {
                recheck_signed_proof_after_ready: false,
                ..FactoryCfg::default()
            },
            "mut_ready_ignores_revoked_proof ready 뒤 서명 증거 재검사 생략",
            &["PROOF"],
        ),
        (
            FactoryCfg {
                revocation_rereview_requires_gates: false,
                ..FactoryCfg::default()
            },
            "mut_revocation_rereview_skips_gates 증거 철회 재리뷰가 gates 재검증을 건너뜀",
            &["HEAD"],
        ),
    ]
}

fn check_case(name: &str, cfg: &FactoryCfg, must: &[&str], show: bool) -> bool {
    let res = run_model(cfg, show);
    let ok = report(name, &res, &F_FACTORY, must.is_empty(), None, show);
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
        "== 모델: 다크 팩토리 루프 항목 상태 기계 (I1~I6, HEAD, HOLD, RECOVERY, M07, INBOX, SLOT, CLOSED, VISION, VISION_START, SCOPE, ADMIT, COMMENT_POLICY, BUDGET, FAILURES, EVIDENCE, PROOF, STOP_WRITE) =="
    );
    ok &= check_case("설계(모든 불변식 활성)", &FactoryCfg::default(), &[], show);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    for (cfg, name, must) in factory_mutations() {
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
    fn clean_factory_loop_model_has_zero_counterexamples() {
        let res = run_model(&FactoryCfg::default(), false);
        assert!(
            found(&res).is_empty(),
            "expected 0 counterexamples, got {:?}",
            found(&res)
        );
        assert!(res.state_table.iter().any(|s| s[I_STAGE] == ST_MERGED));
        assert!(res.state_table.iter().any(|s| s[I_STAGE] == ST_REJECTED));
        assert!(res.state_table.iter().any(|s| s[I_STAGE] == ST_REVERTED));
        assert!(
            res.state_table
                .iter()
                .any(|s| s[I_HELD] == HELD_ITEM_BUDGET)
        );
        assert!(
            res.state_table
                .iter()
                .any(|s| s[I_HELD] == HELD_ISSUE_CLOSED)
        );
        assert!(res.state_table.iter().any(|s| {
            s[I_STAGE] == ST_HELD
                && matches!(s[I_HELD], HELD_ITEM_BUDGET | HELD_ISSUE_CLOSED)
                && s[I_BOARD_RUN] == RUN_ABORTED_KILL
        }));
        assert!(res.state_table.iter().any(|s| {
            s[I_STAGE] == ST_HELD
                && s[I_HELD] == HELD_ISSUE_CLOSED
                && s[I_ITEM_RUN] == 0
                && s[I_BOARD_RUN] == RUN_LIVE
        }));
        assert!(res.state_table.iter().enumerate().any(|(sid, s)| {
            s[I_STAGE] == ST_HELD
                && s[I_HELD] == HELD_PROTECTED
                && s[I_PROTECTED] == 1
                && s[I_GATE_VISION_OK] == 0
                && res.parent[sid].as_ref().is_some_and(|(pid, lab)| {
                    lab == "prog:GatesEvaluated(vision_fail_closed) -> held(protected_path)"
                        && res.state_table[*pid][I_VISION_OK] == 0
                        && res.state_table[*pid][I_PROTECTED] == 0
                })
        }));
        assert!(res.state_table.iter().any(|s| {
            s[I_LOCAL] == 1
                && s[I_GH_ISSUE_CLOSED] == 1
                && s[I_TRUST] == TRUST_ADMITTED
                && s[I_STAGE] == ST_READY
        }));
        assert!(res.state_table.iter().any(|s| {
            s[I_STAGE] == ST_HELD && s[I_HELD] == HELD_COMMENT_POLICY && s[I_COMMENT_VIOLATION] == 1
        }));
        assert!(res.state_table.iter().any(|s| {
            s[I_STAGE] == ST_READY
                && s[I_PR_HEAD] == 2
                && s[I_GATE_HEAD] == 2
                && s[I_COMMENT_VIOLATION] == 0
        }));
        assert!(res.state_table.iter().any(|s| s[I_DAILY_PAUSED] == 1));
        assert!(res.state_table.iter().any(|s| s[I_FAIL_STREAK] == 3));
        assert!(res.state_table.iter().enumerate().any(|(sid, s)| {
            s[I_STAGE] == ST_VERIFYING_GATES
                && s[I_RETRIED] == 1
                && res.parent[sid]
                    .as_ref()
                    .is_some_and(|(_, lab)| lab == "human:Rereview -> verifying(gates)")
        }));
        assert!(res.state_table.iter().enumerate().any(|(sid, s)| {
            s[I_STAGE] == ST_QUEUED
                && s[I_RETRIED] == 1
                && res.parent[sid]
                    .as_ref()
                    .is_some_and(|(_, lab)| lab == "human:Retry(rebuild) -> queued(새 request_id)")
        }));
    }

    fn step_target(s: &FactoryState, cfg: &FactoryCfg, label: &str) -> Outcome<FactoryState> {
        trans_factory(s, cfg)
            .into_iter()
            .find(|step| step.label == label)
            .unwrap_or_else(|| panic!("missing step {label}"))
            .target
    }

    fn next_state(s: &FactoryState, label: &str) -> FactoryState {
        match step_target(s, &FactoryCfg::default(), label) {
            Outcome::State(next) => next,
            _ => panic!("step {label} violated a property"),
        }
    }

    #[test]
    fn revoked_signed_proof_after_ready_returns_to_gates() {
        let res = run_model(&FactoryCfg::default(), false);
        for retried in [0, 1] {
            let ready = *res
                .state_table
                .iter()
                .find(|s| {
                    s[I_STAGE] == ST_READY
                        && s[I_PROOF] == PROOF_SIGNED
                        && s[I_INBOX] == INBOX_READY
                        && s[I_AUTO_MERGE] == 1
                        && s[I_RETRIED] == retried
                        && s[I_KILL] == 0
                        && s[I_GATE_HOLD] == 0
                })
                .expect("signed ready state");
            let revoked = next_state(&ready, "env:ready 뒤 서명 증거 철회");
            let rejected = next_state(&revoked, "prog:ready 증거 재검사 실패");
            let gates = next_state(&rejected, "prog:증거 철회 Rereview -> verifying(gates)");

            let mut expected = ready;
            expected[I_STAGE] = ST_VERIFYING_GATES;
            expected[I_GATE_HEAD] = 0;
            expected[I_GATE_VISION_OK] = 0;
            expected[I_AUTO_MERGE] = 0;
            expected[I_PROOF] = PROOF_NONE;
            assert_eq!(gates, expected);
            assert!(res.state_table.contains(&gates));

            let resolved = next_state(&gates, "prog:plan(ResolveInbox)");
            assert_eq!(resolved[I_INBOX], INBOX_NONE);
        }
    }

    #[test]
    fn stop_before_revocation_write_keeps_ready_state() {
        let write = "prog:증거 철회 Rereview -> verifying(gates)";
        let unguarded = FactoryCfg {
            recheck_stop_before_revocation_write: false,
            ..FactoryCfg::default()
        };
        let res = run_model(&FactoryCfg::default(), false);
        for (kill, gate_hold) in [(1, 0), (0, 1), (1, 1)] {
            let pending = *res
                .state_table
                .iter()
                .find(|s| {
                    s[I_STAGE] == ST_READY
                        && s[I_PROOF] == PROOF_REJECTED
                        && s[I_KILL] == kill
                        && s[I_GATE_HOLD] == gate_hold
                })
                .expect("stop raised between proof check and write");
            assert!(
                trans_factory(&pending, &FactoryCfg::default())
                    .iter()
                    .all(|step| step.label != write)
            );
            let mut expected = pending;
            expected[I_PROOF] = PROOF_REVOKED;
            assert_eq!(
                next_state(&pending, "prog:기록 직전 정지 -> ready 유지"),
                expected
            );
            assert!(matches!(
                step_target(&pending, &unguarded, write),
                Outcome::Viol(msg) if msg.starts_with("STOP_WRITE ")
            ));
        }
    }

    #[test]
    fn every_mutation_produces_expected_counterexample() {
        for (cfg, name, must) in factory_mutations() {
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
