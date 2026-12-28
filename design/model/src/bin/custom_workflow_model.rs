use std::collections::{BTreeSet, VecDeque};
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report, trace};

const R_NONE: i32 = 0;
const R_STARTING: i32 = 1;
const R_LIVE: i32 = 2;
const R_DONE: i32 = 3;
const R_ABORTED: i32 = 4;
const R_BLOCKED_REWORK: i32 = 5;
const R_DENIED_BLOCKED: i32 = 6;
const R_BLOCKED_INVALID: i32 = 7;

const P_NONE: i32 = 0;
const P_WORK: i32 = 1;
const P_REVIEW: i32 = 2;
const P_FIX: i32 = 3;
const P_SPEC_CHECK: i32 = 4;
const P_APPROVAL: i32 = 5;
const P_COMMIT: i32 = 6;
const P_CI_WATCH: i32 = 7;
const P_V21_BAD: i32 = 8;
const P_FINDINGS: i32 = 9;

const KIT_AFDESK12: i32 = 0;
const KIT_AFDESK5: i32 = 1;
const KIT_OLD_IDLE: i32 = 2;
const KIT_OLD_BUSY: i32 = 3;
const KIT_OLD_STALE: i32 = 4;

const Y_BUILTIN_REPORT: i32 = 0;
const Y_CUSTOM_PR: i32 = 1;
const Y_CUSTOM_REPORT: i32 = 2;
const Y_CUSTOM_PR_APPROVAL: i32 = 3;
const Y_CUSTOM_REPORT_V10R: i32 = 4;
const Y_CUSTOM_REPORT_V11: i32 = 5;
const Y_CI_WATCH: i32 = 6;
const Y_FWD_CYCLE: i32 = 7;
const Y_V14_BAD: i32 = 8;
const Y_V21_BAD: i32 = 9;
const Y_DRIFTED: i32 = 10;

const PIN_NONE: i32 = 0;
const PIN_BUILTIN_REPORT: i32 = 1;
const PIN_CUSTOM_PR: i32 = 2;
const PIN_CUSTOM_REPORT: i32 = 3;
const PIN_CI_WATCH: i32 = 4;
const PIN_FWD_CYCLE: i32 = 5;
const PIN_V14_BAD: i32 = 6;
const PIN_V21_BAD: i32 = 7;
const PIN_CUSTOM_REPORT_V10R: i32 = 8;
const PIN_CUSTOM_REPORT_V11: i32 = 9;

const AP_NONE: i32 = 0;
const AP_PENDING: i32 = 1;
const AP_APPROVED: i32 = 2;
const AP_DENIED: i32 = 3;
const AP_AUTO_APPROVED: i32 = 4;

const ROUNDS_MAX: i32 = 2;

const F14: [&str; 12] = [
    "run",
    "phase",
    "kit_ver",
    "yaml_disk",
    "pinned",
    "pin_tamper",
    "start_req",
    "rounds",
    "approval",
    "intent",
    "dc",
    "findings_done",
];

type State14 = [i32; 12];

const INIT14: State14 = [
    R_NONE,
    P_NONE,
    KIT_AFDESK12,
    Y_BUILTIN_REPORT,
    PIN_NONE,
    0,
    0,
    0,
    AP_NONE,
    0,
    0,
    0,
];

#[derive(Clone, Copy)]
struct Cfg14 {
    v14_rounds_cap: bool,
    v14_prestart_guard: bool,
    commit_gate: bool,
    terminal_immutable: bool,
    step0_snapshot_pin: bool,
    bundle_pin: bool,
    pin_digest_check: bool,
    approval_human_only: bool,
    approval_gate_enforced: bool,
    v10r_guard: bool,
    v11_guard: bool,
    v12_stage_guard: bool,
    v12_approval_guard: bool,
    v21_guard: bool,
    v07_forward_dag: bool,
    kit_cap_guard: bool,
    kit_report_cap_guard: bool,
    kit_upgrade_block: bool,
}

impl Default for Cfg14 {
    fn default() -> Self {
        Self {
            v14_rounds_cap: true,
            v14_prestart_guard: true,
            commit_gate: true,
            terminal_immutable: true,
            step0_snapshot_pin: true,
            bundle_pin: true,
            pin_digest_check: true,
            approval_human_only: true,
            approval_gate_enforced: true,
            v10r_guard: true,
            v11_guard: true,
            v12_stage_guard: true,
            v12_approval_guard: true,
            v21_guard: true,
            v07_forward_dag: true,
            kit_cap_guard: true,
            kit_report_cap_guard: true,
            kit_upgrade_block: true,
        }
    }
}

fn is_report_pin(p: i32) -> bool {
    matches!(
        p,
        PIN_BUILTIN_REPORT | PIN_CUSTOM_REPORT | PIN_CUSTOM_REPORT_V10R | PIN_CUSTOM_REPORT_V11
    )
}

