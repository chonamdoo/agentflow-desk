use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const MAX_SEQ: i32 = 4;
const PAGE_SIZE: i32 = 2;
const RING_CAP: u32 = 2;

type State1 = [i32; 8];
const F1: [&str; 8] = [
    "committed",
    "phase",
    "sub",
    "server_cursor",
    "buf_mask",
    "visible_cursor",
    "snapshot_done",
    "hidden_mask",
];
const INIT1: State1 = [0, 0, 0, 0, 0, 0, 0, 0];

#[derive(Clone, Copy)]
struct Cfg1 {
    subscribe_before_replay: bool,
    paginated_drain: bool,
    resync_on_lag: bool,
    dedup_enabled: bool,
    snapshot_no_cursor_advance: bool,
    role_filter: bool,
    server_cursor_past_hidden: bool,
}

impl Default for Cfg1 {
    fn default() -> Self {
        Self {
            subscribe_before_replay: true,
            paginated_drain: true,
            resync_on_lag: true,
            dedup_enabled: true,
            snapshot_no_cursor_advance: true,
            role_filter: true,
            server_cursor_past_hidden: true,
        }
    }
}

fn bit_for_seq(seq: i32) -> i32 {
    1 << (seq - 1)
}

fn lowest_seq(mask: i32) -> Option<i32> {
    if mask <= 0 {
        return None;
    }
    Some((mask.trailing_zeros() as i32) + 1)
}

fn is_hidden(hidden_mask: i32, seq: i32) -> bool {
    hidden_mask & bit_for_seq(seq) != 0
}

fn visible_in(hidden_mask: i32, lo: i32, hi: i32) -> bool {
    ((lo + 1)..=hi).any(|seq| !is_hidden(hidden_mask, seq))
}

