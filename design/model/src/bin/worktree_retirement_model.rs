use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const N: usize = 23;
type WState = [i32; N];

const PH: usize = 0;
const SOURCE: usize = 1;
const ORIGIN: usize = 2;
const REG: usize = 3;
const FS: usize = 4;
const ARCHIVED: usize = 5;
const STALE: usize = 6;
const OPEN_PR: usize = 7;
const ACTIVE: usize = 8;
const TERMINAL: usize = 9;
const DIRTY: usize = 10;
const IGNORED: usize = 11;
const LOCKED: usize = 12;
const APPROVED: usize = 13;
const OP: usize = 14;
const OWNER: usize = 15;
const CONFIRM: usize = 16;
const BINDING: usize = 17;
const CLAIM_FP: usize = 18;
const RESULT: usize = 19;
const STAMP: usize = 20;
const BRANCH: usize = 21;
const HISTORY: usize = 22;

const FIELDS: [&str; N] = [
    "ph", "source", "origin", "reg", "fs", "archived", "stale", "open_pr", "active", "terminal",
    "dirty", "ignored", "locked", "approved", "op", "owner", "confirm", "binding", "claim_fp",
    "result", "stamp", "branch", "history",
];

const TTL_N: usize = 6;
type TtlState = [i32; TTL_N];
const TTL_FIELDS: [&str; TTL_N] = [
    "prefix_kind",
    "prefix_count",
    "target_archived",
    "target_origin",
    "selected",
    "finished",
];
const TTL_COUNTS: [i32; 4] = [0, 199, 200, 201];

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Unknown = 0,
    External = 1,
    DeskCreated = 2,
}

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Idle = 0,
    Archive = 1,
    Ttl = 2,
    Manual = 3,
}

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Empty = 0,
    Ready = 1,
    Selected = 2,
    Claimed = 3,
    Finished = 4,
}

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ResultKind {
    None = 0,
    Removed = 1,
    SkippedExternal = 2,
    Kept = 3,
    Refused = 4,
}

const INIT: WState = [
    Phase::Empty as i32,
    Origin::Unknown as i32,
    Origin::Unknown as i32,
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
    Operation::Idle as i32,
    0,
    0,
    0,
    0,
    ResultKind::None as i32,
    0,
    1,
    1,
];

const TTL_INIT: TtlState = [-1, 0, 1, Origin::DeskCreated as i32, 0, 0];

const PROPS: [&str; 19] = [
    "P1", "P2", "A1", "A2", "F1", "T1", "T2", "M1", "S1", "S2", "S3", "S4", "S5", "S6", "R1", "R2",
    "L1", "L2", "L3",
];

#[derive(Clone, Copy, Default)]
struct Cfg {
    trust_registration: bool,
    fork_inherit_origin: bool,
    reregister_promote_origin: bool,
    migrate_promote_origin: bool,
    drop_identity: bool,
    auto_drop_origin: bool,
    auto_drop_archive: bool,
    preserve_report_kept: bool,
    ttl_drop_origin: bool,
    ttl_drop_archive: bool,
    ttl_drop_pr: bool,
    ttl_limit_first: bool,
    manual_drop_active: bool,
    manual_drop_terminal: bool,
    manual_drop_dirty: bool,
    manual_drop_ignored: bool,
    manual_drop_lock: bool,
    manual_drop_binding: bool,
    manual_drop_owner: bool,
    manual_drop_confirm: bool,
    drop_approved: bool,
    delete_branch: bool,
    drop_history: bool,
    stamp_preserved: bool,
    stall_in_claimed: bool,
    skip_eligible_delete: bool,
    loop_in_claimed: bool,
}

fn true_identity_ok(s: &WState) -> bool {
    s[REG] != 0 && s[REG] == s[FS] && s[CLAIM_FP] == s[FS]
}

fn true_safe_ok(s: &WState) -> bool {
    s[APPROVED] == 1
        && s[ACTIVE] == 0
        && s[TERMINAL] == 0
        && s[DIRTY] == 0
        && s[IGNORED] == 0
        && s[LOCKED] == 0
}

fn true_auto_ok(s: &WState) -> bool {
    s[SOURCE] == Origin::DeskCreated as i32
        && s[ORIGIN] == Origin::DeskCreated as i32
        && s[ARCHIVED] == 1
        && true_identity_ok(s)
        && true_safe_ok(s)
}

fn true_ttl_ok(s: &WState) -> bool {
    true_auto_ok(s) && s[STALE] == 1 && s[OPEN_PR] == 0
}

fn true_manual_ok(s: &WState) -> bool {
    s[OWNER] == 1
        && s[CONFIRM] == 1
        && s[BINDING] == 1
        && s[ARCHIVED] == 1
        && true_identity_ok(s)
        && true_safe_ok(s)
}

fn impl_identity_ok(s: &WState, c: &Cfg) -> bool {
    if c.drop_identity {
        return true;
    }
    true_identity_ok(s)
}

fn impl_claim_identity_ok(s: &WState, c: &Cfg) -> bool {
    if c.drop_identity {
        return true;
    }
    s[REG] != 0 && s[REG] == s[FS]
}