fn is_custom_pin(p: i32) -> bool {
    matches!(
        p,
        PIN_CUSTOM_PR | PIN_CUSTOM_REPORT | PIN_CUSTOM_REPORT_V10R | PIN_CUSTOM_REPORT_V11
    )
}

fn yname(y: i32) -> &'static str {
    match y {
        Y_BUILTIN_REPORT => "BUILTIN_REPORT",
        Y_CUSTOM_PR => "CUSTOM_PR",
        Y_CUSTOM_REPORT => "CUSTOM_REPORT",
        Y_CUSTOM_PR_APPROVAL => "CUSTOM_PR_APPROVAL_V12",
        Y_CUSTOM_REPORT_V10R => "CUSTOM_REPORT_V10R_BAD",
        Y_CUSTOM_REPORT_V11 => "CUSTOM_REPORT_V11_BAD",
        Y_CI_WATCH => "CI_WATCH_STAGE6",
        Y_FWD_CYCLE => "FWD_CYCLE_V07",
        Y_V14_BAD => "UNBOUNDED_V14",
        Y_V21_BAD => "STRUCTURAL_V21",
        Y_DRIFTED => "DRIFTED",
        _ => "UNKNOWN",
    }
}

fn kname(k: i32) -> &'static str {
    match k {
        KIT_AFDESK12 => "afdesk/12",
        KIT_AFDESK5 => "afdesk/5",
        KIT_OLD_IDLE => "afdesk/4(idle,auto-upgrade)",
        KIT_OLD_BUSY => "afdesk/4(live-runs)",
        KIT_OLD_STALE => "afdesk/4(no-afdesk5-machine)",
        _ => "UNKNOWN",
    }
}

