use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const AP: usize = 0;
const BND: usize = 1;
const AC: usize = 2;
const DL: usize = 3;
const PH: usize = 4;
const RID: usize = 5;
const RS: usize = 6;
const SRV: usize = 7;
const ES: usize = 8;
const EPG: usize = 9;
const HID: usize = 10;
const AFS: usize = 11;
const AFN: usize = 12;
const RRUN: usize = 13;
const KNOWN: usize = 14;
const BD: usize = 15;
const RD: usize = 16;
const TP: usize = 17;
const OV: usize = 18;
const OC: usize = 19;
const RH: usize = 20;
const DS: usize = 21;
const FRSN: usize = 22;
const ABT: usize = 23;
const SA: usize = 24;
const RTRY: usize = 25;
const ESB: usize = 26;
const EPB: usize = 27;
const HSB: usize = 28;
const PEB: usize = 29;
const TCHG: usize = 30;
const AL: usize = 31;

const N: usize = 32;

const AP_PENDING: i32 = 1;
const AP_APPROVED: i32 = 2;
const AP_CONSUMED: i32 = 3;
const AP_VOID: i32 = 4;

const D_NONE: i32 = 0;
const D_PENDING: i32 = 1;
const D_RUNNING: i32 = 2;
const D_NEEDS_YOU: i32 = 3;
const D_DONE: i32 = 4;
const D_FAILED: i32 = 5;
const D_CANCELLED: i32 = 6;

const PH_CAS: i32 = 0;
const PH_PERSIST: i32 = 1;
const PH_START: i32 = 2;
const PH_CALL: i32 = 3;
const PH_RECORD: i32 = 4;
const PH_POLL: i32 = 5;

const AF_NONE: i32 = 0;
const AF_LIVE: i32 = 1;
const AF_DONE: i32 = 2;
const AF_ABORTED: i32 = 3;
const AF_FAILED: i32 = 4;

const COND_TRUE: i32 = 1;
const COND_FALSE: i32 = 2;

const TP_NONE: i32 = 0;
const TP_LOCKFILE: i32 = 1;
const TP_PROTECTED: i32 = 2;

const OV_NONE: i32 = 0;
const OV_GRANTED: i32 = 1;
const OV_CONSUMED: i32 = 2;

const FR_ESTOP: i32 = 1;
const FR_HOST: i32 = 2;
const FR_REFUSED: i32 = 3;
const FR_UNKNOWN: i32 = 4;
const FR_TAMPER: i32 = 5;
const FR_COND: i32 = 6;
const FR_AFFAIL: i32 = 7;

const ABT_SENT: i32 = 1;
const ABT_FAILED: i32 = 2;

const F_DEL: [&str; N] = [
    "ap", "bnd", "ac", "dl", "ph", "rid", "rs", "srv", "es", "epg", "hid", "afs", "afn", "rrun",
    "known", "bd", "rd", "tp", "ov", "oc", "rh", "ds", "frsn", "abt", "sa", "rtry", "esb", "epb",
    "hsb", "peb", "tchg", "al",
];

type DState = [i32; N];

