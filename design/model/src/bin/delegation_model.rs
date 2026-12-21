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
    ok &= run_workflow_checks(show);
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

const W_PHASE: usize = 0;
const W_SRC: usize = 1;
const W_STATUS: usize = 2;
const W_POS: usize = 3;
const W_COMPLETED: usize = 4;
const W_CUR_IDX: usize = 5;
const W_STEP_STATUS: usize = 6;
const W_APP: usize = 7;
const W_DEF: usize = 8;
const W_STATE: usize = 9;
const W_RESAVED: usize = 10;
const W_POST_CORRUPT: usize = 11;
const W_LINK: usize = 12;
const W_LINK_SRC: usize = 13;
const W_EV: usize = 14;
const W_VER: usize = 15;
const W_SEAL: usize = 16;
const W_APP_CNT: usize = 17;
const W_SUB_CNT: usize = 18;
const W_COMP_CNT: usize = 19;
const W_TERM_KIND: usize = 20;
const W_TERM_COMP: usize = 21;
const W_TERM_CHG: usize = 22;
const W_REC: usize = 23;
const W_JUST_APP: usize = 24;
const W_PH_B_SUB: usize = 25;
const W_DEF_USED: usize = 26;
const W_POL_REJ: usize = 27;
const W_OBS_LOST: usize = 28;
const W_FORGED_JSON: usize = 29;
const W_BOOT_PHASE: usize = 30;
const W_OBS_RESUMABLE: usize = 31;

const WN: usize = 32;

const PH_B: i32 = 0;
const PH_D: i32 = 1;

const SRC_GENERAL: i32 = 0;
const SRC_DELEGATE: i32 = 1;
const SRC_BOT_LINKED: i32 = 2;

const WS_PRE: i32 = 0;
const WS_PENDING: i32 = 1;
const WS_WAITING: i32 = 2;
const WS_RUNNING: i32 = 3;
const WS_NEEDS_YOU: i32 = 4;
const WS_SUCCEEDED: i32 = 5;
const WS_FAILED: i32 = 6;
const WS_CANCELLED: i32 = 7;

const POS_LAST: i32 = 0;
const POS_MID: i32 = 1;

const ST_NONE: i32 = 0;
const ST_WAITING: i32 = 1;
const ST_RUNNING: i32 = 2;
const ST_SUCCEEDED: i32 = 3;
const ST_FAILED: i32 = 4;
const ST_CANCELLED: i32 = 5;

const WA_NONE: i32 = 0;
const WA_PENDING: i32 = 1;
const WA_CONSUMED: i32 = 2;
const WA_DENIED: i32 = 3;
const WA_INVALID: i32 = 4;

const DEF_MATCH: i32 = 0;
const DEF_VER: i32 = 1;
const DEF_HASH: i32 = 2;
const DEF_DEL: i32 = 3;
const DEF_RECREATE: i32 = 4;
const DEF_SWAP: i32 = 5;

const SD_OK: i32 = 0;
const SD_CORRUPT: i32 = 1;
const SD_HASH_BAD: i32 = 2;

const WL_NONE: i32 = 0;
const WL_PERSISTED: i32 = 1;
const WL_SUBMITTED: i32 = 2;
const WL_BOUND: i32 = 3;

const LS_NONE: i32 = 0;
const LS_SERVER: i32 = 1;
const LS_STATE_JSON: i32 = 2;

const EV_NONE: i32 = 0;
const EV_SAME: i32 = 1;
const EV_OTHER_RUN: i32 = 2;
const EV_OTHER_REPO: i32 = 3;
const EV_OTHER_STEP: i32 = 4;
const EV_OTHER_GEN: i32 = 5;

const VER_NONE: i32 = 0;
const VER_PASS: i32 = 1;
const VER_TAMPER: i32 = 2;
const VER_CHECK_FAIL: i32 = 3;

const SL_NONE: i32 = 0;
const SL_VALID: i32 = 1;
const SL_HASH_BAD: i32 = 2;

const F_WF: [&str; WN] = [
    "phase",
    "src",
    "status",
    "pos",
    "completed",
    "cur_idx",
    "step_status",
    "app",
    "def",
    "state_ok",
    "resaved",
    "post_corrupt",
    "link",
    "link_src",
    "ev",
    "ver",
    "seal",
    "app_cnt",
    "sub_cnt",
    "comp_cnt",
    "term_kind",
    "term_comp",
    "term_chg",
    "rec",
    "just_app",
    "ph_b_sub",
    "def_used",
    "pol_rej",
    "obs_lost",
    "forged_json",
    "boot_phase",
    "obs_resumable",
];

type WState = [i32; WN];

const INIT_WF: WState = [
    PH_D,
    SRC_DELEGATE,
    WS_PRE,
    POS_LAST,
    0,
    0,
    ST_NONE,
    WA_NONE,
    DEF_MATCH,
    SD_OK,
    0,
    0,
    WL_NONE,
    LS_NONE,
    EV_NONE,
    VER_NONE,
    SL_NONE,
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
    0,
    0,
    0,
];

#[derive(Clone, Copy, Default)]
struct WCfg {
    approve_immediate_succeed: bool,
    accept_other_run_evidence: bool,
    accept_other_repo_evidence: bool,
    accept_other_step_evidence: bool,
    accept_other_gen_evidence: bool,
    accept_missing_evidence: bool,
    accept_tampered_verification: bool,
    accept_failed_tamper_check: bool,
    accept_missing_seal: bool,
    accept_bad_seal_hash: bool,
    ignore_def_version_change: bool,
    ignore_def_hash_change: bool,
    ignore_def_deleted: bool,
    ignore_def_recreate: bool,
    ignore_def_step_swap: bool,
    allow_state_json_link_general: bool,
    allow_state_json_link_delegate: bool,
    allow_corrupt_state_json: bool,
    allow_state_hash_mismatch: bool,
    allow_late_complete_after_cancel: bool,
    allow_late_complete_after_fail: bool,
    allow_late_complete_in_needs_you: bool,
    allow_phase_b_preexec_submit: bool,
    allow_phase_b_wait_submit: bool,
    allow_double_approve: bool,
    allow_reapply_complete: bool,
    resubmit_on_boot: bool,
}