fn trans14(s: &State14, c: &Cfg14) -> Vec<Step<State14>> {
    let [
        run,
        phase,
        kit_ver,
        yaml_disk,
        pinned,
        pin_tamper,
        start_req,
        rounds,
        approval,
        intent,
        dc,
        findings_done,
    ] = *s;
    let o = std::cell::RefCell::new(Vec::new());
    let env = |lab: String, t: State14| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    };
    let prog = |lab: String, t: State14| {
        o.borrow_mut().push(Step {
            label: lab,
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    };
    let prog_viol = |lab: &str, msg: &'static str| {
        o.borrow_mut().push(Step {
            label: lab.to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(msg),
        });
    };

    if run == R_LIVE {
        if (pinned == PIN_CUSTOM_REPORT
            || pinned == PIN_CUSTOM_REPORT_V10R
            || pinned == PIN_CUSTOM_REPORT_V11)
            && kit_ver != KIT_AFDESK12
        {
            prog_viol(
                "inv:afdesk/12 미지원 kit에서 커스텀 report run 실행 감지",
                "I7 능력 표지 위반: afdesk/12 없는 kit에 live 커스텀 report run 이 존재함",
            );
            return o.into_inner();
        }
        if pinned == PIN_CUSTOM_PR && matches!(kit_ver, KIT_OLD_IDLE | KIT_OLD_BUSY | KIT_OLD_STALE)
        {
            prog_viol(
                "inv:afdesk/5 미지원 kit에서 커스텀 pr run 실행 감지",
                "I7 능력 표지 위반: afdesk/5 없는 구 kit에 live 커스텀 pr run 이 존재함",
            );
            return o.into_inner();
        }
    }

    if run == R_DONE || run == R_ABORTED {
        if run == R_DONE && !c.terminal_immutable {
            o.borrow_mut().push(Step {
                label: "user:[변이] run.done 이후 af abort 가 단조성 검사 없이 강제 덮어씀"
                    .to_string(),
                kind: StepKind::Env,
                target: Outcome::Viol(
                    "I2 끝 상태 단조성 위반: run.done 이후 run.aborted 로 덮어씀",
                ),
            });
        }
        return o.into_inner();
    }

    if run == R_NONE && start_req == 0 {
        for k in [
            KIT_AFDESK12,
            KIT_AFDESK5,
            KIT_OLD_IDLE,
            KIT_OLD_BUSY,
            KIT_OLD_STALE,
        ] {
            if kit_ver != k {
                let mut t = *s;
                t[2] = k;
                env(format!("env:저장소 kit 상태 전환({})", kname(k)), t);
            }
        }
        for y in [
            Y_BUILTIN_REPORT,
            Y_CUSTOM_PR,
            Y_CUSTOM_REPORT,
            Y_CUSTOM_PR_APPROVAL,
            Y_CUSTOM_REPORT_V10R,
            Y_CUSTOM_REPORT_V11,
            Y_CI_WATCH,
            Y_FWD_CYCLE,
            Y_V14_BAD,
            Y_V21_BAD,
        ] {
            if yaml_disk != y {
                let mut t = *s;
                t[3] = y;
                env(format!("user:YAML 선택({})", yname(y)), t);
            }
        }
        let mut t = *s;
        t[6] = 1;
        env("user:af start --composition".to_string(), t);
    }

    if run == R_NONE && start_req == 1 {
        if yaml_disk == Y_BUILTIN_REPORT {
            let mut t = *s;
            t[0] = R_STARTING;
            t[4] = PIN_BUILTIN_REPORT;
            t[6] = 0;
            prog(
                format!(
                    "af start:내장 보고 그래프 통과({} 하위 호환, definition 생략) → start.requested",
                    kname(kit_ver)
                ),
                t,
            );
        } else if yaml_disk == Y_CI_WATCH {
            if c.v12_stage_guard {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 V12 거부(stage > 1 노드 ci_watch 미지원, 2 composition_invalid)"
                        .to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[0] = R_STARTING;
                t[4] = PIN_CI_WATCH;
                t[6] = 0;
                prog(
                    "af start:[변이] V12 미검사로 ci_watch 포함 YAML 시작".to_string(),
                    t,
                );
            }
        } else if yaml_disk == Y_CUSTOM_PR_APPROVAL {
            if c.v12_approval_guard {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 V12 거부(커스텀 disposition: pr 그래프의 Kind::Approval 금지, 2 composition_invalid)"
                        .to_string(),
                    t,
                );
            } else {
                prog_viol(
                    "af start:[변이] V12 미검사로 커스텀 pr Kind::Approval YAML 시작",
                    "I6 V12 위반: 커스텀 disposition: pr 그래프에 Kind::Approval 이 통과함",
                );
            }
        } else if yaml_disk == Y_CUSTOM_REPORT_V10R {
            if c.v10r_guard {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 V10r 거부(report 그래프 findings/approval 우회 또는 이후 코드 변경, 2 composition_invalid)"
                        .to_string(),
                    t,
                );
            } else if kit_ver == KIT_AFDESK12 {
                let mut t = *s;
                t[0] = R_STARTING;
                t[4] = PIN_CUSTOM_REPORT_V10R;
                t[6] = 0;
                prog(
                    "af start:[변이] V10r 미검사로 report 우회/변이 YAML 시작".to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 kit afdesk/12 미지원 → 종료 78(kit_too_old)".to_string(),
                    t,
                );
            }
        } else if yaml_disk == Y_CUSTOM_REPORT_V11 {
            if c.v11_guard {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 V11 거부(approval 사람 전용·ci:block·display:findings 위반, 2 composition_invalid)"
                        .to_string(),
                    t,
                );
            } else if kit_ver == KIT_AFDESK12 {
                let mut t = *s;
                t[0] = R_STARTING;
                t[4] = PIN_CUSTOM_REPORT_V11;
                t[6] = 0;
                prog(
                    "af start:[변이] V11 미검사로 비인간/미결속 approval YAML 시작".to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 kit afdesk/12 미지원 → 종료 78(kit_too_old)".to_string(),
                    t,
                );
            }
        } else if yaml_disk == Y_FWD_CYCLE {
            if c.v07_forward_dag {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 V07 거부(forward 순환 간선 금지, 2 composition_invalid)"
                        .to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[0] = R_STARTING;
                t[4] = PIN_FWD_CYCLE;
                t[6] = 0;
                prog(
                    "af start:[변이] V07 미검사로 forward 순환 YAML 시작".to_string(),
                    t,
                );
            }
        } else if yaml_disk == Y_V14_BAD {
            if c.v14_prestart_guard {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 V14 거부(rounds_max 상한 초과/누락, 2 composition_invalid)"
                        .to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[0] = R_STARTING;
                t[4] = PIN_V14_BAD;
                t[6] = 0;
                prog(
                    "af start:[변이] V14 사전 검증 누락으로 무제한 rework YAML 시작".to_string(),
                    t,
                );
            }
        } else if yaml_disk == Y_V21_BAD {
            if c.v21_guard {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 V21 거부(구조/예약 프롬프트 위반, 2 composition_invalid)"
                        .to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[0] = R_STARTING;
                t[4] = PIN_V21_BAD;
                t[6] = 0;
                prog(
                    "af start:[변이] V21 미검사로 구조 위반 커스텀 YAML 시작".to_string(),
                    t,
                );
            }
        } else if kit_ver == KIT_OLD_STALE {
            if c.kit_cap_guard {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 kit/기계 afdesk/5 미지원 → 종료 78(kit_too_old)".to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[0] = R_STARTING;
                t[4] = if yaml_disk == Y_CUSTOM_REPORT {
                    PIN_CUSTOM_REPORT
                } else {
                    PIN_CUSTOM_PR
                };
                t[6] = 0;
                prog(
                    "af start:[변이] afdesk/5 검사 없이 구 kit로 커스텀 그래프 시작".to_string(),
                    t,
                );
            }
        } else if kit_ver == KIT_OLD_BUSY {
            if c.kit_upgrade_block {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 구 kit에 미완료 run 존재 → 종료 78(kit_upgrade_blocked)"
                        .to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[0] = R_STARTING;
                t[4] = if yaml_disk == Y_CUSTOM_REPORT {
                    PIN_CUSTOM_REPORT
                } else {
                    PIN_CUSTOM_PR
                };
                t[6] = 0;
                prog(
                    "af start:[변이] 미완료 run이 있는 구 kit에서 강제 자동 갱신/시작".to_string(),
                    t,
                );
            }
        } else if yaml_disk == Y_CUSTOM_REPORT && kit_ver == KIT_AFDESK5 {
            if c.kit_report_cap_guard {
                let mut t = *s;
                t[6] = 0;
                prog(
                    "af start:0단계 kit afdesk/12 미지원(afdesk/5는 pr 전용) → 종료 78(kit_too_old)"
                        .to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[0] = R_STARTING;
                t[4] = PIN_CUSTOM_REPORT;
                t[6] = 0;
                prog(
                    "af start:[변이] afdesk/12 검사 없이 afdesk/5 kit로 커스텀 report 그래프 시작"
                        .to_string(),
                    t,
                );
            }
        } else if kit_ver == KIT_OLD_IDLE {
            let mut t = *s;
            t[0] = R_STARTING;
            t[2] = KIT_AFDESK12;
            t[4] = if yaml_disk == Y_CUSTOM_REPORT {
                PIN_CUSTOM_REPORT
            } else {
                PIN_CUSTOM_PR
            };
            t[6] = 0;
            prog(
                "af start:0단계 §25.4 자동 갱신(미완료 run 없음, afdesk/4→afdesk/12) + 검증 스냅샷 확보 → start.requested"
                    .to_string(),
                t,
            );
        } else if yaml_disk == Y_CUSTOM_REPORT {
            let mut t = *s;
            t[0] = R_STARTING;
            t[4] = PIN_CUSTOM_REPORT;
            t[6] = 0;
            prog(
                "af start:0단계 afdesk/12 커스텀 report YAML 검증 통과(V07/V10r/V11/V12/V14/V21) 스냅샷 확보 → start.requested"
                    .to_string(),
                t,
            );
        } else {
            let mut t = *s;
            t[0] = R_STARTING;
            t[4] = PIN_CUSTOM_PR;
            t[6] = 0;
            prog(
                format!(
                    "af start:0단계 {} 커스텀 pr YAML 검증 통과(V07/V12/V14/V21) 스냅샷 확보 → start.requested",
                    kname(kit_ver)
                ),
                t,
            );
        }
    }

    if (run == R_STARTING || run == R_LIVE)
        && pinned != PIN_NONE
        && pinned != PIN_BUILTIN_REPORT
        && yaml_disk != Y_DRIFTED
    {
        let mut t = *s;
        t[3] = Y_DRIFTED;
        env("env:디스크 커스텀 YAML 수정(drift)".to_string(), t);
    }

    if run == R_STARTING && intent == 0 {
        if pinned == PIN_BUILTIN_REPORT {
            let mut t = *s;
            t[0] = R_LIVE;
            t[1] = P_WORK;
            prog(
                "af start:genesis(내장 보고 그래프, definition 생략) → work 진입".to_string(),
                t,
            );
        } else if !c.step0_snapshot_pin && yaml_disk == Y_DRIFTED {
            prog_viol(
                "af start:[변이] genesis가 Step 0 스냅샷 대신 디스크 YAML을 재읽기(TOCTOU)",
                "I4 Step 0→genesis TOCTOU 위반: start.requested 후 디스크 수정 YAML이 genesis에 유입됨",
            );
        } else {
            let mut t = *s;
            t[0] = R_LIVE;
            t[1] = P_WORK;
            prog(
                "af start:genesis(Step 0 스냅샷을 bundle.pinned.graph.definition으로 직접 고정) → work 진입"
                    .to_string(),
                t,
            );
        }
    }

    if run == R_LIVE && is_custom_pin(pinned) && pin_tamper == 0 {
        let mut t = *s;
        t[5] = 1;
        env(
            "fault:bundle.pinned.graph.definition 다이제스트 불일치 주입".to_string(),
            t,
        );
    }

    if matches!(
        run,
        R_STARTING | R_LIVE | R_BLOCKED_REWORK | R_DENIED_BLOCKED | R_BLOCKED_INVALID
    ) && intent == 0
    {
        let mut t = *s;
        t[9] = 1;
        env(
            "user:af abort(commit.gate 아래에서 abort.intent 공개)".to_string(),
            t,
        );
    }

    if run == R_LIVE
        && is_report_pin(pinned)
        && phase == P_APPROVAL
        && approval == AP_PENDING
        && intent == 0
    {
        let mut t_ok = *s;
        t_ok[8] = AP_APPROVED;
        env(
            "human:보고 approval 게이트 승인(af continue --approve)".to_string(),
            t_ok,
        );
        let mut t_deny = *s;
        t_deny[8] = AP_DENIED;
        env(
            "human:보고 approval 게이트 반려(af continue --deny)".to_string(),
            t_deny,
        );
        let mut t_skip = *s;
        t_skip[0] = R_DENIED_BLOCKED;
        env(
            "human:보고 approval 게이트 건너뜀(skipped) → DeniedBlocked 정지".to_string(),
            t_skip,
        );
        if !c.approval_human_only || pinned == PIN_CUSTOM_REPORT_V11 {
            let mut t_auto = *s;
            t_auto[8] = AP_AUTO_APPROVED;
            env(
                "worker:[변이] 비인간/워커가 approval 게이트 승인".to_string(),
                t_auto,
            );
        } else {
            env(
                "worker:워커가 approval 자가 승인 시도 → af 동사 게이트 거부".to_string(),
                *s,
            );
        }
    }

    if run == R_LIVE && dc == 1 {
        if intent == 1 {
            prog_viol(
                "af:[변이] commit.gate 없이 run.done rename 실행",
                "I1 commit.gate 위반: durable abort.intent 공개 후 run.done 이 커밋됨",
            );
        } else {
            let mut t = *s;
            t[0] = R_DONE;
            t[10] = 0;
            prog("af:run.done rename 커밋".to_string(), t);
        }
    }

    if intent == 1
        && matches!(
            run,
            R_STARTING | R_LIVE | R_BLOCKED_REWORK | R_DENIED_BLOCKED | R_BLOCKED_INVALID
        )
    {
        let mut t = *s;
        t[0] = R_ABORTED;
        t[10] = 0;
        prog(
            "reconcile:abort.intent 확인 → run.aborted 승격".to_string(),
            t,
        );
    }

    if run == R_LIVE && intent == 0 && dc == 0 {
        if pin_tamper == 1 {
            if c.pin_digest_check {
                let mut t = *s;
                t[0] = R_BLOCKED_INVALID;
                prog(
                    "af next:bundle.pinned.graph.definition 다이제스트 불일치 → Blocked::BundleInvalid"
                        .to_string(),
                    t,
                );
            } else {
                prog_viol(
                    "af next:[변이] definition 다이제스트 미검증으로 변조된 그래프 전이 진행",
                    "I4 pin 다이제스트 위반: 변조된 bundle.pinned.graph.definition 이 차단 없이 실행됨",
                );
            }
        } else if !c.bundle_pin && pinned != PIN_BUILTIN_REPORT && yaml_disk == Y_DRIFTED {
            prog_viol(
                "af next:[변이] bundle.pinned 미검증 → 디스크 수정 YAML(DRIFTED)로 활성 전이 변경",
                "I4 bundle.pinned 위반: 실행 중 커스텀 YAML 수정(drift)이 활성 전이를 변조함",
            );
        } else if phase == P_WORK {
            if pinned == PIN_CI_WATCH {
                let mut t = *s;
                t[1] = P_CI_WATCH;
                prog("af next:work → ci_watch 노드 진입".to_string(), t);
            } else if pinned == PIN_V21_BAD {
                let mut t = *s;
                t[1] = P_V21_BAD;
                prog("af next:work → V21 구조 위반 노드 진입".to_string(), t);
            } else if pinned == PIN_CUSTOM_REPORT_V10R {
                let mut t = *s;
                t[1] = P_COMMIT;
                prog(
                    "af next:[변이] 보고 work → commit 직행(findings/approval 우회)".to_string(),
                    t,
                );
            } else if is_report_pin(pinned) {
                let mut t = *s;
                t[1] = P_FINDINGS;
                prog("af next:보고 work → findings".to_string(), t);
            } else {
                let mut t = *s;
                t[1] = P_REVIEW;
                prog("af next:work → review".to_string(), t);
            }
        } else if phase == P_FINDINGS {
            if c.approval_gate_enforced {
                let mut t = *s;
                t[1] = P_APPROVAL;
                t[8] = AP_PENDING;
                t[11] = 1;
                prog(
                    "af next:보고 findings(bound) → approval_gate 진입".to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[1] = P_COMMIT;
                t[11] = 1;
                prog(
                    "af next:[변이] 보고 findings(bound) → approval_gate 생략 후 commit 직행"
                        .to_string(),
                    t,
                );
            }
            if c.v14_rounds_cap {
                if rounds < ROUNDS_MAX {
                    let mut t = *s;
                    t[1] = P_WORK;
                    t[7] = rounds + 1;
                    t[8] = AP_NONE;
                    t[11] = 0;
                    prog(
                        format!(
                            "af next:보고 findings(unbound, rework) → work (round={})",
                            rounds + 1
                        ),
                        t,
                    );
                } else {
                    let mut t = *s;
                    t[0] = R_BLOCKED_REWORK;
                    prog(
                        "af next:보고 findings(unbound) → rounds_max 도달 → Blocked::ReworkCap"
                            .to_string(),
                        t,
                    );
                }
            } else {
                let mut t = *s;
                t[1] = P_WORK;
                t[8] = AP_NONE;
                t[11] = 0;
                prog(
                    "af next:[변이] 보고 findings(unbound, rework) → work (rounds_max 미검사)"
                        .to_string(),
                    t,
                );
            }
        } else if phase == P_CI_WATCH {
            prog_viol(
                "af next:ci_watch 실행 시도 → WaitOn::NoHandler",
                "I6 V12 위반: stage-1 러너가 지원하지 않는 노드(ci_watch/NoHandler)에 진입",
            );
        } else if phase == P_V21_BAD {
            prog_viol(
                "af next:V21 구조 위반 노드 실행 시도",
                "I6 V21 위반: done 지배/구조 계약을 어긴 커스텀 그래프가 런타임에 도달함",
            );
        } else if phase == P_REVIEW {
            if pinned == PIN_FWD_CYCLE {
                let mut t = *s;
                t[1] = P_WORK;
                prog(
                    "af next:[변이] review → work (forward 순환 간선)".to_string(),
                    t,
                );
            } else {
                let mut t_spec = *s;
                t_spec[1] = P_SPEC_CHECK;
                prog(
                    "af next:커스텀 PR review(approve) → spec_check 진입".to_string(),
                    t_spec,
                );
                if pinned == PIN_V14_BAD {
                    let mut t = *s;
                    t[1] = P_FIX;
                    prog(
                        "af next:[변이] V14 사전 미검증 커스텀 review(request_changes) → fix_loop(무제한)"
                            .to_string(),
                        t,
                    );
                } else if c.v14_rounds_cap {
                    if rounds < ROUNDS_MAX {
                        let mut t = *s;
                        t[1] = P_FIX;
                        t[7] = rounds + 1;
                        prog(
                            format!(
                                "af next:review(request_changes, rework) → fix_loop (round={})",
                                rounds + 1
                            ),
                            t,
                        );
                    } else {
                        let mut t = *s;
                        t[0] = R_BLOCKED_REWORK;
                        prog(
                            "af next:review(request_changes) → rounds_max 도달 → Blocked::ReworkCap"
                                .to_string(),
                            t,
                        );
                    }
                } else {
                    let mut t = *s;
                    t[1] = P_FIX;
                    prog(
                        "af next:[변이] review(request_changes, rework) → fix_loop (rounds_max 미검사)"
                            .to_string(),
                        t,
                    );
                }
            }
        } else if phase == P_FIX {
            let mut t = *s;
            t[1] = P_REVIEW;
            prog("af next:fix_loop → review".to_string(), t);
        } else if phase == P_SPEC_CHECK {
            let mut t = *s;
            t[1] = P_COMMIT;
            prog("af next:spec_check 통과 → commit 진입".to_string(), t);
        } else if phase == P_APPROVAL {
            if approval == AP_APPROVED || approval == AP_AUTO_APPROVED {
                let mut t = *s;
                t[1] = P_COMMIT;
                prog(
                    "af next:approval_gate 승인 확인 → commit 진입".to_string(),
                    t,
                );
            } else if approval == AP_DENIED {
                if c.v14_rounds_cap {
                    if rounds < ROUNDS_MAX {
                        let mut t = *s;
                        t[1] = P_WORK;
                        t[7] = rounds + 1;
                        t[8] = AP_NONE;
                        t[11] = 0;
                        prog(
                            format!(
                                "af next:보고 approval_gate(reject, rework) → work (round={})",
                                rounds + 1
                            ),
                            t,
                        );
                    } else {
                        let mut t = *s;
                        t[0] = R_BLOCKED_REWORK;
                        prog(
                            "af next:보고 approval_gate(reject) → rounds_max 도달 → Blocked::ReworkCap"
                                .to_string(),
                            t,
                        );
                    }
                } else {
                    let mut t = *s;
                    t[1] = P_WORK;
                    t[8] = AP_NONE;
                    t[11] = 0;
                    prog(
                        "af next:[변이] 보고 approval_gate(reject, rework) → work (rounds_max 미검사)"
                            .to_string(),
                        t,
                    );
                }
            }
        } else if phase == P_COMMIT {
            if is_report_pin(pinned) && findings_done == 0 {
                prog_viol(
                    "af next:보고 commit 진입 검사(findings 미경유)",
                    "I6 V10r 위반: report 그래프가 findings 확인 없이 commit / run.done 에 도달함",
                );
            } else if is_report_pin(pinned) && approval != AP_APPROVED {
                prog_viol(
                    "af next:보고 commit 진입 검사",
                    "I5 승인 게이트 위반: 보고 그래프가 사람 승인 없이 commit / run.done 에 도달함",
                );
            } else if c.commit_gate {
                let mut t = *s;
                t[0] = R_DONE;
                prog(
                    "af:commit.gate 아래에서 abort.intent 없음 확인 후 run.done 커밋".to_string(),
                    t,
                );
            } else {
                let mut t = *s;
                t[10] = 1;
                prog(
                    "af:[변이] commit.gate 없이 abort.intent 없음만 확인(rename 전)".to_string(),
                    t,
                );
            }
        }
    }

    o.into_inner()
}

