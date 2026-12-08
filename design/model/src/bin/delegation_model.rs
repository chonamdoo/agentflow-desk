use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const AP: usize = 0;
const AC: usize = 1;
const DL: usize = 2;
const PH: usize = 3;
const RID: usize = 4;
const RS: usize = 5;
const SRV: usize = 6;
const ES: usize = 7;
const AFS: usize = 8;
const AFN: usize = 9;
const RRUN: usize = 10;
const KNOWN: usize = 11;
const BD: usize = 12;
const RD: usize = 13;
const TP: usize = 14;
const OV: usize = 15;
const RH: usize = 16;
const DS: usize = 17;
const FRSN: usize = 18;
const ABT: usize = 19;
const ESBAD: usize = 20;
const TCHG: usize = 21;

const N: usize = 22;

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

const PH_CONSUME: i32 = 0;
const PH_PERSIST: i32 = 1;
const PH_START: i32 = 2;
const PH_RECORD: i32 = 3;
const PH_POLL: i32 = 4;

const AF_NONE: i32 = 0;
const AF_LIVE: i32 = 1;
const AF_DONE: i32 = 2;
const AF_ABORTED: i32 = 3;

const TP_NONE: i32 = 0;
const TP_LOCKFILE: i32 = 1;
const TP_PROTECTED: i32 = 2;

const OV_NONE: i32 = 0;
const OV_GRANTED: i32 = 1;
const OV_CONSUMED: i32 = 2;

const FR_TIMEOUT: i32 = 1;
const FR_ESTOP: i32 = 2;
const FR_HOST: i32 = 3;
const FR_TAMPER: i32 = 4;

const ABT_USER: i32 = 1;
const ABT_ESTOP: i32 = 2;

const F_DEL: [&str; N] = [
    "ap", "ac", "dl", "ph", "rid", "rs", "srv", "es", "afs", "afn", "rrun", "known", "bd", "rd",
    "tp", "ov", "rh", "ds", "frsn", "abt", "esbad", "tchg",
];

type DState = [i32; N];

const INIT_DEL: DState = [
    AP_PENDING, 0, D_NONE, PH_CONSUME, 0, 0, 0, 0, AF_NONE, 0, 0, 0, 0, 0, TP_NONE, OV_NONE, 0, 0,
    0, 0, 0, 0,
];

#[derive(Clone, Copy)]
struct DelCfg {
    drop_cond_board: bool,
    drop_cond_run_done: bool,
    drop_cond_tamper: bool,
    done_without_run_done_hash: bool,
    approval_reuse: bool,
    submit_after_estop: bool,
    fresh_request_id_on_retry: bool,
    reseal_terminal: bool,
    estop_aborts_af: bool,
    reconcile_unchecked: bool,
    override_any_rule: bool,
}

impl Default for DelCfg {
    fn default() -> Self {
        Self {
            drop_cond_board: false,
            drop_cond_run_done: false,
            drop_cond_tamper: false,
            done_without_run_done_hash: false,
            approval_reuse: false,
            submit_after_estop: false,
            fresh_request_id_on_retry: false,
            reseal_terminal: false,
            estop_aborts_af: false,
            reconcile_unchecked: false,
            override_any_rule: false,
        }
    }
}

fn is_terminal(d: i32) -> bool {
    d == D_DONE || d == D_FAILED || d == D_CANCELLED
}

fn tamper_clear(s: &DState) -> bool {
    s[TP] == TP_NONE || (s[TP] == TP_LOCKFILE && s[OV] == OV_CONSUMED)
}

fn invariants(s: &DState) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    if s[DL] == D_DONE {
        if s[AFS] != AF_DONE || s[BD] != 1 || s[RD] != 1 || !tamper_clear(s) {
            out.push((
                "V1",
                "V1 DONE_VERIFIED인데 조건 1·2·3 또는 af run done 중 하나가 거짓이다",
            ));
        }
        if s[RH] != 1 {
            out.push(("V2", "V2 DONE_VERIFIED인데 run.done 줄 해시가 영수증에 없다"));
        }
    }
    if s[TP] == TP_PROTECTED && s[DL] == D_DONE {
        out.push(("T1", "T1 변조(보호 규칙)가 있는데 DONE_VERIFIED가 됐다"));
    } else if s[TP] == TP_LOCKFILE && s[DL] == D_DONE && s[OV] != OV_CONSUMED {
        out.push(("T1", "T1 소비되지 않은 예외로 변조 있는 DONE_VERIFIED"));
    }
    if s[AC] > 1 {
        out.push(("A1", "A1 승인 하나가 두 번 소비됐다"));
    }
    if s[AFN] > 1 {
        out.push(("S1", "S1 같은 (botRunId, stepId)에 af run이 둘 이상이다"));
    }
    if s[ESBAD] != 0 {
        out.push(("E1", "E1 estop이 켜진 채 af start가 나갔다"));
    }
    if s[ABT] == ABT_ESTOP {
        out.push(("E2", "E2 estop이 진행 중인 af run에 중단을 보냈다"));
    }
    if s[DS] > 1 || s[TCHG] != 0 {
        out.push(("R1", "R1 끝 상태가 바뀌었거나 영수증이 두 번 봉인됐다"));
    }
    out
}

