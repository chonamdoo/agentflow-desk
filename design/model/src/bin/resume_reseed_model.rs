use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{explore, found, report, Outcome, Step, StepKind};

const PH_IDLE: i32 = 0;
const PH_QUEUED: i32 = 1;
const PH_LEASED: i32 = 2;
const PH_SPAWNED: i32 = 3;
const PH_SIDE_EFFECT: i32 = 4;
const PH_PROV_OK: i32 = 5;
const PH_PROV_FAIL: i32 = 6;
const PH_PROV_SNF: i32 = 7;
const PH_CANCELLED: i32 = 8;
const PH_STALE_COMMIT: i32 = 9;
const PH_DONE: i32 = 10;
const PH_FAILED: i32 = 11;

const SESS_DIRTY: i32 = -1;

const I_DB_TOK: usize = 0;
const I_DB_EPOCH: usize = 1;
const I_DB_BIND: usize = 2;
const I_CUR_BIND: usize = 3;
const I_HIST_VER: usize = 4;
const I_ESTOP: usize = 5;
const I_ENQ_ORDER: usize = 6;
const I_SPAWN_ORDER: usize = 7;
const I_SESS_USED: usize = 8;
const I_SESS_VER_1: usize = 9;
const I_SESS_VER_2: usize = 10;
const I_SESS_VER_3: usize = 11;
const I_SESS_BIND_1: usize = 12;
const I_SESS_BIND_2: usize = 13;
const I_SESS_BIND_3: usize = 14;
const I_PHASE_0: usize = 15;
const I_PHASE_1: usize = 16;
const I_LEASE_TOK_0: usize = 17;
const I_LEASE_TOK_1: usize = 18;
const I_LEASE_EPOCH_0: usize = 19;
const I_LEASE_EPOCH_1: usize = 20;
const I_TURN_BIND_0: usize = 21;
const I_TURN_BIND_1: usize = 22;
const I_ATTEMPT_0: usize = 23;
const I_ATTEMPT_1: usize = 24;
const I_HAD_EFFECT_0: usize = 25;
const I_HAD_EFFECT_1: usize = 26;
const I_RESUME_REQ_0: usize = 27;
const I_RESUME_REQ_1: usize = 28;

type State = [i32; 29];

const FIELD_NAMES: [&str; 29] = [
    "db_tok",
    "db_epoch",
    "db_bind",
    "cur_bind",
    "hist_ver",
    "estop",
    "enq_order",
    "spawn_order",
    "sess_used",
    "sess_ver_1",
    "sess_ver_2",
    "sess_ver_3",
    "sess_bind_1",
    "sess_bind_2",
    "sess_bind_3",
    "phase_0",
    "phase_1",
    "lease_tok_0",
    "lease_tok_1",
    "lease_epoch_0",
    "lease_epoch_1",
    "turn_bind_0",
    "turn_bind_1",
    "attempt_0",
    "attempt_1",
    "had_effect_0",
    "had_effect_1",
    "resume_req_0",
    "resume_req_1",
];

const INIT: State = [
    1, 1, 0, 0, 1, 0, 0, 0, 0, 1, SESS_DIRTY, SESS_DIRTY, 0, 0, 0, PH_IDLE, PH_IDLE, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0,
];

#[derive(Clone, Copy)]
struct Cfg {
    pre_clear: bool,
    rotate_on_done_only: bool,
    epoch_guard: bool,
    gate_serializes: bool,
    binding_checked: bool,
    retry_requires_zero_evidence: bool,
    retry_once: bool,
    estop_blocks_preclear: bool,
    estop_blocks_spawn: bool,
}

impl Default for Cfg {
    fn default() -> Self {
        Self {
            pre_clear: true,
            rotate_on_done_only: true,
            epoch_guard: true,
            gate_serializes: true,
            binding_checked: true,
            retry_requires_zero_evidence: true,
            retry_once: true,
            estop_blocks_preclear: true,
            estop_blocks_spawn: true,
        }
    }
}

fn phase_idx(turn: usize) -> usize {
    if turn == 0 {
        I_PHASE_0
    } else {
        I_PHASE_1
    }
}

fn lease_tok_idx(turn: usize) -> usize {
    if turn == 0 {
        I_LEASE_TOK_0
    } else {
        I_LEASE_TOK_1
    }
}

fn lease_epoch_idx(turn: usize) -> usize {
    if turn == 0 {
        I_LEASE_EPOCH_0
    } else {
        I_LEASE_EPOCH_1
    }
}

fn turn_bind_idx(turn: usize) -> usize {
    if turn == 0 {
        I_TURN_BIND_0
    } else {
        I_TURN_BIND_1
    }
}

fn attempt_idx(turn: usize) -> usize {
    if turn == 0 {
        I_ATTEMPT_0
    } else {
        I_ATTEMPT_1
    }
}

fn had_effect_idx(turn: usize) -> usize {
    if turn == 0 {
        I_HAD_EFFECT_0
    } else {
        I_HAD_EFFECT_1
    }
}

fn resume_req_idx(turn: usize) -> usize {
    if turn == 0 {
        I_RESUME_REQ_0
    } else {
        I_RESUME_REQ_1
    }
}

fn sess_ver_idx(tok: i32) -> usize {
    match tok {
        1 => I_SESS_VER_1,
        2 => I_SESS_VER_2,
        _ => I_SESS_VER_3,
    }
}

fn sess_bind_idx(tok: i32) -> usize {
    match tok {
        1 => I_SESS_BIND_1,
        2 => I_SESS_BIND_2,
        _ => I_SESS_BIND_3,
    }
}

fn out_gen(turn: usize) -> i32 {
    (turn as i32) + 2
}

fn is_running(phase: i32) -> bool {
    phase == PH_SPAWNED || phase == PH_SIDE_EFFECT
}

fn is_terminal(phase: i32) -> bool {
    phase == PH_DONE || phase == PH_FAILED
}

fn has_released_queue_ticket(phase: i32) -> bool {
    is_terminal(phase) || phase == PH_STALE_COMMIT
}

fn push_order(order: i32, turn: usize) -> i32 {
    match (order, turn) {
        (0, 0) => 1,
        (0, 1) => 2,
        (1, 1) => 3,
        (2, 0) => 4,
        _ => order,
    }
}

fn has_turn_in_order(order: i32, turn: usize) -> bool {
    match turn {
        0 => order == 1 || order == 3 || order == 4,
        _ => order == 2 || order == 3 || order == 4,
    }
}

fn is_queue_head(s: &State, turn: usize) -> bool {
    let enq = s[I_ENQ_ORDER];
    if turn == 0 {
        if enq == 1 || enq == 3 {
            true
        } else {
            has_released_queue_ticket(s[I_PHASE_1])
        }
    } else if enq == 2 || enq == 4 {
        true
    } else {
        has_released_queue_ticket(s[I_PHASE_0])
    }
}

