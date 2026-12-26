use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const MODE_UNKNOWN: i32 = 0;
const MODE_NATIVE: i32 = 1;
const MODE_HOST: i32 = 2;

const OWNER_NONE: i32 = 0;
const OWNER_NATIVE: i32 = 1;
const OWNER_DESK: i32 = 2;

const AF_NONE: i32 = 0;
const AF_RUNNING: i32 = 1;
const AF_DONE: i32 = 2;
const AF_MERGED: i32 = 3;

type State = [i32; 12];

const FIELDS: [&str; 12] = [
    "mode",
    "b_off",
    "owner",
    "claims",
    "n_act",
    "d_act",
    "sess_ep",
    "af",
    "conflict",
    "board_done",
    "lost",
    "estop",
];

const INIT: State = [MODE_UNKNOWN, 0, OWNER_NONE, 0, 0, 0, 0, AF_NONE, 0, 0, 0, 0];

#[derive(Clone, Copy, Debug, Default)]
struct Cfg {
    non_atomic_claim: bool,
    dual_active_children: bool,
    exceed_research_cap: bool,
    research_marks_board_done: bool,
    ignore_conflict_on_done: bool,
    spawn_on_unknown: bool,
    desk_when_b_off: bool,
    reclaim_after_lost: bool,
    reclaim_on_resumed_session: bool,
}

fn check_state(s: &State) -> Option<&'static str> {
    let [
        mode,
        b_off,
        owner,
        claims,
        n_act,
        d_act,
        _sess_ep,
        af,
        conflict,
        board_done,
        _lost,
        _estop,
    ] = *s;

    if claims > 1 {
        return Some("D22S1");
    }

    if (n_act > 0 && (d_act > 0 || owner != OWNER_NATIVE)) || (d_act > 0 && owner != OWNER_DESK) {
        return Some("D22S2");
    }

    if n_act > 2 || d_act > 2 {
        return Some("D22S3");
    }

    if board_done == 1 && (!matches!(af, AF_DONE | AF_MERGED) || conflict == 1) {
        return Some("D22S4");
    }

    if mode == MODE_UNKNOWN && (n_act > 0 || d_act > 0) {
        return Some("D22S5");
    }

    if b_off == 1 && d_act > 0 {
        return Some("D22S6");
    }

    None
}

fn check_transition(prev: &State, next: &State) -> Option<&'static str> {
    let [
        _p_mode,
        _p_b,
        p_owner,
        p_claims,
        _p_na,
        _p_da,
        p_ep,
        _p_af,
        _p_cf,
        _p_bd,
        p_lost,
        _p_es,
    ] = *prev;
    let [
        _n_mode,
        _n_b,
        n_owner,
        n_claims,
        _n_na,
        _n_da,
        _n_ep,
        _n_af,
        _n_cf,
        _n_bd,
        _n_lost,
        _n_es,
    ] = *next;

    if (p_lost == 1 || p_ep == 1)
        && p_owner != OWNER_NONE
        && (n_owner != p_owner || n_claims > p_claims)
    {
        return Some("D22S7");
    }

    None
}

