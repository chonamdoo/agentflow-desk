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

type State = [i32; 14];

const FIELDS: [&str; 14] = [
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
    let [
        trust,
        _host_key,
        ticket,
        path,
        _gen,
        _cand,
        _cand_kind,
        run,
        want_abort,
        _abort_req,
        view,
        _mut_state,
        mut_exec,
        hold,
    ] = *s;
    if trust == TRUST_ACTIVE && want_abort == 0 && (run == RUN_STOP_DURABLE || hold == 1) {
        return Some("ER1 transport_lost triggered abort or hold");
    }
    if view == VIEW_STOPPED && run != RUN_STOP_DURABLE {
        return Some("ER2 optimistic abort confirmation before durable stop");
    }
    if mut_exec > 1 {
        return Some("ER4 duplicate mutation execution across handover");
    }
    if trust == TRUST_REVOKED && (path != PATH_NONE || ticket == TICKET_VALID) {
        return Some("ER5 revoked device retained active path or valid ticket");
    }
    None
}

fn trans(s: &State, c: &Cfg) -> Vec<Step<State>> {
    let mut out = Vec::new();
    let [
        trust,
        host_key,
        ticket,
        path,
        conn_gen,
        cand,
        cand_kind,
        run,
        want_abort,
        abort_req,
        view,
        mut_state,
        mut_exec,
        _hold,
    ] = *s;

    if let Some(msg) = check_state(s) {
        out.push(Step {
            label: "invariant".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol(msg),
        });
        return out;
    }

    let push_env = |out: &mut Vec<Step<State>>, label: &str, nx: State| {
        out.push(Step {
            label: label.to_string(),
            kind: StepKind::Env,
            target: Outcome::State(nx),
        });
    };
    let push_prog = |out: &mut Vec<Step<State>>, label: &str, nx: State| {
        out.push(Step {
            label: label.to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(nx),
        });
    };

    if trust == TRUST_ACTIVE && path != PATH_NONE {
        let mut nx = *s;
        nx[3] = PATH_NONE;
        if abort_req == AREQ_INFLIGHT_CUR {
            nx[9] = if run == RUN_STOP_DURABLE {
                AREQ_ACK_LOST
            } else {
                AREQ_NONE
            };
            if view == VIEW_RUNNING {
                nx[10] = VIEW_UNKNOWN;
            }
        } else if abort_req == AREQ_INFLIGHT_OLD {
            nx[9] = AREQ_NONE;
        }
        if mut_state == MUT_INFLIGHT_CUR {
            nx[11] = if mut_exec >= 1 {
                MUT_ACK_LOST
            } else {
                MUT_NONE
            };
        } else if mut_state == MUT_INFLIGHT_OLD {
            nx[11] = MUT_NONE;
        }
        if c.abort_on_transport_lost && want_abort == 0 && run == RUN_ACTIVE {
            nx[7] = RUN_STOP_DURABLE;
            nx[13] = 1;
        } else if c.hold_on_transport_lost && want_abort == 0 {
            nx[13] = 1;
        } else if c.optimistic_abort_on_disconnect
            && run == RUN_ACTIVE
            && (abort_req == AREQ_INFLIGHT_CUR || abort_req == AREQ_INFLIGHT_OLD)
        {
            nx[10] = VIEW_STOPPED;
        }
        push_env(&mut out, "env:transport_lost", nx);
    }

    if trust == TRUST_ACTIVE && host_key == HOST_KEY_PINNED && path == PATH_NONE {
        let mut nx = *s;
        nx[1] = HOST_KEY_CHANGED;
        push_env(&mut out, "env:host_key_changed", nx);
    }

    if trust == TRUST_ACTIVE && ticket == TICKET_VALID {
        let mut nx = *s;
        nx[2] = TICKET_EXPIRED;
        push_env(&mut out, "env:ticket_expired", nx);
    }

    if trust == TRUST_ACTIVE {
        let mut nx = *s;
        nx[0] = TRUST_REVOKED;
        if !c.keep_conn_on_revoke {
            nx[3] = PATH_NONE;
            nx[5] = CAND_NONE;
            nx[6] = CK_NONE;
            if abort_req == AREQ_INFLIGHT_CUR || abort_req == AREQ_INFLIGHT_OLD {
                nx[9] = AREQ_NONE;
            }
            if mut_state == MUT_INFLIGHT_CUR || mut_state == MUT_INFLIGHT_OLD {
                nx[11] = MUT_NONE;
            }
        }
        if !c.keep_ticket_on_revoke {
            nx[2] = TICKET_NONE;
        }
        nx[10] = VIEW_REVOKED;
        nx[13] = 1;
        push_env(&mut out, "env:device_revoked", nx);
    }

    if trust == TRUST_ACTIVE && want_abort == 0 && run == RUN_ACTIVE {
        let mut nx = *s;
        nx[8] = 1;
        push_env(&mut out, "env:user_abort_request", nx);
    }

    if trust == TRUST_ACTIVE
        && host_key == HOST_KEY_PINNED
        && path != PATH_NONE
        && mut_state == MUT_NONE
        && mut_exec == 0
    {
        let mut nx = *s;
        nx[11] = MUT_INFLIGHT_CUR;
        push_env(&mut out, "env:send_idempotent_mutation", nx);
    }

    if trust == TRUST_ACTIVE
        && host_key == HOST_KEY_PINNED
        && path != PATH_NONE
        && ticket == TICKET_NONE
        && cand == CAND_NONE
    {
        let mut nx = *s;
        nx[2] = TICKET_VALID;
        push_env(&mut out, "env:issue_resumption_ticket", nx);
    }

    if cand == CAND_NONE {
        if trust == TRUST_ACTIVE && host_key == HOST_KEY_PINNED {
            let need_conn = path == PATH_NONE;
            if need_conn {
                let mut nx = *s;
                nx[5] = CAND_MSG1;
                nx[6] = CK_FULL_AUTH;
                push_prog(&mut out, "prog:reconnect_noise_ik_msg1_full", nx);
                if ticket == TICKET_VALID {
                    let mut nt = *s;
                    nt[5] = CAND_MSG1;
                    nt[6] = CK_TICKET_VALID;
                    push_prog(&mut out, "prog:reconnect_noise_ik_msg1_ticket", nt);
                }
            } else if conn_gen < MAX_GEN {
                let mut nx = *s;
                nx[5] = CAND_MSG1;
                nx[6] = CK_FULL_AUTH;
                push_env(&mut out, "env:handover_noise_ik_msg1_full", nx);
                if ticket == TICKET_VALID {
                    let mut nt = *s;
                    nt[5] = CAND_MSG1;
                    nt[6] = CK_TICKET_VALID;
                    push_env(&mut out, "env:handover_noise_ik_msg1_ticket", nt);
                }
            }
            if ticket == TICKET_EXPIRED {
                let mut nx = *s;
                nx[5] = CAND_MSG1;
                nx[6] = CK_TICKET_EXPIRED;
                push_env(&mut out, "env:attempt_expired_ticket_resume", nx);
            }
            if ticket == TICKET_CONSUMED {
                let mut nx = *s;
                nx[5] = CAND_MSG1;
                nx[6] = CK_TICKET_CONSUMED;
                push_env(&mut out, "env:attempt_replayed_ticket_resume", nx);
            }
        } else if trust == TRUST_REVOKED {
            let mut nx = *s;
            nx[5] = CAND_MSG1;
            nx[6] = CK_FULL_AUTH;
            push_env(&mut out, "env:revoked_device_attempt_resume", nx);
        } else if host_key == HOST_KEY_CHANGED {
            let mut nx = *s;
            nx[5] = CAND_MSG1;
            nx[6] = CK_FULL_AUTH;
            push_env(&mut out, "env:attempt_connect_changed_host_key", nx);
        }
    }

    if cand == CAND_MSG1 {
        if c.allow_zero_rtt && trust == TRUST_ACTIVE && host_key == HOST_KEY_PINNED {
            out.push(Step {
                label: "mut:zero_rtt_business_data".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("ER6 business data sent before Noise IK AUTH completed"),
            });
        }
        if trust == TRUST_REVOKED {
            if c.allow_revoked_resume {
                out.push(Step {
                    label: "mut:allow_revoked_resume".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("ER5 revoked device resumed session"),
                });
            } else {
                let mut nx = *s;
                nx[5] = CAND_NONE;
                nx[6] = CK_NONE;
                push_prog(&mut out, "prog:reject_revoked_resume", nx);
            }
        } else if host_key == HOST_KEY_CHANGED {
            if c.allow_host_key_mismatch {
                out.push(Step {
                    label: "mut:allow_host_key_mismatch".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("ER5 unpinned host key accepted"),
                });
            } else {
                let mut nx = *s;
                nx[5] = CAND_NONE;
                nx[6] = CK_NONE;
                push_prog(&mut out, "prog:reject_changed_host_key", nx);
            }
        } else if cand_kind == CK_TICKET_EXPIRED {
            if c.allow_expired_ticket_resume {
                out.push(Step {
                    label: "mut:allow_expired_ticket_resume".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("ER5 expired resumption ticket accepted"),
                });
            } else {
                let mut nx = *s;
                nx[5] = CAND_NONE;
                nx[6] = CK_NONE;
                push_prog(&mut out, "prog:reject_expired_ticket", nx);
            }
        } else if cand_kind == CK_TICKET_CONSUMED {
            if c.allow_replayed_ticket_resume {
                out.push(Step {
                    label: "mut:allow_replayed_ticket_resume".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("ER5 replayed resumption ticket accepted"),
                });
            } else {
                let mut nx = *s;
                nx[5] = CAND_NONE;
                nx[6] = CK_NONE;
                push_prog(&mut out, "prog:reject_replayed_ticket", nx);
            }
        } else if cand_kind == CK_FULL_AUTH {
            let mut nx = *s;
            nx[5] = CAND_AUTHED;
            push_prog(&mut out, "prog:auth_ok_full_device_key", nx);
        } else if cand_kind == CK_TICKET_VALID {
            if ticket == TICKET_VALID {
                let mut nx = *s;
                nx[5] = CAND_AUTHED;
                nx[2] = TICKET_CONSUMED;
                push_prog(&mut out, "prog:auth_ok_ticket_consumed", nx);
            } else if ticket == TICKET_EXPIRED && c.allow_expired_ticket_resume {
                out.push(Step {
                    label: "mut:allow_expired_ticket_mid_handshake".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("ER5 expired resumption ticket accepted"),
                });
            } else if ticket == TICKET_CONSUMED && c.allow_replayed_ticket_resume {
                out.push(Step {
                    label: "mut:allow_replayed_ticket_mid_handshake".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("ER5 replayed resumption ticket accepted"),
                });
            } else {
                let mut nx = *s;
                nx[5] = CAND_NONE;
                nx[6] = CK_NONE;
                push_prog(&mut out, "prog:reject_stale_ticket_mid_handshake", nx);
            }
        }
    }

    if cand == CAND_AUTHED && trust == TRUST_ACTIVE && host_key == HOST_KEY_PINNED {
        let mut nx = *s;
        nx[3] = match path {
            PATH_NONE => PATH_RELAY_5G,
            PATH_WIFI => PATH_RELAY_5G,
            PATH_RELAY_5G => PATH_WIFI,
            _ => PATH_RELAY_5G,
        };
        nx[4] = if conn_gen < MAX_GEN {
            conn_gen + 1
        } else {
            conn_gen
        };
        nx[5] = CAND_NONE;
        nx[6] = CK_NONE;
        if abort_req == AREQ_INFLIGHT_CUR {
            nx[9] = AREQ_INFLIGHT_OLD;
        }
        if mut_state == MUT_INFLIGHT_CUR {
            nx[11] = MUT_INFLIGHT_OLD;
        }
        push_prog(&mut out, "prog:atomic_swap_connection_generation", nx);
    }

    if trust == TRUST_ACTIVE && host_key == HOST_KEY_PINNED && path != PATH_NONE {
        if abort_req == AREQ_INFLIGHT_OLD {
            if c.accept_stale_gen_abort {
                out.push(Step {
                    label: "mut:accept_stale_gen_abort".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("ER4 stale generation abort accepted after swap"),
                });
            } else if c.lose_abort_on_handover {
                let mut nx = *s;
                nx[9] = AREQ_ACKED;
                nx[8] = 0;
                push_prog(&mut out, "mut:drop_abort_without_retry", nx);
            } else {
                let mut nx = *s;
                nx[9] = AREQ_NONE;
                push_prog(&mut out, "prog:fence_stale_gen_abort", nx);
            }
        }

        if mut_state == MUT_INFLIGHT_OLD {
            if c.accept_stale_gen_write {
                out.push(Step {
                    label: "mut:accept_stale_gen_write".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("ER4 stale generation write accepted after swap"),
                });
            } else {
                let mut nx = *s;
                nx[11] = MUT_NONE;
                push_prog(&mut out, "prog:fence_stale_gen_write", nx);
            }
        }

        if abort_req == AREQ_INFLIGHT_CUR {
            let mut acked = *s;
            acked[7] = RUN_STOP_DURABLE;
            acked[9] = AREQ_ACKED;
            acked[10] = VIEW_STOPPED;
            push_prog(&mut out, "prog:abort_durable_and_acked", acked);

            let mut lost = *s;
            lost[7] = RUN_STOP_DURABLE;
            lost[9] = AREQ_ACK_LOST;
            if view == VIEW_RUNNING {
                lost[10] = VIEW_UNKNOWN;
            }
            push_env(&mut out, "env:abort_durable_ack_lost", lost);
        }

        if run == RUN_STOP_DURABLE && view != VIEW_STOPPED && !c.skip_reconcile_after_ack_lost {
            let mut nx = *s;
            nx[9] = AREQ_ACKED;
            nx[10] = VIEW_STOPPED;
            push_prog(&mut out, "prog:reconcile_durable_stop", nx);
        } else if want_abort == 1
            && run == RUN_ACTIVE
            && abort_req == AREQ_NONE
            && !c.skip_abort_retry_after_reconnect
        {
            let mut nx = *s;
            nx[9] = AREQ_INFLIGHT_CUR;
            push_prog(&mut out, "prog:send_abort_on_current_gen", nx);
        }

        if mut_state == MUT_INFLIGHT_CUR {
            if mut_exec == 0 {
                let mut ok = *s;
                ok[12] = 1;
                ok[11] = MUT_CONFIRMED;
                push_prog(&mut out, "prog:exec_mutation_once_confirmed", ok);

                let mut lost = *s;
                lost[12] = 1;
                lost[11] = MUT_ACK_LOST;
                push_env(&mut out, "env:exec_mutation_once_ack_lost", lost);
            } else if c.disable_idempotency {
                let mut dup = *s;
                dup[12] = mut_exec + 1;
                dup[11] = MUT_CONFIRMED;
                push_prog(&mut out, "mut:duplicate_exec_no_idempotency", dup);
            } else {
                let mut dedup = *s;
                dedup[11] = MUT_CONFIRMED;
                push_prog(&mut out, "prog:dedup_idempotent_retry", dedup);
            }
        }

        if mut_state == MUT_ACK_LOST {
            let mut nx = *s;
            nx[11] = MUT_INFLIGHT_CUR;
            push_prog(&mut out, "prog:retry_mutation_same_key", nx);
        }
    }

    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let [
        trust,
        host_key,
        ticket,
        path,
        _gen,
        _cand,
        _cand_kind,
        run,
        want_abort,
        _abort_req,
        view,
        _mut_state,
        _mut_exec,
        _hold,
    ] = *s;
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
}
