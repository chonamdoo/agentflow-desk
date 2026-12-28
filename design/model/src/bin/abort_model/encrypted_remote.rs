use std::collections::BTreeSet;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const TRUST_ACTIVE: i32 = 0;
const TRUST_REVOKED: i32 = 1;

const HOST_KEY_PINNED: i32 = 0;
const HOST_KEY_CHANGED: i32 = 1;

const TICKET_NONE: i32 = 0;
const TICKET_VALID: i32 = 1;
const TICKET_CONSUMED: i32 = 2;
const TICKET_EXPIRED: i32 = 3;

const PATH_NONE: i32 = 0;
const PATH_WIFI: i32 = 1;
const PATH_RELAY_5G: i32 = 2;

const CAND_NONE: i32 = 0;
const CAND_MSG1: i32 = 1;
const CAND_AUTHED: i32 = 2;

const CK_NONE: i32 = 0;
const CK_FULL_AUTH: i32 = 1;
const CK_TICKET_VALID: i32 = 2;
const CK_TICKET_EXPIRED: i32 = 3;
const CK_TICKET_CONSUMED: i32 = 4;

const RUN_ACTIVE: i32 = 0;
const RUN_STOP_DURABLE: i32 = 1;

const AREQ_NONE: i32 = 0;
const AREQ_INFLIGHT_CUR: i32 = 1;
const AREQ_INFLIGHT_OLD: i32 = 2;
const AREQ_ACK_LOST: i32 = 3;
const AREQ_ACKED: i32 = 4;

const VIEW_RUNNING: i32 = 0;
const VIEW_UNKNOWN: i32 = 1;
const VIEW_STOPPED: i32 = 2;
const VIEW_REVOKED: i32 = 3;

const MUT_NONE: i32 = 0;
const MUT_INFLIGHT_CUR: i32 = 1;
const MUT_INFLIGHT_OLD: i32 = 2;
const MUT_ACK_LOST: i32 = 3;
const MUT_CONFIRMED: i32 = 4;

const MAX_GEN: i32 = 3;

const IDX_TRUST: usize = 0;
const IDX_HOST_KEY: usize = 1;
const IDX_TICKET: usize = 2;
const IDX_PATH: usize = 3;
const IDX_GEN: usize = 4;
const IDX_CAND: usize = 5;
const IDX_CAND_KIND: usize = 6;
const IDX_RUN: usize = 7;
const IDX_WANT_ABORT: usize = 8;
const IDX_ABORT_REQ: usize = 9;
const IDX_VIEW: usize = 10;
const IDX_MUT_STATE: usize = 11;
const IDX_MUT_EXEC: usize = 12;
const IDX_HOLD: usize = 13;
const IDX_ZERO_RTT_SENT: usize = 14;
const IDX_ABORT_NEEDS_RETRY: usize = 15;

type State = [i32; 16];

const FIELDS: [&str; 16] = [
    "trust",
    "host_key",
    "ticket",
    "path",
    "gen",
    "cand",
    "cand_kind",
    "run",
    "want_abort",
    "abort_req",
    "view",
    "mut_state",
    "mut_exec",
    "hold",
    "zero_rtt_sent",
    "abort_needs_retry",
];

const INIT: State = [
    TRUST_ACTIVE,
    HOST_KEY_PINNED,
    TICKET_NONE,
    PATH_WIFI,
    1,
    CAND_NONE,
    CK_NONE,
    RUN_ACTIVE,
    0,
    AREQ_NONE,
    VIEW_RUNNING,
    MUT_NONE,
    0,
    0,
    0,
    0,
];

#[derive(Clone, Copy, Debug, Default)]
struct Cfg {
    abort_on_transport_lost: bool,
    hold_on_transport_lost: bool,
    optimistic_abort_on_disconnect: bool,
    lose_abort_on_handover: bool,
    skip_abort_retry_after_reconnect: bool,
    skip_reconcile_after_ack_lost: bool,
    accept_stale_gen_write: bool,
    accept_stale_gen_abort: bool,
    disable_idempotency: bool,
    keep_conn_on_revoke: bool,
    keep_ticket_on_revoke: bool,
    allow_revoked_resume: bool,
    allow_expired_ticket_resume: bool,
    allow_replayed_ticket_resume: bool,
    allow_host_key_mismatch: bool,
    allow_zero_rtt: bool,
}