fn sinks14(s: &State14) -> Vec<&'static str> {
    let [
        run,
        phase,
        _,
        _,
        pinned,
        _,
        start_req,
        _,
        approval,
        intent,
        dc,
        _,
    ] = *s;
    let mut bad = Vec::new();
    if start_req != 0 || dc != 0 {
        bad.push("C");
    }
    if intent == 1 && run != R_DONE && run != R_ABORTED {
        bad.push("C");
    }
    if run == R_DONE && intent == 1 {
        bad.push("I1");
    }
    if matches!(
        run,
        R_NONE | R_DONE | R_ABORTED | R_BLOCKED_REWORK | R_DENIED_BLOCKED | R_BLOCKED_INVALID
    ) {
        return bad;
    }
    if run == R_LIVE
        && is_report_pin(pinned)
        && phase == P_APPROVAL
        && approval == AP_PENDING
        && intent == 0
    {
        return bad;
    }
    bad.push("C");
    bad
}

fn cyc_class14(_s: &State14) -> &'static str {
    "I3"
}

fn find_cycle_path(cfg: &Cfg14, target: State14) -> Vec<String> {
    let mut q: VecDeque<(State14, Vec<String>)> = VecDeque::new();
    let mut seen: BTreeSet<State14> = BTreeSet::new();
    q.push_back((target, Vec::new()));
    while let Some((cur, path)) = q.pop_front() {
        for step in trans14(&cur, cfg) {
            if step.kind != StepKind::Prog {
                continue;
            }
            let Outcome::State(nxt) = step.target else {
                continue;
            };
            if nxt == cur {
                continue;
            }
            let mut npath = path.clone();
            npath.push(step.label);
            if nxt == target {
                return npath;
            }
            if seen.insert(nxt) {
                q.push_back((nxt, npath));
            }
        }
    }
    Vec::new()
}