const INIT_DEL: DState = [
    AP_PENDING, 0, 0, D_NONE, PH_CAS, 0, 0, 0, 0, 0, 0, AF_NONE, 0, 0, 0, 0, 0, TP_NONE, OV_NONE,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

#[derive(Clone, Copy, Default)]
struct DelCfg {
    literal_contract: bool,
    drop_cond_board: bool,
    drop_cond_run_done: bool,
    drop_cond_tamper: bool,
    done_without_run_done_hash: bool,
    approval_reuse: bool,
    separate_cas_and_persist: bool,
    skip_binding_check: bool,
    mismatch_unrecorded: bool,
    mark_after_start: bool,
    submit_without_approval: bool,
    submit_after_estop: bool,
    submit_without_host_id: bool,
    fail_claims_not_called: bool,
    no_request_id_persist: bool,
    fresh_request_id_on_retry: bool,
    reseal_terminal: bool,
    overwrite_terminal: bool,
    estop_aborts_af: bool,
    poll_ignores_estop: bool,
    poller_ignores_condition_false: bool,
    cancel_abort_unrecorded: bool,
    override_any_rule: bool,
    reuse_consumed_exception: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    Plain,
    Human,
    Poll,
}

fn is_terminal(d: i32) -> bool {
    d == D_DONE || d == D_FAILED || d == D_CANCELLED
}

fn invariants(s: &DState) -> Vec<&'static str> {
    let mut out = Vec::new();
    if s[DL] == D_DONE && (s[AFS] != AF_DONE || s[BD] != COND_TRUE || s[RD] != COND_TRUE) {
        out.push("V1 DONE_VERIFIED인데 조건 1·2 또는 af run done 중 하나가 거짓이다");
    }
    if s[DL] == D_DONE && s[RH] != 1 {
        out.push("V2 DONE_VERIFIED인데 run.done 줄 해시가 영수증에 없다");
    }
    let exception_ok = s[TP] == TP_LOCKFILE && s[OV] == OV_CONSUMED && s[OC] == 1;
    if (s[DL] == D_DONE && s[TP] != TP_NONE && !exception_ok)
        || s[OC] > 1
        || (s[OV] != OV_NONE && s[TP] != TP_LOCKFILE)
    {
        out.push("T1 변조가 있는데 완료됐거나 소유자 예외가 lockfile 규칙 밖이거나 두 번 소비됐다");
    }
    if s[AC] > 1
        || ((s[DL] != D_NONE || s[AFN] != 0)
            && s[AL] == 0
            && !(s[AP] == AP_CONSUMED && s[BND] == 1))
    {
        out.push("A1 승인이 두 번 소비됐거나, 정책이 Ask인데 소비·결속 없이 위임이 제출됐다");
    }
    if s[AFN] > 1 {
        out.push("S1 같은 (botRunId, stepId)에 af run이 둘 이상이다");
    }
    if s[RRUN] != 0 && s[RID] != 1 {
        out.push("P1 request-id를 영속하기 전에 af start가 나갔다");
    }
    if s[RRUN] != 0 && s[SA] != 1 {
        out.push("P2 start-attempted 표지를 영속하기 전에 af start가 나갔다");
    }
    if s[ESB] != 0 {
        out.push("E1 estop이 켜진 채 af start가 나갔다");
    }
    if s[EPB] != 0 {
        out.push("E3 승인 소비 뒤 estop이 켜졌다 꺼진(epoch가 바뀐) 위임이 af start를 냈다");
    }
    if s[PEB] != 0 {
        out.push("E4 estop 중에 위임 폴링·종결이 일어났다");
    }
    if s[HSB] != 0 {
        out.push("H1 호스트 id 없이 af start가 나갔다");
    }
    if s[TCHG] != 0 {
        out.push("R1 끝 상태가 바뀌었다");
    }
    if s[DS] > 1 || (s[DL] == D_DONE && s[DS] != 1) {
        out.push("R2 영수증이 정확히 한 번 봉인되지 않았다");
    }
    if is_terminal(s[DL]) && s[AFS] == AF_LIVE && s[ABT] != ABT_FAILED && s[FRSN] != FR_UNKNOWN {
        out.push("O1 위임 행은 끝 상태인데 af run이 살아 있고 중단 시도도 기록도 없다");
    }
    if s[DL] == D_FAILED
        && (s[FRSN] == FR_HOST || s[FRSN] == FR_REFUSED || s[FRSN] == FR_ESTOP)
        && s[AFN] > 0
    {
        out.push("O2 af start를 부르지 않았다는 실패 사유인데 af run이 있다");
    }
    out
}