fn check_state(s: &State) -> Option<&'static str> {
    let trust = s[IDX_TRUST];
    let host_key = s[IDX_HOST_KEY];
    let ticket = s[IDX_TICKET];
    let path = s[IDX_PATH];
    let cand = s[IDX_CAND];
    let cand_kind = s[IDX_CAND_KIND];
    let run = s[IDX_RUN];
    let want_abort = s[IDX_WANT_ABORT];
    let view = s[IDX_VIEW];
    let mut_exec = s[IDX_MUT_EXEC];
    let hold = s[IDX_HOLD];
    let zero_rtt_sent = s[IDX_ZERO_RTT_SENT];

    if trust == TRUST_ACTIVE && want_abort == 0 && (run == RUN_STOP_DURABLE || hold == 1) {
        return Some("ER1 transport_lost triggered abort or hold");
    }
    if view == VIEW_STOPPED && run != RUN_STOP_DURABLE {
        return Some("ER2 optimistic abort confirmation before durable stop");
    }
    if mut_exec > 1 {
        return Some("ER4 duplicate mutation execution across handover");
    }
    if trust == TRUST_REVOKED
        && (path != PATH_NONE || ticket == TICKET_VALID || cand == CAND_AUTHED)
    {
        return Some("ER5 revoked device retained active path, ticket, or auth");
    }
    if cand == CAND_AUTHED
        && (host_key == HOST_KEY_CHANGED
            || cand_kind == CK_TICKET_EXPIRED
            || cand_kind == CK_TICKET_CONSUMED
            || (cand_kind == CK_TICKET_VALID && ticket == TICKET_EXPIRED))
    {
        return Some("ER5 invalid host key or resumption ticket reached CAND_AUTHED");
    }
    if zero_rtt_sent != 0 {
        return Some("ER6 business data sent before Noise IK AUTH completed");
    }
    None
}

fn check_transition(prev: &State, next: &State) -> Option<&'static str> {
    if prev[IDX_CAND] == CAND_MSG1 && next[IDX_CAND] == CAND_AUTHED {
        if prev[IDX_TRUST] == TRUST_REVOKED {
            return Some("ER5 revoked device resumed session");
        }
        if prev[IDX_HOST_KEY] == HOST_KEY_CHANGED {
            return Some("ER5 unpinned host key accepted");
        }
        if prev[IDX_CAND_KIND] == CK_TICKET_EXPIRED
            || (prev[IDX_CAND_KIND] == CK_TICKET_VALID && prev[IDX_TICKET] == TICKET_EXPIRED)
        {
            return Some("ER5 expired resumption ticket accepted");
        }
        if prev[IDX_CAND_KIND] == CK_TICKET_CONSUMED
            || (prev[IDX_CAND_KIND] == CK_TICKET_VALID && prev[IDX_TICKET] == TICKET_CONSUMED)
        {
            return Some("ER5 replayed resumption ticket accepted");
        }
    }
    if prev[IDX_CAND] == CAND_MSG1 && next[IDX_ZERO_RTT_SENT] > prev[IDX_ZERO_RTT_SENT] {
        return Some("ER6 business data sent before Noise IK AUTH completed");
    }
    if prev[IDX_ABORT_REQ] == AREQ_INFLIGHT_OLD
        && prev[IDX_RUN] == RUN_ACTIVE
        && next[IDX_RUN] == RUN_STOP_DURABLE
    {
        return Some("ER4 stale generation abort accepted after swap");
    }
    if prev[IDX_MUT_STATE] == MUT_INFLIGHT_OLD && next[IDX_MUT_EXEC] > prev[IDX_MUT_EXEC] {
        return Some("ER4 stale generation write accepted after swap");
    }
    None
}

fn emit_step(out: &mut Vec<Step<State>>, label: &str, kind: StepKind, prev: &State, nx: State) {
    let target = if let Some(msg) = check_transition(prev, &nx) {
        Outcome::Viol(msg)
    } else {
        Outcome::State(nx)
    };
    out.push(Step {
        label: label.to_string(),
        kind,
        target,
    });
}