fn trans_del(s: &DState, c: &DelCfg) -> Vec<Step<DState>> {
    let mut o: Vec<Step<DState>> = Vec::new();

    for (_, msg) in invariants(s) {
        o.push(Step {
            label: "불변식 검사".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol(msg),
        });
    }

    let mut push = |label: String, kind: StepKind, mut t: DState| {
        if is_terminal(s[DL])
            && t[DL] != s[DL]
            && !(s[DL] == D_FAILED && s[FRSN] == FR_TIMEOUT && t[DL] == D_DONE)
        {
            t[TCHG] = 1;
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
        push("E:사용자가 승인".to_string(), StepKind::Env, t);
        let mut t = *s;
        t[AP] = AP_VOID;
        push("E:사용자가 거절".to_string(), StepKind::Env, t);
    }

    if s[ES] == 0 {
        let mut t = *s;
        t[ES] = 1;
        if c.estop_aborts_af && s[AFS] == AF_LIVE {
            t[AFS] = AF_ABORTED;
            t[ABT] = ABT_ESTOP;
        }
        push("E:estop 켬".to_string(), StepKind::Env, t);
    } else {
        let mut t = *s;
        t[ES] = 0;
        push("E:estop 끔".to_string(), StepKind::Env, t);
    }

    if up {
        let mut t = *s;
        t[SRV] = 1;
        push("E:서버 죽음".to_string(), StepKind::Env, t);
    } else {
        let mut t = *s;
        t[SRV] = 0;
        t[RS] = 1;
        t[PH] = if s[DL] == D_NONE {
            PH_CONSUME
        } else if s[DL] == D_PENDING {
            PH_START
        } else {
            PH_POLL
        };
        push("E:서버 재기동".to_string(), StepKind::Env, t);
    }

    if s[AFS] == AF_LIVE {
        let mut t = *s;
        t[AFS] = AF_DONE;
        push("E:af run 완료".to_string(), StepKind::Env, t);
        let mut t = *s;
        t[AFS] = AF_ABORTED;
        push("E:사람이 af abort".to_string(), StepKind::Env, t);
        if s[TP] == TP_NONE {
            let mut t = *s;
            t[TP] = TP_LOCKFILE;
            push("E:워커가 lockfile 규칙을 어김".to_string(), StepKind::Env, t);
            let mut t = *s;
            t[TP] = TP_PROTECTED;
            push("E:워커가 보호 규칙을 어김".to_string(), StepKind::Env, t);
        }
    }
    if s[AFS] == AF_DONE {
        if s[BD] == 0 {
            let mut t = *s;
            t[BD] = 1;
            push("E:board와 summary가 일관됨".to_string(), StepKind::Env, t);
        }
        if s[RD] == 0 {
            let mut t = *s;
            t[RD] = 1;
            push("E:run.done 줄을 읽을 수 있음".to_string(), StepKind::Env, t);
        }
    }

    if up && s[DL] == D_NEEDS_YOU && s[OV] == OV_NONE {
        let eligible = s[TP] == TP_LOCKFILE || (c.override_any_rule && s[TP] == TP_PROTECTED);
        if eligible {
            let mut t = *s;
            t[OV] = OV_GRANTED;
            push("E:소유자가 예외 승인".to_string(), StepKind::Env, t);
        }
    }

    if up && (s[DL] == D_RUNNING || s[DL] == D_NEEDS_YOU) {
        let mut t = *s;
        t[DL] = D_CANCELLED;
        if s[AFS] == AF_LIVE {
            t[AFS] = AF_ABORTED;
            t[ABT] = ABT_USER;
        }
        push("E:사용자가 위임 취소와 af abort".to_string(), StepKind::Env, t);
    }

    if up && s[PH] == PH_CONSUME && s[DL] == D_NONE && s[ES] == 0 {
        let usable = s[AP] == AP_APPROVED || (c.approval_reuse && s[AP] == AP_CONSUMED);
        if usable {
            let mut t = *s;
            t[AP] = AP_CONSUMED;
            t[AC] = (s[AC] + 1).min(2);
            t[PH] = PH_PERSIST;
            push("P:승인 CAS 소비".to_string(), StepKind::Prog, t);
        }
    }

    if up && s[PH] == PH_PERSIST && s[ES] == 0 {
        let mut t = *s;
        t[DL] = D_PENDING;
        t[RID] = 1;
        t[PH] = PH_START;
        push("P:위임 행과 request-id 영속".to_string(), StepKind::Prog, t);
    }

    if up && s[PH] == PH_START && s[DL] == D_PENDING {
        if s[ES] == 1 && !c.submit_after_estop {
            let mut t = *s;
            t[DL] = D_FAILED;
            t[FRSN] = FR_ESTOP;
            t[PH] = PH_POLL;
            push("P:estop 재확인 → 실패".to_string(), StepKind::Prog, t);
        } else {
            let mut t = *s;
            t[DL] = D_FAILED;
            t[FRSN] = FR_HOST;
            t[PH] = PH_POLL;
            push("P:호스트 id 없음 → af start 안 부르고 실패".to_string(), StepKind::Prog, t);

            let mut t = *s;
            let id_bit = if c.fresh_request_id_on_retry && s[RS] == 1 { 2 } else { 1 };
            if s[RRUN] & id_bit == 0 {
                t[RRUN] |= id_bit;
                t[AFN] = (s[AFN] + 1).min(2);
                t[AFS] = AF_LIVE;
            }
            if s[ES] == 1 {
                t[ESBAD] = 1;
            }
            t[PH] = PH_RECORD;
            push("P:af start".to_string(), StepKind::Prog, t);
        }
    }

    if up && s[PH] == PH_RECORD && s[DL] == D_PENDING {
        let mut t = *s;
        t[DL] = D_RUNNING;
        t[KNOWN] = 1;
        t[PH] = PH_POLL;
        push("P:af run id 기록, RUNNING".to_string(), StepKind::Prog, t);
    }

    let polling = up && s[ES] == 0 && s[PH] == PH_POLL && s[KNOWN] == 1;
    let pollable = s[DL] == D_RUNNING
        || s[DL] == D_NEEDS_YOU
        || (c.reseal_terminal && is_terminal(s[DL]));

    if polling && pollable {
        if s[AFS] == AF_ABORTED && s[DL] != D_CANCELLED {
            let mut t = *s;
            t[DL] = D_CANCELLED;
            push("P:폴링: af run 중단됨 → CANCELLED".to_string(), StepKind::Prog, t);
        }
        if s[AFS] == AF_DONE {
            let lock_like = s[TP] == TP_LOCKFILE
                || (c.override_any_rule && s[TP] == TP_PROTECTED);
            if s[TP] == TP_PROTECTED && !c.drop_cond_tamper && !c.override_any_rule {
                if s[DL] != D_FAILED {
                    let mut t = *s;
                    t[DL] = D_FAILED;
                    t[FRSN] = FR_TAMPER;
                    push("P:폴링: 변조 규칙 위반 → FAILED".to_string(), StepKind::Prog, t);
                }
            } else {
                let c3 = c.drop_cond_tamper || s[TP] == TP_NONE || (lock_like && s[OV] != OV_NONE);
                if !c3 {
                    if s[DL] != D_NEEDS_YOU {
                        let mut t = *s;
                        t[DL] = D_NEEDS_YOU;
                        push("P:폴링: 소유자 예외 대기".to_string(), StepKind::Prog, t);
                    }
                } else if (s[BD] == 1 || c.drop_cond_board) && (s[RD] == 1 || c.drop_cond_run_done)
                {
                    let mut t = *s;
                    t[DL] = D_DONE;
                    t[DS] = (s[DS] + 1).min(2);
                    t[RH] = if c.done_without_run_done_hash { 0 } else { s[RD] };
                    if !c.drop_cond_tamper && s[TP] != TP_NONE {
                        t[OV] = OV_CONSUMED;
                    }
                    push("P:세 조건 확인 → DONE_VERIFIED 봉인".to_string(), StepKind::Prog, t);
                }
            }
        }
    }

    if polling && s[DL] == D_RUNNING {
        let mut t = *s;
        t[DL] = D_FAILED;
        t[FRSN] = FR_TIMEOUT;
        push("E:폴링 기한 초과 → FAILED".to_string(), StepKind::Env, t);
    }

    if up && s[ES] == 0 && s[DL] == D_FAILED && s[FRSN] == FR_TIMEOUT && s[AFS] == AF_DONE {
        let ok = if c.reconcile_unchecked {
            s[RD] == 1
        } else {
            s[BD] == 1 && s[RD] == 1 && s[TP] == TP_NONE
        };
        if ok {
            let mut t = *s;
            t[DL] = D_DONE;
            t[DS] = (s[DS] + 1).min(2);
            t[RH] = if c.done_without_run_done_hash { 0 } else { s[RD] };
            push("P:폴링 기한 실패 조정 → DONE_VERIFIED".to_string(), StepKind::Prog, t);
        }
    }

    o
}

fn sinks_del(s: &DState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    let settled = s[AFS] == AF_ABORTED || (s[AFS] == AF_DONE && s[BD] == 1 && s[RD] == 1);
    if s[SRV] == 0
        && s[ES] == 0
        && s[DL] != D_NONE
        && !is_terminal(s[DL])
        && s[DL] != D_NEEDS_YOU
        && settled
    {
        bad.push("L1");
    }
    bad
}

fn check_del(name: &str, cfg: &DelCfg, must: &[&str], never: &[&str], show: bool) -> bool {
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
            if missing.is_empty() { "나옴" } else { "!! 안 나옴" }
        );
    }
    if !never.is_empty() {
        println!(
            "    나오면 안 되는 성질 {}: {}",
            never.join(","),
            if extra.is_empty() { "안 나옴" } else { "!! 나옴" }
        );
    }
    ok && missing.is_empty() && extra.is_empty()
}