fn spawn_violates_order(s: &State, turn: usize) -> bool {
    if has_turn_in_order(s[I_SPAWN_ORDER], turn) {
        return false;
    }
    let enq = s[I_ENQ_ORDER];
    if turn == 1 && enq == 3 {
        return !has_turn_in_order(s[I_SPAWN_ORDER], 0) && !is_terminal(s[I_PHASE_0]);
    }
    if turn == 0 && enq == 4 {
        return !has_turn_in_order(s[I_SPAWN_ORDER], 1) && !is_terminal(s[I_PHASE_1]);
    }
    false
}

fn clear_turn_runtime(t: &mut State, turn: usize) {
    t[lease_tok_idx(turn)] = 0;
    t[lease_epoch_idx(turn)] = 0;
    t[turn_bind_idx(turn)] = 0;
    t[had_effect_idx(turn)] = 0;
    t[resume_req_idx(turn)] = 0;
}

fn maybe_rotate_on_non_done(t: &mut State, s: &State, c: &Cfg, turn: usize) {
    if c.rotate_on_done_only || !has_turn_in_order(s[I_SPAWN_ORDER], turn) {
        return;
    }
    let epoch_ok = !c.epoch_guard || s[lease_epoch_idx(turn)] == s[I_DB_EPOCH];
    if epoch_ok {
        t[I_DB_TOK] = out_gen(turn);
        t[I_DB_BIND] = s[turn_bind_idx(turn)];
    }
}

fn push_step(out: &mut Vec<Step<State>>, label: String, kind: StepKind, target: Outcome<State>) {
    out.push(Step {
        label,
        kind,
        target,
    });
}

fn emit_state_invariants(s: &State, out: &mut Vec<Step<State>>) {
    if s[I_DB_TOK] != 0 && (is_running(s[I_PHASE_0]) || is_running(s[I_PHASE_1])) {
        push_step(
            out,
            "check:v4_db_tok_non_null_while_running".to_string(),
            StepKind::Env,
            Outcome::Viol("V4 db_tok is non-zero while a turn is spawned or has side effects"),
        );
    }
    if (s[I_ENQ_ORDER] == 3 && s[I_SPAWN_ORDER] == 4)
        || (s[I_ENQ_ORDER] == 4 && s[I_SPAWN_ORDER] == 3)
    {
        push_step(
            out,
            "check:v5_spawn_order_mismatch".to_string(),
            StepKind::Env,
            Outcome::Viol("V5 spawn_order differs from Enqueue order"),
        );
    }
    if s[I_ATTEMPT_0] > 1 || s[I_ATTEMPT_1] > 1 {
        push_step(
            out,
            "check:v6_retry_limit_exceeded".to_string(),
            StepKind::Env,
            Outcome::Viol("V6 attempt count exceeded 1"),
        );
    }
}

fn emit_global_env_steps(s: &State, out: &mut Vec<Step<State>>) {
    if s[I_ESTOP] == 0 {
        let mut t = *s;
        t[I_ESTOP] = 1;
        push_step(
            out,
            "env:EstopOn".to_string(),
            StepKind::Env,
            Outcome::State(t),
        );
    }

    if s[I_CUR_BIND] == 0 {
        let mut t = *s;
        t[I_CUR_BIND] = 1;
        push_step(
            out,
            "env:BindChange".to_string(),
            StepKind::Env,
            Outcome::State(t),
        );
    }

    let any_open = [0usize, 1usize]
        .iter()
        .any(|&i| s[phase_idx(i)] != PH_IDLE && !is_terminal(s[phase_idx(i)]));
    if any_open {
        let mut t = *s;
        for turn in 0..2 {
            let ph = s[phase_idx(turn)];
            if ph != PH_IDLE && !is_terminal(ph) {
                let ltok = s[lease_tok_idx(turn)];
                if is_running(ph) && ltok != 0 {
                    t[sess_ver_idx(ltok)] = SESS_DIRTY;
                }
                t[phase_idx(turn)] = PH_FAILED;
                clear_turn_runtime(&mut t, turn);
            }
        }
        push_step(
            out,
            "env:Crash".to_string(),
            StepKind::Env,
            Outcome::State(t),
        );
    }
}

fn emit_turn_queued_steps(s: &State, c: &Cfg, turn: usize, out: &mut Vec<Step<State>>) {
    let mut cancelled = *s;
    cancelled[phase_idx(turn)] = PH_CANCELLED;
    push_step(
        out,
        format!("env:Cancel({turn})"),
        StepKind::Env,
        Outcome::State(cancelled),
    );

    let mut dropped = *s;
    dropped[phase_idx(turn)] = PH_FAILED;
    clear_turn_runtime(&mut dropped, turn);
    push_step(
        out,
        format!("env:Drop({turn})"),
        StepKind::Env,
        Outcome::State(dropped),
    );

    let gate_allows = !c.gate_serializes || is_queue_head(s, turn);
    if !gate_allows {
        return;
    }

    if s[I_ESTOP] == 1 && c.estop_blocks_preclear {
        let mut failed = *s;
        failed[phase_idx(turn)] = PH_FAILED;
        clear_turn_runtime(&mut failed, turn);
        push_step(
            out,
            format!("prog:CommitFailed({turn},estop_before_preclear)"),
            StepKind::Prog,
            Outcome::State(failed),
        );
        return;
    }

    let bind_ok = !c.binding_checked || s[I_DB_BIND] == s[I_CUR_BIND];
    let granted_tok = if s[I_DB_TOK] != 0 && bind_ok {
        s[I_DB_TOK]
    } else {
        0
    };

    let mut leased = *s;
    leased[phase_idx(turn)] = PH_LEASED;
    leased[turn_bind_idx(turn)] = s[I_CUR_BIND];
    if c.pre_clear {
        leased[I_DB_TOK] = 0;
        leased[I_DB_BIND] = 0;
        leased[I_DB_EPOCH] = s[I_DB_EPOCH] + 1;
        leased[lease_epoch_idx(turn)] = leased[I_DB_EPOCH];
    } else {
        leased[lease_epoch_idx(turn)] = s[I_DB_EPOCH];
    }
    leased[lease_tok_idx(turn)] = granted_tok;
    leased[resume_req_idx(turn)] = i32::from(granted_tok != 0);
    push_step(
        out,
        format!("prog:PreClear({turn},tok={granted_tok})"),
        StepKind::Prog,
        Outcome::State(leased),
    );

    if granted_tok != 0 {
        let mut reseed = leased;
        reseed[lease_tok_idx(turn)] = 0;
        reseed[resume_req_idx(turn)] = 0;
        push_step(
            out,
            format!("prog:PreClear({turn},reseed_threshold)"),
            StepKind::Prog,
            Outcome::State(reseed),
        );
    }
}