fn check14(
    name: &str,
    cfg: &Cfg14,
    expect_clean: bool,
    expected_props: &[&str],
    detail: bool,
) -> bool {
    const PROPS: [&str; 8] = ["I1", "I2", "I3", "I4", "I5", "I6", "I7", "C"];
    let res = explore(
        INIT14,
        cfg,
        detail,
        trans14,
        sinks14,
        Some(cyc_class14),
        None::<fn(&State14) -> bool>,
    );
    let mut ok = report(name, &res, &F14, expect_clean, Some(&PROPS), detail);
    if detail && let Some(cid) = res.cycle {
        let prefix = trace(&res.parent, cid);
        let loop_steps = find_cycle_path(cfg, res.state_table[cid]);
        println!("    순환 진입 경로:");
        for (i, st) in prefix.iter().enumerate() {
            println!("      {:>2}. {st}", i + 1);
        }
        println!("    순환 루프 ({}단계):", loop_steps.len());
        for (i, st) in loop_steps.iter().enumerate() {
            println!("      ↻{:>2}. {st}", i + 1);
        }
    }
    let mut got: BTreeSet<String> = found(&res)
        .into_iter()
        .map(|n| n.split('(').next().unwrap_or("").to_string())
        .collect();
    if let Some(cc) = res.cyc_class {
        got.insert(cc.to_string());
    }
    if !expected_props.is_empty() {
        let missing: Vec<&str> = expected_props
            .iter()
            .copied()
            .filter(|p| !got.contains(*p))
            .collect();
        println!(
            "    기대 성질 {}: {}",
            expected_props.join(","),
            if missing.is_empty() {
                "나옴"
            } else {
                "!! 안 나옴"
            }
        );
        ok &= missing.is_empty();
    }
    ok
}