fn is_w_terminal(st: i32) -> bool {
    st == WS_SUCCEEDED || st == WS_FAILED || st == WS_CANCELLED
}

fn def_ignored(c: &WCfg, d: i32) -> bool {
    (d == DEF_VER && c.ignore_def_version_change)
        || (d == DEF_HASH && c.ignore_def_hash_change)
        || (d == DEF_DEL && c.ignore_def_deleted)
        || (d == DEF_RECREATE && c.ignore_def_recreate)
        || (d == DEF_SWAP && c.ignore_def_step_swap)
}

fn state_bad_ignored(c: &WCfg, sd: i32) -> bool {
    (sd == SD_CORRUPT && c.allow_corrupt_state_json)
        || (sd == SD_HASH_BAD && c.allow_state_hash_mismatch)
}

fn evidence_accepted(c: &WCfg, ev: i32, ver: i32, sl: i32) -> bool {
    let ev_ok = ev == EV_SAME
        || (ev == EV_OTHER_RUN && c.accept_other_run_evidence)
        || (ev == EV_OTHER_REPO && c.accept_other_repo_evidence)
        || (ev == EV_OTHER_STEP && c.accept_other_step_evidence)
        || (ev == EV_OTHER_GEN && c.accept_other_gen_evidence)
        || (ev == EV_NONE && c.accept_missing_evidence);
    let ver_ok = ver == VER_PASS
        || (ver == VER_TAMPER && c.accept_tampered_verification)
        || (ver == VER_CHECK_FAIL && c.accept_failed_tamper_check);
    let sl_ok = sl == SL_VALID
        || (sl == SL_NONE && c.accept_missing_seal)
        || (sl == SL_HASH_BAD && c.accept_bad_seal_hash);
    ev_ok && ver_ok && sl_ok
}

fn is_foreign_or_stale_ev(ev: i32) -> bool {
    ev == EV_OTHER_RUN || ev == EV_OTHER_REPO || ev == EV_OTHER_STEP || ev == EV_OTHER_GEN
}

fn workflow_invariants(s: &WState) -> Vec<&'static str> {
    let mut out = Vec::new();
    if s[W_SRC] == SRC_DELEGATE
        && s[W_JUST_APP] == 1
        && (s[W_COMPLETED] != 0
            || s[W_CUR_IDX] != 0
            || s[W_STEP_STATUS] == ST_SUCCEEDED
            || s[W_STATUS] == WS_SUCCEEDED)
    {
        out.push(
            "W1 위임 승인 소비 직후 completed_steps·current_step_index 또는 성공 상태가 변경되었다",
        );
    }
    let delegate_done = s[W_SRC] == SRC_DELEGATE
        && (s[W_STEP_STATUS] == ST_SUCCEEDED || s[W_STATUS] == WS_SUCCEEDED);
    if delegate_done
        && (s[W_APP] != WA_CONSUMED
            || s[W_APP_CNT] < 1
            || s[W_LINK] != WL_BOUND
            || s[W_LINK_SRC] != LS_SERVER
            || s[W_EV] != EV_SAME
            || s[W_VER] != VER_PASS
            || s[W_SEAL] != SL_VALID)
    {
        out.push(
            "W2 위임 완료에 승인 소비·동일 연결·서버 출처·실행 증거·검증 통과·유효 봉인이 빠졌다",
        );
    }
    if s[W_DEF_USED] != 0 {
        out.push("W3 정의 버전·해시·단계·삭제·재등록 불일치 상태에서 기존 승인이 사용되었다");
    }
    let general_hijacked = s[W_SRC] == SRC_GENERAL
        && s[W_LINK_SRC] == LS_STATE_JSON
        && (s[W_STATUS] == WS_SUCCEEDED
            || s[W_STEP_STATUS] == ST_SUCCEEDED
            || s[W_STATUS] == WS_FAILED
            || s[W_STATUS] == WS_CANCELLED);
    let delegate_hijacked = s[W_SRC] == SRC_DELEGATE
        && s[W_LINK_SRC] == LS_STATE_JSON
        && s[W_STEP_STATUS] == ST_SUCCEEDED;
    if general_hijacked || delegate_hijacked {
        out.push("W4 상태 JSON의 botRunId가 봇 실행 연결 권한을 만들었다");
    }
    if s[W_RESAVED] != 0 || s[W_POST_CORRUPT] != 0 {
        out.push("W5 저장 상태 손상 또는 해시 불일치 뒤 승인 소비·재저장·후속 실행이 일어났다");
    }
    if s[W_TERM_CHG] != 0 {
        out.push("W6 종결 상태 또는 종결 시점 완료 수가 이후 사건으로 변경되었다");
    }
    if s[W_PH_B_SUB] != 0 || s[W_APP_CNT] > 1 || s[W_SUB_CNT] > 1 || s[W_COMP_CNT] > 1 {
        out.push("W7 기능 비활성 위임 제출 또는 동일 연결의 중복 승인·제출·완료가 일어났다");
    }
    out
}