fn emit_turn_leased_steps(s: &State, c: &Cfg, turn: usize, out: &mut Vec<Step<State>>) {
    let mut cancelled = *s;
    cancelled[phase_idx(turn)] = PH_CANCELLED;
    push_step(
        out,
        format!("env:Cancel({turn})"),
        StepKind::Env,
        Outcome::State(cancelled),
    );

    let mut dropped = *s;
    dropped[phase_idx(turn)] = PH_FAILED;
    clear_turn_runtime(&mut dropped, turn);
    push_step(
        out,
        format!("env:Drop({turn})"),
        StepKind::Env,
        Outcome::State(dropped),
    );

    if s[I_ESTOP] == 1 && c.estop_blocks_spawn {
        let mut failed = *s;
        failed[phase_idx(turn)] = PH_FAILED;
        clear_turn_runtime(&mut failed, turn);
        push_step(
            out,
            format!("prog:CommitFailed({turn},estop_before_spawn)"),
            StepKind::Prog,
            Outcome::State(failed),
        );
        return;
    }

    let ltok = s[lease_tok_idx(turn)];
    let tbind = s[turn_bind_idx(turn)];
    if s[I_ESTOP] == 1 {
        push_step(
            out,
            format!("prog:Spawn({turn},estop_active)"),
            StepKind::Prog,
            Outcome::Viol("V7 Spawn occurred while estop is active"),
        );
    }
    if spawn_violates_order(s, turn) {
        push_step(
            out,
            format!("prog:Spawn({turn},out_of_order)"),
            StepKind::Prog,
            Outcome::Viol("V5 Spawn occurred ahead of earlier enqueued turn"),
        );
    }
    if ltok != 0 {
        let bit = 1 << (ltok - 1);
        if (s[I_SESS_USED] & bit) != 0 {
            push_step(
                out,
                format!("prog:Spawn({turn},reused_tok={ltok})"),
                StepKind::Prog,
                Outcome::Viol("V1 session generation leased to more than one spawned turn"),
            );
        }
        if s[sess_ver_idx(ltok)] != s[I_HIST_VER] || s[sess_bind_idx(ltok)] != tbind {
            push_step(
                out,
                format!("prog:Spawn({turn},stale_or_bind_mismatch_tok={ltok})"),
                StepKind::Prog,
                Outcome::Viol("V2 Spawn used stale session version or mismatched binding"),
            );
        }
    }

    let mut spawned = *s;
    spawned[phase_idx(turn)] = PH_SPAWNED;
    spawned[I_SPAWN_ORDER] = push_order(s[I_SPAWN_ORDER], turn);
    if ltok != 0 {
        spawned[I_SESS_USED] = s[I_SESS_USED] | (1 << (ltok - 1));
    }
    push_step(
        out,
        format!("prog:Spawn({turn},tok={ltok})"),
        StepKind::Prog,
        Outcome::State(spawned),
    );
}

fn emit_turn_running_steps(s: &State, turn: usize, out: &mut Vec<Step<State>>) {
    let ph = s[phase_idx(turn)];
    let ltok = s[lease_tok_idx(turn)];
    let tbind = s[turn_bind_idx(turn)];
    let rreq = s[resume_req_idx(turn)];
    let next_gen = out_gen(turn);

    if ph == PH_SPAWNED {
        let mut eff = *s;
        eff[phase_idx(turn)] = PH_SIDE_EFFECT;
        eff[had_effect_idx(turn)] = 1;
        if ltok != 0 {
            eff[sess_ver_idx(ltok)] = SESS_DIRTY;
        }
        push_step(
            out,
            format!("env:ToolEffect({turn})"),
            StepKind::Env,
            Outcome::State(eff),
        );
    }

    let mut ok = *s;
    ok[phase_idx(turn)] = PH_PROV_OK;
    if ltok != 0 {
        ok[sess_ver_idx(ltok)] = SESS_DIRTY;
    }
    ok[sess_ver_idx(next_gen)] = s[I_HIST_VER] + 1;
    ok[sess_bind_idx(next_gen)] = tbind;
    push_step(
        out,
        format!("env:ProviderOk({turn})"),
        StepKind::Env,
        Outcome::State(ok),
    );

    let mut fail = *s;
    fail[phase_idx(turn)] = PH_PROV_FAIL;
    if ltok != 0 {
        fail[sess_ver_idx(ltok)] = SESS_DIRTY;
    }
    fail[sess_ver_idx(next_gen)] = SESS_DIRTY;
    fail[sess_bind_idx(next_gen)] = tbind;
    push_step(
        out,
        format!("env:ProviderFail({turn})"),
        StepKind::Env,
        Outcome::State(fail),
    );

    if rreq == 1 {
        let mut snf = *s;
        snf[phase_idx(turn)] = PH_PROV_SNF;
        if ltok != 0 {
            snf[sess_ver_idx(ltok)] = SESS_DIRTY;
        }
        snf[sess_ver_idx(next_gen)] = SESS_DIRTY;
        snf[sess_bind_idx(next_gen)] = tbind;
        push_step(
            out,
            format!("env:SessionNotFound({turn})"),
            StepKind::Env,
            Outcome::State(snf),
        );
    }

    let mut cancel = *s;
    cancel[phase_idx(turn)] = PH_CANCELLED;
    if ltok != 0 {
        cancel[sess_ver_idx(ltok)] = SESS_DIRTY;
    }
    cancel[sess_ver_idx(next_gen)] = SESS_DIRTY;
    cancel[sess_bind_idx(next_gen)] = tbind;
    push_step(
        out,
        format!("env:Cancel({turn})"),
        StepKind::Env,
        Outcome::State(cancel),
    );

    let mut dropped = *s;
    dropped[phase_idx(turn)] = PH_FAILED;
    if ltok != 0 {
        dropped[sess_ver_idx(ltok)] = SESS_DIRTY;
    }
    clear_turn_runtime(&mut dropped, turn);
    push_step(
        out,
        format!("env:Drop({turn})"),
        StepKind::Env,
        Outcome::State(dropped),
    );
}