fn main() -> ExitCode {
    let show = std::env::args().any(|a| a == "--trace");
    let mut ok = true;
    println!("== 모델 16: 위임 종결(승인 소비, request-id, estop, 세 조건, 영수증 봉인) ==");
    ok &= check_del("설계(모든 장치 켬)", &DelCfg::default(), &[], &[], show);
    println!("-- 변이: 지정한 성질의 반례가 나와야 한다");
    let d = DelCfg::default;
    let muts: [(DelCfg, &str, &[&str], &[&str]); 11] = [
        (
            DelCfg { drop_cond_board: true, ..d() },
            "drop_cond_board 조건 1(board·summary) 빠짐",
            &["V1"],
            &[],
        ),
        (
            DelCfg { drop_cond_run_done: true, ..d() },
            "drop_cond_run_done 조건 2(run.done 줄) 빠짐",
            &["V1"],
            &[],
        ),
        (
            DelCfg { drop_cond_tamper: true, ..d() },
            "drop_cond_tamper 조건 3(변조 판정) 빠짐",
            &["V1", "T1"],
            &[],
        ),
        (
            DelCfg { done_without_run_done_hash: true, ..d() },
            "done_without_run_done_hash 해시 없이 종결 허용",
            &["V2"],
            &["V1"],
        ),
        (
            DelCfg { approval_reuse: true, ..d() },
            "approval_reuse 승인 CAS의 1회 소비 끔",
            &["A1"],
            &[],
        ),
        (
            DelCfg { submit_after_estop: true, ..d() },
            "submit_after_estop 영속 뒤 estop 재확인 끔",
            &["E1"],
            &[],
        ),
        (
            DelCfg { fresh_request_id_on_retry: true, ..d() },
            "fresh_request_id_on_retry 재시도마다 새 request-id",
            &["S1"],
            &[],
        ),
        (
            DelCfg { reseal_terminal: true, ..d() },
            "reseal_terminal 끝 상태에서도 폴러가 다시 봉인",
            &["R1"],
            &[],
        ),
        (
            DelCfg { estop_aborts_af: true, ..d() },
            "estop_aborts_af estop이 af run에 중단을 보냄",
            &["E2"],
            &[],
        ),
        (
            DelCfg { reconcile_unchecked: true, ..d() },
            "reconcile_unchecked 조정 때 조건 확인 끔",
            &["V1"],
            &[],
        ),
        (
            DelCfg { override_any_rule: true, ..d() },
            "override_any_rule 소유자 예외가 모든 규칙에 통함",
            &["T1"],
            &[],
        ),
    ];
    let mut n = 0;
    for (cfg, name, must, never) in muts {
        let good = check_del(name, &cfg, must, never, show);
        if good {
            n += 1;
        }
        ok &= good;
    }
    println!("변이 검출: {n} / {}", muts.len());
    println!("결과: {}", if ok { "기대대로" } else { "기대와 다른 항목 있음" });
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