fn trans(s: &State, c: &Cfg) -> Vec<Step<State>> {
    let mut out = Vec::new();
    let trust = s[IDX_TRUST];
    let host_key = s[IDX_HOST_KEY];
    let ticket = s[IDX_TICKET];
    let path = s[IDX_PATH];
    let conn_gen = s[IDX_GEN];
    let cand = s[IDX_CAND];
    let cand_kind = s[IDX_CAND_KIND];
    let run = s[IDX_RUN];
    let want_abort = s[IDX_WANT_ABORT];
    let abort_req = s[IDX_ABORT_REQ];
    let view = s[IDX_VIEW];
    let mut_state = s[IDX_MUT_STATE];
    let mut_exec = s[IDX_MUT_EXEC];
    let zero_rtt_sent = s[IDX_ZERO_RTT_SENT];
    let abort_needs_retry = s[IDX_ABORT_NEEDS_RETRY];

    if let Some(msg) = check_state(s) {
        out.push(Step {
            label: "invariant".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }

    if trust == TRUST_ACTIVE && path != PATH_NONE {
        let mut nx = *s;
        nx[IDX_PATH] = PATH_NONE;
        if abort_req == AREQ_INFLIGHT_CUR {
            nx[IDX_ABORT_REQ] = AREQ_NONE;
            nx[IDX_ABORT_NEEDS_RETRY] = 1;
            if view == VIEW_RUNNING {
                nx[IDX_VIEW] = VIEW_UNKNOWN;
            }
        } else if abort_req == AREQ_INFLIGHT_OLD {
            nx[IDX_ABORT_REQ] = AREQ_NONE;
            nx[IDX_ABORT_NEEDS_RETRY] = 1;
        }
        if mut_state == MUT_INFLIGHT_CUR {
            nx[IDX_MUT_STATE] = if mut_exec >= 1 {
                MUT_ACK_LOST
            } else {
                MUT_NONE
            };
        } else if mut_state == MUT_INFLIGHT_OLD {
            nx[IDX_MUT_STATE] = MUT_NONE;
        }
        if c.abort_on_transport_lost && want_abort == 0 && run == RUN_ACTIVE {
            nx[IDX_RUN] = RUN_STOP_DURABLE;
            nx[IDX_HOLD] = 1;
        } else if c.hold_on_transport_lost && want_abort == 0 {
            nx[IDX_HOLD] = 1;
        } else if c.optimistic_abort_on_disconnect
            && run == RUN_ACTIVE
            && (abort_req == AREQ_INFLIGHT_CUR || abort_req == AREQ_INFLIGHT_OLD)
        {
            nx[IDX_VIEW] = VIEW_STOPPED;
        }
        emit_step(&mut out, "env:transport_lost", StepKind::Env, s, nx);
    }

    if trust == TRUST_ACTIVE
        && host_key == HOST_KEY_PINNED
        && path == PATH_NONE
        && cand != CAND_AUTHED
    {
        let mut nx = *s;
        nx[IDX_HOST_KEY] = HOST_KEY_CHANGED;
        emit_step(&mut out, "env:host_key_changed", StepKind::Env, s, nx);
    }

    if trust == TRUST_ACTIVE && ticket == TICKET_VALID {
        let mut nx = *s;
        nx[IDX_TICKET] = TICKET_EXPIRED;
        emit_step(&mut out, "env:ticket_expired", StepKind::Env, s, nx);
    }

    if trust == TRUST_ACTIVE {
        let mut nx = *s;
        nx[IDX_TRUST] = TRUST_REVOKED;
        if !c.keep_conn_on_revoke {
            nx[IDX_PATH] = PATH_NONE;
            nx[IDX_CAND] = CAND_NONE;
            nx[IDX_CAND_KIND] = CK_NONE;
            if abort_req == AREQ_INFLIGHT_CUR || abort_req == AREQ_INFLIGHT_OLD {
                nx[IDX_ABORT_REQ] = AREQ_NONE;
            }
            if mut_state == MUT_INFLIGHT_CUR || mut_state == MUT_INFLIGHT_OLD {
                nx[IDX_MUT_STATE] = MUT_NONE;
            }
        }
        if !c.keep_ticket_on_revoke {
            nx[IDX_TICKET] = TICKET_NONE;
        }
        nx[IDX_VIEW] = VIEW_REVOKED;
        nx[IDX_HOLD] = 1;
        emit_step(&mut out, "env:device_revoked", StepKind::Env, s, nx);
    }

    if trust == TRUST_ACTIVE && want_abort == 0 && run == RUN_ACTIVE {
        let mut nx = *s;
        nx[IDX_WANT_ABORT] = 1;
        emit_step(&mut out, "env:user_abort_request", StepKind::Env, s, nx);
    }

    if trust == TRUST_ACTIVE
        && host_key == HOST_KEY_PINNED
        && path != PATH_NONE
        && mut_state == MUT_NONE
        && mut_exec == 0
    {
        let mut nx = *s;
        nx[IDX_MUT_STATE] = MUT_INFLIGHT_CUR;
        emit_step(
            &mut out,
            "env:send_idempotent_mutation",
            StepKind::Env,
            s,
            nx,
        );
    }

    if trust == TRUST_ACTIVE
        && host_key == HOST_KEY_PINNED
        && path != PATH_NONE
        && ticket == TICKET_NONE
        && cand == CAND_NONE
    {
        let mut nx = *s;
        nx[IDX_TICKET] = TICKET_VALID;
        emit_step(
            &mut out,
            "env:issue_resumption_ticket",
            StepKind::Env,
            s,
            nx,
        );
    }

    if cand == CAND_NONE {
        if trust == TRUST_ACTIVE && host_key == HOST_KEY_PINNED {
            let need_conn = path == PATH_NONE;
            if need_conn {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_MSG1;
                nx[IDX_CAND_KIND] = CK_FULL_AUTH;
                emit_step(
                    &mut out,
                    "prog:reconnect_noise_ik_msg1_full",
                    StepKind::Prog,
                    s,
                    nx,
                );
                if ticket == TICKET_VALID {
                    let mut nt = *s;
                    nt[IDX_CAND] = CAND_MSG1;
                    nt[IDX_CAND_KIND] = CK_TICKET_VALID;
                    emit_step(
                        &mut out,
                        "prog:reconnect_noise_ik_msg1_ticket",
                        StepKind::Prog,
                        s,
                        nt,
                    );
                }
            } else if conn_gen < MAX_GEN {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_MSG1;
                nx[IDX_CAND_KIND] = CK_FULL_AUTH;
                emit_step(
                    &mut out,
                    "env:handover_noise_ik_msg1_full",
                    StepKind::Env,
                    s,
                    nx,
                );
                if ticket == TICKET_VALID {
                    let mut nt = *s;
                    nt[IDX_CAND] = CAND_MSG1;
                    nt[IDX_CAND_KIND] = CK_TICKET_VALID;
                    emit_step(
                        &mut out,
                        "env:handover_noise_ik_msg1_ticket",
                        StepKind::Env,
                        s,
                        nt,
                    );
                }
            }
            if ticket == TICKET_EXPIRED {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_MSG1;
                nx[IDX_CAND_KIND] = CK_TICKET_EXPIRED;
                emit_step(
                    &mut out,
                    "env:attempt_expired_ticket_resume",
                    StepKind::Env,
                    s,
                    nx,
                );
            }
            if ticket == TICKET_CONSUMED {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_MSG1;
                nx[IDX_CAND_KIND] = CK_TICKET_CONSUMED;
                emit_step(
                    &mut out,
                    "env:attempt_replayed_ticket_resume",
                    StepKind::Env,
                    s,
                    nx,
                );
            }
        } else if trust == TRUST_REVOKED {
            let mut nx = *s;
            nx[IDX_CAND] = CAND_MSG1;
            nx[IDX_CAND_KIND] = CK_FULL_AUTH;
            emit_step(
                &mut out,
                "env:revoked_device_attempt_resume",
                StepKind::Env,
                s,
                nx,
            );
        } else if host_key == HOST_KEY_CHANGED {
            let mut nx = *s;
            nx[IDX_CAND] = CAND_MSG1;
            nx[IDX_CAND_KIND] = CK_FULL_AUTH;
            emit_step(
                &mut out,
                "env:attempt_connect_changed_host_key",
                StepKind::Env,
                s,
                nx,
            );
        }
    }

    if cand == CAND_MSG1 {
        if c.allow_zero_rtt
            && trust == TRUST_ACTIVE
            && host_key == HOST_KEY_PINNED
            && zero_rtt_sent == 0
        {
            let mut nx = *s;
            nx[IDX_ZERO_RTT_SENT] = 1;
            emit_step(
                &mut out,
                "mut:zero_rtt_business_data",
                StepKind::Prog,
                s,
                nx,
            );
        }
        if trust == TRUST_REVOKED {
            if c.allow_revoked_resume {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_AUTHED;
                emit_step(&mut out, "mut:allow_revoked_resume", StepKind::Prog, s, nx);
            } else {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_NONE;
                nx[IDX_CAND_KIND] = CK_NONE;
                emit_step(
                    &mut out,
                    "prog:reject_revoked_resume",
                    StepKind::Prog,
                    s,
                    nx,
                );
            }
        } else if host_key == HOST_KEY_CHANGED {
            if c.allow_host_key_mismatch {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_AUTHED;
                emit_step(
                    &mut out,
                    "mut:allow_host_key_mismatch",
                    StepKind::Prog,
                    s,
                    nx,
                );
            } else {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_NONE;
                nx[IDX_CAND_KIND] = CK_NONE;
                emit_step(
                    &mut out,
                    "prog:reject_changed_host_key",
                    StepKind::Prog,
                    s,
                    nx,
                );
            }
        } else if cand_kind == CK_TICKET_EXPIRED {
            if c.allow_expired_ticket_resume {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_AUTHED;
                emit_step(
                    &mut out,
                    "mut:allow_expired_ticket_resume",
                    StepKind::Prog,
                    s,
                    nx,
                );
            } else {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_NONE;
                nx[IDX_CAND_KIND] = CK_NONE;
                emit_step(
                    &mut out,
                    "prog:reject_expired_ticket",
                    StepKind::Prog,
                    s,
                    nx,
                );
            }
        } else if cand_kind == CK_TICKET_CONSUMED {
            if c.allow_replayed_ticket_resume {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_AUTHED;
                emit_step(
                    &mut out,
                    "mut:allow_replayed_ticket_resume",
                    StepKind::Prog,
                    s,
                    nx,
                );
            } else {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_NONE;
                nx[IDX_CAND_KIND] = CK_NONE;
                emit_step(
                    &mut out,
                    "prog:reject_replayed_ticket",
                    StepKind::Prog,
                    s,
                    nx,
                );
            }
        } else if cand_kind == CK_FULL_AUTH {
            let mut nx = *s;
            nx[IDX_CAND] = CAND_AUTHED;
            emit_step(
                &mut out,
                "prog:auth_ok_full_device_key",
                StepKind::Prog,
                s,
                nx,
            );
        } else if cand_kind == CK_TICKET_VALID {
            if ticket == TICKET_VALID {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_AUTHED;
                nx[IDX_TICKET] = TICKET_CONSUMED;
                emit_step(
                    &mut out,
                    "prog:auth_ok_ticket_consumed",
                    StepKind::Prog,
                    s,
                    nx,
                );
            } else if ticket == TICKET_EXPIRED && c.allow_expired_ticket_resume {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_AUTHED;
                emit_step(
                    &mut out,
                    "mut:allow_expired_ticket_mid_handshake",
                    StepKind::Prog,
                    s,
                    nx,
                );
            } else {
                let mut nx = *s;
                nx[IDX_CAND] = CAND_NONE;
                nx[IDX_CAND_KIND] = CK_NONE;
                emit_step(
                    &mut out,
                    "prog:reject_stale_ticket_mid_handshake",
                    StepKind::Prog,
                    s,
                    nx,
                );
            }
        }
    }

    if cand == CAND_AUTHED && trust == TRUST_ACTIVE && host_key == HOST_KEY_PINNED {
        let mut nx = *s;
        nx[IDX_PATH] = match path {
            PATH_NONE => PATH_RELAY_5G,
            PATH_WIFI => PATH_RELAY_5G,
            PATH_RELAY_5G => PATH_WIFI,
            _ => PATH_RELAY_5G,
        };
        nx[IDX_GEN] = if conn_gen < MAX_GEN {
            conn_gen + 1
        } else {
            conn_gen
        };
        nx[IDX_CAND] = CAND_NONE;
        nx[IDX_CAND_KIND] = CK_NONE;
        if abort_req == AREQ_INFLIGHT_CUR {
            nx[IDX_ABORT_REQ] = AREQ_INFLIGHT_OLD;
        }
        if mut_state == MUT_INFLIGHT_CUR {
            nx[IDX_MUT_STATE] = MUT_INFLIGHT_OLD;
        }
        emit_step(
            &mut out,
            "prog:atomic_swap_connection_generation",
            StepKind::Prog,
            s,
            nx,
        );
    }

    if trust == TRUST_ACTIVE && host_key == HOST_KEY_PINNED && path != PATH_NONE {
        if abort_req == AREQ_INFLIGHT_OLD {
            if c.accept_stale_gen_abort {
                let mut nx = *s;
                nx[IDX_RUN] = RUN_STOP_DURABLE;
                nx[IDX_ABORT_REQ] = AREQ_ACKED;
                nx[IDX_VIEW] = VIEW_STOPPED;
                emit_step(
                    &mut out,
                    "mut:accept_stale_gen_abort",
                    StepKind::Prog,
                    s,
                    nx,
                );
            } else if c.lose_abort_on_handover {
                let mut nx = *s;
                nx[IDX_ABORT_REQ] = AREQ_ACKED;
                emit_step(
                    &mut out,
                    "mut:drop_abort_without_retry",
                    StepKind::Prog,
                    s,
                    nx,
                );
            } else {
                let mut nx = *s;
                nx[IDX_ABORT_REQ] = AREQ_NONE;
                nx[IDX_ABORT_NEEDS_RETRY] = 1;
                emit_step(
                    &mut out,
                    "prog:fence_stale_gen_abort",
                    StepKind::Prog,
                    s,
                    nx,
                );
            }
        }

        if mut_state == MUT_INFLIGHT_OLD {
            if c.accept_stale_gen_write {
                let mut nx = *s;
                nx[IDX_MUT_EXEC] = mut_exec + 1;
                nx[IDX_MUT_STATE] = MUT_CONFIRMED;
                emit_step(
                    &mut out,
                    "mut:accept_stale_gen_write",
                    StepKind::Prog,
                    s,
                    nx,
                );
            } else {
                let mut nx = *s;
                nx[IDX_MUT_STATE] = MUT_NONE;
                emit_step(
                    &mut out,
                    "prog:fence_stale_gen_write",
                    StepKind::Prog,
                    s,
                    nx,
                );
            }
        }

        if abort_req == AREQ_INFLIGHT_CUR {
            let mut acked = *s;
            acked[IDX_RUN] = RUN_STOP_DURABLE;
            acked[IDX_ABORT_REQ] = AREQ_ACKED;
            acked[IDX_VIEW] = VIEW_STOPPED;
            acked[IDX_ABORT_NEEDS_RETRY] = 0;
            emit_step(
                &mut out,
                "prog:abort_durable_and_acked",
                StepKind::Prog,
                s,
                acked,
            );

            let mut lost = *s;
            lost[IDX_RUN] = RUN_STOP_DURABLE;
            lost[IDX_ABORT_REQ] = AREQ_ACK_LOST;
            if view == VIEW_RUNNING {
                lost[IDX_VIEW] = VIEW_UNKNOWN;
            }
            emit_step(
                &mut out,
                "env:abort_durable_ack_lost",
                StepKind::Env,
                s,
                lost,
            );
        }

        if run == RUN_STOP_DURABLE && view != VIEW_STOPPED && !c.skip_reconcile_after_ack_lost {
            let mut nx = *s;
            nx[IDX_ABORT_REQ] = AREQ_ACKED;
            nx[IDX_VIEW] = VIEW_STOPPED;
            nx[IDX_ABORT_NEEDS_RETRY] = 0;
            emit_step(
                &mut out,
                "prog:reconcile_durable_stop",
                StepKind::Prog,
                s,
                nx,
            );
        } else if want_abort == 1 && run == RUN_ACTIVE && abort_req == AREQ_NONE {
            if abort_needs_retry == 0 {
                let mut nx = *s;
                nx[IDX_ABORT_REQ] = AREQ_INFLIGHT_CUR;
                emit_step(
                    &mut out,
                    "prog:send_abort_on_current_gen",
                    StepKind::Prog,
                    s,
                    nx,
                );
            } else if !c.skip_abort_retry_after_reconnect {
                let mut nx = *s;
                nx[IDX_ABORT_REQ] = AREQ_INFLIGHT_CUR;
                emit_step(
                    &mut out,
                    "prog:retry_abort_after_reconnect",
                    StepKind::Prog,
                    s,
                    nx,
                );
            }
        }

        if mut_state == MUT_INFLIGHT_CUR {
            if mut_exec == 0 {
                let mut ok = *s;
                ok[IDX_MUT_EXEC] = 1;
                ok[IDX_MUT_STATE] = MUT_CONFIRMED;
                emit_step(
                    &mut out,
                    "prog:exec_mutation_once_confirmed",
                    StepKind::Prog,
                    s,
                    ok,
                );

                let mut lost = *s;
                lost[IDX_MUT_EXEC] = 1;
                lost[IDX_MUT_STATE] = MUT_ACK_LOST;
                emit_step(
                    &mut out,
                    "env:exec_mutation_once_ack_lost",
                    StepKind::Env,
                    s,
                    lost,
                );
            } else if c.disable_idempotency {
                let mut dup = *s;
                dup[IDX_MUT_EXEC] = mut_exec + 1;
                dup[IDX_MUT_STATE] = MUT_CONFIRMED;
                emit_step(
                    &mut out,
                    "mut:duplicate_exec_no_idempotency",
                    StepKind::Prog,
                    s,
                    dup,
                );
            } else {
                let mut dedup = *s;
                dedup[IDX_MUT_STATE] = MUT_CONFIRMED;
                emit_step(
                    &mut out,
                    "prog:dedup_idempotent_retry",
                    StepKind::Prog,
                    s,
                    dedup,
                );
            }
        }

        if mut_state == MUT_ACK_LOST {
            let mut nx = *s;
            nx[IDX_MUT_STATE] = MUT_INFLIGHT_CUR;
            emit_step(
                &mut out,
                "prog:retry_mutation_same_key",
                StepKind::Prog,
                s,
                nx,
            );
        }
    }

    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let trust = s[IDX_TRUST];
    let host_key = s[IDX_HOST_KEY];
    let ticket = s[IDX_TICKET];
    let path = s[IDX_PATH];
    let run = s[IDX_RUN];
    let want_abort = s[IDX_WANT_ABORT];
    let view = s[IDX_VIEW];
    let mut bad = Vec::new();
    if trust == TRUST_ACTIVE && host_key == HOST_KEY_PINNED && want_abort == 1 {
        if run != RUN_STOP_DURABLE || view != VIEW_STOPPED {
            bad.push("ER3");
        }
    }
    if trust == TRUST_REVOKED && (path != PATH_NONE || ticket == TICKET_VALID) {
        bad.push("ER5");
    }
    bad
}

pub fn check(trace: bool) -> bool {
    println!("== 모델 17: encrypted-remote 연결 전환·재연결 중단·티켓 복구·철회 ==");
    let base = explore(
        INIT,
        &Cfg::default(),
        trace,
        trans,
        sinks,
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    );
    let mut allok = report("설계(모든 장치 켬)", &base, &FIELDS, true, None, trace);

    let muts: [(&str, Cfg, &str); 16] = [
        (
            "transport_lost가 진행 중 턴을 중단함",
            Cfg {
                abort_on_transport_lost: true,
                ..Cfg::default()
            },
            "ER1",
        ),
        (
            "transport_lost가 hold를 호출함",
            Cfg {
                hold_on_transport_lost: true,
                ..Cfg::default()
            },
            "ER1",
        ),
        (
            "단절 중 낙관적 중단 완료 표시",
            Cfg {
                optimistic_abort_on_disconnect: true,
                ..Cfg::default()
            },
            "ER2",
        ),
        (
            "전환 중 이전 세대 중단 유실",
            Cfg {
                lose_abort_on_handover: true,
                ..Cfg::default()
            },
            "ER3",
        ),
        (
            "재연결 뒤 중단 재전송 생략",
            Cfg {
                skip_abort_retry_after_reconnect: true,
                ..Cfg::default()
            },
            "ER3",
        ),
        (
            "ack 유실 뒤 내구 상태 대조 생략",
            Cfg {
                skip_reconcile_after_ack_lost: true,
                ..Cfg::default()
            },
            "ER3",
        ),
        (
            "전환 뒤 이전 세대 쓰기 허용",
            Cfg {
                accept_stale_gen_write: true,
                ..Cfg::default()
            },
            "ER4",
        ),
        (
            "전환 뒤 이전 세대 중단 수락",
            Cfg {
                accept_stale_gen_abort: true,
                ..Cfg::default()
            },
            "ER4",
        ),
        (
            "clientMessageId 중복 방지 끔",
            Cfg {
                disable_idempotency: true,
                ..Cfg::default()
            },
            "ER4",
        ),
        (
            "기기 철회 시 활성 연결 유지",
            Cfg {
                keep_conn_on_revoke: true,
                ..Cfg::default()
            },
            "ER5",
        ),
        (
            "기기 철회 시 복구 티켓 유지",
            Cfg {
                keep_ticket_on_revoke: true,
                ..Cfg::default()
            },
            "ER5",
        ),
        (
            "철회된 기기 재연결 허용",
            Cfg {
                allow_revoked_resume: true,
                ..Cfg::default()
            },
            "ER5",
        ),
        (
            "만료된 복구 티켓 수락",
            Cfg {
                allow_expired_ticket_resume: true,
                ..Cfg::default()
            },
            "ER5",
        ),
        (
            "재사용된 복구 티켓 수락",
            Cfg {
                allow_replayed_ticket_resume: true,
                ..Cfg::default()
            },
            "ER5",
        ),
        (
            "변경된 호스트 공개키 수락",
            Cfg {
                allow_host_key_mismatch: true,
                ..Cfg::default()
            },
            "ER5",
        ),
        (
            "AUTH 전 0-RTT 업무 데이터 전송",
            Cfg {
                allow_zero_rtt: true,
                ..Cfg::default()
            },
            "ER6",
        ),
    ];

    let mut detected = 0usize;
    for (name, cfg, expected) in &muts {
        let res = explore(
            INIT,
            cfg,
            trace,
            trans,
            sinks,
            None::<fn(&State) -> &'static str>,
            None::<fn(&State) -> bool>,
        );
        let ok = report(name, &res, &FIELDS, false, None, trace);
        let got: BTreeSet<String> = found(&res)
            .into_iter()
            .map(|n| n.split('(').next().unwrap_or("").to_string())
            .collect();
        let hit = got.contains(*expected);
        if ok && hit {
            detected += 1;
        } else {
            println!(
                "    !! 기대 성질 {expected} 미검출 (실제: {})",
                found(&res).join(",")
            );
            allok = false;
        }
    }
    println!("모델 17 변이 검출: {detected} / {}", muts.len());
    allok && detected == muts.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_remote_model_clean_and_all_mutations_detected() {
        assert!(check(false));
    }

    #[test]
    fn skip_abort_retry_still_sends_initial_abort_before_failing_retry() {
        let cfg = Cfg {
            skip_abort_retry_after_reconnect: true,
            ..Cfg::default()
        };
        let res = explore(
            INIT,
            &cfg,
            false,
            trans,
            sinks,
            None::<fn(&State) -> &'static str>,
            None::<fn(&State) -> bool>,
        );
        let sent_initial = res
            .state_table
            .iter()
            .any(|s| s[IDX_ABORT_REQ] == AREQ_INFLIGHT_CUR && s[IDX_ABORT_NEEDS_RETRY] == 0);
        assert!(sent_initial);
        let got = found(&res);
        assert!(got.iter().any(|n| n == "ER3"));
    }
}