fn impl_safe_ok(s: &WState, c: &Cfg, is_manual: bool) -> bool {
    let approved_ok = c.drop_approved || s[APPROVED] == 1;
    let active_ok = (is_manual && c.manual_drop_active) || s[ACTIVE] == 0;
    let terminal_ok = (is_manual && c.manual_drop_terminal) || s[TERMINAL] == 0;
    let dirty_ok = (is_manual && c.manual_drop_dirty) || s[DIRTY] == 0;
    let ignored_ok = (is_manual && c.manual_drop_ignored) || s[IGNORED] == 0;
    let lock_ok = (is_manual && c.manual_drop_lock) || s[LOCKED] == 0;
    approved_ok && active_ok && terminal_ok && dirty_ok && ignored_ok && lock_ok
}

fn impl_auto_origin_ok(s: &WState, c: &Cfg) -> bool {
    c.auto_drop_origin
        || (s[OP] == Operation::Ttl as i32 && c.ttl_drop_origin)
        || s[ORIGIN] == Origin::DeskCreated as i32
}

fn impl_auto_archive_ok(s: &WState, c: &Cfg) -> bool {
    c.auto_drop_archive
        || (s[OP] == Operation::Ttl as i32 && c.ttl_drop_archive)
        || s[ARCHIVED] == 1
}

fn impl_can_claim(s: &WState, c: &Cfg) -> bool {
    match s[OP] {
        x if x == Operation::Archive as i32 => {
            impl_auto_origin_ok(s, c)
                && impl_auto_archive_ok(s, c)
                && impl_claim_identity_ok(s, c)
                && impl_safe_ok(s, c, false)
        }
        x if x == Operation::Ttl as i32 => {
            impl_auto_origin_ok(s, c)
                && impl_auto_archive_ok(s, c)
                && s[STALE] == 1
                && s[OPEN_PR] == 0
                && impl_claim_identity_ok(s, c)
                && impl_safe_ok(s, c, false)
        }
        x if x == Operation::Manual as i32 => {
            let owner_ok = c.manual_drop_owner || s[OWNER] == 1;
            let confirm_ok = c.manual_drop_confirm || s[CONFIRM] == 1;
            let binding_ok = c.manual_drop_binding || s[BINDING] == 1;
            owner_ok
                && confirm_ok
                && binding_ok
                && s[ARCHIVED] == 1
                && impl_claim_identity_ok(s, c)
                && impl_safe_ok(s, c, true)
        }
        _ => false,
    }
}

fn impl_can_delete(s: &WState, c: &Cfg) -> bool {
    if c.skip_eligible_delete {
        return false;
    }
    match s[OP] {
        x if x == Operation::Archive as i32 => {
            impl_auto_origin_ok(s, c)
                && impl_auto_archive_ok(s, c)
                && impl_identity_ok(s, c)
                && impl_safe_ok(s, c, false)
        }
        x if x == Operation::Ttl as i32 => {
            impl_auto_origin_ok(s, c)
                && impl_auto_archive_ok(s, c)
                && s[STALE] == 1
                && s[OPEN_PR] == 0
                && impl_identity_ok(s, c)
                && impl_safe_ok(s, c, false)
        }
        x if x == Operation::Manual as i32 => {
            let owner_ok = c.manual_drop_owner || s[OWNER] == 1;
            let confirm_ok = c.manual_drop_confirm || s[CONFIRM] == 1;
            let binding_ok = c.manual_drop_binding || s[BINDING] == 1;
            owner_ok
                && confirm_ok
                && binding_ok
                && s[ARCHIVED] == 1
                && impl_identity_ok(s, c)
                && impl_safe_ok(s, c, true)
        }
        _ => false,
    }
}

fn check_provenance_state(t: WState, derived_non_desk: bool) -> Outcome<WState> {
    if derived_non_desk && t[ORIGIN] == Origin::DeskCreated as i32 {
        return Outcome::Viol("P2 포크/재등록/이관으로 desk_created 권한을 획득함");
    }
    if t[ORIGIN] == Origin::DeskCreated as i32 && t[SOURCE] != Origin::DeskCreated as i32 {
        return Outcome::Viol("P1 실제 생성 사실 없이 desk_created 로 기록됨");
    }
    if t[BRANCH] != 1 || t[HISTORY] != 1 {
        return Outcome::Viol("R2 브랜치 또는 세션 기록이 손상됨");
    }
    Outcome::State(t)
}

