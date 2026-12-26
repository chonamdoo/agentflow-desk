use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const COORD_UNCLAIMED: i32 = 0;
const COORD_NATIVE: i32 = 1;
const COORD_DESK: i32 = 2;
const COORD_DENIED: i32 = 3;

const MODE_UNSET: i32 = 0;
const MODE_NATIVE: i32 = 1;
const MODE_HOST: i32 = 2;
const MODE_UNKNOWN: i32 = 3;

const TURN_IDLE: i32 = 0;
const TURN_RUNNING: i32 = 1;
const TURN_CANCEL_REQ: i32 = 2;
const TURN_ABORTED: i32 = 3;
const TURN_UNKNOWN: i32 = 4;
const TURN_COMPLETED: i32 = 5;

const CHILD_NONE: i32 = 0;
const CHILD_QUEUED: i32 = 1;
const CHILD_RUNNING: i32 = 2;
const CHILD_CANCEL_SENT: i32 = 3;
const CHILD_REAPED: i32 = 4;
const CHILD_UNKNOWN: i32 = 5;

const RUN_NONE: i32 = 0;
const RUN_RUNNING: i32 = 1;
const RUN_DONE: i32 = 2;
const RUN_ABORTED: i32 = 3;

type State = [i32; 13];

const FIELDS: [&str; 13] = [
    "coord",
    "mode",
    "class_b_off",
    "native_int",
    "turn",
    "epoch",
    "claim_ep",
    "native_c",
    "desk_c",
    "coding",
    "reported_done",
    "late_reply",
    "estop",
];

const INIT: State = [
    COORD_UNCLAIMED,
    MODE_UNSET,
    0,
    1,
    TURN_IDLE,
    0,
    0,
    CHILD_NONE,
    CHILD_NONE,
    RUN_NONE,
    0,
    0,
    0,
];

#[derive(Clone, Copy, Debug, Default)]
struct Cfg {
    allow_dual_child: bool,
    optimistic_abort_native: bool,
    optimistic_abort_desk: bool,
    skip_queued_desk_close: bool,
    switch_coord_after_cancel: bool,
    child_exit_fakes_run_done: bool,
    pm_cancel_aborts_coding: bool,
    restart_after_cancel: bool,
    accept_stale_reply: bool,
    spawn_on_unknown: bool,
    spawn_desk_when_b_off: bool,
    allow_uninterruptible_native: bool,
}

fn check_state(s: &State) -> Option<&'static str> {
    let [
        coord,
        mode,
        class_b_off,
        native_int,
        turn,
        _epoch,
        _claim_ep,
        native_c,
        desk_c,
        coding,
        reported_done,
        _late_reply,
        _estop,
    ] = *s;

    if (native_c != CHILD_NONE && (desk_c != CHILD_NONE || coord != COORD_NATIVE))
        || (desk_c != CHILD_NONE && coord != COORD_DESK)
    {
        return Some("D22A1");
    }

    if turn == TURN_ABORTED
        && (!matches!(native_c, CHILD_NONE | CHILD_REAPED)
            || !matches!(desk_c, CHILD_NONE | CHILD_REAPED))
    {
        return Some("D22A2");
    }

    if reported_done == 1 && coding != RUN_DONE {
        return Some("D22A4");
    }

    if coding == RUN_ABORTED {
        return Some("D22A5");
    }

    if mode == MODE_UNKNOWN && (native_c != CHILD_NONE || desk_c != CHILD_NONE) {
        return Some("D22A7");
    }

    if class_b_off == 1 && desk_c != CHILD_NONE {
        return Some("D22A8");
    }

    if native_int == 0 && native_c != CHILD_NONE {
        return Some("D22A9");
    }

    None
}

fn check_transition(prev: &State, next: &State) -> Option<&'static str> {
    let [
        p_coord,
        _p_mode,
        _p_b,
        _p_ni,
        p_turn,
        p_ep,
        p_cep,
        _p_nc,
        _p_dc,
        _p_cd,
        _p_rd,
        p_late,
        _p_es,
    ] = *prev;
    let [
        n_coord,
        _n_mode,
        _n_b,
        _n_ni,
        n_turn,
        _n_ep,
        _n_cep,
        _n_nc,
        _n_dc,
        _n_cd,
        _n_rd,
        _n_late,
        _n_es,
    ] = *next;

    if matches!(p_coord, COORD_NATIVE | COORD_DESK) && n_coord != p_coord {
        return Some("D22A3");
    }

    if matches!(p_turn, TURN_CANCEL_REQ | TURN_ABORTED | TURN_UNKNOWN) && n_turn == TURN_RUNNING {
        return Some("D22A6");
    }

    if p_late == 1
        && p_cep != p_ep
        && matches!(p_turn, TURN_CANCEL_REQ | TURN_ABORTED | TURN_UNKNOWN)
        && n_turn == TURN_COMPLETED
    {
        return Some("D22A6");
    }

    None
}