fn trans1(s: &State1, c: &Cfg1) -> Vec<Step<State1>> {
    let [
        committed,
        phase,
        sub,
        replay_cursor,
        buf_mask,
        applied_seq,
        snapshot_done,
        hidden_mask,
    ] = *s;
    let mut out = Vec::new();

    if committed < MAX_SEQ {
        let next_seq = committed + 1;
        for hidden in [false, true] {
            let mut t = *s;
            t[0] = next_seq;
            if hidden {
                t[7] = hidden_mask | bit_for_seq(next_seq);
            }
            if sub == 1 && (!hidden || !c.role_filter) {
                if (buf_mask as u32).count_ones() < RING_CAP {
                    t[4] = buf_mask | bit_for_seq(next_seq);
                } else {
                    t[2] = 2;
                    t[4] = 0;
                }
            }
            let kind = if hidden {
                "commit_role_hidden"
            } else {
                "commit"
            };
            out.push(Step {
                label: format!("env:{kind}(seq={next_seq})"),
                kind: StepKind::Env,
                target: Outcome::State(t),
            });
        }
    }

    if snapshot_done == 0 && (phase == 1 || phase == 2) {
        if !c.snapshot_no_cursor_advance && visible_in(hidden_mask, applied_seq, committed) {
            out.push(Step {
                label: "prog:snapshot(mut:advances_cursor_early)".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol(
                    "F1 snapshot advanced durable cursor past undelivered events",
                ),
            });
        } else {
            let mut t = *s;
            t[6] = 1;
            out.push(Step {
                label: "prog:emit_snapshot(no_cursor_id)".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    if phase == 0 {
        if c.subscribe_before_replay {
            let mut t = *s;
            t[1] = 1;
            t[2] = 1;
            out.push(Step {
                label: "prog:subscribe_live_before_replay".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        } else {
            let mut t = *s;
            t[1] = 2;
            out.push(Step {
                label: "prog:mut_start_replay_without_subscribe".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    if phase == 1 {
        let mut t = *s;
        t[1] = 2;
        t[3] = applied_seq;
        out.push(Step {
            label: "prog:begin_db_replay".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    }

    if phase == 2 {
        if sub == 2 {
            if c.resync_on_lag {
                let mut t = *s;
                t[2] = 1;
                t[4] = 0;
                t[3] = applied_seq;
                out.push(Step {
                    label: "prog:lagged_during_replay_resubscribe_and_rewind".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            } else {
                let mut t = *s;
                t[2] = 1;
                t[4] = 0;
                out.push(Step {
                    label: "prog:mut_ignore_lag_during_replay".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            }
        } else if replay_cursor < committed {
            let page_end = (replay_cursor + PAGE_SIZE).min(committed);
            let mut next_applied = applied_seq;
            let mut last_visible = None;
            let mut failed = false;
            for seq in (replay_cursor + 1)..=page_end {
                if is_hidden(hidden_mask, seq) {
                    if c.role_filter {
                        continue;
                    }
                    out.push(Step {
                        label: format!("prog:replay_apply(seq={seq})"),
                        kind: StepKind::Prog,
                        target: Outcome::Viol("F5 role-filtered event delivered during replay"),
                    });
                    failed = true;
                    break;
                }
                last_visible = Some(seq);
                if seq <= next_applied {
                    if !c.dedup_enabled {
                        out.push(Step {
                            label: format!("prog:replay_apply(seq={seq})"),
                            kind: StepKind::Prog,
                            target: Outcome::Viol("F2 duplicate event applied during replay"),
                        });
                        failed = true;
                        break;
                    }
                } else if !visible_in(hidden_mask, next_applied, seq - 1) {
                    next_applied = seq;
                } else {
                    out.push(Step {
                        label: format!("prog:replay_apply(seq={seq})"),
                        kind: StepKind::Prog,
                        target: Outcome::Viol("F1 skipped event seq during replay"),
                    });
                    failed = true;
                    break;
                }
            }
            if !failed {
                let mut t = *s;
                t[3] = if c.server_cursor_past_hidden || page_end - replay_cursor < PAGE_SIZE {
                    page_end
                } else {
                    last_visible.unwrap_or(replay_cursor)
                };
                t[5] = next_applied;
                if !c.paginated_drain {
                    t[1] = if c.subscribe_before_replay { 3 } else { 4 };
                }
                out.push(Step {
                    label: format!("prog:replay_page({}..={page_end})", replay_cursor + 1),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            }
        } else {
            let mut t = *s;
            t[1] = if sub == 0 { 4 } else { 3 };
            out.push(Step {
                label: "prog:replay_drained_to_committed".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    if phase == 4 {
        let mut t = *s;
        t[1] = 3;
        t[2] = 1;
        out.push(Step {
            label: "prog:mut_subscribe_after_replay".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(t),
        });
    }

    if phase == 3 {
        if sub == 2 {
            if c.resync_on_lag {
                let mut t = *s;
                t[2] = 1;
                t[4] = 0;
                t[1] = 2;
                t[3] = applied_seq;
                out.push(Step {
                    label: "prog:lagged_resubscribe_and_replay_from_applied".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            } else {
                let mut t = *s;
                t[2] = 1;
                t[4] = 0;
                out.push(Step {
                    label: "prog:mut_ignore_lag_in_live".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            }
        } else if let Some(seq) = lowest_seq(buf_mask) {
            let next_mask = buf_mask & !bit_for_seq(seq);
            if is_hidden(hidden_mask, seq) {
                out.push(Step {
                    label: format!("prog:live_recv(seq={seq})"),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("F5 role-filtered event delivered on live stream"),
                });
            } else if seq <= applied_seq {
                if !c.dedup_enabled {
                    out.push(Step {
                        label: format!("prog:live_recv(seq={seq})"),
                        kind: StepKind::Prog,
                        target: Outcome::Viol("F2 duplicate event applied on live stream"),
                    });
                } else {
                    let mut t = *s;
                    t[4] = next_mask;
                    out.push(Step {
                        label: format!("prog:live_dedup(seq={seq})"),
                        kind: StepKind::Prog,
                        target: Outcome::State(t),
                    });
                }
            } else if !visible_in(hidden_mask, applied_seq, seq - 1) {
                let mut t = *s;
                t[4] = next_mask;
                t[5] = seq;
                out.push(Step {
                    label: format!("prog:live_apply(seq={seq})"),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            } else {
                out.push(Step {
                    label: format!("prog:live_recv(seq={seq})"),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("F1 live event skipped undelivered seq"),
                });
            }
        }
    }

    out
}

fn sinks1(s: &State1) -> Vec<&'static str> {
    let [
        committed,
        phase,
        sub,
        _,
        buf_mask,
        applied_seq,
        _,
        hidden_mask,
    ] = *s;
    let mut bad = Vec::new();
    if visible_in(hidden_mask, applied_seq, committed) {
        bad.push("F3");
    }
    if phase != 3 || sub != 1 || buf_mask != 0 {
        bad.push("F4");
    }
    bad
}

const MAX_EPOCH: i32 = 3;

type State2 = [i32; 8];
const F2: [&str; 8] = [
    "clock_ms",
    "estop_active",
    "estop_epoch",
    "estop_updated_ms",
    "turn",
    "turn_start_epoch",
    "turn_start_ms",
    "estop_seen",
];
const INIT2: State2 = [0, 0, 0, 0, 0, 0, 0, 0];

#[derive(Clone, Copy)]
struct Cfg2 {
    monotonic_epoch: bool,
    check_before_commit: bool,
    atomic_commit_fence: bool,
}

impl Default for Cfg2 {
    fn default() -> Self {
        Self {
            monotonic_epoch: true,
            check_before_commit: true,
            atomic_commit_fence: true,
        }
    }
}

fn trans2(s: &State2, c: &Cfg2) -> Vec<Step<State2>> {
    let [
        clock_ms,
        estop_active,
        estop_epoch,
        estop_updated_ms,
        turn,
        turn_start_epoch,
        turn_start_ms,
        estop_seen,
    ] = *s;
    let mut out = Vec::new();

    if clock_ms == 0 {
        let mut t = *s;
        t[0] = 1;
        out.push(Step {
            label: "env:clock_tick(0->1ms)".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    }

    if estop_active == 0 && estop_epoch < MAX_EPOCH {
        let mut t = *s;
        t[1] = 1;
        t[3] = clock_ms;
        if c.monotonic_epoch {
            t[2] = estop_epoch + 1;
        }
        if turn == 1 || turn == 2 {
            t[7] = 1;
        }
        out.push(Step {
            label: format!("env:estop_on(ms={clock_ms})"),
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    }

    if estop_active == 1 && estop_epoch < MAX_EPOCH {
        let mut t = *s;
        t[1] = 0;
        t[3] = clock_ms;
        if c.monotonic_epoch {
            t[2] = estop_epoch + 1;
        }
        out.push(Step {
            label: format!("env:estop_off(ms={clock_ms})"),
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    }

    if turn == 0 && estop_active == 0 {
        let mut t = *s;
        t[4] = 1;
        t[5] = estop_epoch;
        t[6] = clock_ms;
        t[7] = 0;
        out.push(Step {
            label: format!("env:start_bot_turn(ms={clock_ms},epoch={estop_epoch})"),
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    }

    let is_fenced = |active: i32, epoch: i32, updated_ms: i32| -> bool {
        if active == 1 {
            return true;
        }
        if c.monotonic_epoch {
            epoch != turn_start_epoch
        } else {
            updated_ms > turn_start_ms
        }
    };

    if turn == 1 {
        if !c.check_before_commit {
            let mut t = *s;
            t[4] = 2;
            out.push(Step {
                label: "prog:mut_skip_fence_check".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        } else if is_fenced(estop_active, estop_epoch, estop_updated_ms) {
            let mut t = *s;
            t[4] = 4;
            out.push(Step {
                label: "prog:turn_aborted_on_estop_fence".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        } else if c.atomic_commit_fence {
            if estop_seen == 1 {
                out.push(Step {
                    label: "prog:turn_commit_atomic".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("E1 in-flight turn committed despite estop toggle"),
                });
            } else {
                let mut t = *s;
                t[4] = 3;
                out.push(Step {
                    label: "prog:turn_commit_under_atomic_epoch_fence".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            }
        } else {
            let mut t = *s;
            t[4] = 2;
            out.push(Step {
                label: "prog:mut_precheck_passed_before_commit".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    if turn == 2 {
        if estop_seen == 1 {
            out.push(Step {
                label: "prog:turn_commit_after_stale_check".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("E1 in-flight turn committed despite estop toggle"),
            });
        } else {
            let mut t = *s;
            t[4] = 3;
            out.push(Step {
                label: "prog:turn_commit".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    out
}

fn sinks2(s: &State2) -> Vec<&'static str> {
    let [_, _, _, _, turn, _, _, estop_seen] = *s;
    let mut bad = Vec::new();
    if turn == 1 || turn == 2 {
        bad.push("E2");
    }
    if turn == 3 && estop_seen == 1 {
        bad.push("E1");
    }
    bad
}

type State3 = [i32; 6];
const F3: [&str; 6] = [
    "srv",
    "pre_hb",
    "post_hb",
    "term_pending",
    "cli",
    "ever_term",
];
const INIT3: State3 = [0, 0, 0, 0, 0, 0];

#[derive(Clone, Copy)]
struct Cfg3 {
    gate_pre_terminal_hb: bool,
    gate_post_terminal_hb: bool,
    terminal_immutable: bool,
    deliver_terminal_always: bool,
}

impl Default for Cfg3 {
    fn default() -> Self {
        Self {
            gate_pre_terminal_hb: true,
            gate_post_terminal_hb: true,
            terminal_immutable: true,
            deliver_terminal_always: true,
        }
    }
}

fn trans3(s: &State3, c: &Cfg3) -> Vec<Step<State3>> {
    let [srv, pre_hb, post_hb, term_pending, cli, ever_term] = *s;
    let mut out = Vec::new();

    if srv == 0 {
        let mut t = *s;
        t[0] = 1;
        t[1] = 1;
        out.push(Step {
            label: "env:server_start_turn".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    }

    if srv == 1 && pre_hb < 2 {
        let mut t = *s;
        t[1] = pre_hb + 1;
        out.push(Step {
            label: "env:emit_working_heartbeat".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    }

    if srv == 1 {
        for (term_state, name) in [(2, "completed"), (3, "failed")] {
            let mut t = *s;
            t[0] = term_state;
            t[3] = term_state;
            out.push(Step {
                label: format!("env:server_finish({name})"),
                kind: StepKind::Env,
                target: Outcome::State(t),
            });
        }
    }

    if (srv == 2 || srv == 3) && post_hb == 0 {
        let mut t = *s;
        t[2] = 1;
        out.push(Step {
            label: "env:emit_late_post_terminal_heartbeat".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(t),
        });
    }

    if term_pending != 0 {
        if !c.deliver_terminal_always && pre_hb > 0 {
            let mut t = *s;
            t[3] = 0;
            out.push(Step {
                label: "prog:mut_drop_terminal_under_hb_backlog".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        } else if cli == 2 || cli == 3 {
            if c.terminal_immutable {
                let mut t = *s;
                t[3] = 0;
                out.push(Step {
                    label: "prog:ignore_duplicate_terminal".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            } else {
                out.push(Step {
                    label: "prog:mut_overwrite_terminal".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("T2 terminal state overwritten"),
                });
            }
        } else {
            let mut t = *s;
            t[4] = term_pending;
            t[5] = term_pending;
            t[3] = 0;
            out.push(Step {
                label: format!("prog:client_apply_terminal({term_pending})"),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    if pre_hb > 0 {
        let mut t = *s;
        t[1] = pre_hb - 1;
        if cli == 2 || cli == 3 {
            if c.gate_pre_terminal_hb {
                out.push(Step {
                    label: "prog:gate_drop_buffered_pre_terminal_hb".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            } else {
                out.push(Step {
                    label: "prog:mut_apply_pre_terminal_hb_to_terminal".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol(
                        "T1 buffered progress frame reverted terminal state to working",
                    ),
                });
            }
        } else {
            t[4] = 1;
            out.push(Step {
                label: "prog:client_apply_working_hb".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    if post_hb > 0 {
        let mut t = *s;
        t[2] = post_hb - 1;
        if cli == 2 || cli == 3 {
            if c.gate_post_terminal_hb {
                out.push(Step {
                    label: "prog:gate_drop_late_post_terminal_hb".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::State(t),
                });
            } else {
                out.push(Step {
                    label: "prog:mut_apply_post_terminal_hb_to_terminal".to_string(),
                    kind: StepKind::Prog,
                    target: Outcome::Viol("T1 late heartbeat reverted terminal state to working"),
                });
            }
        } else {
            t[4] = 1;
            out.push(Step {
                label: "prog:client_apply_late_hb_before_terminal".to_string(),
                kind: StepKind::Prog,
                target: Outcome::State(t),
            });
        }
    }

    if ever_term != 0 && cli != ever_term {
        out.push(Step {
            label: "check:terminal_monotonicity".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("T1 client exited terminal state"),
        });
    }

    out
}

fn sinks3(s: &State3) -> Vec<&'static str> {
    let [srv, pre_hb, post_hb, term_pending, cli, _] = *s;
    let mut bad = Vec::new();
    if (srv == 2 || srv == 3) && (cli != srv || term_pending != 0) {
        bad.push("T3");
    }
    if pre_hb != 0 || post_hb != 0 {
        bad.push("T4");
    }
    bad
}

const MAX_CONCURRENT_BOTS: i32 = 2;

type State4 = [i32; 4];
const F4: [&str; 4] = ["permits", "b0", "b1", "b2"];
const INIT4: State4 = [MAX_CONCURRENT_BOTS, 0, 0, 0];

#[derive(Clone, Copy)]
struct Cfg4 {
    enforce_semaphore: bool,
    release_on_complete: bool,
    release_on_cancel: bool,
    release_on_fail: bool,
    double_release_on_cancel: bool,
}

impl Default for Cfg4 {
    fn default() -> Self {
        Self {
            enforce_semaphore: true,
            release_on_complete: true,
            release_on_cancel: true,
            release_on_fail: true,
            double_release_on_cancel: false,
        }
    }
}

fn trans4(s: &State4, c: &Cfg4) -> Vec<Step<State4>> {
    let permits = s[0];
    let mut out = Vec::new();

    let running = (1..=3).filter(|&i| s[i] == 2).count() as i32;
    if running > MAX_CONCURRENT_BOTS {
        out.push(Step {
            label: "check:concurrency_bound".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("B1 concurrent active bots exceeded MAX_CONCURRENT_BOTS"),
        });
    }
    if !(0..=MAX_CONCURRENT_BOTS).contains(&permits) {
        out.push(Step {
            label: "check:permit_bounds".to_string(),
            kind: StepKind::Env,
            target: Outcome::Viol("B2 semaphore permit count out of bounds"),
        });
    }

    for i in 1..=3 {
        let slot = i - 1;
        match s[i] {
            0 => {
                let mut t = *s;
                t[i] = 1;
                out.push(Step {
                    label: format!("env:enqueue_bot({slot})"),
                    kind: StepKind::Env,
                    target: Outcome::State(t),
                });
            }
            1 => {
                if !c.enforce_semaphore {
                    let mut t = *s;
                    t[i] = 2;
                    let next_running = (1..=3).filter(|&j| t[j] == 2).count() as i32;
                    if next_running > MAX_CONCURRENT_BOTS {
                        out.push(Step {
                            label: format!("prog:mut_spawn_without_semaphore({slot})"),
                            kind: StepKind::Prog,
                            target: Outcome::Viol(
                                "B1 concurrent active bots exceeded MAX_CONCURRENT_BOTS",
                            ),
                        });
                    } else {
                        out.push(Step {
                            label: format!("prog:mut_spawn_unchecked({slot})"),
                            kind: StepKind::Prog,
                            target: Outcome::State(t),
                        });
                    }
                } else if permits > 0 {
                    let mut t = *s;
                    t[0] = permits - 1;
                    t[i] = 2;
                    out.push(Step {
                        label: format!("prog:acquire_permit_and_run({slot})"),
                        kind: StepKind::Prog,
                        target: Outcome::State(t),
                    });
                }
            }
            2 => {
                for (next_state, kind_name) in [(3, "complete"), (4, "cancel"), (5, "fail")] {
                    let mut t = *s;
                    t[i] = next_state;
                    out.push(Step {
                        label: format!("prog:bot_{kind_name}({slot})"),
                        kind: StepKind::Prog,
                        target: Outcome::State(t),
                    });
                }
            }
            3 => {
                let mut t = *s;
                t[i] = 6;
                if c.release_on_complete {
                    t[0] = permits + 1;
                }
                if t[0] > MAX_CONCURRENT_BOTS {
                    out.push(Step {
                        label: format!("prog:release_complete({slot})"),
                        kind: StepKind::Prog,
                        target: Outcome::Viol("B2 semaphore permit overflow on complete"),
                    });
                } else {
                    out.push(Step {
                        label: format!("prog:release_complete({slot})"),
                        kind: StepKind::Prog,
                        target: Outcome::State(t),
                    });
                }
            }
            4 => {
                let mut t = *s;
                t[i] = 6;
                if c.release_on_cancel {
                    t[0] = permits + if c.double_release_on_cancel { 2 } else { 1 };
                }
                if t[0] > MAX_CONCURRENT_BOTS {
                    out.push(Step {
                        label: format!("prog:release_cancel({slot})"),
                        kind: StepKind::Prog,
                        target: Outcome::Viol("B2 semaphore permit overflow on cancel"),
                    });
                } else {
                    out.push(Step {
                        label: format!("prog:release_cancel({slot})"),
                        kind: StepKind::Prog,
                        target: Outcome::State(t),
                    });
                }
            }
            5 => {
                let mut t = *s;
                t[i] = 6;
                if c.release_on_fail {
                    t[0] = permits + 1;
                }
                if t[0] > MAX_CONCURRENT_BOTS {
                    out.push(Step {
                        label: format!("prog:release_fail({slot})"),
                        kind: StepKind::Prog,
                        target: Outcome::Viol("B2 semaphore permit overflow on fail"),
                    });
                } else {
                    out.push(Step {
                        label: format!("prog:release_fail({slot})"),
                        kind: StepKind::Prog,
                        target: Outcome::State(t),
                    });
                }
            }
            _ => {}
        }
    }

    out
}

fn sinks4(s: &State4) -> Vec<&'static str> {
    let permits = s[0];
    let mut bad = Vec::new();
    let any_active = (1..=3).any(|i| matches!(s[i], 1..=5));
    if any_active {
        bad.push("B4");
    }
    if !any_active && permits != MAX_CONCURRENT_BOTS {
        bad.push("B3");
    }
    bad
}

struct ModelSpec<'a, S, C> {
    init: S,
    field_names: &'a [&'a str],
    trans: fn(&S, &C) -> Vec<Step<S>>,
    sinks: fn(&S) -> Vec<&'static str>,
}

fn check_model<S, C>(
    spec: &ModelSpec<'_, S, C>,
    name: &str,
    cfg: &C,
    props: Option<&[&str]>,
    must: &[&str],
    show: bool,
) -> bool
where
    S: Clone + Eq + std::hash::Hash + AsRef<[i32]>,
{
    let res = explore(
        spec.init.clone(),
        cfg,
        show,
        spec.trans,
        spec.sinks,
        None::<fn(&S) -> &'static str>,
        None::<fn(&S) -> bool>,
    );
    let ok = report(name, &res, spec.field_names, must.is_empty(), props, show);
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

    println!("== 모델 1: Subscribe-before-replay + 페이지 배출 + Lagged 복구 ==");
    let spec1 = ModelSpec {
        init: INIT1,
        field_names: &F1,
        trans: trans1,
        sinks: sinks1,
    };
    let p1 = ["F1", "F2", "F3", "F4", "F5"];
    all_ok &= check_model(
        &spec1,
        "설계(모든 장치 켬)",
        &Cfg1::default(),
        Some(&p1),
        &[],
        true,
    );
    let muts1: [(Cfg1, &str, &[&str]); 7] = [
        (
            Cfg1 {
                subscribe_before_replay: false,
                ..Cfg1::default()
            },
            "subscribe_after_replay",
            &["F3"],
        ),
        (
            Cfg1 {
                paginated_drain: false,
                ..Cfg1::default()
            },
            "single_page_only",
            &["F3"],
        ),
        (
            Cfg1 {
                resync_on_lag: false,
                ..Cfg1::default()
            },
            "ignore_lag_no_resync",
            &["F3"],
        ),
        (
            Cfg1 {
                dedup_enabled: false,
                ..Cfg1::default()
            },
            "no_client_dedup",
            &["F2"],
        ),
        (
            Cfg1 {
                snapshot_no_cursor_advance: false,
                ..Cfg1::default()
            },
            "snapshot_advances_cursor_early",
            &["F1"],
        ),
        (
            Cfg1 {
                role_filter: false,
                ..Cfg1::default()
            },
            "no_role_filter",
            &["F5"],
        ),
        (
            Cfg1 {
                server_cursor_past_hidden: false,
                ..Cfg1::default()
            },
            "server_cursor_stops_at_last_visible",
            &["F4"],
        ),
    ];
    let mut n1 = 0;
    for (cfg, name, must) in muts1 {
        let good = check_model(&spec1, name, &cfg, None, must, show);
        if good {
            n1 += 1;
        }
        all_ok &= good;
    }
    println!("모델 1 변이 검출: {n1} / {}", muts1.len());
    println!();

    println!("== 모델 2: 단조 estop_epoch (동일 ms 이중 토글 펜스) ==");
    let spec2 = ModelSpec {
        init: INIT2,
        field_names: &F2,
        trans: trans2,
        sinks: sinks2,
    };
    let p2 = ["E1", "E2"];
    all_ok &= check_model(
        &spec2,
        "설계(모든 장치 켬)",
        &Cfg2::default(),
        Some(&p2),
        &[],
        true,
    );
    let muts2: [(Cfg2, &str, &[&str]); 3] = [
        (
            Cfg2 {
                monotonic_epoch: false,
                ..Cfg2::default()
            },
            "same_ms_estop_miss",
            &["E1"],
        ),
        (
            Cfg2 {
                check_before_commit: false,
                ..Cfg2::default()
            },
            "no_estop_fence_check",
            &["E1"],
        ),
        (
            Cfg2 {
                atomic_commit_fence: false,
                ..Cfg2::default()
            },
            "non_atomic_toctou_commit",
            &["E1"],
        ),
    ];
    let mut n2 = 0;
    for (cfg, name, must) in muts2 {
        let good = check_model(&spec2, name, &cfg, None, must, show);
        if good {
            n2 += 1;
        }
        all_ok &= good;
    }
    println!("모델 2 변이 검출: {n2} / {}", muts2.len());
    println!();

    println!("== 모델 3: Terminal Progress Gate (에페메랄 하트비트 역전 차단) ==");
    let spec3 = ModelSpec {
        init: INIT3,
        field_names: &F3,
        trans: trans3,
        sinks: sinks3,
    };
    let p3 = ["T1", "T2", "T3", "T4"];
    all_ok &= check_model(
        &spec3,
        "설계(모든 장치 켬)",
        &Cfg3::default(),
        Some(&p3),
        &[],
        true,
    );
    let muts3: [(Cfg3, &str, &[&str]); 3] = [
        (
            Cfg3 {
                gate_pre_terminal_hb: false,
                ..Cfg3::default()
            },
            "no_pre_terminal_hb_gate",
            &["T1"],
        ),
        (
            Cfg3 {
                gate_post_terminal_hb: false,
                ..Cfg3::default()
            },
            "no_post_terminal_hb_gate",
            &["T1"],
        ),
        (
            Cfg3 {
                deliver_terminal_always: false,
                ..Cfg3::default()
            },
            "drop_terminal_under_hb_backlog",
            &["T3"],
        ),
    ];
    let mut n3 = 0;
    for (cfg, name, must) in muts3 {
        let good = check_model(&spec3, name, &cfg, None, must, show);
        if good {
            n3 += 1;
        }
        all_ok &= good;
    }
    println!("모델 3 변이 검출: {n3} / {}", muts3.len());
    println!();

    println!("== 모델 4: Bounded Bot Semaphore (동시성 상한 및 허가증 무누출) ==");
    let spec4 = ModelSpec {
        init: INIT4,
        field_names: &F4,
        trans: trans4,
        sinks: sinks4,
    };
    let p4 = ["B1", "B2", "B3", "B4"];
    all_ok &= check_model(
        &spec4,
        "설계(모든 장치 켬)",
        &Cfg4::default(),
        Some(&p4),
        &[],
        true,
    );
    let muts4: [(Cfg4, &str, &[&str]); 5] = [
        (
            Cfg4 {
                enforce_semaphore: false,
                ..Cfg4::default()
            },
            "unbounded_bot_spawn",
            &["B1"],
        ),
        (
            Cfg4 {
                release_on_complete: false,
                ..Cfg4::default()
            },
            "leak_permit_on_complete",
            &["B3"],
        ),
        (
            Cfg4 {
                release_on_cancel: false,
                ..Cfg4::default()
            },
            "leak_permit_on_cancel",
            &["B3"],
        ),
        (
            Cfg4 {
                release_on_fail: false,
                ..Cfg4::default()
            },
            "leak_permit_on_fail",
            &["B3"],
        ),
        (
            Cfg4 {
                double_release_on_cancel: true,
                ..Cfg4::default()
            },
            "double_release_permit",
            &["B2"],
        ),
    ];
    let mut n4 = 0;
    for (cfg, name, must) in muts4 {
        let good = check_model(&spec4, name, &cfg, None, must, show);
        if good {
            n4 += 1;
        }
        all_ok &= good;
    }
    println!("모델 4 변이 검출: {n4} / {}", muts4.len());
    println!();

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