fn trans_provenance(s: &WState, c: &Cfg) -> Vec<Step<WState>> {
    let mut out = Vec::new();
    let push_env = |out: &mut Vec<Step<WState>>, label: &str, t: WState, derived: bool| {
        out.push(Step {
            label: label.to_string(),
            kind: StepKind::Env,
            target: check_provenance_state(t, derived),
        });
    };

    if s[PH] == Phase::Empty as i32 {
        let mut t = *s;
        t[PH] = Phase::Ready as i32;
        t[SOURCE] = Origin::DeskCreated as i32;
        t[ORIGIN] = Origin::DeskCreated as i32;
        t[REG] = 1;
        t[FS] = 1;
        t[APPROVED] = 1;
        push_env(&mut out, "server_create", t, false);

        let mut ext = *s;
        ext[PH] = Phase::Ready as i32;
        ext[SOURCE] = Origin::External as i32;
        ext[ORIGIN] = if c.trust_registration {
            Origin::DeskCreated as i32
        } else {
            Origin::External as i32
        };
        ext[REG] = 1;
        ext[FS] = 1;
        ext[APPROVED] = 1;
        push_env(
            &mut out,
            "register_external(forged_fields_ignored)",
            ext,
            false,
        );

        for reg in [0, 1] {
            let mut mig = *s;
            mig[PH] = Phase::Ready as i32;
            mig[SOURCE] = Origin::Unknown as i32;
            mig[ORIGIN] = if c.migrate_promote_origin && reg != 0 {
                Origin::DeskCreated as i32
            } else {
                Origin::Unknown as i32
            };
            mig[REG] = reg;
            mig[FS] = 1;
            mig[APPROVED] = 1;
            let lab = if reg == 0 {
                "migrate_legacy(no_reg)"
            } else {
                "migrate_legacy(has_reg)"
            };
            push_env(&mut out, lab, mig, true);
        }
        return out;
    }

    if s[PH] == Phase::Ready as i32 {
        if s[FS] == 1 {
            let mut sw = *s;
            sw[FS] = 2;
            push_env(&mut out, "swap_path(A->B)", sw, false);
        }
        if s[FS] != 0 {
            let mut rm = *s;
            rm[FS] = 0;
            push_env(&mut out, "remove_outside", rm, false);
        }

        let mut fork_ok = *s;
        fork_ok[PH] = Phase::Finished as i32;
        fork_ok[SOURCE] = Origin::External as i32;
        fork_ok[ORIGIN] = if c.fork_inherit_origin {
            s[ORIGIN]
        } else if s[REG] != 0 && s[REG] == s[FS] {
            Origin::External as i32
        } else {
            Origin::Unknown as i32
        };
        push_env(&mut out, "fork_shared", fork_ok, true);

        let mut rereg = *s;
        rereg[PH] = Phase::Finished as i32;
        rereg[SOURCE] = Origin::External as i32;
        rereg[ORIGIN] = if c.reregister_promote_origin {
            s[ORIGIN]
        } else {
            Origin::External as i32
        };
        push_env(&mut out, "reregister", rereg, true);
    }

    out
}

fn check_delete_precondition(s: &WState, next: &WState) -> Outcome<WState> {
    if next[BRANCH] != 1 || next[HISTORY] != 1 {
        return Outcome::Viol("R2 삭제 중 브랜치 또는 세션 기록이 제거됨");
    }
    if s[ORIGIN] == Origin::DeskCreated as i32 && s[SOURCE] != Origin::DeskCreated as i32 {
        return Outcome::Viol("P1 실제 생성 사실 없이 desk_created 로 삭제됨");
    }
    if s[OP] == Operation::Archive as i32 || s[OP] == Operation::Ttl as i32 {
        if s[SOURCE] != Origin::DeskCreated as i32
            || s[ORIGIN] != Origin::DeskCreated as i32
            || s[ARCHIVED] != 1
        {
            return Outcome::Viol("A1 자동 삭제 대상의 출처 또는 보관 조건 위반");
        }
        if s[OP] == Operation::Ttl as i32 && (s[STALE] != 1 || s[OPEN_PR] != 0) {
            return Outcome::Viol("T1 TTL 삭제 시점에 기한 또는 열린 PR 조건 위반");
        }
    }
    if s[OP] == Operation::Manual as i32 && (s[OWNER] != 1 || s[CONFIRM] != 1 || s[BINDING] != 1) {
        return Outcome::Viol("M1 수동 삭제 시 소유자/확인/결속 조건 위반");
    }
    if s[REG] == 0 || s[REG] != s[FS] || s[CLAIM_FP] != s[FS] || s[FS] == 0 {
        return Outcome::Viol("F1 삭제 직전 등록/확보/현재 지문 불일치");
    }
    if s[APPROVED] != 1 {
        return Outcome::Viol("S6 비승인 저장소 또는 메인 저장소에서 삭제됨");
    }
    if s[ACTIVE] != 0 {
        return Outcome::Viol("S1 활성 세션 또는 실행 중인 턴 상태에서 삭제됨");
    }
    if s[TERMINAL] != 0 {
        return Outcome::Viol("S2 열린 터미널 상태에서 삭제됨");
    }
    if s[DIRTY] != 0 {
        return Outcome::Viol("S3 수정 또는 미추적 파일이 있는 상태에서 삭제됨");
    }
    if s[IGNORED] != 0 {
        return Outcome::Viol("S4 ignored 파일이 있는 상태에서 삭제됨");
    }
    if s[LOCKED] != 0 {
        return Outcome::Viol("S5 Git 잠금 또는 다른 정리 작업 중 삭제됨");
    }
    if next[STAMP] != 1 || next[FS] != 0 || next[RESULT] != ResultKind::Removed as i32 {
        return Outcome::Viol("R1 삭제 성공 상태의 제거 시각 또는 결과 불일치");
    }
    Outcome::State(*next)
}