fn push(out: &mut Vec<Step<State>>, prev: &State, label: &str, kind: StepKind, next: State) {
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
        mode,
        b_off,
        owner,
        claims,
        n_act,
        d_act,
        sess_ep,
        af,
        conflict,
        board_done,
        lost,
        estop,
    ] = *s;
    let mut out = Vec::new();

    if owner == OWNER_NONE && claims == 0 && sess_ep == 0 {
        for m in [MODE_NATIVE, MODE_HOST] {
            if mode == MODE_UNKNOWN {
                let mut t = *s;
                t[0] = m;
                push(&mut out, s, "env:모드 확정", StepKind::Env, t);
            }
        }
        if b_off == 0 {
            let mut t = *s;
            t[1] = 1;
            push(&mut out, s, "env:Class B 끔", StepKind::Env, t);
        }
    }

    if estop == 0 && owner == OWNER_NONE && claims == 0 {
        if mode == MODE_NATIVE {
            let mut t = *s;
            t[2] = OWNER_NATIVE;
            t[3] = 1;
            push(
                &mut out,
                s,
                "prog:네이티브 주체 원자 선점",
                StepKind::Prog,
                t,
            );
        }
        if mode == MODE_HOST && (b_off == 0 || c.desk_when_b_off) {
            let mut t = *s;
            t[2] = OWNER_DESK;
            t[3] = 1;
            push(&mut out, s, "prog:Desk 주체 원자 선점", StepKind::Prog, t);
        }
        if c.spawn_on_unknown && mode == MODE_UNKNOWN {
            let mut t = *s;
            t[2] = OWNER_DESK;
            t[3] = 1;
            t[5] = 1;
            push(
                &mut out,
                s,
                "fault:미확인 모드 자식 시작",
                StepKind::Prog,
                t,
            );
        }
    }

    if c.non_atomic_claim && owner != OWNER_NONE && claims == 1 && lost == 0 && sess_ep == 0 {
        let mut t = *s;
        t[3] = claims + 1;
        push(&mut out, s, "fault:비원자 동시 선점", StepKind::Prog, t);
    }

    if sess_ep == 0 && owner != OWNER_NONE {
        let mut t = *s;
        t[6] = 1;
        push(
            &mut out,
            s,
            "env:같은 user_turn_id 세션 재개",
            StepKind::Env,
            t,
        );
    }

    if c.reclaim_on_resumed_session && sess_ep == 1 && owner != OWNER_NONE {
        let mut t = *s;
        t[2] = if owner == OWNER_NATIVE {
            OWNER_DESK
        } else {
            OWNER_NATIVE
        };
        t[3] = claims + 1;
        push(&mut out, s, "fault:재개 세션 재선점", StepKind::Prog, t);
    }

    if owner != OWNER_NONE && lost == 0 {
        let mut t = *s;
        t[10] = 1;
        push(&mut out, s, "env:응답 유실(unknown)", StepKind::Env, t);
    }

    if c.reclaim_after_lost && lost == 1 && owner != OWNER_NONE {
        let mut t = *s;
        t[2] = if owner == OWNER_NATIVE {
            OWNER_DESK
        } else {
            OWNER_NATIVE
        };
        t[3] = claims + 1;
        push(&mut out, s, "fault:응답 유실 후 재선점", StepKind::Prog, t);
    }

    if estop == 0 && lost == 0 {
        if owner == OWNER_NATIVE && n_act < 2 {
            let mut t = *s;
            t[4] = n_act + 1;
            push(
                &mut out,
                s,
                "prog:네이티브 조사 자식 슬롯 확보",
                StepKind::Prog,
                t,
            );
        }
        if owner == OWNER_DESK && d_act < 2 && (b_off == 0 || c.desk_when_b_off) {
            let mut t = *s;
            t[5] = d_act + 1;
            push(
                &mut out,
                s,
                "prog:Desk 조사 자식 슬롯 확보",
                StepKind::Prog,
                t,
            );
        }
        if c.dual_active_children && owner == OWNER_NATIVE && n_act > 0 && d_act == 0 {
            let mut t = *s;
            t[5] = 1;
            push(
                &mut out,
                s,
                "fault:양쪽 조사 자식 동시 활성",
                StepKind::Prog,
                t,
            );
        }
        if c.exceed_research_cap && owner == OWNER_DESK && d_act == 2 {
            let mut t = *s;
            t[5] = 3;
            push(&mut out, s, "fault:조사 상한 초과 시작", StepKind::Prog, t);
        }
    }

    if n_act > 0 {
        let mut t = *s;
        t[4] = n_act - 1;
        push(&mut out, s, "env:네이티브 조사 자식 종료", StepKind::Env, t);
    }
    if d_act > 0 {
        let mut t = *s;
        t[5] = d_act - 1;
        push(&mut out, s, "env:Desk 조사 자식 종료", StepKind::Env, t);
    }

    if af == AF_NONE && estop == 0 {
        let mut t = *s;
        t[7] = AF_RUNNING;
        push(&mut out, s, "env:af 코딩 실행 시작", StepKind::Env, t);
    }
    if af == AF_RUNNING {
        let mut td = *s;
        td[7] = AF_DONE;
        push(&mut out, s, "env:원장 run.done", StepKind::Env, td);
        let mut tm = *s;
        tm[7] = AF_MERGED;
        push(&mut out, s, "env:원장 run.merged", StepKind::Env, tm);
    }
    if conflict == 0 {
        let mut t = *s;
        t[8] = 1;
        if !c.ignore_conflict_on_done {
            t[9] = 0;
        }
        push(&mut out, s, "env:충돌 발생", StepKind::Env, t);
    }
    if conflict == 1 {
        let mut t = *s;
        t[8] = 0;
        push(&mut out, s, "env:충돌 해소", StepKind::Env, t);
    }

    if board_done == 0
        && matches!(af, AF_DONE | AF_MERGED)
        && (conflict == 0 || c.ignore_conflict_on_done)
    {
        let mut t = *s;
        t[9] = 1;
        push(&mut out, s, "prog:보드 완료 표시", StepKind::Prog, t);
    }
    if c.research_marks_board_done && board_done == 0 && af == AF_NONE && owner != OWNER_NONE {
        let mut t = *s;
        t[9] = 1;
        push(
            &mut out,
            s,
            "fault:조사 완료를 보드 완료로 표시",
            StepKind::Prog,
            t,
        );
    }

    if estop == 0 {
        let mut t = *s;
        t[11] = 1;
        push(&mut out, s, "env:estop", StepKind::Env, t);
    }

    out
}