fn main() -> ExitCode {
    let detail = std::env::args().any(|a| a == "--trace");
    let mut allok = true;
    println!("== 모델 14: v2 커스텀 YAML phase 조합 규칙 (ADR-0007, afdesk/5 · afdesk/12) ==");
    allok &= check14("설계(모든 장치 켬)", &Cfg14::default(), true, &[], detail);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    let mutants: [(Cfg14, &str, &[&str]); 18] = [
        (
            Cfg14 {
                v14_rounds_cap: false,
                ..Cfg14::default()
            },
            "no_v14_rounds_cap (V14 런타임 rounds_max 상한 끔)",
            &["I3"],
        ),
        (
            Cfg14 {
                v14_prestart_guard: false,
                ..Cfg14::default()
            },
            "no_v14_prestart_guard (V14 0단계 rounds_max 검사 끔)",
            &["I3"],
        ),
        (
            Cfg14 {
                commit_gate: false,
                ..Cfg14::default()
            },
            "no_commit_gate (commit.gate 배타 잠금 끔)",
            &["I1"],
        ),
        (
            Cfg14 {
                terminal_immutable: false,
                ..Cfg14::default()
            },
            "no_terminal_lock (끝 상태 단조성 검사 끔)",
            &["I2"],
        ),
        (
            Cfg14 {
                step0_snapshot_pin: false,
                ..Cfg14::default()
            },
            "no_step0_snapshot_pin (Step 0→genesis 디스크 재읽기 TOCTOU)",
            &["I4"],
        ),
        (
            Cfg14 {
                bundle_pin: false,
                ..Cfg14::default()
            },
            "no_bundle_pin (실행 중 bundle.pinned 다이제스트 고정 끔)",
            &["I4"],
        ),
        (
            Cfg14 {
                pin_digest_check: false,
                ..Cfg14::default()
            },
            "no_pin_digest_check (definition 다이제스트 검증 끔)",
            &["I4"],
        ),
        (
            Cfg14 {
                approval_human_only: false,
                ..Cfg14::default()
            },
            "worker_self_approve (보고 워커 자가 승인 허용)",
            &["I5"],
        ),
        (
            Cfg14 {
                approval_gate_enforced: false,
                ..Cfg14::default()
            },
            "no_approval_gate (보고 approval gate 우회 허용)",
            &["I5"],
        ),
        (
            Cfg14 {
                v10r_guard: false,
                ..Cfg14::default()
            },
            "no_v10r_guard (V10r report findings/approval 경유·무변이 검사 끔)",
            &["I6"],
        ),
        (
            Cfg14 {
                v11_guard: false,
                ..Cfg14::default()
            },
            "no_v11_guard (V11 approval 사람 전용·ci:block·display:findings 검사 끔)",
            &["I5"],
        ),
        (
            Cfg14 {
                v12_stage_guard: false,
                ..Cfg14::default()
            },
            "no_v12_stage_guard (V12 stage > 1 노드 검사 끔)",
            &["I6"],
        ),
        (
            Cfg14 {
                v12_approval_guard: false,
                ..Cfg14::default()
            },
            "no_v12_approval_guard (V12 커스텀 pr Kind::Approval 금지 끔)",
            &["I6"],
        ),
        (
            Cfg14 {
                v21_guard: false,
                ..Cfg14::default()
            },
            "no_v21_guard (V21 구조/프롬프트 검사 끔)",
            &["I6"],
        ),
        (
            Cfg14 {
                v07_forward_dag: false,
                ..Cfg14::default()
            },
            "no_v07_forward_dag (V07 forward DAG 검사 끔)",
            &["I3"],
        ),
        (
            Cfg14 {
                kit_cap_guard: false,
                ..Cfg14::default()
            },
            "no_kit_cap_guard (afdesk/5 미지원 구 kit 78 kit_too_old 끔)",
            &["I7"],
        ),
        (
            Cfg14 {
                kit_report_cap_guard: false,
                ..Cfg14::default()
            },
            "no_kit_report_cap_guard (afdesk/12 미지원 afdesk/5 kit 커스텀 report 78 kit_too_old 끔)",
            &["I7"],
        ),
        (
            Cfg14 {
                kit_upgrade_block: false,
                ..Cfg14::default()
            },
            "no_kit_upgrade_block (미완료 run 구 kit 78 kit_upgrade_blocked 끔)",
            &["I7"],
        ),
    ];
    let mut caught = 0usize;
    for (cfg, name, props) in mutants {
        let good = check14(name, &cfg, false, props, detail);
        if good {
            caught += 1;
        }
        allok &= good;
    }
    println!("변이 검출: {caught} / {}", mutants.len());
    println!(
        "결과: {}",
        if allok {
            "기대대로"
        } else {
            "기대와 다른 항목 있음"
        }
    );
    if allok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