fn trans_del(s: &DState, c: &DelCfg) -> Vec<Step<DState>> {
    let mut o: Vec<Step<DState>> = Vec::new();

    for msg in invariants(s) {
        o.push(Step {
            label: "불변식 검사".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(msg),
        });
    }

    let mut push = |label: String, kind: StepKind, mut t: DState, tag: Tag| {
        if is_terminal(s[DL]) && t[DL] != s[DL] {
            t[TCHG] = 1;
        }
        if tag == Tag::Poll && s[ES] == 1 {
            t[PEB] = 1;
        }
        if s[AFS] == AF_LIVE && t[AFS] == AF_ABORTED && tag != Tag::Human {
            o.push(Step {
                label: label.clone(),
                kind,
                target: Outcome::Viol("E2 사람이 아닌 경로가 진행 중인 af run에 중단을 보냈다"),
            });
        }
        o.push(Step {
            label,
            kind,
            target: Outcome::State(t),
        });
    };

    let up = s[SRV] == 0;

    if s[AP] == AP_PENDING {
        let mut t = *s;
        t[AP] = AP_APPROVED;
        t[BND] = 1;
        push(
            "E:사용자가 이 위임에 결속된 승인".to_string(),
            StepKind::Env,
            t,
            Tag::Plain,
        );
        let mut t = *s;
        t[AP] = AP_APPROVED;
        t[BND] = 0;
        push(
            "E:사용자가 다른 run·step·payload·epoch에 결속된 승인".to_string(),
            StepKind::Env,
            t,
            Tag::Plain,
        );
        let mut t = *s;
        t[AP] = AP_VOID;
        push("E:사용자가 거절".to_string(), StepKind::Env, t, Tag::Plain);
    }

    if s[AL] == 0 && s[AP] == AP_PENDING && s[DL] == D_NONE && s[PH] == PH_CAS {
        let mut t = *s;
        t[AL] = 1;
        push(
            "E:정책 평가 결과가 Allow(승인 불필요)".to_string(),
            StepKind::Env,
            t,
            Tag::Plain,
        );
    }

    if s[ES] == 0 {
        let mut t = *s;
        t[ES] = 1;
        if s[AP] == AP_CONSUMED || s[DL] != D_NONE {
            t[EPG] = 1;
        }
        if c.estop_aborts_af && s[AFS] == AF_LIVE {
            t[AFS] = AF_ABORTED;
            t[ABT] = ABT_SENT;
        }
        push("E:estop 켬".to_string(), StepKind::Env, t, Tag::Plain);
    } else {
        let mut t = *s;
        t[ES] = 0;
        push("E:estop 끔".to_string(), StepKind::Env, t, Tag::Plain);
    }

    let mut t = *s;
    t[HID] = 1 - s[HID];
    push(
        "E:호스트 id 가용성 바뀜".to_string(),
        StepKind::Env,
        t,
        Tag::Plain,
    );

    if up {
        let mut t = *s;
        t[SRV] = 1;
        push("E:서버 죽음".to_string(), StepKind::Env, t, Tag::Plain);
    } else {
        let mut t = *s;
        t[SRV] = 0;
        t[RS] = 1;
        t[PH] = if s[DL] == D_NONE {
            PH_CAS
        } else if s[DL] == D_PENDING {
            PH_START
        } else {
            PH_POLL
        };
        push("E:서버 재기동".to_string(), StepKind::Env, t, Tag::Plain);
    }

    if s[AFS] == AF_LIVE {
        for bd in [COND_TRUE, COND_FALSE] {
            for rd in [COND_TRUE, COND_FALSE] {
                let mut t = *s;
                t[AFS] = AF_DONE;
                t[BD] = bd;
                t[RD] = rd;
                push(
                    format!(
                        "E:af run 완료(조건1 {}, 조건2 {})",
                        if bd == COND_TRUE {
                            "참"
                        } else {
                            "영구 거짓"
                        },
                        if rd == COND_TRUE {
                            "참"
                        } else {
                            "영구 거짓"
                        }
                    ),
                    StepKind::Env,
                    t,
                    Tag::Plain,
                );
            }
        }
        let mut t = *s;
        t[AFS] = AF_FAILED;
        push("E:af run 실패".to_string(), StepKind::Env, t, Tag::Plain);
        let mut t = *s;
        t[AFS] = AF_ABORTED;
        push(
            "E:사람이 af abort".to_string(),
            StepKind::Env,
            t,
            Tag::Human,
        );
        if s[TP] == TP_NONE {
            let mut t = *s;
            t[TP] = TP_LOCKFILE;
            push(
                "E:워커가 lockfile 규칙을 어김".to_string(),
                StepKind::Env,
                t,
                Tag::Plain,
            );
            let mut t = *s;
            t[TP] = TP_PROTECTED;
            push(
                "E:워커가 보호 규칙을 어김".to_string(),
                StepKind::Env,
                t,
                Tag::Plain,
            );
        }
    }

    if up && s[DL] == D_NEEDS_YOU && s[OV] == OV_NONE {
        let eligible = s[TP] == TP_LOCKFILE || (c.override_any_rule && s[TP] == TP_PROTECTED);
        if eligible {
            let mut t = *s;
            t[OV] = OV_GRANTED;
            push(
                "E:소유자가 예외 승인".to_string(),
                StepKind::Env,
                t,
                Tag::Plain,
            );
        }
    }

    if up && (s[DL] == D_RUNNING || s[DL] == D_NEEDS_YOU) {
        let mut t = *s;
        t[DL] = D_CANCELLED;
        if s[AFS] == AF_LIVE {
            let mut ok = t;
            ok[AFS] = AF_ABORTED;
            ok[ABT] = ABT_SENT;
            push(
                "E:사용자 취소, af abort 성공".to_string(),
                StepKind::Env,
                ok,
                Tag::Human,
            );
            let mut failed = t;
            failed[ABT] = if c.cancel_abort_unrecorded {
                0
            } else {
                ABT_FAILED
            };
            push(
                "E:사용자 취소, af abort 실패".to_string(),
                StepKind::Env,
                failed,
                Tag::Human,
            );
        } else {
            push("E:사용자 취소".to_string(), StepKind::Env, t, Tag::Human);
        }
    }

    let once_guard = |ap: i32| ap == AP_APPROVED || (c.approval_reuse && ap == AP_CONSUMED);
    let cas_usable = if c.submit_without_approval {
        true
    } else {
        once_guard(s[AP]) && (s[BND] == 1 || c.skip_binding_check)
    };
    let split = c.separate_cas_and_persist;

    if up && s[ES] == 0 && s[AC] == 1 && s[DL] != D_NONE && once_guard(s[AP]) {
        let mut t = *s;
        t[AC] = 2;
        push(
            "E:다른 소비자가 같은 승인을 다시 소비".to_string(),
            StepKind::Env,
            t,
            Tag::Plain,
        );
    }

    if up
        && s[PH] == PH_CAS
        && s[DL] == D_NONE
        && s[ES] == 0
        && s[AP] == AP_APPROVED
        && s[BND] == 0
        && s[AL] == 0
        && !c.skip_binding_check
        && !c.mismatch_unrecorded
        && !c.submit_without_approval
    {
        let mut t = *s;
        t[AP] = AP_VOID;
        push(
            "P:승인 결속 불일치 → 거절 기록".to_string(),
            StepKind::Prog,
            t,
            Tag::Plain,
        );
    }

    if up && s[PH] == PH_CAS && s[DL] == D_NONE && s[ES] == 0 && cas_usable {
        let mut t = *s;
        if !c.submit_without_approval {
            t[AP] = AP_CONSUMED;
            t[AC] = (s[AC] + 1).min(2);
        }
        if split {
            t[PH] = PH_PERSIST;
            push(
                "P:승인 CAS 소비(별도 트랜잭션)".to_string(),
                StepKind::Prog,
                t,
                Tag::Plain,
            );
        } else {
            t[DL] = D_PENDING;
            t[RID] = if c.no_request_id_persist { 0 } else { 1 };
            t[PH] = PH_START;
            push(
                "P:승인 CAS 소비 + 위임 행 + request-id 영속(한 트랜잭션)".to_string(),
                StepKind::Prog,
                t,
                Tag::Plain,
            );
        }
    }

    if up && s[PH] == PH_CAS && s[DL] == D_NONE && s[ES] == 0 && s[AL] == 1 {
        let mut t = *s;
        t[DL] = D_PENDING;
        t[RID] = if c.no_request_id_persist { 0 } else { 1 };
        t[PH] = PH_START;
        push(
            "P:정책 Allow → 승인 없이 위임 행 + request-id 영속".to_string(),
            StepKind::Prog,
            t,
            Tag::Plain,
        );
    }

    if up && s[PH] == PH_PERSIST && s[DL] == D_NONE && s[ES] == 0 {
        let mut t = *s;
        t[DL] = D_PENDING;
        t[RID] = if c.no_request_id_persist { 0 } else { 1 };
        t[PH] = PH_START;
        push(
            "P:위임 행과 request-id 영속".to_string(),
            StepKind::Prog,
            t,
            Tag::Plain,
        );
    }

    if up && s[PH] == PH_START && s[DL] == D_PENDING {
        let mut t = *s;
        t[RTRY] = s[SA];
        if !c.mark_after_start {
            t[SA] = 1;
        }
        t[PH] = PH_CALL;
        push(
            "P:start-attempted 표지 영속".to_string(),
            StepKind::Prog,
            t,
            Tag::Plain,
        );
    }

    if up && s[PH] == PH_CALL && s[DL] == D_PENDING {
        let fail_not_called = |reason_clean: i32| {
            let mut t = *s;
            t[DL] = D_FAILED;
            t[FRSN] = if s[RTRY] == 0 {
                reason_clean
            } else {
                FR_UNKNOWN
            };
            t[PH] = PH_POLL;
            t
        };
        let estop_block = s[ES] == 1 && !c.submit_after_estop;
        let epoch_block = s[EPG] == 1 && !c.literal_contract && !c.submit_after_estop;
        if estop_block || epoch_block {
            push(
                "P:estop 재확인 → 실패".to_string(),
                StepKind::Prog,
                fail_not_called(FR_ESTOP),
                Tag::Plain,
            );
        } else if s[HID] == 1 && !c.submit_without_host_id {
            let mut t = fail_not_called(FR_HOST);
            if c.fail_claims_not_called {
                t[FRSN] = FR_HOST;
            }
            push(
                "P:호스트 id 없음 → af start 안 부르고 실패".to_string(),
                StepKind::Prog,
                t,
                Tag::Plain,
            );
        } else {
            let id_bit = if c.fresh_request_id_on_retry && s[RS] == 1 {
                2
            } else {
                1
            };
            let mut flagged = *s;
            if s[ES] == 1 {
                flagged[ESB] = 1;
            }
            if s[EPG] == 1 {
                flagged[EPB] = 1;
            }
            if s[HID] == 1 {
                flagged[HSB] = 1;
            }
            let created = |base: &DState| {
                let mut t = *base;
                if t[RRUN] & id_bit == 0 {
                    t[RRUN] |= id_bit;
                    t[AFN] = (t[AFN] + 1).min(2);
                    t[AFS] = AF_LIVE;
                }
                t
            };
            let mut ok = created(&flagged);
            ok[PH] = PH_RECORD;
            push(
                "P:af start 성공".to_string(),
                StepKind::Prog,
                ok,
                Tag::Plain,
            );

            let mut refused = flagged;
            refused[DL] = D_FAILED;
            refused[FRSN] = if s[RTRY] == 0 { FR_REFUSED } else { FR_UNKNOWN };
            refused[PH] = PH_POLL;
            push(
                "P:af start 거절(busy·declined) → 실패".to_string(),
                StepKind::Prog,
                refused,
                Tag::Plain,
            );

            let mut timed = created(&flagged);
            timed[DL] = D_FAILED;
            timed[FRSN] = FR_UNKNOWN;
            timed[PH] = PH_POLL;
            push(
                "P:af start 시간 초과(run은 만들어졌을 수 있음) → 실패".to_string(),
                StepKind::Prog,
                timed,
                Tag::Plain,
            );
        }
    }

    if up && s[PH] == PH_RECORD && s[DL] == D_PENDING {
        let mut t = *s;
        t[DL] = D_RUNNING;
        t[KNOWN] = 1;
        t[SA] = 1;
        t[PH] = PH_POLL;
        push(
            "P:af run id 기록, RUNNING".to_string(),
            StepKind::Prog,
            t,
            Tag::Plain,
        );
    }

    let polling = up && (s[ES] == 0 || c.poll_ignores_estop) && s[PH] == PH_POLL && s[KNOWN] == 1;
    let pollable = s[DL] == D_RUNNING
        || s[DL] == D_NEEDS_YOU
        || (c.reseal_terminal && s[DL] == D_DONE)
        || (c.overwrite_terminal && (s[DL] == D_FAILED || s[DL] == D_CANCELLED));

    if polling && pollable {
        let mut finish = |label: &str, dl: i32, frsn: i32| {
            if s[DL] != dl {
                let mut t = *s;
                t[DL] = dl;
                if frsn != 0 {
                    t[FRSN] = frsn;
                }
                push(label.to_string(), StepKind::Prog, t, Tag::Poll);
            }
        };
        if s[AFS] == AF_ABORTED {
            finish("P:폴링: af run 중단됨 → CANCELLED", D_CANCELLED, 0);
        }
        if s[AFS] == AF_FAILED {
            finish("P:폴링: af run 실패 → FAILED", D_FAILED, FR_AFFAIL);
        }
        if s[AFS] == AF_DONE {
            let tamper_active = !c.drop_cond_tamper
                && (s[TP] == TP_LOCKFILE || (c.override_any_rule && s[TP] == TP_PROTECTED));
            let cond_false = (s[BD] == COND_FALSE && !c.drop_cond_board)
                || (s[RD] == COND_FALSE && !c.drop_cond_run_done);
            let conds_ok = (s[BD] == COND_TRUE || c.drop_cond_board)
                && (s[RD] == COND_TRUE || c.drop_cond_run_done);
            if s[TP] == TP_PROTECTED && !c.drop_cond_tamper && !c.override_any_rule {
                finish("P:폴링: 변조 규칙 위반 → FAILED", D_FAILED, FR_TAMPER);
            } else if cond_false && !c.poller_ignores_condition_false {
                finish("P:폴링: 조건이 영구 거짓 → FAILED", D_FAILED, FR_COND);
            } else if !cond_false && tamper_active && s[OV] == OV_NONE {
                finish("P:폴링: 소유자 예외 대기", D_NEEDS_YOU, 0);
            } else if !cond_false {
                let mut sealed = false;
                if tamper_active
                    && (s[OV] == OV_GRANTED || (c.reuse_consumed_exception && s[OV] == OV_CONSUMED))
                {
                    let mut t = *s;
                    t[OV] = OV_CONSUMED;
                    t[OC] = (s[OC] + 1).min(2);
                    push(
                        "P:소유자 예외 CAS 소비".to_string(),
                        StepKind::Prog,
                        t,
                        Tag::Poll,
                    );
                }
                if !tamper_active || s[OV] == OV_CONSUMED {
                    sealed = conds_ok;
                }
                if sealed {
                    let mut t = *s;
                    t[DL] = D_DONE;
                    t[DS] = (s[DS] + 1).min(2);
                    t[RH] = if c.done_without_run_done_hash || s[RD] != COND_TRUE {
                        0
                    } else {
                        1
                    };
                    push(
                        "P:세 조건 확인 → DONE_VERIFIED 봉인".to_string(),
                        StepKind::Prog,
                        t,
                        Tag::Poll,
                    );
                }
            }
        }
    }

    o
}