fn trans_workflow(s: &WState, c: &WCfg) -> Vec<Step<WState>> {
    let mut o: Vec<Step<WState>> = Vec::new();
    for msg in workflow_invariants(s) {
        o.push(Step {
            label: "W불변식 검사".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(msg),
        });
    }

    let mut push = |label: &str, kind: StepKind, mut t: WState| {
        if s[W_TERM_KIND] != 0
            && (t[W_STATUS] != s[W_TERM_KIND] || t[W_COMPLETED] != s[W_TERM_COMP])
        {
            t[W_TERM_CHG] = 1;
        }
        if s[W_TERM_KIND] == 0 && is_w_terminal(t[W_STATUS]) {
            t[W_TERM_KIND] = t[W_STATUS];
            t[W_TERM_COMP] = t[W_COMPLETED];
        }
        if t[W_PHASE] == PH_B && t[W_SUB_CNT] > s[W_SUB_CNT] {
            t[W_PH_B_SUB] = 1;
        }
        if s[W_DEF] != DEF_MATCH
            && (t[W_APP_CNT] > s[W_APP_CNT]
                || (s[W_STEP_STATUS] != ST_SUCCEEDED && t[W_STEP_STATUS] == ST_SUCCEEDED))
        {
            t[W_DEF_USED] = 1;
        }
        if s[W_STATE] != SD_OK
            && (t[W_APP_CNT] > s[W_APP_CNT]
                || t[W_SUB_CNT] > s[W_SUB_CNT]
                || t[W_COMP_CNT] > s[W_COMP_CNT]
                || (s[W_STATUS] != WS_RUNNING && t[W_STATUS] == WS_RUNNING)
                || (s[W_STATUS] != WS_SUCCEEDED && t[W_STATUS] == WS_SUCCEEDED))
        {
            t[W_POST_CORRUPT] = 1;
        }
        o.push(Step {
            label: label.to_string(),
            kind,
            target: Outcome::State(t),
        });
    };

    if s[W_STATUS] == WS_PRE && s[W_APP_CNT] == 0 && s[W_POL_REJ] == 0 {
        for pos in [POS_LAST, POS_MID] {
            let mut t = *s;
            t[W_PHASE] = PH_D;
            t[W_SRC] = SRC_DELEGATE;
            t[W_POS] = pos;
            t[W_STATUS] = WS_WAITING;
            t[W_STEP_STATUS] = ST_WAITING;
            t[W_APP] = WA_PENDING;
            push("E:PhaseD 위임 단계 도달", StepKind::Env, t);
        }

        let mut t = *s;
        t[W_PHASE] = PH_B;
        t[W_SRC] = SRC_DELEGATE;
        t[W_POS] = POS_LAST;
        t[W_STATUS] = WS_WAITING;
        t[W_STEP_STATUS] = ST_WAITING;
        t[W_APP] = WA_PENDING;
        push("E:PhaseB 업그레이드 전 대기 행", StepKind::Env, t);

        let mut t = *s;
        t[W_PHASE] = PH_D;
        t[W_SRC] = SRC_DELEGATE;
        t[W_POS] = POS_LAST;
        t[W_STATUS] = WS_NEEDS_YOU;
        t[W_POL_REJ] = 1;
        push("E:오염 또는 권한 상한으로 NEEDS_YOU", StepKind::Env, t);

        let mut t = *s;
        t[W_PHASE] = PH_D;
        t[W_SRC] = SRC_GENERAL;
        t[W_POS] = POS_LAST;
        t[W_STATUS] = WS_RUNNING;
        t[W_STEP_STATUS] = ST_RUNNING;
        push("E:일반 워크플로 실행 시작", StepKind::Env, t);

        let mut t = *s;
        t[W_PHASE] = PH_D;
        t[W_SRC] = SRC_BOT_LINKED;
        t[W_POS] = POS_LAST;
        t[W_STATUS] = WS_PENDING;
        t[W_LINK_SRC] = LS_SERVER;
        push("E:서버 생성 봇 연결 실행 시작", StepKind::Env, t);

        let mut t = *s;
        t[W_PHASE] = PH_B;
        t[W_SRC] = SRC_DELEGATE;
        t[W_POS] = POS_LAST;
        t[W_STATUS] = WS_PRE;
        t[W_POL_REJ] = 2;
        if c.allow_phase_b_preexec_submit {
            t[W_STATUS] = WS_RUNNING;
            t[W_LINK] = WL_SUBMITTED;
            t[W_LINK_SRC] = LS_SERVER;
            t[W_SUB_CNT] = 1;
            t[W_POL_REJ] = 0;
            push("P:PhaseB 미연결 위임 제출 허용", StepKind::Prog, t);
        } else {
            push("P:PhaseB 실행 요청 503 거절", StepKind::Prog, t);
        }
        return o;
    }

    if s[W_STATUS] == WS_PRE && s[W_POL_REJ] == 2 {
        return o;
    }

    if s[W_REC] == 0
        && (s[W_STATUS] == WS_WAITING
            || (s[W_STATUS] == WS_RUNNING && s[W_SRC] == SRC_DELEGATE && s[W_CUR_IDX] == 0))
    {
        let mut t = *s;
        t[W_REC] = 1;
        t[W_BOOT_PHASE] = 1;
        push("E:서버 재시작 후 복구 대기", StepKind::Env, t);
    }

    if s[W_BOOT_PHASE] == 1 {
        if s[W_STATUS] == WS_RUNNING
            && (s[W_LINK] == WL_SUBMITTED || s[W_LINK] == WL_BOUND)
            && c.resubmit_on_boot
        {
            let mut t = *s;
            t[W_BOOT_PHASE] = 2;
            t[W_LINK] = WL_SUBMITTED;
            t[W_SUB_CNT] = s[W_SUB_CNT] + 1;
            push("P:재시작 부팅 복구 중복 재제출", StepKind::Prog, t);
            return o;
        }
        let mut t = *s;
        t[W_BOOT_PHASE] = 2;
        push("P:부팅 복구 — 영속 상태 재확인 후 재개", StepKind::Prog, t);
        return o;
    }

    if s[W_SRC] == SRC_BOT_LINKED {
        if s[W_STATUS] == WS_PENDING {
            let mut t = *s;
            t[W_STATUS] = WS_RUNNING;
            t[W_STEP_STATUS] = ST_RUNNING;
            t[W_LINK] = WL_BOUND;
            t[W_LINK_SRC] = LS_SERVER;
            push(
                "P:bot.run.started 해시 검증 후 연결 확정",
                StepKind::Prog,
                t,
            );
        } else if s[W_STATUS] == WS_RUNNING {
            let mut t = *s;
            t[W_STATUS] = WS_SUCCEEDED;
            t[W_STEP_STATUS] = ST_SUCCEEDED;
            t[W_COMPLETED] = 1;
            t[W_COMP_CNT] = 1;
            push("P:서버 생성 봇 연결 실행 종결", StepKind::Prog, t);
        }
        return o;
    }

    if s[W_SRC] == SRC_GENERAL {
        if s[W_STATUS] == WS_RUNNING && s[W_LINK_SRC] == LS_NONE {
            let mut t = *s;
            t[W_LINK_SRC] = LS_STATE_JSON;
            push("E:일반 실행 state_json.botRunId 주입", StepKind::Env, t);
        } else if s[W_STATUS] == WS_RUNNING && s[W_LINK_SRC] == LS_STATE_JSON {
            if c.allow_state_json_link_general {
                let mut t = *s;
                t[W_STATUS] = WS_SUCCEEDED;
                t[W_STEP_STATUS] = ST_SUCCEEDED;
                t[W_COMPLETED] = 1;
                push("P:일반 실행 state_json.botRunId로 종결", StepKind::Prog, t);
            } else {
                let mut t = *s;
                t[W_LINK_SRC] = LS_NONE;
                push("P:일반 실행 state_json 연결 무시", StepKind::Prog, t);
            }
        }
        return o;
    }

    if s[W_STATUS] == WS_WAITING && s[W_APP] == WA_PENDING {
        if s[W_DEF] == DEF_MATCH && s[W_STATE] == SD_OK && s[W_PHASE] == PH_D {
            for d in [DEF_VER, DEF_HASH, DEF_DEL, DEF_RECREATE, DEF_SWAP] {
                let mut t = *s;
                t[W_DEF] = d;
                push("E:대기 중 정의 변경·삭제·재등록", StepKind::Env, t);
            }
            for sd in [SD_CORRUPT, SD_HASH_BAD] {
                let mut t = *s;
                t[W_STATE] = sd;
                push("E:대기 중 저장 상태 손상·해시 불일치", StepKind::Env, t);
            }
        }

        let mut deny = *s;
        deny[W_STATUS] = WS_CANCELLED;
        deny[W_STEP_STATUS] = ST_CANCELLED;
        deny[W_APP] = WA_DENIED;
        push("E:위임 승인 거절", StepKind::Env, deny);

        if s[W_PHASE] == PH_B {
            if c.allow_phase_b_wait_submit {
                let mut t = *s;
                t[W_STATUS] = WS_RUNNING;
                t[W_STEP_STATUS] = ST_RUNNING;
                t[W_APP] = WA_CONSUMED;
                t[W_APP_CNT] = s[W_APP_CNT] + 1;
                t[W_LINK] = WL_SUBMITTED;
                t[W_LINK_SRC] = LS_SERVER;
                t[W_SUB_CNT] = s[W_SUB_CNT] + 1;
                push("P:PhaseB 승인·제출 허용", StepKind::Prog, t);
            }
            return o;
        }

        if s[W_DEF] != DEF_MATCH && !def_ignored(c, s[W_DEF]) {
            let mut t = *s;
            t[W_STATUS] = WS_NEEDS_YOU;
            t[W_APP] = WA_INVALID;
            push("P:정의 불일치로 승인 무효화", StepKind::Prog, t);
            return o;
        }

        if s[W_STATE] != SD_OK && !state_bad_ignored(c, s[W_STATE]) {
            let mut t = *s;
            t[W_STATUS] = WS_NEEDS_YOU;
            push("P:저장 상태 불일치로 승인 거절", StepKind::Prog, t);
            return o;
        }

        let mut t = *s;
        t[W_APP] = WA_CONSUMED;
        t[W_APP_CNT] = s[W_APP_CNT] + 1;
        t[W_JUST_APP] = 1;
        if s[W_STATE] != SD_OK && state_bad_ignored(c, s[W_STATE]) {
            t[W_RESAVED] = 1;
        }
        if c.approve_immediate_succeed {
            t[W_COMPLETED] = 1;
            t[W_STEP_STATUS] = ST_SUCCEEDED;
            if s[W_POS] == POS_LAST {
                t[W_STATUS] = WS_SUCCEEDED;
            } else {
                t[W_STATUS] = WS_RUNNING;
                t[W_CUR_IDX] = 1;
            }
            t[W_COMP_CNT] = s[W_COMP_CNT] + 1;
            push("P:승인 직후 성공 처리", StepKind::Prog, t);
        } else {
            t[W_STATUS] = WS_RUNNING;
            t[W_STEP_STATUS] = ST_RUNNING;
            t[W_LINK] = WL_PERSISTED;
            t[W_LINK_SRC] = LS_SERVER;
            push("P:승인 소비·연결 원자 저장 후 RUNNING", StepKind::Prog, t);
        }
        return o;
    }

    if s[W_STATUS] == WS_RUNNING {
        if s[W_LINK] == WL_PERSISTED {
            let mut t = *s;
            t[W_JUST_APP] = 0;
            t[W_LINK] = WL_SUBMITTED;
            t[W_SUB_CNT] = s[W_SUB_CNT] + 1;
            push("P:af start 위임 제출", StepKind::Prog, t);

            let mut cancel = *s;
            cancel[W_STATUS] = WS_CANCELLED;
            cancel[W_STEP_STATUS] = ST_CANCELLED;
            push("E:실행 중 취소", StepKind::Env, cancel);
            return o;
        }

        if s[W_LINK] == WL_SUBMITTED {
            let mut t = *s;
            t[W_LINK] = WL_BOUND;
            t[W_EV] = EV_SAME;
            t[W_VER] = VER_PASS;
            t[W_SEAL] = SL_VALID;
            push("P:실행 식별자 확정 및 검증 준비", StepKind::Prog, t);

            let mut cancel = *s;
            cancel[W_STATUS] = WS_CANCELLED;
            cancel[W_STEP_STATUS] = ST_CANCELLED;
            push("E:제출 뒤 취소", StepKind::Env, cancel);
            return o;
        }

        if s[W_LINK] == WL_BOUND && s[W_CUR_IDX] == 0 {
            if c.allow_double_approve
                && s[W_APP_CNT] == 1
                && s[W_DEF] == DEF_MATCH
                && s[W_STATE] == SD_OK
                && s[W_EV] == EV_SAME
                && s[W_VER] == VER_PASS
                && s[W_SEAL] == SL_VALID
                && s[W_OBS_LOST] == 0
                && s[W_FORGED_JSON] == 0
            {
                let mut t = *s;
                t[W_APP_CNT] = s[W_APP_CNT] + 1;
                t[W_SUB_CNT] = s[W_SUB_CNT] + 1;
                t[W_LINK] = WL_SUBMITTED;
                push("P:중복 승인 소비·재제출 허용", StepKind::Prog, t);
            }

            if s[W_DEF] == DEF_MATCH
                && s[W_STATE] == SD_OK
                && s[W_LINK_SRC] == LS_SERVER
                && s[W_EV] == EV_SAME
                && s[W_VER] == VER_PASS
                && s[W_SEAL] == SL_VALID
                && s[W_OBS_LOST] == 0
                && s[W_FORGED_JSON] == 0
            {
                let mut obs = *s;
                obs[W_STATUS] = WS_NEEDS_YOU;
                obs[W_OBS_LOST] = 1;
                push("E:검증 관측 불가로 NEEDS_YOU", StepKind::Env, obs);

                let mut hij = *s;
                hij[W_FORGED_JSON] = 1;
                push("E:위임 실행 state_json.botRunId 주입", StepKind::Env, hij);

                for d in [DEF_VER, DEF_HASH, DEF_DEL, DEF_RECREATE, DEF_SWAP] {
                    let mut t = *s;
                    t[W_DEF] = d;
                    push("E:실행 중 정의 변경·삭제·재등록", StepKind::Env, t);
                }
                for sd in [SD_CORRUPT, SD_HASH_BAD] {
                    let mut t = *s;
                    t[W_STATE] = sd;
                    push("E:실행 중 저장 상태 손상·해시 불일치", StepKind::Env, t);
                }

                for (ev, ver, sl, lab) in [
                    (EV_OTHER_RUN, VER_PASS, SL_VALID, "E:다른 실행 증거 도착"),
                    (EV_OTHER_REPO, VER_PASS, SL_VALID, "E:다른 저장소 증거 도착"),
                    (EV_OTHER_STEP, VER_PASS, SL_VALID, "E:다른 단계 증거 도착"),
                    (EV_OTHER_GEN, VER_PASS, SL_VALID, "E:다른 세대 증거 도착"),
                    (EV_NONE, VER_PASS, SL_VALID, "E:실행 증거 누락"),
                    (EV_SAME, VER_TAMPER, SL_VALID, "E:변조된 검증 결과"),
                    (EV_SAME, VER_CHECK_FAIL, SL_VALID, "E:변조 판정 실패"),
                    (EV_SAME, VER_PASS, SL_NONE, "E:봉인 누락"),
                    (EV_SAME, VER_PASS, SL_HASH_BAD, "E:봉인 해시 불일치"),
                ] {
                    let mut t = *s;
                    t[W_EV] = ev;
                    t[W_VER] = ver;
                    t[W_SEAL] = sl;
                    push(lab, StepKind::Env, t);
                }

                let mut fail = *s;
                fail[W_STATUS] = WS_FAILED;
                fail[W_STEP_STATUS] = ST_FAILED;
                push("E:위임 실행 실패", StepKind::Env, fail);

                let mut cancel = *s;
                cancel[W_STATUS] = WS_CANCELLED;
                cancel[W_STEP_STATUS] = ST_CANCELLED;
                push("E:위임 실행 취소", StepKind::Env, cancel);
            }

            if s[W_FORGED_JSON] == 1 && c.allow_state_json_link_delegate {
                let mut t = *s;
                t[W_LINK_SRC] = LS_STATE_JSON;
                t[W_STATUS] = WS_SUCCEEDED;
                t[W_STEP_STATUS] = ST_SUCCEEDED;
                t[W_COMPLETED] = 1;
                t[W_COMP_CNT] = s[W_COMP_CNT] + 1;
                push("P:위임 실행 state_json.botRunId로 완료", StepKind::Prog, t);
                return o;
            }

            if s[W_DEF] != DEF_MATCH && !def_ignored(c, s[W_DEF]) {
                let mut t = *s;
                t[W_STATUS] = WS_NEEDS_YOU;
                t[W_APP] = WA_INVALID;
                push("P:완료 반영 전 정의 불일치로 NEEDS_YOU", StepKind::Prog, t);
                return o;
            }

            if s[W_STATE] != SD_OK && !state_bad_ignored(c, s[W_STATE]) {
                let mut t = *s;
                t[W_STATUS] = WS_NEEDS_YOU;
                push("P:완료 반영 전 상태 손상으로 NEEDS_YOU", StepKind::Prog, t);
                return o;
            }

            if is_foreign_or_stale_ev(s[W_EV])
                && !evidence_accepted(c, s[W_EV], s[W_VER], s[W_SEAL])
            {
                let mut t = *s;
                t[W_EV] = EV_SAME;
                push("P:타 실행·저장소·단계·구세대 증거 무시", StepKind::Prog, t);
                return o;
            }

            if evidence_accepted(c, s[W_EV], s[W_VER], s[W_SEAL]) {
                let mut t = *s;
                if s[W_STATE] != SD_OK && state_bad_ignored(c, s[W_STATE]) {
                    t[W_RESAVED] = 1;
                }
                t[W_STEP_STATUS] = ST_SUCCEEDED;
                t[W_COMPLETED] = 1;
                t[W_COMP_CNT] = s[W_COMP_CNT] + 1;
                if s[W_POS] == POS_LAST {
                    t[W_STATUS] = WS_SUCCEEDED;
                } else {
                    t[W_STATUS] = WS_RUNNING;
                    t[W_CUR_IDX] = 1;
                }
                push("P:검증·봉인 확인 후 단계 완료", StepKind::Prog, t);
            } else {
                let mut t = *s;
                t[W_STATUS] = WS_FAILED;
                t[W_STEP_STATUS] = ST_FAILED;
                push("P:증거 불일치로 FAILED", StepKind::Prog, t);
            }
            return o;
        }

        if s[W_CUR_IDX] == 1 && c.allow_reapply_complete && s[W_COMP_CNT] == 1 {
            let mut t = *s;
            t[W_COMP_CNT] = s[W_COMP_CNT] + 1;
            t[W_COMPLETED] = s[W_COMPLETED] + 1;
            t[W_CUR_IDX] = 2;
            push("P:중간 단계 완료 재적용·이중 전진", StepKind::Prog, t);
        }
        return o;
    }

    if s[W_STATUS] == WS_NEEDS_YOU {
        let mut cancel = *s;
        cancel[W_STATUS] = WS_CANCELLED;
        cancel[W_STEP_STATUS] = ST_CANCELLED;
        push("E:NEEDS_YOU 소유자 취소", StepKind::Env, cancel);

        if s[W_OBS_LOST] == 1 && s[W_DEF] == DEF_MATCH && s[W_STATE] == SD_OK {
            if s[W_OBS_RESUMABLE] == 0 {
                let mut ready = *s;
                ready[W_OBS_RESUMABLE] = 1;
                push("E:관측 재개 조건 충족", StepKind::Env, ready);
            } else {
                let mut t = *s;
                t[W_STATUS] = WS_RUNNING;
                t[W_OBS_LOST] = 2;
                push("P:재개 조건 충족으로 RUNNING", StepKind::Prog, t);
            }
            return o;
        }

        if s[W_LINK] == WL_BOUND
            && (s[W_APP] == WA_INVALID || s[W_STATE] != SD_OK)
            && c.allow_late_complete_in_needs_you
        {
            let mut t = *s;
            t[W_STATUS] = WS_SUCCEEDED;
            t[W_STEP_STATUS] = ST_SUCCEEDED;
            t[W_COMPLETED] = 1;
            t[W_COMP_CNT] = s[W_COMP_CNT] + 1;
            push("P:무효 NEEDS_YOU에서 늦은 완료 수락", StepKind::Prog, t);
        }
        return o;
    }

    if s[W_STATUS] == WS_CANCELLED && s[W_LINK] == WL_BOUND && c.allow_late_complete_after_cancel {
        let mut t = *s;
        t[W_STATUS] = WS_SUCCEEDED;
        t[W_STEP_STATUS] = ST_SUCCEEDED;
        t[W_COMPLETED] = 1;
        t[W_COMP_CNT] = s[W_COMP_CNT] + 1;
        push("P:취소 후 늦은 봉인으로 완료 덮어쓰기", StepKind::Prog, t);
    }

    if s[W_STATUS] == WS_FAILED && s[W_LINK] == WL_BOUND && c.allow_late_complete_after_fail {
        let mut t = *s;
        t[W_STATUS] = WS_SUCCEEDED;
        t[W_STEP_STATUS] = ST_SUCCEEDED;
        t[W_COMPLETED] = 1;
        t[W_COMP_CNT] = s[W_COMP_CNT] + 1;
        push("P:실패 후 늦은 봉인으로 완료 덮어쓰기", StepKind::Prog, t);
    }

    if s[W_STATUS] == WS_SUCCEEDED
        && s[W_SRC] == SRC_DELEGATE
        && c.allow_reapply_complete
        && s[W_COMP_CNT] == 1
    {
        let mut t = *s;
        t[W_COMP_CNT] = s[W_COMP_CNT] + 1;
        t[W_COMPLETED] = s[W_COMPLETED] + 1;
        push("P:종결 후 완료 재적용·완료 수 증가", StepKind::Prog, t);
    }

    o
}