fn emit_turn_prov_ok_steps(s: &State, c: &Cfg, turn: usize, out: &mut Vec<Step<State>>) {
    let mut dropped = *s;
    dropped[phase_idx(turn)] = PH_FAILED;
    clear_turn_runtime(&mut dropped, turn);
    push_step(
        out,
        format!("env:Drop({turn},before_done_commit)"),
        StepKind::Env,
        Outcome::State(dropped),
    );

    let mut stale = *s;
    stale[phase_idx(turn)] = PH_STALE_COMMIT;
    stale[lease_tok_idx(turn)] = 0;
    stale[had_effect_idx(turn)] = 0;
    stale[resume_req_idx(turn)] = 0;
    push_step(
        out,
        format!("env:TicketReleasedBeforeCommit({turn})"),
        StepKind::Env,
        Outcome::State(stale),
    );

    let mut db_fail = *s;
    db_fail[phase_idx(turn)] = PH_FAILED;
    maybe_rotate_on_non_done(&mut db_fail, s, c, turn);
    clear_turn_runtime(&mut db_fail, turn);
    push_step(
        out,
        format!("env:DoneUpdateFail({turn})"),
        StepKind::Env,
        Outcome::State(db_fail),
    );

    if s[I_ESTOP] == 1 {
        let mut failed = *s;
        failed[phase_idx(turn)] = PH_FAILED;
        maybe_rotate_on_non_done(&mut failed, s, c, turn);
        clear_turn_runtime(&mut failed, turn);
        push_step(
            out,
            format!("prog:CommitFailed({turn},estop_blocks_done)"),
            StepKind::Prog,
            Outcome::State(failed),
        );
        return;
    }

    let epoch_ok = !c.epoch_guard || s[lease_epoch_idx(turn)] == s[I_DB_EPOCH];
    let mut done_rot = *s;
    done_rot[I_HIST_VER] = s[I_HIST_VER] + 1;
    done_rot[phase_idx(turn)] = PH_DONE;
    if epoch_ok {
        done_rot[I_DB_TOK] = out_gen(turn);
        done_rot[I_DB_BIND] = s[turn_bind_idx(turn)];
    }
    clear_turn_runtime(&mut done_rot, turn);
    push_step(
        out,
        format!("prog:CommitDoneRotate({turn})"),
        StepKind::Prog,
        Outcome::State(done_rot),
    );

    let mut done_empty = *s;
    done_empty[I_HIST_VER] = s[I_HIST_VER] + 1;
    done_empty[phase_idx(turn)] = PH_DONE;
    clear_turn_runtime(&mut done_empty, turn);
    push_step(
        out,
        format!("prog:CommitDoneNoToken({turn})"),
        StepKind::Prog,
        Outcome::State(done_empty),
    );
}

fn emit_turn_stale_commit_steps(s: &State, c: &Cfg, turn: usize, out: &mut Vec<Step<State>>) {
    let mut dropped = *s;
    dropped[phase_idx(turn)] = PH_FAILED;
    clear_turn_runtime(&mut dropped, turn);
    push_step(
        out,
        format!("env:Drop({turn},stale_abandoned)"),
        StepKind::Env,
        Outcome::State(dropped),
    );

    if s[I_ESTOP] == 1 {
        let mut failed = *s;
        failed[phase_idx(turn)] = PH_FAILED;
        maybe_rotate_on_non_done(&mut failed, s, c, turn);
        clear_turn_runtime(&mut failed, turn);
        push_step(
            out,
            format!("prog:CommitFailed({turn},estop_blocks_stale_done)"),
            StepKind::Prog,
            Outcome::State(failed),
        );
        return;
    }

    let epoch_ok = !c.epoch_guard || s[lease_epoch_idx(turn)] == s[I_DB_EPOCH];
    let mut stale_done = *s;
    stale_done[I_HIST_VER] = s[I_HIST_VER] + 1;
    stale_done[phase_idx(turn)] = PH_DONE;
    if epoch_ok {
        stale_done[I_DB_TOK] = out_gen(turn);
        stale_done[I_DB_BIND] = s[turn_bind_idx(turn)];
    }
    clear_turn_runtime(&mut stale_done, turn);
    push_step(
        out,
        format!("prog:StaleCommitDoneRotate({turn})"),
        StepKind::Prog,
        Outcome::State(stale_done),
    );
}

fn emit_turn_snf_steps(s: &State, c: &Cfg, turn: usize, out: &mut Vec<Step<State>>) {
    let mut cancelled = *s;
    cancelled[phase_idx(turn)] = PH_CANCELLED;
    push_step(
        out,
        format!("env:Cancel({turn})"),
        StepKind::Env,
        Outcome::State(cancelled),
    );

    let mut dropped = *s;
    dropped[phase_idx(turn)] = PH_FAILED;
    clear_turn_runtime(&mut dropped, turn);
    push_step(
        out,
        format!("env:Drop({turn})"),
        StepKind::Env,
        Outcome::State(dropped),
    );

    let rreq = s[resume_req_idx(turn)];
    let eff = s[had_effect_idx(turn)];
    let att = s[attempt_idx(turn)];

    let can_retry = rreq == 1
        && (!c.retry_requires_zero_evidence || eff == 0)
        && (!c.estop_blocks_spawn || s[I_ESTOP] == 0)
        && (!c.retry_once || att == 0)
        && att < 2;

    if can_retry {
        if eff != 0 {
            push_step(
                out,
                format!("prog:Retry({turn},with_side_effect)"),
                StepKind::Prog,
                Outcome::Viol("V3 Retry occurred with non-zero side effect evidence"),
            );
        }
        if att + 1 > 1 {
            push_step(
                out,
                format!("prog:Retry({turn},attempt={})", att + 1),
                StepKind::Prog,
                Outcome::Viol("V6 Retry exceeded maximum attempt count of 1"),
            );
        }
        if s[I_ESTOP] == 1 {
            push_step(
                out,
                format!("prog:Retry({turn},estop_active)"),
                StepKind::Prog,
                Outcome::Viol("V7 Retry spawned while estop is active"),
            );
        }

        let mut retried = *s;
        retried[phase_idx(turn)] = PH_SPAWNED;
        retried[lease_tok_idx(turn)] = 0;
        retried[resume_req_idx(turn)] = i32::from(!c.retry_once);
        retried[had_effect_idx(turn)] = 0;
        retried[attempt_idx(turn)] = att + 1;
        push_step(
            out,
            format!("prog:Retry({turn},attempt={})", att + 1),
            StepKind::Prog,
            Outcome::State(retried),
        );
    } else {
        let mut failed = *s;
        failed[phase_idx(turn)] = PH_FAILED;
        maybe_rotate_on_non_done(&mut failed, s, c, turn);
        clear_turn_runtime(&mut failed, turn);
        push_step(
            out,
            format!("prog:CommitFailed({turn},snf_no_retry)"),
            StepKind::Prog,
            Outcome::State(failed),
        );
    }
}