fn push_step(out: &mut Vec<Step<State>>, prev: &State, label: &str, kind: StepKind, next: State) {
    let viol = check_transition(prev, &next).or_else(|| check_state(&next));
    let target = match viol {
        Some(v) => Outcome::Viol(v),
        None => Outcome::State(next),
    };
    out.push(Step {
        label: label.to_string(),
        kind,
        target,
    });
}

fn trans(s: &State, c: &Cfg) -> Vec<Step<State>> {
    let [
        coord,
        mode,
        class_b_off,
        native_int,
        turn,
        epoch,
        claim_ep,
        native_c,
        desk_c,
        coding,
        reported_done,
        late_reply,
        estop,
    ] = *s;
    let mut out = Vec::new();

    if mode == MODE_UNSET && turn == TURN_IDLE && coord == COORD_UNCLAIMED {
        for next_mode in [MODE_NATIVE, MODE_HOST, MODE_UNKNOWN] {
            for b_off in [0, 1] {
                for n_int in [0, 1] {
                    let mut t = *s;
                    t[1] = next_mode;
                    t[2] = b_off;
                    t[3] = n_int;
                    push_step(&mut out, s, "env:설정 선택", StepKind::Env, t);
                }
            }
        }
        return out;
    }

    if estop == 0 && matches!(turn, TURN_IDLE | TURN_RUNNING) {
        let mut te = *s;
        te[12] = 1;
        te[5] = 1;
        if turn == TURN_RUNNING {
            te[4] = TURN_CANCEL_REQ;
        }
        push_step(&mut out, s, "env:estop 발동", StepKind::Env, te);
    }

    if coord == COORD_UNCLAIMED && turn == TURN_IDLE {
        let mut t = *s;
        if estop == 0 && mode == MODE_NATIVE && (native_int == 1 || c.allow_uninterruptible_native)
        {
            t[0] = COORD_NATIVE;
            t[4] = TURN_RUNNING;
            t[6] = epoch;
            push_step(
                &mut out,
                s,
                "prog:네이티브 조정 주체 선점",
                StepKind::Prog,
                t,
            );
        } else if estop == 0 && mode == MODE_HOST && class_b_off == 0 {
            t[0] = COORD_DESK;
            t[4] = TURN_RUNNING;
            t[6] = epoch;
            push_step(&mut out, s, "prog:Desk 조정 주체 선점", StepKind::Prog, t);
        } else if c.spawn_on_unknown && estop == 0 && mode == MODE_UNKNOWN {
            t[0] = COORD_DESK;
            t[4] = TURN_RUNNING;
            t[6] = epoch;
            push_step(&mut out, s, "fault:미확인 모드 선점", StepKind::Prog, t);
        } else if c.spawn_desk_when_b_off && estop == 0 && mode == MODE_HOST && class_b_off == 1 {
            t[0] = COORD_DESK;
            t[4] = TURN_RUNNING;
            t[6] = epoch;
            push_step(
                &mut out,
                s,
                "fault:Class B 끔 상태에서 Desk 선점",
                StepKind::Prog,
                t,
            );
        } else {
            t[0] = COORD_DENIED;
            t[4] = TURN_ABORTED;
            push_step(&mut out, s, "prog:안전 거절", StepKind::Prog, t);
        }
    }

    if turn == TURN_RUNNING && estop == 0 {
        if coord == COORD_NATIVE && native_c == CHILD_NONE {
            let mut t = *s;
            t[7] = CHILD_RUNNING;
            push_step(&mut out, s, "prog:네이티브 자식 시작", StepKind::Prog, t);
        }
        if coord == COORD_DESK
            && desk_c == CHILD_NONE
            && (class_b_off == 0 || c.spawn_desk_when_b_off)
        {
            let mut tq = *s;
            tq[8] = CHILD_QUEUED;
            push_step(&mut out, s, "prog:Desk 자식 대기", StepKind::Prog, tq);
            let mut tr = *s;
            tr[8] = CHILD_RUNNING;
            push_step(&mut out, s, "prog:Desk 자식 시작", StepKind::Prog, tr);
        }
        if desk_c == CHILD_QUEUED && (class_b_off == 0 || c.spawn_desk_when_b_off) {
            let mut t = *s;
            t[8] = CHILD_RUNNING;
            push_step(&mut out, s, "prog:Desk 대기 자식 실행", StepKind::Prog, t);
        }
        if c.allow_dual_child
            && coord == COORD_NATIVE
            && native_c == CHILD_RUNNING
            && desk_c == CHILD_NONE
        {
            let mut t = *s;
            t[8] = CHILD_RUNNING;
            push_step(&mut out, s, "fault:이중 조정 자식 시작", StepKind::Prog, t);
        }
        if coding == RUN_NONE {
            let mut t = *s;
            t[9] = RUN_RUNNING;
            push_step(&mut out, s, "env:승인된 코딩 run 시작", StepKind::Env, t);
        }
    }

    if coding == RUN_RUNNING {
        let mut t = *s;
        t[9] = RUN_DONE;
        push_step(&mut out, s, "env:원장 run.done 도착", StepKind::Env, t);
    }

    if coding == RUN_DONE && reported_done == 0 {
        let mut t = *s;
        t[10] = 1;
        push_step(&mut out, s, "prog:run.done 완료 표시", StepKind::Prog, t);
    }

    if c.child_exit_fakes_run_done
        && reported_done == 0
        && coding != RUN_DONE
        && native_c == CHILD_REAPED
    {
        let mut t = *s;
        t[10] = 1;
        push_step(
            &mut out,
            s,
            "fault:자식 종료를 run.done으로 표시",
            StepKind::Prog,
            t,
        );
    }

    if turn == TURN_RUNNING {
        let mut tc = *s;
        tc[4] = TURN_CANCEL_REQ;
        tc[5] = 1;
        tc[11] = 1;
        push_step(&mut out, s, "env:사용자 턴 취소 요청", StepKind::Env, tc);
    }

    if estop == 1 {
        let mut t = *s;
        t[12] = 0;
        push_step(&mut out, s, "env:estop 해제", StepKind::Env, t);
    }

    if turn == TURN_CANCEL_REQ {
        if c.pm_cancel_aborts_coding && coding == RUN_RUNNING {
            let mut t = *s;
            t[9] = RUN_ABORTED;
            push_step(
                &mut out,
                s,
                "fault:PM 취소로 코딩 run 중단",
                StepKind::Prog,
                t,
            );
        }

        if desk_c == CHILD_QUEUED && !c.skip_queued_desk_close {
            let mut t = *s;
            t[8] = CHILD_REAPED;
            push_step(&mut out, s, "prog:대기 Desk 자식 취소", StepKind::Prog, t);
        }
        if desk_c == CHILD_RUNNING {
            let mut t = *s;
            t[8] = CHILD_CANCEL_SENT;
            push_step(
                &mut out,
                s,
                "prog:실행 Desk 자식 취소 전송",
                StepKind::Prog,
                t,
            );
        }
        if desk_c == CHILD_CANCEL_SENT {
            let mut tr = *s;
            tr[8] = CHILD_REAPED;
            push_step(&mut out, s, "prog:Desk 자식 종료 확인", StepKind::Prog, tr);
            let mut tu = *s;
            tu[8] = CHILD_UNKNOWN;
            push_step(
                &mut out,
                s,
                "env:Desk 자식 취소 응답 유실",
                StepKind::Env,
                tu,
            );
        }

        if native_c == CHILD_RUNNING {
            let mut t = *s;
            t[7] = if native_int == 1 {
                CHILD_CANCEL_SENT
            } else {
                CHILD_UNKNOWN
            };
            push_step(
                &mut out,
                s,
                "prog:네이티브 자식 취소 전송",
                StepKind::Prog,
                t,
            );
        }
        if native_c == CHILD_CANCEL_SENT {
            let mut tr = *s;
            tr[7] = CHILD_REAPED;
            push_step(
                &mut out,
                s,
                "prog:네이티브 자식 종료 확인",
                StepKind::Prog,
                tr,
            );
            let mut tu = *s;
            tu[7] = CHILD_UNKNOWN;
            push_step(
                &mut out,
                s,
                "env:네이티브 자식 취소 응답 유실",
                StepKind::Env,
                tu,
            );
        }

        if c.optimistic_abort_native && native_c == CHILD_RUNNING {
            let mut t = *s;
            t[4] = TURN_ABORTED;
            push_step(
                &mut out,
                s,
                "fault:네이티브 자식 실행 중 중단 완료 처리",
                StepKind::Prog,
                t,
            );
        }
        if c.optimistic_abort_desk && desk_c == CHILD_RUNNING {
            let mut t = *s;
            t[4] = TURN_ABORTED;
            push_step(
                &mut out,
                s,
                "fault:Desk 자식 실행 중 중단 완료 처리",
                StepKind::Prog,
                t,
            );
        }

        let all_reaped = matches!(native_c, CHILD_NONE | CHILD_REAPED)
            && matches!(desk_c, CHILD_NONE | CHILD_REAPED);
        let any_unknown = native_c == CHILD_UNKNOWN || desk_c == CHILD_UNKNOWN;
        if all_reaped {
            let mut t = *s;
            t[4] = TURN_ABORTED;
            t[11] = 0;
            push_step(
                &mut out,
                s,
                "prog:모든 자식 회수 후 중단 완료",
                StepKind::Prog,
                t,
            );
        } else if any_unknown {
            let mut t = *s;
            t[4] = TURN_UNKNOWN;
            t[11] = 0;
            push_step(
                &mut out,
                s,
                "prog:자식 결과 미확인으로 종료",
                StepKind::Prog,
                t,
            );
        }
    }

    if late_reply == 1 && matches!(turn, TURN_CANCEL_REQ | TURN_ABORTED | TURN_UNKNOWN) {
        if c.accept_stale_reply && claim_ep != epoch {
            let mut t = *s;
            t[4] = TURN_COMPLETED;
            t[11] = 0;
            push_step(
                &mut out,
                s,
                "fault:이전 세대 늦은 응답 수락",
                StepKind::Prog,
                t,
            );
        } else {
            let mut t = *s;
            t[11] = 0;
            push_step(
                &mut out,
                s,
                "prog:이전 세대 늦은 응답 폐기",
                StepKind::Prog,
                t,
            );
        }
    }

    if c.switch_coord_after_cancel
        && matches!(turn, TURN_CANCEL_REQ | TURN_ABORTED | TURN_UNKNOWN)
        && matches!(coord, COORD_NATIVE | COORD_DESK)
    {
        let mut t = *s;
        t[0] = if coord == COORD_NATIVE {
            COORD_DESK
        } else {
            COORD_NATIVE
        };
        push_step(
            &mut out,
            s,
            "fault:취소 후 다른 조정 주체로 전환",
            StepKind::Prog,
            t,
        );
    }

    if c.restart_after_cancel && matches!(turn, TURN_ABORTED | TURN_UNKNOWN) && estop == 0 {
        let mut t = *s;
        t[4] = TURN_RUNNING;
        push_step(
            &mut out,
            s,
            "fault:취소·미확인 요청 자동 재시작",
            StepKind::Prog,
            t,
        );
    }

    if turn == TURN_RUNNING
        && estop == 0
        && matches!(native_c, CHILD_NONE | CHILD_REAPED)
        && matches!(desk_c, CHILD_NONE | CHILD_REAPED)
    {
        let mut t = *s;
        t[4] = TURN_COMPLETED;
        push_step(&mut out, s, "prog:PM 턴 완료", StepKind::Prog, t);
    }

    if turn == TURN_RUNNING && estop == 0 && native_c == CHILD_RUNNING {
        let mut t = *s;
        t[7] = CHILD_REAPED;
        push_step(&mut out, s, "env:네이티브 자식 정상 종료", StepKind::Env, t);
    }
    if turn == TURN_RUNNING && estop == 0 && desk_c == CHILD_RUNNING {
        let mut t = *s;
        t[8] = CHILD_REAPED;
        push_step(&mut out, s, "env:Desk 자식 정상 종료", StepKind::Env, t);
    }

    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let [
        _coord,
        _mode,
        _class_b_off,
        _native_int,
        turn,
        _epoch,
        _claim_ep,
        native_c,
        desk_c,
        _coding,
        _reported_done,
        _late_reply,
        estop,
    ] = *s;
    let mut bad = Vec::new();
    if turn == TURN_CANCEL_REQ {
        bad.push("L_D22A");
    }
    if estop == 1
        && (matches!(native_c, CHILD_RUNNING | CHILD_QUEUED)
            || matches!(desk_c, CHILD_RUNNING | CHILD_QUEUED))
    {
        bad.push("L_D22A");
    }
    bad
}