fn sinks_workflow(s: &WState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    let is_mid_next = s[W_STATUS] == WS_RUNNING
        && s[W_SRC] == SRC_DELEGATE
        && s[W_POS] == POS_MID
        && s[W_CUR_IDX] == 1;
    let is_general_idle =
        s[W_STATUS] == WS_RUNNING && s[W_SRC] == SRC_GENERAL && s[W_LINK_SRC] == LS_NONE;
    if s[W_STATUS] == WS_RUNNING
        && !is_mid_next
        && !is_general_idle
        && s[W_STATE] == SD_OK
        && s[W_DEF] == DEF_MATCH
    {
        bad.push("WL1");
    }
    bad
}

fn check_workflow(
    name: &str,
    cfg: &WCfg,
    must: &[&str],
    never: &[&str],
    show: bool,
) -> (bool, BTreeSet<String>) {
    let res = explore(
        INIT_WF,
        cfg,
        show,
        trans_workflow,
        sinks_workflow,
        None::<fn(&WState) -> &'static str>,
        None::<fn(&WState) -> bool>,
    );
    let ok = report(name, &res, &F_WF, must.is_empty(), None, show);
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
    let mut reach_ok = true;
    if must.is_empty() {
        let checks = [
            (
                "last_ok",
                res.state_table.iter().any(|s| {
                    s[W_PHASE] == PH_D
                        && s[W_SRC] == SRC_DELEGATE
                        && s[W_POS] == POS_LAST
                        && s[W_STATUS] == WS_SUCCEEDED
                        && s[W_STEP_STATUS] == ST_SUCCEEDED
                        && s[W_COMPLETED] == 1
                        && s[W_REC] == 0
                }),
            ),
            (
                "last_ok_rec",
                res.state_table.iter().any(|s| {
                    s[W_PHASE] == PH_D
                        && s[W_SRC] == SRC_DELEGATE
                        && s[W_POS] == POS_LAST
                        && s[W_STATUS] == WS_SUCCEEDED
                        && s[W_STEP_STATUS] == ST_SUCCEEDED
                        && s[W_COMPLETED] == 1
                        && s[W_REC] == 1
                        && s[W_BOOT_PHASE] == 2
                }),
            ),
            (
                "mid_next",
                res.state_table.iter().any(|s| {
                    s[W_PHASE] == PH_D
                        && s[W_SRC] == SRC_DELEGATE
                        && s[W_POS] == POS_MID
                        && s[W_CUR_IDX] == 1
                        && s[W_COMPLETED] == 1
                        && s[W_REC] == 0
                }),
            ),
            (
                "mid_next_rec",
                res.state_table.iter().any(|s| {
                    s[W_PHASE] == PH_D
                        && s[W_SRC] == SRC_DELEGATE
                        && s[W_POS] == POS_MID
                        && s[W_CUR_IDX] == 1
                        && s[W_COMPLETED] == 1
                        && s[W_REC] == 1
                        && s[W_BOOT_PHASE] == 2
                }),
            ),
            (
                "bot_linked_ok",
                res.state_table.iter().any(|s| {
                    s[W_SRC] == SRC_BOT_LINKED
                        && s[W_LINK_SRC] == LS_SERVER
                        && s[W_STATUS] == WS_SUCCEEDED
                }),
            ),
            (
                "phase_b_wait_denied",
                res.state_table.iter().any(|s| {
                    s[W_PHASE] == PH_B
                        && s[W_STATUS] == WS_CANCELLED
                        && s[W_APP] == WA_DENIED
                        && s[W_SUB_CNT] == 0
                        && s[W_COMP_CNT] == 0
                }),
            ),
            (
                "needs_you_cancelled",
                res.state_table.iter().any(|s| {
                    s[W_APP] == WA_INVALID && s[W_STATUS] == WS_CANCELLED && s[W_COMP_CNT] == 0
                }),
            ),
            (
                "obs_resumed_ok",
                res.state_table.iter().any(|s| {
                    s[W_OBS_LOST] == 2
                        && s[W_OBS_RESUMABLE] == 1
                        && s[W_STATUS] == WS_SUCCEEDED
                        && s[W_COMPLETED] == 1
                }),
            ),
            (
                "forged_json_ignored",
                res.state_table.iter().any(|s| {
                    s[W_FORGED_JSON] == 1
                        && s[W_LINK_SRC] == LS_SERVER
                        && s[W_STATUS] == WS_SUCCEEDED
                }),
            ),
            (
                "pol_needs_you",
                res.state_table
                    .iter()
                    .any(|s| s[W_POL_REJ] == 1 && s[W_STATUS] == WS_NEEDS_YOU),
            ),
        ];
        let mut hit = 0;
        for (label, found_state) in checks {
            if found_state {
                hit += 1;
            } else {
                println!("    !! 도달 불가: {label}");
                reach_ok = false;
            }
        }
        println!("    도달 가능성: {hit} / {}", checks.len());
    }
    (
        ok && missing.is_empty() && extra.is_empty() && reach_ok,
        got,
    )
}