fn trans(s: &State, c: &Cfg) -> Vec<Step<State>> {
    let mut out = Vec::new();
    emit_state_invariants(s, &mut out);
    emit_global_env_steps(s, &mut out);

    for turn in 0..2 {
        match s[phase_idx(turn)] {
            PH_IDLE => {
                if s[I_ESTOP] == 0 {
                    let mut t = *s;
                    t[phase_idx(turn)] = PH_QUEUED;
                    t[I_ENQ_ORDER] = push_order(s[I_ENQ_ORDER], turn);
                    push_step(
                        &mut out,
                        format!("prog:Enqueue({turn})"),
                        StepKind::Prog,
                        Outcome::State(t),
                    );
                }
            }
            PH_QUEUED => emit_turn_queued_steps(s, c, turn, &mut out),
            PH_LEASED => emit_turn_leased_steps(s, c, turn, &mut out),
            PH_SPAWNED | PH_SIDE_EFFECT => emit_turn_running_steps(s, turn, &mut out),
            PH_PROV_OK => emit_turn_prov_ok_steps(s, c, turn, &mut out),
            PH_STALE_COMMIT => emit_turn_stale_commit_steps(s, c, turn, &mut out),
            PH_PROV_FAIL | PH_CANCELLED => {
                let mut failed = *s;
                failed[phase_idx(turn)] = PH_FAILED;
                maybe_rotate_on_non_done(&mut failed, s, c, turn);
                clear_turn_runtime(&mut failed, turn);
                push_step(
                    &mut out,
                    format!("prog:CommitFailed({turn})"),
                    StepKind::Prog,
                    Outcome::State(failed),
                );
            }
            PH_PROV_SNF => emit_turn_snf_steps(s, c, turn, &mut out),
            _ => {}
        }
    }

    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    if is_running(s[I_PHASE_0]) || is_running(s[I_PHASE_1]) {
        return Vec::new();
    }
    let mut bad = Vec::new();
    for ph in [s[I_PHASE_0], s[I_PHASE_1]] {
        if ph != PH_IDLE && !is_terminal(ph) {
            bad.push("L1");
            break;
        }
    }
    bad
}