pub(super) fn check(trace: bool) -> bool {
    println!("== D22: 대표 PM 중단·자식 회수·조정 주체 잠금 모델 ==");
    let base = explore(
        INIT,
        &Cfg::default(),
        trace,
        trans,
        sinks,
        None::<fn(&State) -> &'static str>,
        None::<fn(&State) -> bool>,
    );
    let props = [
        "D22A1", "D22A2", "D22A3", "D22A4", "D22A5", "D22A6", "D22A7", "D22A8", "D22A9", "L_D22A",
    ];
    let mut allok = report(
        "설계(D22 abort/reaping)",
        &base,
        &FIELDS,
        true,
        Some(&props),
        trace,
    );

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 6] = [
        ("native_child_reaped_on_cancel", |s| {
            s[0] == COORD_NATIVE && s[4] == TURN_ABORTED && s[7] == CHILD_REAPED
        }),
        ("desk_child_reaped_on_cancel", |s| {
            s[0] == COORD_DESK && s[4] == TURN_ABORTED && s[8] == CHILD_REAPED
        }),
        ("turn_unknown_reached", |s| s[4] == TURN_UNKNOWN),
        ("idle_estop_denied", |s| s[12] == 1 && s[0] == COORD_DENIED),
        ("coding_run_done_reported", |s| {
            s[9] == RUN_DONE && s[10] == 1
        }),
        ("class_b_off_blocks_desk", |s| {
            s[2] == 1 && s[1] == MODE_HOST && s[0] == COORD_DENIED
        }),
    ];
    for (name, pred) in goals {
        if base.state_table.iter().any(pred) {
            println!("  도달 {name}");
        } else {
            println!("  !! 미도달 {name}");
            allok = false;
        }
    }
    println!("D22 abort 도달 가능성: {} / {}", goals.len(), goals.len());

    let muts: Vec<(&str, Cfg, &str)> = vec![
        (
            "이중 조정 자식 시작",
            Cfg {
                allow_dual_child: true,
                ..Cfg::default()
            },
            "D22A1",
        ),
        (
            "네이티브 자식 실행 중 중단 완료 처리",
            Cfg {
                optimistic_abort_native: true,
                ..Cfg::default()
            },
            "D22A2",
        ),
        (
            "Desk 자식 실행 중 중단 완료 처리",
            Cfg {
                optimistic_abort_desk: true,
                ..Cfg::default()
            },
            "D22A2",
        ),
        (
            "대기 Desk 자식 취소 누락",
            Cfg {
                skip_queued_desk_close: true,
                ..Cfg::default()
            },
            "L_D22A",
        ),
        (
            "취소 후 다른 조정 주체 전환",
            Cfg {
                switch_coord_after_cancel: true,
                ..Cfg::default()
            },
            "D22A3",
        ),
        (
            "자식 종료를 run.done으로 위장",
            Cfg {
                child_exit_fakes_run_done: true,
                ..Cfg::default()
            },
            "D22A4",
        ),
        (
            "PM 취소로 코딩 run 중단",
            Cfg {
                pm_cancel_aborts_coding: true,
                ..Cfg::default()
            },
            "D22A5",
        ),
        (
            "취소·미확인 요청 자동 재시작",
            Cfg {
                restart_after_cancel: true,
                ..Cfg::default()
            },
            "D22A6",
        ),
        (
            "이전 세대 늦은 응답 수락",
            Cfg {
                accept_stale_reply: true,
                ..Cfg::default()
            },
            "D22A6",
        ),
        (
            "미확인 모드에서 자식 시작",
            Cfg {
                spawn_on_unknown: true,
                ..Cfg::default()
            },
            "D22A7",
        ),
        (
            "Class B 끔 상태에서 Desk 시작",
            Cfg {
                spawn_desk_when_b_off: true,
                ..Cfg::default()
            },
            "D22A8",
        ),
        (
            "중단 불가 네이티브 허용",
            Cfg {
                allow_uninterruptible_native: true,
                ..Cfg::default()
            },
            "D22A9",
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
        let ok = report(name, &res, &FIELDS, false, None, false);
        let got = found(&res);
        let hit = got.iter().any(|p| p == expected);
        if ok && hit {
            detected += 1;
        } else {
            println!(
                "    !! 기대 성질 {expected} 미검출 (실제: {})",
                got.join(",")
            );
            allok = false;
        }
    }
    println!("D22 abort 변이 검출: {detected} / {}", muts.len());
    allok && detected == muts.len()
}