fn sinks_del(s: &DState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    let waiting_owner = s[DL] == D_NEEDS_YOU && s[OV] == OV_NONE;
    let waiting_decision = s[DL] == D_NONE && (s[AP] == AP_PENDING || s[AP] == AP_VOID);
    if s[SRV] == 0
        && s[ES] == 0
        && !is_terminal(s[DL])
        && !waiting_owner
        && !waiting_decision
        && s[AFS] != AF_LIVE
    {
        bad.push("L1");
    }
    bad
}

fn check_del(
    name: &str,
    cfg: &DelCfg,
    must: &[&str],
    never: &[&str],
    show: bool,
) -> (bool, BTreeSet<String>) {
    let res = explore(
        INIT_DEL,
        cfg,
        show,
        trans_del,
        sinks_del,
        None::<fn(&DState) -> &'static str>,
        None::<fn(&DState) -> bool>,
    );
    let ok = report(name, &res, &F_DEL, must.is_empty(), None, show);
    let got: BTreeSet<String> = found(&res)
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
    (ok && missing.is_empty() && extra.is_empty(), got)
}

const PROPS: [&str; 17] = [
    "V1", "V2", "T1", "A1", "S1", "P1", "P2", "E1", "E2", "E3", "E4", "H1", "R1", "R2", "L1", "O1",
    "O2",
];