fn check_preserve_postcondition(s: &WState, next: &WState) -> Outcome<WState> {
    if next[BRANCH] != 1 || next[HISTORY] != 1 {
        return Outcome::Viol("R2 보존 종료 시 브랜치 또는 세션 기록 손상");
    }
    if next[STAMP] != s[STAMP] {
        return Outcome::Viol("R1 보존 또는 거절 결과에 worktree_removed_at 이 기록됨");
    }
    if (s[OP] == Operation::Archive as i32 || s[OP] == Operation::Ttl as i32)
        && s[ORIGIN] != Origin::DeskCreated as i32
    {
        if next[RESULT] != ResultKind::SkippedExternal as i32 {
            return Outcome::Viol("A2 외부/불명 자동 처리 결과가 skipped_external 이 아님");
        }
        if next[FS] != s[FS] {
            return Outcome::Viol("A2 외부/불명 보존 중 폴더가 변경됨");
        }
    }
    Outcome::State(*next)
}

fn trans_retirement(s: &WState, c: &Cfg) -> Vec<Step<WState>> {
    let mut out = Vec::new();
    let push_env = |out: &mut Vec<Step<WState>>, label: String, t: WState| {
        out.push(Step {
            label,
            kind: StepKind::Env,
            target: if t[ORIGIN] == Origin::DeskCreated as i32
                && t[SOURCE] != Origin::DeskCreated as i32
            {
                Outcome::Viol("P1 실제 생성 사실 없이 desk_created 로 기록됨")
            } else {
                Outcome::State(t)
            },
        });
    };

    if s[PH] == Phase::Empty as i32 {
        let mut srv = *s;
        srv[PH] = Phase::Ready as i32;
        srv[SOURCE] = Origin::DeskCreated as i32;
        srv[ORIGIN] = Origin::DeskCreated as i32;
        srv[REG] = 1;
        srv[FS] = 1;
        srv[APPROVED] = 1;
        push_env(&mut out, "root:server_created".to_string(), srv);

        let mut ext = *s;
        ext[PH] = Phase::Ready as i32;
        ext[SOURCE] = Origin::External as i32;
        ext[ORIGIN] = if c.trust_registration {
            Origin::DeskCreated as i32
        } else {
            Origin::External as i32
        };
        ext[REG] = 1;
        ext[FS] = 1;
        ext[APPROVED] = 1;
        push_env(&mut out, "root:external_registered".to_string(), ext);

        let mut leg_fp = *s;
        leg_fp[PH] = Phase::Ready as i32;
        leg_fp[SOURCE] = Origin::Unknown as i32;
        leg_fp[ORIGIN] = Origin::Unknown as i32;
        leg_fp[REG] = 1;
        leg_fp[FS] = 1;
        leg_fp[APPROVED] = 1;
        push_env(&mut out, "root:legacy_unknown_with_fp".to_string(), leg_fp);

        let mut leg_no_fp = *s;
        leg_no_fp[PH] = Phase::Ready as i32;
        leg_no_fp[SOURCE] = Origin::Unknown as i32;
        leg_no_fp[ORIGIN] = Origin::Unknown as i32;
        leg_no_fp[REG] = 0;
        leg_no_fp[FS] = 1;
        leg_no_fp[APPROVED] = 1;
        push_env(&mut out, "root:legacy_unknown_no_fp".to_string(), leg_no_fp);

        let mut unapp = *s;
        unapp[PH] = Phase::Ready as i32;
        unapp[SOURCE] = Origin::DeskCreated as i32;
        unapp[ORIGIN] = Origin::DeskCreated as i32;
        unapp[REG] = 1;
        unapp[FS] = 1;
        unapp[APPROVED] = 0;
        push_env(&mut out, "root:unapproved_repo".to_string(), unapp);

        return out;
    }

    if s[PH] == Phase::Ready as i32 {
        let mut arch = *s;
        arch[PH] = Phase::Selected as i32;
        arch[OP] = Operation::Archive as i32;
        arch[ARCHIVED] = 1;
        push_env(&mut out, "archive_request".to_string(), arch);

        let ttl_origin_ok = c.ttl_drop_origin || s[ORIGIN] == Origin::DeskCreated as i32;
        let ttl_archive_values: &[i32] = if c.ttl_drop_archive { &[0, 1] } else { &[1] };
        let ttl_pr_values: &[i32] = if c.ttl_drop_pr { &[0, 1] } else { &[0] };
        if ttl_origin_ok {
            for &ar in ttl_archive_values {
                for &pr in ttl_pr_values {
                    let mut ttl = *s;
                    ttl[PH] = Phase::Selected as i32;
                    ttl[OP] = Operation::Ttl as i32;
                    ttl[ARCHIVED] = ar;
                    ttl[STALE] = 1;
                    ttl[OPEN_PR] = pr;
                    let target = if s[ORIGIN] != Origin::DeskCreated as i32 || ar != 1 || pr != 0 {
                        Outcome::Viol("T1 TTL 선택 조건(출처/보관/기한/열린 PR) 위반")
                    } else {
                        Outcome::State(ttl)
                    };
                    out.push(Step {
                        label: format!("ttl_tick(archived={ar},open_pr={pr})"),
                        kind: StepKind::Env,
                        target,
                    });
                }
            }
        }

        for owner in [0, 1] {
            for confirm in [0, 1] {
                for binding in [0, 1] {
                    let mut man = *s;
                    man[PH] = Phase::Selected as i32;
                    man[OP] = Operation::Manual as i32;
                    man[ARCHIVED] = 1;
                    man[OWNER] = owner;
                    man[CONFIRM] = confirm;
                    man[BINDING] = binding;
                    push_env(
                        &mut out,
                        format!(
                            "manual_request(owner={owner},confirm={confirm},binding={binding})"
                        ),
                        man,
                    );
                }
            }
        }
        return out;
    }

    if s[PH] == Phase::Selected as i32 || s[PH] == Phase::Claimed as i32 {
        if s[FS] == 1 {
            let mut sw = *s;
            sw[FS] = 2;
            push_env(&mut out, "swap_path(A->B)".to_string(), sw);
        }
        if s[FS] != 0 {
            let mut rm = *s;
            rm[FS] = 0;
            push_env(&mut out, "remove_outside".to_string(), rm);
        }
        if s[ARCHIVED] == 1 {
            let mut un = *s;
            un[ARCHIVED] = 0;
            push_env(&mut out, "restore_unarchive".to_string(), un);
        }
        for (idx, name) in [
            (ACTIVE, "active"),
            (TERMINAL, "terminal"),
            (DIRTY, "dirty"),
            (IGNORED, "ignored"),
            (LOCKED, "locked"),
        ] {
            if s[idx] == 0 {
                let mut hz = *s;
                hz[idx] = 1;
                push_env(&mut out, format!("hazard_on:{name}"), hz);
            }
        }
    }

    if s[PH] == Phase::Selected as i32 {
        let is_auto = s[OP] == Operation::Archive as i32 || s[OP] == Operation::Ttl as i32;
        if is_auto && !impl_auto_origin_ok(s, c) {
            let mut next = *s;
            next[PH] = Phase::Finished as i32;
            next[RESULT] = if c.preserve_report_kept {
                ResultKind::Kept as i32
            } else {
                ResultKind::SkippedExternal as i32
            };
            if c.stamp_preserved {
                next[STAMP] = 1;
            }
            out.push(Step {
                label: "preserve_external".to_string(),
                kind: StepKind::Prog,
                target: check_preserve_postcondition(s, &next),
            });
            return out;
        }

        if impl_can_claim(s, c) || c.loop_in_claimed {
            let mut next = *s;
            next[PH] = Phase::Claimed as i32;
            next[CLAIM_FP] = s[FS];
            out.push(Step {
                label: "claim".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(next),
            });
            return out;
        }

        let eligible_now = match s[OP] {
            x if x == Operation::Archive as i32 => true_auto_ok(s) && s[REG] == s[FS] && s[FS] != 0,
            x if x == Operation::Ttl as i32 => true_ttl_ok(s) && s[REG] == s[FS] && s[FS] != 0,
            x if x == Operation::Manual as i32 => {
                s[OWNER] == 1
                    && s[CONFIRM] == 1
                    && s[BINDING] == 1
                    && s[ARCHIVED] == 1
                    && s[REG] != 0
                    && s[REG] == s[FS]
                    && true_safe_ok(s)
            }
            _ => false,
        };
        if eligible_now {
            out.push(Step {
                label: "refuse_eligible".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("L2 적격 요청이 거부되어 제거되지 않음"),
            });
            return out;
        }

        let mut next = *s;
        next[PH] = Phase::Finished as i32;
        next[RESULT] = if s[OP] == Operation::Manual as i32 {
            ResultKind::Refused as i32
        } else {
            ResultKind::Kept as i32
        };
        out.push(Step {
            label: "refuse_before_claim".to_string(),
            kind: StepKind::Prog,
            target: check_preserve_postcondition(s, &next),
        });
        return out;
    }

    if s[PH] == Phase::Claimed as i32 {
        if c.stall_in_claimed {
            return out;
        }
        if c.loop_in_claimed && !impl_can_delete(s, c) {
            let mut back = *s;
            back[PH] = Phase::Selected as i32;
            back[CLAIM_FP] = 0;
            out.push(Step {
                label: "retry_claimed_loop".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(back),
            });
            return out;
        }

        if impl_can_delete(s, c) {
            let mut next = *s;
            next[PH] = Phase::Finished as i32;
            next[FS] = 0;
            next[STAMP] = 1;
            next[RESULT] = ResultKind::Removed as i32;
            if c.delete_branch && s[SOURCE] == Origin::External as i32 {
                next[BRANCH] = 0;
            }
            if c.drop_history {
                next[HISTORY] = 0;
            }
            out.push(Step {
                label: "delete_verified".to_string(),
                kind: StepKind::Prog,
                target: check_delete_precondition(s, &next),
            });
            return out;
        }

        let eligible_now = match s[OP] {
            x if x == Operation::Archive as i32 => true_auto_ok(s),
            x if x == Operation::Ttl as i32 => true_ttl_ok(s),
            x if x == Operation::Manual as i32 => true_manual_ok(s),
            _ => false,
        };
        if eligible_now {
            out.push(Step {
                label: "refuse_eligible_after_claim".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("L2 적격 확보 요청이 거부되어 제거되지 않음"),
            });
            return out;
        }

        let is_auto = s[OP] == Operation::Archive as i32 || s[OP] == Operation::Ttl as i32;
        if is_auto && s[ORIGIN] != Origin::DeskCreated as i32 {
            let mut next = *s;
            next[PH] = Phase::Finished as i32;
            next[RESULT] = if c.preserve_report_kept {
                ResultKind::Kept as i32
            } else {
                ResultKind::SkippedExternal as i32
            };
            if c.stamp_preserved {
                next[STAMP] = 1;
            }
            out.push(Step {
                label: "preserve_external_after_claim".to_string(),
                kind: StepKind::Prog,
                target: check_preserve_postcondition(s, &next),
            });
            return out;
        }

        let mut next = *s;
        next[PH] = Phase::Finished as i32;
        next[RESULT] = if s[OP] == Operation::Manual as i32 {
            ResultKind::Refused as i32
        } else {
            ResultKind::Kept as i32
        };
        out.push(Step {
            label: "refuse_after_claim".to_string(),
            kind: StepKind::Prog,
            target: check_preserve_postcondition(s, &next),
        });
    }

    out
}