fn check_cfg(name: &str, cfg: &Cfg, props: Option<&[&str]>, must: &[&str], show: bool) -> bool {
    let res = explore(
        INIT,
        cfg,
        show,
        trans,
        sinks,
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    );
    let ok = report(name, &res, &FIELD_NAMES, must.is_empty(), props, show);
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

const VD_I_DB_TOK: usize = 0;
const VD_I_DB_SEQ: usize = 1;
const VD_I_HIST_SEQ: usize = 2;
const VD_I_SESS1_VER: usize = 3;
const VD_I_SESS1_USED: usize = 4;
const VD_I_ESTOP: usize = 5;
const VD_I_ENQ_ORDER: usize = 6;
const VD_I_SPAWN_ORDER: usize = 7;
const VD_I_VD_PHASE: usize = 8;
const VD_I_VD_USES_RESUME: usize = 9;
const VD_I_NORM_PHASE: usize = 10;
const VD_I_NORM_LEASE_TOK: usize = 11;
const VD_I_NORM_EXP_SEQ: usize = 12;

type VdState = [i32; 13];

const VD_FIELD_NAMES: [&str; 13] = [
    "db_tok",
    "db_seq",
    "hist_seq",
    "sess1_ver",
    "sess1_used",
    "estop",
    "enq_order",
    "spawn_order",
    "vd_phase",
    "vd_uses_resume",
    "norm_phase",
    "norm_lease_tok",
    "norm_exp_seq",
];

const VD_INIT: VdState = [1, 1, 1, 1, 0, 0, 0, 0, PH_IDLE, 0, PH_IDLE, 0, 0];

#[derive(Clone, Copy)]
struct VdCfg {
    vd_stateless_no_resume: bool,
    vd_no_rotate: bool,
    through_seq_in_binding: bool,
    gate_serializes: bool,
    estop_blocks_vd: bool,
}

impl Default for VdCfg {
    fn default() -> Self {
        Self {
            vd_stateless_no_resume: true,
            vd_no_rotate: true,
            through_seq_in_binding: true,
            gate_serializes: true,
            estop_blocks_vd: true,
        }
    }
}

fn vd_is_queue_head(s: &VdState, turn: usize) -> bool {
    let enq = s[VD_I_ENQ_ORDER];
    if turn == 0 {
        if enq == 1 || enq == 3 {
            true
        } else {
            is_terminal(s[VD_I_NORM_PHASE])
        }
    } else if enq == 2 || enq == 4 {
        true
    } else {
        is_terminal(s[VD_I_VD_PHASE])
    }
}

fn vd_spawn_violates_order(s: &VdState, turn: usize) -> bool {
    if has_turn_in_order(s[VD_I_SPAWN_ORDER], turn) {
        return false;
    }
    let enq = s[VD_I_ENQ_ORDER];
    if turn == 1 && enq == 3 {
        return !has_turn_in_order(s[VD_I_SPAWN_ORDER], 0) && !is_terminal(s[VD_I_VD_PHASE]);
    }
    if turn == 0 && enq == 4 {
        return !has_turn_in_order(s[VD_I_SPAWN_ORDER], 1) && !is_terminal(s[VD_I_NORM_PHASE]);
    }
    false
}

fn vd_trans(s: &VdState, c: &VdCfg) -> Vec<Step<VdState>> {
    let mut out = Vec::new();
    let push =
        |out: &mut Vec<Step<VdState>>, label: String, kind: StepKind, target: Outcome<VdState>| {
            out.push(Step {
                label,
                kind,
                target,
            });
        };

    if s[VD_I_DB_TOK] != 0
        && (s[VD_I_NORM_PHASE] == PH_SPAWNED
            || (s[VD_I_VD_PHASE] == PH_SPAWNED && s[VD_I_VD_USES_RESUME] == 1))
    {
        push(
            &mut out,
            "check:v4_db_tok_non_null_while_resuming_turn_spawned".to_string(),
            StepKind::Env,
            Outcome::Viol("V4 db_tok is non-zero while a resuming turn is spawned"),
        );
    }
    if (s[VD_I_ENQ_ORDER] == 3 && s[VD_I_SPAWN_ORDER] == 4)
        || (s[VD_I_ENQ_ORDER] == 4 && s[VD_I_SPAWN_ORDER] == 3)
    {
        push(
            &mut out,
            "check:v5_spawn_order_mismatch".to_string(),
            StepKind::Env,
            Outcome::Viol("V5 spawn_order differs from Enqueue order"),
        );
    }

    if s[VD_I_ESTOP] == 0 {
        let mut t = *s;
        t[VD_I_ESTOP] = 1;
        push(
            &mut out,
            "env:EstopOn".to_string(),
            StepKind::Env,
            Outcome::State(t),
        );
    }

    if s[VD_I_VD_PHASE] == PH_IDLE {
        let mut t = *s;
        t[VD_I_VD_PHASE] = PH_QUEUED;
        t[VD_I_HIST_SEQ] = s[VD_I_HIST_SEQ] + 1;
        t[VD_I_ENQ_ORDER] = push_order(s[VD_I_ENQ_ORDER], 0);
        push(
            &mut out,
            "env:EnqueueVisualDecision".to_string(),
            StepKind::Env,
            Outcome::State(t),
        );
    }

    if s[VD_I_NORM_PHASE] == PH_IDLE {
        let mut t = *s;
        t[VD_I_NORM_PHASE] = PH_QUEUED;
        t[VD_I_NORM_EXP_SEQ] = s[VD_I_HIST_SEQ];
        t[VD_I_HIST_SEQ] = s[VD_I_HIST_SEQ] + 1;
        t[VD_I_ENQ_ORDER] = push_order(s[VD_I_ENQ_ORDER], 1);
        push(
            &mut out,
            "env:EnqueueNormalTurn".to_string(),
            StepKind::Env,
            Outcome::State(t),
        );
    }

    if s[VD_I_VD_PHASE] == PH_QUEUED && (!c.gate_serializes || vd_is_queue_head(s, 0)) {
        if s[VD_I_ESTOP] == 1 && c.estop_blocks_vd {
            let mut failed = *s;
            failed[VD_I_VD_PHASE] = PH_FAILED;
            push(
                &mut out,
                "prog:VdBlockedByEstop".to_string(),
                StepKind::Prog,
                Outcome::State(failed),
            );
        } else {
            if s[VD_I_ESTOP] == 1 {
                push(
                    &mut out,
                    "prog:VdSpawn(estop_active)".to_string(),
                    StepKind::Prog,
                    Outcome::Viol("V7 visual_decision spawned while estop is active"),
                );
            }
            if vd_spawn_violates_order(s, 0) {
                push(
                    &mut out,
                    "prog:VdSpawn(out_of_order)".to_string(),
                    StepKind::Prog,
                    Outcome::Viol("V5 visual_decision spawned ahead of earlier turn"),
                );
            }
            let uses_resume = !c.vd_stateless_no_resume && s[VD_I_DB_TOK] == 1;
            if uses_resume && s[VD_I_SESS1_USED] == 1 {
                push(
                    &mut out,
                    "prog:VdSpawn(reused_tok=1)".to_string(),
                    StepKind::Prog,
                    Outcome::Viol("V1 visual_decision reused already-used session token"),
                );
            }
            let mut spawned = *s;
            spawned[VD_I_VD_PHASE] = PH_SPAWNED;
            spawned[VD_I_VD_USES_RESUME] = i32::from(uses_resume);
            spawned[VD_I_SPAWN_ORDER] = push_order(s[VD_I_SPAWN_ORDER], 0);
            if uses_resume {
                spawned[VD_I_SESS1_USED] = 1;
            }
            push(
                &mut out,
                format!("prog:VdSpawn(resume={uses_resume})"),
                StepKind::Prog,
                Outcome::State(spawned),
            );
        }
    }

    if s[VD_I_VD_PHASE] == PH_SPAWNED {
        let mut done = *s;
        done[VD_I_VD_PHASE] = PH_DONE;
        done[VD_I_VD_USES_RESUME] = 0;
        if s[VD_I_VD_USES_RESUME] == 1 {
            done[VD_I_SESS1_VER] = SESS_DIRTY;
        }
        if !c.vd_no_rotate && done[VD_I_DB_TOK] == 1 {
            done[VD_I_DB_SEQ] = done[VD_I_HIST_SEQ];
        }
        push(
            &mut out,
            "prog:VdDone".to_string(),
            StepKind::Prog,
            Outcome::State(done),
        );

        let mut fail = *s;
        fail[VD_I_VD_PHASE] = PH_FAILED;
        fail[VD_I_VD_USES_RESUME] = 0;
        if s[VD_I_VD_USES_RESUME] == 1 {
            fail[VD_I_SESS1_VER] = SESS_DIRTY;
        }
        push(
            &mut out,
            "env:VdFailOrCrash".to_string(),
            StepKind::Env,
            Outcome::State(fail),
        );
    }

    if s[VD_I_NORM_PHASE] == PH_QUEUED && (!c.gate_serializes || vd_is_queue_head(s, 1)) {
        if s[VD_I_ESTOP] == 1 {
            let mut failed = *s;
            failed[VD_I_NORM_PHASE] = PH_FAILED;
            push(
                &mut out,
                "prog:NormBlockedByEstop".to_string(),
                StepKind::Prog,
                Outcome::State(failed),
            );
        } else {
            let mut leased = *s;
            let raw_tok = s[VD_I_DB_TOK];
            leased[VD_I_DB_TOK] = 0;
            leased[VD_I_NORM_PHASE] = PH_LEASED;
            let bind_ok = !c.through_seq_in_binding || s[VD_I_DB_SEQ] == s[VD_I_NORM_EXP_SEQ];
            leased[VD_I_NORM_LEASE_TOK] = if raw_tok != 0 && bind_ok { raw_tok } else { 0 };
            push(
                &mut out,
                format!("prog:NormPreClear(tok={})", leased[VD_I_NORM_LEASE_TOK]),
                StepKind::Prog,
                Outcome::State(leased),
            );
        }
    }

    if s[VD_I_NORM_PHASE] == PH_LEASED {
        if s[VD_I_ESTOP] == 1 {
            let mut failed = *s;
            failed[VD_I_NORM_PHASE] = PH_FAILED;
            failed[VD_I_NORM_LEASE_TOK] = 0;
            push(
                &mut out,
                "prog:NormFailedEstopBeforeSpawn".to_string(),
                StepKind::Prog,
                Outcome::State(failed),
            );
        } else {
            if vd_spawn_violates_order(s, 1) {
                push(
                    &mut out,
                    "prog:NormSpawn(out_of_order)".to_string(),
                    StepKind::Prog,
                    Outcome::Viol("V5 normal turn spawned ahead of earlier visual_decision"),
                );
            }
            let ltok = s[VD_I_NORM_LEASE_TOK];
            if ltok == 1 {
                if s[VD_I_SESS1_USED] == 1 {
                    push(
                        &mut out,
                        "prog:NormSpawn(reused_tok=1)".to_string(),
                        StepKind::Prog,
                        Outcome::Viol("V1 normal turn reused already-used session token"),
                    );
                }
                if s[VD_I_SESS1_VER] != s[VD_I_NORM_EXP_SEQ] {
                    push(
                        &mut out,
                        "prog:NormSpawn(stale_sess1)".to_string(),
                        StepKind::Prog,
                        Outcome::Viol(
                            "V2 normal turn resumed stale session missing visual_decision",
                        ),
                    );
                }
            }
            let mut spawned = *s;
            spawned[VD_I_NORM_PHASE] = PH_SPAWNED;
            spawned[VD_I_SPAWN_ORDER] = push_order(s[VD_I_SPAWN_ORDER], 1);
            if ltok == 1 {
                spawned[VD_I_SESS1_USED] = 1;
            }
            push(
                &mut out,
                format!("prog:NormSpawn(tok={ltok})"),
                StepKind::Prog,
                Outcome::State(spawned),
            );
        }
    }

    if s[VD_I_NORM_PHASE] == PH_SPAWNED {
        let mut done = *s;
        done[VD_I_NORM_PHASE] = PH_DONE;
        if s[VD_I_NORM_LEASE_TOK] == 1 {
            done[VD_I_SESS1_VER] = SESS_DIRTY;
        }
        done[VD_I_NORM_LEASE_TOK] = 0;
        done[VD_I_DB_TOK] = 2;
        done[VD_I_DB_SEQ] = s[VD_I_NORM_EXP_SEQ] + 1;
        push(
            &mut out,
            "prog:NormDone".to_string(),
            StepKind::Prog,
            Outcome::State(done),
        );

        let mut fail = *s;
        fail[VD_I_NORM_PHASE] = PH_FAILED;
        if s[VD_I_NORM_LEASE_TOK] == 1 {
            fail[VD_I_SESS1_VER] = SESS_DIRTY;
        }
        fail[VD_I_NORM_LEASE_TOK] = 0;
        push(
            &mut out,
            "env:NormFailOrCrash".to_string(),
            StepKind::Env,
            Outcome::State(fail),
        );
    }

    out
}

fn vd_sinks(s: &VdState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    let vd_open = s[VD_I_VD_PHASE] != PH_IDLE && !is_terminal(s[VD_I_VD_PHASE]);
    let norm_open = s[VD_I_NORM_PHASE] != PH_IDLE && !is_terminal(s[VD_I_NORM_PHASE]);
    if vd_open || norm_open {
        bad.push("L1");
    }
    bad
}

fn check_vd_cfg(
    label: &str,
    cfg: &VdCfg,
    props: Option<&[&str]>,
    must: &[&str],
    show: bool,
) -> bool {
    let res = explore(
        VD_INIT,
        cfg,
        show,
        vd_trans,
        vd_sinks,
        None::<fn(&VdState) -> &'static str>,
        None::<fn(&VdState) -> bool>,
    );
    let ok = report(label, &res, &VD_FIELD_NAMES, must.is_empty(), props, show);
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
    let mut all_ok = true;

    println!("== 모델: Pre-clear Fail-Safe 1:1 --resume 재시드 프로토콜 (V1-V7) ==");
    let props = ["V1", "V2", "V3", "V4", "V5", "V6", "V7"];
    all_ok &= check_cfg(
        "설계(모든 장치 켬)",
        &Cfg::default(),
        Some(&props),
        &[],
        true,
    );

    println!("-- 변이 8종: 각 장치를 끄면 지정한 반례가 나와야 한다");
    let muts: [(Cfg, &str, &[&str]); 8] = [
        (
            Cfg {
                pre_clear: false,
                ..Cfg::default()
            },
            "mut_no_pre_clear",
            &["V1", "V2"],
        ),
        (
            Cfg {
                rotate_on_done_only: false,
                ..Cfg::default()
            },
            "mut_rotate_on_non_done",
            &["V2"],
        ),
        (
            Cfg {
                epoch_guard: false,
                ..Cfg::default()
            },
            "mut_no_epoch_guard",
            &["V4"],
        ),
        (
            Cfg {
                gate_serializes: false,
                ..Cfg::default()
            },
            "mut_no_gate_serializes",
            &["V5"],
        ),
        (
            Cfg {
                binding_checked: false,
                ..Cfg::default()
            },
            "mut_no_binding_check",
            &["V2"],
        ),
        (
            Cfg {
                retry_requires_zero_evidence: false,
                ..Cfg::default()
            },
            "mut_retry_with_side_effects",
            &["V3"],
        ),
        (
            Cfg {
                retry_once: false,
                ..Cfg::default()
            },
            "mut_unbounded_retry",
            &["V6"],
        ),
        (
            Cfg {
                estop_blocks_spawn: false,
                ..Cfg::default()
            },
            "mut_estop_allows_spawn",
            &["V7"],
        ),
    ];

    let mut detected = 0;
    for (cfg, name, must) in muts {
        let good = check_cfg(name, &cfg, None, must, show);
        if good {
            detected += 1;
        }
        all_ok &= good;
    }
    println!("변이 검출: {detected} / {}", muts.len());

    println!("== 모델 2: 무상태 visual_decision 턴과 일반 직접 턴 교차 (V1, V2, V4, V5, V7) ==");
    let vd_props = ["V1", "V2", "V4", "V5", "V7"];
    all_ok &= check_vd_cfg(
        "설계(무상태 visual_decision + through_seq 결합)",
        &VdCfg::default(),
        Some(&vd_props),
        &[],
        true,
    );
    let vd_muts: [(VdCfg, &str, &[&str]); 5] = [
        (
            VdCfg {
                vd_stateless_no_resume: false,
                ..VdCfg::default()
            },
            "mut_vd_resumes_db_tok",
            &["V4"],
        ),
        (
            VdCfg {
                vd_no_rotate: false,
                ..VdCfg::default()
            },
            "mut_vd_rotates_resume",
            &["V2"],
        ),
        (
            VdCfg {
                through_seq_in_binding: false,
                ..VdCfg::default()
            },
            "mut_vd_skips_through_seq_binding",
            &["V2"],
        ),
        (
            VdCfg {
                gate_serializes: false,
                ..VdCfg::default()
            },
            "mut_vd_no_gate_serializes",
            &["V5"],
        ),
        (
            VdCfg {
                estop_blocks_vd: false,
                ..VdCfg::default()
            },
            "mut_vd_ignores_estop",
            &["V7"],
        ),
    ];
    let mut vd_detected = 0;
    for (cfg, name, must) in vd_muts {
        let good = check_vd_cfg(name, &cfg, None, must, show);
        if good {
            vd_detected += 1;
        }
        all_ok &= good;
    }
    println!(
        "visual_decision 변이 검출: {vd_detected} / {}",
        vd_muts.len()
    );
    println!(
        "결과: {}",
        if all_ok {
            "기대대로"
        } else {
            "기대와 다른 항목 있음"
        }
    );

    if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_explore(cfg: &Cfg) -> af_design_model::ExploreResult<State> {
        explore(
            INIT,
            cfg,
            false,
            trans,
            sinks,
            None::<fn(&State) -> &'static str>,
            None::<fn(&State) -> bool>,
        )
    }

    #[test]
    fn default_config_satisfies_v1_through_v7() {
        let res = run_explore(&Cfg::default());
        assert!(
            found(&res).is_empty(),
            "expected zero counterexamples, got {:?}",
            found(&res)
        );
    }

    #[test]
    fn all_eight_mutations_produce_expected_counterexamples() {
        let cases: [(Cfg, &[&str]); 8] = [
            (
                Cfg {
                    pre_clear: false,
                    ..Cfg::default()
                },
                &["V1", "V2"],
            ),
            (
                Cfg {
                    rotate_on_done_only: false,
                    ..Cfg::default()
                },
                &["V2"],
            ),
            (
                Cfg {
                    epoch_guard: false,
                    ..Cfg::default()
                },
                &["V4"],
            ),
            (
                Cfg {
                    gate_serializes: false,
                    ..Cfg::default()
                },
                &["V5"],
            ),
            (
                Cfg {
                    binding_checked: false,
                    ..Cfg::default()
                },
                &["V2"],
            ),
            (
                Cfg {
                    retry_requires_zero_evidence: false,
                    ..Cfg::default()
                },
                &["V3"],
            ),
            (
                Cfg {
                    retry_once: false,
                    ..Cfg::default()
                },
                &["V6"],
            ),
            (
                Cfg {
                    estop_blocks_spawn: false,
                    ..Cfg::default()
                },
                &["V7"],
            ),
        ];

        for (idx, (cfg, expected)) in cases.iter().enumerate() {
            let res = run_explore(cfg);
            let got: BTreeSet<String> = found(&res)
                .into_iter()
                .map(|n| n.split('(').next().unwrap_or("").to_string())
                .collect();
            for prop in *expected {
                assert!(
                    got.contains(*prop),
                    "mutation {idx} missing expected violation {prop}, got {got:?}"
                );
            }
        }
    }

    #[test]
    fn disabling_epoch_guard_and_gate_together_also_triggers_v4() {
        let res = run_explore(&Cfg {
            epoch_guard: false,
            gate_serializes: false,
            ..Cfg::default()
        });
        let got: BTreeSet<String> = found(&res)
            .into_iter()
            .map(|n| n.split('(').next().unwrap_or("").to_string())
            .collect();
        assert!(got.contains("V4"), "expected V4, got {got:?}");
    }

    #[test]
    fn estop_before_preclear_guard_prevents_clearing_db_token() {
        let mut queued_estop = INIT;
        queued_estop[I_ESTOP] = 1;
        queued_estop[I_ENQ_ORDER] = 1;
        queued_estop[I_PHASE_0] = PH_QUEUED;

        let guarded_steps = trans(&queued_estop, &Cfg::default());
        let fail_step = guarded_steps
            .into_iter()
            .find(|st| st.label == "prog:CommitFailed(0,estop_before_preclear)")
            .expect("estop failure step must exist");
        match fail_step.target {
            Outcome::State(next) => {
                assert_eq!(next[I_DB_TOK], 1);
                assert_eq!(next[I_DB_EPOCH], 1);
                assert_eq!(next[I_PHASE_0], PH_FAILED);
            }
            _ => panic!("expected state transition"),
        }

        let unguarded_steps = trans(
            &queued_estop,
            &Cfg {
                estop_blocks_preclear: false,
                ..Cfg::default()
            },
        );
        let preclear_step = unguarded_steps
            .into_iter()
            .find(|st| st.label == "prog:PreClear(0,tok=1)")
            .expect("unguarded preclear step must exist");
        match preclear_step.target {
            Outcome::State(next) => {
                assert_eq!(next[I_DB_TOK], 0);
                assert_eq!(next[I_DB_EPOCH], 2);
                assert_eq!(next[I_PHASE_0], PH_LEASED);
            }
            _ => panic!("expected state transition"),
        }
    }

    #[test]
    fn non_resume_turn_never_emits_session_not_found_and_retry_clears_resume_req() {
        let mut fresh_spawned = INIT;
        fresh_spawned[I_DB_TOK] = 0;
        fresh_spawned[I_DB_EPOCH] = 2;
        fresh_spawned[I_ENQ_ORDER] = 1;
        fresh_spawned[I_SPAWN_ORDER] = 1;
        fresh_spawned[I_PHASE_0] = PH_SPAWNED;
        fresh_spawned[I_LEASE_TOK_0] = 0;
        fresh_spawned[I_RESUME_REQ_0] = 0;

        let fresh_steps = trans(&fresh_spawned, &Cfg::default());
        assert!(
            !fresh_steps
                .iter()
                .any(|st| st.label.starts_with("env:SessionNotFound")),
            "non-resume turn must not emit SessionNotFound"
        );

        let mut snf_state = INIT;
        snf_state[I_DB_TOK] = 0;
        snf_state[I_DB_EPOCH] = 2;
        snf_state[I_ENQ_ORDER] = 1;
        snf_state[I_SPAWN_ORDER] = 1;
        snf_state[I_PHASE_0] = PH_PROV_SNF;
        snf_state[I_LEASE_TOK_0] = 1;
        snf_state[I_RESUME_REQ_0] = 1;

        let retry_steps = trans(&snf_state, &Cfg::default());
        let retry = retry_steps
            .into_iter()
            .find(|st| st.label == "prog:Retry(0,attempt=1)")
            .expect("retry step must exist");
        match retry.target {
            Outcome::State(next) => {
                assert_eq!(next[I_LEASE_TOK_0], 0);
                assert_eq!(next[I_RESUME_REQ_0], 0);
                assert_eq!(next[I_ATTEMPT_0], 1);
                let after_retry = trans(&next, &Cfg::default());
                assert!(
                    !after_retry
                        .iter()
                        .any(|st| st.label.starts_with("env:SessionNotFound")),
                    "retried fresh turn must not emit SessionNotFound"
                );
            }
            _ => panic!("expected state transition"),
        }
    }

    #[test]
    fn visual_decision_model_has_zero_counterexamples_and_detects_all_mutations() {
        let clean = explore(
            VD_INIT,
            &VdCfg::default(),
            false,
            vd_trans,
            vd_sinks,
            None::<fn(&VdState) -> &'static str>,
            None::<fn(&VdState) -> bool>,
        );
        assert!(
            found(&clean).is_empty(),
            "expected zero counterexamples, got {:?}",
            found(&clean)
        );
        let cases: [(VdCfg, &str); 5] = [
            (
                VdCfg {
                    vd_stateless_no_resume: false,
                    ..VdCfg::default()
                },
                "V4",
            ),
            (
                VdCfg {
                    vd_no_rotate: false,
                    ..VdCfg::default()
                },
                "V2",
            ),
            (
                VdCfg {
                    through_seq_in_binding: false,
                    ..VdCfg::default()
                },
                "V2",
            ),
            (
                VdCfg {
                    gate_serializes: false,
                    ..VdCfg::default()
                },
                "V5",
            ),
            (
                VdCfg {
                    estop_blocks_vd: false,
                    ..VdCfg::default()
                },
                "V7",
            ),
        ];
        for (idx, (cfg, prop)) in cases.iter().enumerate() {
            let res = explore(
                VD_INIT,
                cfg,
                false,
                vd_trans,
                vd_sinks,
                None::<fn(&VdState) -> &'static str>,
                None::<fn(&VdState) -> bool>,
            );
            let got: BTreeSet<String> = found(&res)
                .into_iter()
                .map(|n| n.split('(').next().unwrap_or("").to_string())
                .collect();
            assert!(
                got.contains(*prop),
                "vd mutation {idx} missing expected {prop}, got {got:?}"
            );
        }
    }
}