fn main() -> ExitCode {
    let show = std::env::args().any(|a| a == "--trace");
    let mut ok = true;
    let mut killed: BTreeSet<String> = BTreeSet::new();
    println!("== 모델 16: 위임 종결(승인 소비, request-id, estop, 세 조건, 영수증 봉인) ==");
    let d = DelCfg::default;
    ok &= check_del("설계(estop epoch 비교 포함)", &d(), &[], &[], show).0;
    println!(
        "-- 설계 발견: 계약 문구 그대로(estop은 깃발만 재확인)는 E3 반례가 나온다(design-change 에스컬레이션)"
    );
    let (good, got) = check_del(
        "계약 문구 그대로(epoch 비교 없음)",
        &DelCfg {
            literal_contract: true,
            ..d()
        },
        &["E3"],
        &[],
        show,
    );
    ok &= good;
    killed.extend(got);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    let muts: [(DelCfg, &str, &[&str], &[&str]); 23] = [
        (
            DelCfg {
                drop_cond_board: true,
                ..d()
            },
            "drop_cond_board 조건 1(board·summary) 빠짐",
            &["V1"],
            &[],
        ),
        (
            DelCfg {
                drop_cond_run_done: true,
                ..d()
            },
            "drop_cond_run_done 조건 2(run.done 줄) 빠짐",
            &["V1"],
            &[],
        ),
        (
            DelCfg {
                drop_cond_tamper: true,
                ..d()
            },
            "drop_cond_tamper 조건 3(변조 판정) 빠짐",
            &["T1"],
            &["V1"],
        ),
        (
            DelCfg {
                done_without_run_done_hash: true,
                ..d()
            },
            "done_without_run_done_hash 해시 없이 종결 허용",
            &["V2"],
            &["V1"],
        ),
        (
            DelCfg {
                approval_reuse: true,
                ..d()
            },
            "approval_reuse 승인 CAS의 1회 소비 가드 끔(두 번째 소비자가 통과)",
            &["A1"],
            &[],
        ),
        (
            DelCfg {
                mismatch_unrecorded: true,
                ..d()
            },
            "mismatch_unrecorded 결속 불일치 승인을 거절로 기록하지 않음",
            &["L1"],
            &["A1"],
        ),
        (
            DelCfg {
                mark_after_start: true,
                ..d()
            },
            "mark_after_start start-attempted 표지를 af start 뒤에 영속",
            &["P2", "O2"],
            &[],
        ),
        (
            DelCfg {
                skip_binding_check: true,
                ..d()
            },
            "skip_binding_check 승인의 run·step·payload·epoch 결속 검사 끔",
            &["A1"],
            &[],
        ),
        (
            DelCfg {
                submit_without_approval: true,
                ..d()
            },
            "submit_without_approval 승인 소비 없이 제출",
            &["A1"],
            &[],
        ),
        (
            DelCfg {
                submit_after_estop: true,
                ..d()
            },
            "submit_after_estop 영속 뒤 estop 재확인 끔",
            &["E1"],
            &[],
        ),
        (
            DelCfg {
                submit_without_host_id: true,
                ..d()
            },
            "submit_without_host_id 호스트 id 없이 af start",
            &["H1"],
            &[],
        ),
        (
            DelCfg {
                fail_claims_not_called: true,
                ..d()
            },
            "fail_claims_not_called af start 뒤 재제출 실패를 '부르지 않음'으로 적음",
            &["O2"],
            &[],
        ),
        (
            DelCfg {
                no_request_id_persist: true,
                ..d()
            },
            "no_request_id_persist request-id를 영속하지 않고 af start",
            &["P1"],
            &[],
        ),
        (
            DelCfg {
                fresh_request_id_on_retry: true,
                ..d()
            },
            "fresh_request_id_on_retry 재시도마다 새 request-id",
            &["S1"],
            &[],
        ),
        (
            DelCfg {
                reseal_terminal: true,
                ..d()
            },
            "reseal_terminal 완료된 행을 폴러가 다시 봉인",
            &["R2"],
            &["R1"],
        ),
        (
            DelCfg {
                overwrite_terminal: true,
                ..d()
            },
            "overwrite_terminal 실패·취소된 행을 폴러가 덮어씀",
            &["R1"],
            &[],
        ),
        (
            DelCfg {
                estop_aborts_af: true,
                ..d()
            },
            "estop_aborts_af estop이 사용자 취소 경로로 af run을 중단",
            &["E2"],
            &[],
        ),
        (
            DelCfg {
                poll_ignores_estop: true,
                ..d()
            },
            "poll_ignores_estop 폴러가 estop 중에도 종결",
            &["E4"],
            &[],
        ),
        (
            DelCfg {
                poller_ignores_condition_false: true,
                ..d()
            },
            "poller_ignores_condition_false 조건이 영구 거짓인데 실패로 끝내지 않음",
            &["L1"],
            &["V1"],
        ),
        (
            DelCfg {
                separate_cas_and_persist: true,
                ..d()
            },
            "separate_cas_and_persist 승인 CAS와 위임 행 영속이 서로 다른 트랜잭션",
            &["L1"],
            &["A1"],
        ),
        (
            DelCfg {
                cancel_abort_unrecorded: true,
                ..d()
            },
            "cancel_abort_unrecorded 취소 뒤 af abort 실패를 기록하지 않음",
            &["O1"],
            &[],
        ),
        (
            DelCfg {
                override_any_rule: true,
                ..d()
            },
            "override_any_rule 소유자 예외가 모든 규칙에 통함",
            &["T1"],
            &[],
        ),
        (
            DelCfg {
                reuse_consumed_exception: true,
                ..d()
            },
            "reuse_consumed_exception 소비된 소유자 예외를 다시 소비",
            &["T1"],
            &[],
        ),
    ];
    let mut n = 0;
    for (cfg, name, must, never) in muts {
        let (good, got) = check_del(name, &cfg, must, never, show);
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
        .filter(|p| !killed.contains(*p))
        .collect();
    println!(
        "성질별 반례가 나온 설정이 있는 성질: {} / {}",
        PROPS.len() - unkilled.len(),
        PROPS.len()
    );
    if !unkilled.is_empty() {
        println!(
            "    !! 반례가 나온 설정이 없는 성질: {}",
            unkilled.join(",")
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