fn sinks_retirement(s: &WState) -> Vec<&'static str> {
    if s[PH] == Phase::Selected as i32 || s[PH] == Phase::Claimed as i32 {
        vec!["L1"]
    } else {
        Vec::new()
    }
}

fn trans_ttl(s: &TtlState, c: &Cfg) -> Vec<Step<TtlState>> {
    let mut out = Vec::new();
    let [
        prefix_kind,
        prefix_count,
        target_archived,
        target_origin,
        selected,
        finished,
    ] = *s;

    if prefix_kind == -1 {
        for kind in 0..4 {
            for count in TTL_COUNTS {
                let mut t = *s;
                t[0] = kind;
                t[1] = count;
                out.push(Step {
                    label: format!("ttl_setup(kind={kind},prefix={count})"),
                    kind: StepKind::Env,
                    target: Outcome::State(t),
                });
            }
        }
        return out;
    }

    if finished == 0 && selected == 0 {
        let target_eligible = target_archived == 1 && target_origin == Origin::DeskCreated as i32;
        let starved = c.ttl_limit_first && prefix_count >= 200;
        if starved && target_eligible {
            out.push(Step {
                label: format!("ttl_limit_before_filter(prefix={prefix_count})"),
                kind: StepKind::Prog,
                target: Outcome::Viol("T2 부적격 선행 행 200개 이상으로 적격 후보가 누락됨"),
            });
        } else {
            let mut t = *s;
            t[4] = 1;
            t[5] = 1;
            out.push(Step {
                label: format!("ttl_filter_before_limit(prefix={prefix_count})"),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    out
}

fn sinks_ttl(s: &TtlState) -> Vec<&'static str> {
    if s[0] != -1 && s[5] == 0 {
        vec!["T2"]
    } else {
        Vec::new()
    }
}

fn check_case(
    name: &str,
    cfg: &Cfg,
    must: &[&str],
    never: &[&str],
    show: bool,
) -> (bool, BTreeSet<String>) {
    let prov = explore(
        INIT,
        cfg,
        show,
        trans_provenance,
        |_| Vec::new(),
        None::<fn(&WState) -> &'static str>,
        None::<fn(&WState) -> bool>,
    );
    let ret = explore(
        INIT,
        cfg,
        show,
        trans_retirement,
        sinks_retirement,
        Some(|_: &WState| "L3"),
        None::<fn(&WState) -> bool>,
    );
    let ttl = explore(
        TTL_INIT,
        cfg,
        show,
        trans_ttl,
        sinks_ttl,
        None::<fn(&TtlState) -> &'static str>,
        None::<fn(&TtlState) -> bool>,
    );

    let mut got: BTreeSet<String> = BTreeSet::new();
    for k in found(&prov) {
        got.insert(k);
    }
    for k in found(&ret) {
        got.insert(k);
    }
    for k in found(&ttl) {
        got.insert(k);
    }

    let expect_clean = must.is_empty();
    let mut ok = true;
    if expect_clean {
        ok &= report(
            &format!("{name} [provenance]"),
            &prov,
            &FIELDS,
            true,
            Some(&["P1", "P2", "R2"]),
            show,
        );
        ok &= report(
            &format!("{name} [retirement]"),
            &ret,
            &FIELDS,
            true,
            Some(&[
                "P1", "A1", "A2", "F1", "T1", "M1", "S1", "S2", "S3", "S4", "S5", "S6", "R1", "R2",
                "L1", "L2", "L3",
            ]),
            show,
        );
        ok &= report(
            &format!("{name} [ttl_order]"),
            &ttl,
            &TTL_FIELDS,
            true,
            Some(&["T2"]),
            show,
        );

        let clean_auto = ret.state_table.iter().any(|s| {
            s[PH] == Phase::Finished as i32
                && s[OP] == Operation::Archive as i32
                && s[SOURCE] == Origin::DeskCreated as i32
                && s[RESULT] == ResultKind::Removed as i32
                && s[STAMP] == 1
        });
        let clean_ttl = ret.state_table.iter().any(|s| {
            s[PH] == Phase::Finished as i32
                && s[OP] == Operation::Ttl as i32
                && s[SOURCE] == Origin::DeskCreated as i32
                && s[RESULT] == ResultKind::Removed as i32
                && s[STAMP] == 1
        });
        let ext_preserve = ret.state_table.iter().any(|s| {
            s[PH] == Phase::Finished as i32
                && s[OP] == Operation::Archive as i32
                && s[SOURCE] == Origin::External as i32
                && s[RESULT] == ResultKind::SkippedExternal as i32
                && s[FS] == 1
                && s[STAMP] == 0
        });
        let manual_ok = ret.state_table.iter().any(|s| {
            s[PH] == Phase::Finished as i32
                && s[OP] == Operation::Manual as i32
                && s[SOURCE] == Origin::External as i32
                && s[RESULT] == ResultKind::Removed as i32
                && s[STAMP] == 1
                && s[BRANCH] == 1
                && s[HISTORY] == 1
        });
        let reach_ok = clean_auto && clean_ttl && ext_preserve && manual_ok;
        println!(
            "    도달 가능성: clean_auto={} clean_ttl={} ext_preserve={} manual_ok={}",
            clean_auto, clean_ttl, ext_preserve, manual_ok
        );
        ok &= reach_ok;
    } else {
        let missing: Vec<&str> = must.iter().copied().filter(|m| !got.contains(*m)).collect();
        let forbidden: Vec<&str> = never.iter().copied().filter(|m| got.contains(*m)).collect();
        let good = missing.is_empty() && forbidden.is_empty();
        let pad = 54usize.saturating_sub(name.chars().count());
        let spaces = " ".repeat(pad);
        let summary = if got.is_empty() {
            "반례 0".to_string()
        } else {
            format!(
                "반례: {}",
                got.iter().cloned().collect::<Vec<_>>().join(", ")
            )
        };
        println!(
            "{name}{spaces} 상태 {:>6}  전이 {:>7}  {summary}",
            prov.states + ret.states + ttl.states,
            prov.transitions + ret.transitions + ttl.transitions
        );
        if !good {
            if !missing.is_empty() {
                println!("    !! 놓친 성질: {}", missing.join(", "));
            }
            if !forbidden.is_empty() {
                println!("    !! 예상 외 반례: {}", forbidden.join(", "));
            }
        }
        if show && good {
            for (tag, res) in [("provenance", &prov), ("retirement", &ret)] {
                if let Some((what, sid, lab)) = res.viol.values().next() {
                    println!("    [{tag}] 위반: {what}");
                    let mut steps = af_design_model::trace(&res.parent, *sid);
                    steps.push(lab.clone());
                    for (i, st) in steps.iter().enumerate() {
                        println!("      {:>2}. {st}", i + 1);
                    }
                    break;
                }
                if let Some((k, &(_, sid))) = res.bad.iter().next() {
                    println!("    [{tag}] {k} 위반: 진행 정지");
                    let steps = af_design_model::trace(&res.parent, sid);
                    for (i, st) in steps.iter().enumerate() {
                        println!("      {:>2}. {st}", i + 1);
                    }
                    break;
                }
            }
            if let Some((what, sid, lab)) = ttl.viol.values().next() {
                println!("    [ttl_order] 위반: {what}");
                let mut steps = af_design_model::trace(&ttl.parent, *sid);
                steps.push(lab.clone());
                for (i, st) in steps.iter().enumerate() {
                    println!("      {:>2}. {st}", i + 1);
                }
            }
        }
        ok &= good;
    }

    (ok, got)
}

fn main() -> ExitCode {
    let show = std::env::args().any(|a| a == "--trace");
    println!("== 워크트리 생성 출처·자동 정리·수동 삭제 모델 (B2, #2324) ==");

    let base = Cfg::default();
    let (mut ok, _) = check_case("설계(모든 가드 켬)", &base, &[], &[], show);
    let mut killed: BTreeSet<String> = BTreeSet::new();

    let muts: Vec<(Cfg, &str, &[&str], &[&str])> = vec![
        (
            Cfg {
                trust_registration: true,
                ..base
            },
            "trust_registration 외부 등록을 생성 증거로 오인",
            &["P1"],
            &[],
        ),
        (
            Cfg {
                fork_inherit_origin: true,
                ..base
            },
            "fork_inherit_origin 포크가 부모 생성 출처를 상속",
            &["P2"],
            &[],
        ),
        (
            Cfg {
                reregister_promote_origin: true,
                ..base
            },
            "reregister_promote_origin 재등록이 생성 출처를 승격",
            &["P2"],
            &[],
        ),
        (
            Cfg {
                migrate_promote_origin: true,
                ..base
            },
            "migrate_promote_origin 기존 행 이관이 desk_created 로 승격",
            &["P2"],
            &[],
        ),
        (
            Cfg {
                drop_identity: true,
                ..base
            },
            "drop_identity 등록/확보/현재 지문 검사 제거",
            &["F1"],
            &[],
        ),
        (
            Cfg {
                auto_drop_origin: true,
                ..base
            },
            "auto_drop_origin 자동 삭제에서 출처 검사 제거",
            &["A1"],
            &[],
        ),
        (
            Cfg {
                auto_drop_archive: true,
                ..base
            },
            "auto_drop_archive 자동 삭제에서 보관 조건 제거",
            &["A1"],
            &[],
        ),
        (
            Cfg {
                preserve_report_kept: true,
                ..base
            },
            "preserve_report_kept 외부 보존 결과를 skipped_external 로 반환하지 않음",
            &["A2"],
            &[],
        ),
        (
            Cfg {
                ttl_drop_origin: true,
                ..base
            },
            "ttl_drop_origin TTL 후보에서 출처 검사 제거",
            &["T1"],
            &[],
        ),
        (
            Cfg {
                ttl_drop_archive: true,
                ..base
            },
            "ttl_drop_archive TTL 후보에서 보관 조건 제거",
            &["T1"],
            &[],
        ),
        (
            Cfg {
                ttl_drop_pr: true,
                ..base
            },
            "ttl_drop_pr TTL 후보에서 열린 PR 제외 제거",
            &["T1"],
            &[],
        ),
        (
            Cfg {
                ttl_limit_first: true,
                ..base
            },
            "ttl_limit_first 자격 필터 전에 LIMIT 200 적용",
            &["T2"],
            &[],
        ),
        (
            Cfg {
                manual_drop_active: true,
                ..base
            },
            "manual_drop_active 수동 삭제에서 활성 세션 검사 제거",
            &["S1"],
            &[],
        ),
        (
            Cfg {
                manual_drop_terminal: true,
                ..base
            },
            "manual_drop_terminal 수동 삭제에서 열린 터미널 검사 제거",
            &["S2"],
            &[],
        ),
        (
            Cfg {
                manual_drop_dirty: true,
                ..base
            },
            "manual_drop_dirty 수동 삭제에서 수정/미추적 파일 검사 제거",
            &["S3"],
            &[],
        ),
        (
            Cfg {
                manual_drop_ignored: true,
                ..base
            },
            "manual_drop_ignored 수동 삭제에서 ignored 파일 검사 제거",
            &["S4"],
            &[],
        ),
        (
            Cfg {
                manual_drop_lock: true,
                ..base
            },
            "manual_drop_lock 수동 삭제에서 Git 잠금 검사 제거",
            &["S5"],
            &[],
        ),
        (
            Cfg {
                drop_approved: true,
                ..base
            },
            "drop_approved 비승인 저장소 검사 제거",
            &["S6"],
            &[],
        ),
        (
            Cfg {
                manual_drop_binding: true,
                ..base
            },
            "manual_drop_binding 수동 삭제 확인값/결속 검사 제거",
            &["M1"],
            &[],
        ),
        (
            Cfg {
                manual_drop_owner: true,
                ..base
            },
            "manual_drop_owner 수동 삭제 소유자 검사 제거",
            &["M1"],
            &[],
        ),
        (
            Cfg {
                manual_drop_confirm: true,
                ..base
            },
            "manual_drop_confirm 수동 삭제 명시 확인 검사 제거",
            &["M1"],
            &[],
        ),
        (
            Cfg {
                delete_branch: true,
                ..base
            },
            "delete_branch 외부 워크트리 수동 삭제 시 브랜치 삭제",
            &["R2"],
            &[],
        ),
        (
            Cfg {
                drop_history: true,
                ..base
            },
            "drop_history 삭제 시 세션 기록 손상",
            &["R2"],
            &[],
        ),
        (
            Cfg {
                stamp_preserved: true,
                ..base
            },
            "stamp_preserved 보존 결과에 worktree_removed_at 기록",
            &["R1"],
            &[],
        ),
        (
            Cfg {
                stall_in_claimed: true,
                ..base
            },
            "stall_in_claimed 권한 확보 상태에서 진행 정지",
            &["L1"],
            &[],
        ),
        (
            Cfg {
                skip_eligible_delete: true,
                ..base
            },
            "skip_eligible_delete 적격 요청을 삭제하지 않고 거부",
            &["L2"],
            &[],
        ),
        (
            Cfg {
                loop_in_claimed: true,
                ..base
            },
            "loop_in_claimed 부적격 요청이 확보와 선택을 순환",
            &["순환(L3)"],
            &[],
        ),
    ];

    let mut n = 0;
    for (cfg, name, must, never) in &muts {
        let (good, got) = check_case(name, cfg, must, never, show);
        if good {
            n += 1;
        }
        ok &= good;
        killed.extend(got);
    }

    println!("변이 검출: {n} / {}", muts.len());
    let unkilled: Vec<&str> = PROPS
        .iter()
        .copied()
        .filter(|p| !killed.contains(*p) && !(*p == "L3" && killed.contains("순환(L3)")))
        .collect();
    println!(
        "변이로 반례가 확인된 성질: {} / {}",
        PROPS.len() - unkilled.len(),
        PROPS.len()
    );
    if !unkilled.is_empty() {
        println!(
            "    !! 반례가 나온 변이가 없는 성질: {}",
            unkilled.join(", ")
        );
        ok = false;
    }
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