fn sinks(_s: &State) -> Vec<&'static str> {
    Vec::new()
}

pub(super) fn check(trace: bool) -> bool {
    println!("== D22: 조정 주체 선점·조사 슬롯 상한·보드 run.done 투영 모델 ==");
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
        "D22S1", "D22S2", "D22S3", "D22S4", "D22S5", "D22S6", "D22S7",
    ];
    let mut allok = report(
        "설계(D22 swarm board)",
        &base,
        &FIELDS,
        true,
        Some(&props),
        trace,
    );

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 6] = [
        ("native_two_children_active", |s| {
            s[2] == OWNER_NATIVE && s[4] == 2 && s[5] == 0
        }),
        ("desk_two_children_active", |s| {
            s[2] == OWNER_DESK && s[5] == 2 && s[4] == 0
        }),
        ("board_done_after_run_done", |s| {
            s[7] == AF_DONE && s[8] == 0 && s[9] == 1
        }),
        ("conflict_clears_board_done", |s| {
            s[7] == AF_DONE && s[8] == 1 && s[9] == 0
        }),
        ("resumed_session_preserves_owner", |s| {
            s[6] == 1 && s[2] != OWNER_NONE && s[3] == 1
        }),
        ("lost_reply_preserves_owner", |s| {
            s[10] == 1 && s[2] != OWNER_NONE && s[3] == 1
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
    println!("D22 board 도달 가능성: {} / {}", goals.len(), goals.len());

    let muts: Vec<(&str, Cfg, &str)> = vec![
        (
            "비원자 동시 선점",
            Cfg {
                non_atomic_claim: true,
                ..Cfg::default()
            },
            "D22S1",
        ),
        (
            "양쪽 조사 자식 동시 활성",
            Cfg {
                dual_active_children: true,
                ..Cfg::default()
            },
            "D22S2",
        ),
        (
            "조사 상한 초과 시작",
            Cfg {
                exceed_research_cap: true,
                ..Cfg::default()
            },
            "D22S3",
        ),
        (
            "조사 완료를 보드 완료로 표시",
            Cfg {
                research_marks_board_done: true,
                ..Cfg::default()
            },
            "D22S4",
        ),
        (
            "미해소 충돌 무시하고 보드 완료",
            Cfg {
                ignore_conflict_on_done: true,
                ..Cfg::default()
            },
            "D22S4",
        ),
        (
            "미확인 모드 자식 시작",
            Cfg {
                spawn_on_unknown: true,
                ..Cfg::default()
            },
            "D22S5",
        ),
        (
            "Class B 끔 상태에서 Desk 활성",
            Cfg {
                desk_when_b_off: true,
                ..Cfg::default()
            },
            "D22S6",
        ),
        (
            "응답 유실 후 재선점",
            Cfg {
                reclaim_after_lost: true,
                ..Cfg::default()
            },
            "D22S7",
        ),
        (
            "재개 세션 재선점",
            Cfg {
                reclaim_on_resumed_session: true,
                ..Cfg::default()
            },
            "D22S7",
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
    println!("D22 board 변이 검출: {detected} / {}", muts.len());
    allok && detected == muts.len()
}