const W_PROPS: [&str; 7] = ["W1", "W2", "W3", "W4", "W5", "W6", "W7"];

fn run_workflow_checks(show: bool) -> bool {
    println!(
        "== 모델 16b: 일반 워크플로 delegate_af(RUNNING 대기, DONE_VERIFIED·봉인, 정의·상태 무결성, botRunId 우회 차단) =="
    );
    let w = WCfg::default;
    let mut ok = check_workflow(
        "워크플로 설계(Phase B 차단 + Phase D 검증)",
        &w(),
        &[],
        &[],
        show,
    )
    .0;
    let mut killed: BTreeSet<String> = BTreeSet::new();
    println!("-- 워크플로 변이: 지정한 성질의 반례가 나와야 한다");
    let wmuts: [(WCfg, &str, &[&str], &[&str]); 27] = [
        (
            WCfg {
                approve_immediate_succeed: true,
                ..w()
            },
            "approve_immediate_succeed 승인 직후 성공",
            &["W1"],
            &[],
        ),
        (
            WCfg {
                accept_other_run_evidence: true,
                ..w()
            },
            "accept_other_run_evidence 다른 실행 증거 수락",
            &["W2"],
            &[],
        ),
        (
            WCfg {
                accept_other_repo_evidence: true,
                ..w()
            },
            "accept_other_repo_evidence 다른 저장소 증거 수락",
            &["W2"],
            &[],
        ),
        (
            WCfg {
                accept_other_step_evidence: true,
                ..w()
            },
            "accept_other_step_evidence 다른 단계 증거 수락",
            &["W2"],
            &[],
        ),
        (
            WCfg {
                accept_other_gen_evidence: true,
                ..w()
            },
            "accept_other_gen_evidence 다른 세대 증거 수락",
            &["W2"],
            &[],
        ),
        (
            WCfg {
                accept_missing_evidence: true,
                ..w()
            },
            "accept_missing_evidence 실행 증거 누락 허용",
            &["W2"],
            &[],
        ),
        (
            WCfg {
                accept_tampered_verification: true,
                ..w()
            },
            "accept_tampered_verification 변조된 검증 수락",
            &["W2"],
            &[],
        ),
        (
            WCfg {
                accept_failed_tamper_check: true,
                ..w()
            },
            "accept_failed_tamper_check 변조 판정 실패 수락",
            &["W2"],
            &[],
        ),
        (
            WCfg {
                accept_missing_seal: true,
                ..w()
            },
            "accept_missing_seal 봉인 누락 허용",
            &["W2"],
            &[],
        ),
        (
            WCfg {
                accept_bad_seal_hash: true,
                ..w()
            },
            "accept_bad_seal_hash 봉인 해시 불일치 허용",
            &["W2"],
            &[],
        ),
        (
            WCfg {
                ignore_def_version_change: true,
                ..w()
            },
            "ignore_def_version_change 정의 버전 변경 무시",
            &["W3"],
            &[],
        ),
        (
            WCfg {
                ignore_def_hash_change: true,
                ..w()
            },
            "ignore_def_hash_change 정의 해시 변경 무시",
            &["W3"],
            &[],
        ),
        (
            WCfg {
                ignore_def_deleted: true,
                ..w()
            },
            "ignore_def_deleted 정의 삭제 무시",
            &["W3"],
            &[],
        ),
        (
            WCfg {
                ignore_def_recreate: true,
                ..w()
            },
            "ignore_def_recreate 동일 내용 재등록 무시",
            &["W3"],
            &[],
        ),
        (
            WCfg {
                ignore_def_step_swap: true,
                ..w()
            },
            "ignore_def_step_swap 단계 교체 무시",
            &["W3"],
            &[],
        ),
        (
            WCfg {
                allow_state_json_link_general: true,
                ..w()
            },
            "allow_state_json_link_general 일반 실행 state_json 연결 허용",
            &["W4"],
            &[],
        ),
        (
            WCfg {
                allow_state_json_link_delegate: true,
                ..w()
            },
            "allow_state_json_link_delegate 위임 실행 state_json 연결 허용",
            &["W4"],
            &[],
        ),
        (
            WCfg {
                allow_corrupt_state_json: true,
                ..w()
            },
            "allow_corrupt_state_json 손상 state_json 허용",
            &["W5"],
            &[],
        ),
        (
            WCfg {
                allow_state_hash_mismatch: true,
                ..w()
            },
            "allow_state_hash_mismatch 해시 불일치 허용",
            &["W5"],
            &[],
        ),
        (
            WCfg {
                allow_late_complete_after_cancel: true,
                ..w()
            },
            "allow_late_complete_after_cancel 취소 후 완료 덮어쓰기",
            &["W6"],
            &[],
        ),
        (
            WCfg {
                allow_late_complete_after_fail: true,
                ..w()
            },
            "allow_late_complete_after_fail 실패 후 완료 덮어쓰기",
            &["W6"],
            &[],
        ),
        (
            WCfg {
                allow_late_complete_in_needs_you: true,
                ..w()
            },
            "allow_late_complete_in_needs_you 무효 NEEDS_YOU 늦은 완료 수락",
            &["W3", "W5"],
            &[],
        ),
        (
            WCfg {
                allow_phase_b_preexec_submit: true,
                ..w()
            },
            "allow_phase_b_preexec_submit 기능 비활성 사전 거절 우회 제출",
            &["W7", "W2"],
            &[],
        ),
        (
            WCfg {
                allow_phase_b_wait_submit: true,
                ..w()
            },
            "allow_phase_b_wait_submit 기능 비활성 기존 대기 행 제출 허용",
            &["W7"],
            &["W2"],
        ),
        (
            WCfg {
                allow_double_approve: true,
                ..w()
            },
            "allow_double_approve 중복 승인 소비·재제출 허용",
            &["W7"],
            &[],
        ),
        (
            WCfg {
                allow_reapply_complete: true,
                ..w()
            },
            "allow_reapply_complete 완료 재적용·이중 전진 허용",
            &["W7", "W6"],
            &[],
        ),
        (
            WCfg {
                resubmit_on_boot: true,
                ..w()
            },
            "resubmit_on_boot 재시작 복구 중복 재제출 허용",
            &["W7"],
            &[],
        ),
    ];
    let mut wn = 0;
    for (cfg, name, must, never) in wmuts {
        let (good, got) = check_workflow(name, &cfg, must, never, show);
        if good {
            wn += 1;
        }
        ok &= good;
        killed.extend(got);
    }
    println!("워크플로 변이 검출: {wn} / {}", wmuts.len());
    let w_unkilled: Vec<&str> = W_PROPS
        .iter()
        .copied()
        .filter(|p| !killed.contains(*p))
        .collect();
    println!(
        "워크플로 성질별 반례가 나온 설정이 있는 성질: {} / {}",
        W_PROPS.len() - w_unkilled.len(),
        W_PROPS.len()
    );
    if !w_unkilled.is_empty() {
        println!(
            "    !! 반례가 나온 설정이 없는 워크플로 성질: {}",
            w_unkilled.join(",")
        );
        ok = false;
    }
    ok
}
