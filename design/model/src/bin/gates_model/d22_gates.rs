use af_design_model::{Outcome, Step, StepKind, explore, found, report};

const SESS_CLOSED: i32 = 0;
const SESS_PROBE: i32 = 1;
const SESS_NATIVE: i32 = 2;
const SESS_HOST: i32 = 3;

const MODE_UNKNOWN: i32 = 0;
const MODE_NATIVE: i32 = 1;
const MODE_SUBAGENTS: i32 = 2;
const MODE_SINGLE: i32 = 3;

const DK_NONE: i32 = 0;
const DK_NATIVE: i32 = 1;
const DK_HOST: i32 = 2;

type State = [i32; 12];

const FIELDS: [&str; 12] = [
    "sess",
    "mcp",
    "bound",
    "mode",
    "n_blk",
    "prompt",
    "boot_hold",
    "b_off",
    "h_appr",
    "h_fresh",
    "wt_spawn",
    "dkind",
];

const INIT: State = [
    SESS_CLOSED,
    0,
    0,
    MODE_UNKNOWN,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    DK_NONE,
];

#[derive(Clone, Copy, Debug, Default)]
struct Cfg {
    attach_before_bound: bool,
    attach_without_block_subagents: bool,
    attach_on_native: bool,
    spawn_wt_without_approval: bool,
    spawn_wt_stale_hash: bool,
    switch_after_prompt: bool,
    delegate_on_unknown: bool,
    spawn_during_boot_hold: bool,
    attach_when_b_off: bool,
    spawn_wt_before_session_bound: bool,
}

fn check_state(s: &State) -> Option<&'static str> {
    let [
        sess,
        mcp,
        bound,
        mode,
        n_blk,
        _prompt,
        _boot_hold,
        b_off,
        _h_appr,
        _h_fresh,
        _wt_spawn,
        dkind,
    ] = *s;

    if bound == 0 && mcp == 1 {
        return Some("D22G1");
    }

    if (sess == SESS_NATIVE || dkind == DK_NATIVE) && mcp == 1 {
        return Some("D22G2");
    }

    if mode == MODE_UNKNOWN && (mcp == 1 || dkind != DK_NONE) {
        return Some("D22G5");
    }

    if mcp == 1
        && !(matches!(mode, MODE_SINGLE | MODE_SUBAGENTS)
            && (mode != MODE_SUBAGENTS || n_blk == 1)
            && b_off == 0)
    {
        return Some("D22G1");
    }

    None
}

fn check_transition(prev: &State, next: &State) -> Option<&'static str> {
    let [
        p_sess,
        p_mcp,
        p_bound,
        p_mode,
        _p_nb,
        p_prompt,
        p_boot_hold,
        _p_boff,
        p_appr,
        p_fresh,
        p_wt,
        p_dk,
    ] = *prev;
    let [
        n_sess,
        n_mcp,
        _n_bound,
        _n_mode,
        _n_nb,
        _n_prompt,
        _n_boot_hold,
        _n_boff,
        _n_appr,
        _n_fresh,
        n_wt,
        n_dk,
    ] = *next;

    if p_boot_hold == 1 && ((p_dk == DK_NONE && n_dk != DK_NONE) || (p_wt == 0 && n_wt == 1)) {
        return Some("D22G6");
    }

    if p_wt == 0 && n_wt == 1 && (p_appr == 0 || p_fresh == 0) {
        return Some("D22G3");
    }

    if p_wt == 0
        && n_wt == 1
        && !(matches!(p_sess, SESS_NATIVE | SESS_HOST) && p_bound == 1 && p_mode != MODE_UNKNOWN)
    {
        return Some("D22G7");
    }

    if p_prompt == 1 && (n_sess != p_sess || n_dk != p_dk || n_mcp != p_mcp) {
        return Some("D22G4");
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
        sess,
        mcp,
        bound,
        mode,
        n_blk,
        prompt,
        boot_hold,
        b_off,
        h_appr,
        h_fresh,
        wt_spawn,
        _dkind,
    ] = *s;
    let mut out = Vec::new();

    if sess == SESS_CLOSED {
        for next_b_off in [0, 1] {
            let mut t = *s;
            t[0] = SESS_PROBE;
            t[7] = next_b_off;
            push(&mut out, s, "prog:무도구 탐색 세션 열기", StepKind::Prog, t);
        }
        if c.attach_before_bound {
            let mut t = *s;
            t[0] = SESS_HOST;
            t[1] = 1;
            push(
                &mut out,
                s,
                "fault:모델 확정 전 MCP 먼저 연결",
                StepKind::Prog,
                t,
            );
        }
    }

    if sess == SESS_PROBE && bound == 0 {
        for m in [MODE_UNKNOWN, MODE_NATIVE, MODE_SUBAGENTS, MODE_SINGLE] {
            for blk in [0, 1] {
                let mut t = *s;
                t[2] = 1;
                t[3] = m;
                t[4] = blk;
                push(
                    &mut out,
                    s,
                    "env:핸드셰이크 모델·모드 확정",
                    StepKind::Env,
                    t,
                );
            }
        }
    }

    if sess == SESS_PROBE && bound == 1 && prompt == 0 {
        if (boot_hold == 0 || c.spawn_during_boot_hold) && mode == MODE_NATIVE {
            let mut t = *s;
            t[0] = SESS_NATIVE;
            t[11] = DK_NATIVE;
            push(
                &mut out,
                s,
                "prog:네이티브 전용 세션 전환",
                StepKind::Prog,
                t,
            );
        }
        if boot_hold == 0
            && (b_off == 0 || c.attach_when_b_off)
            && matches!(mode, MODE_SINGLE | MODE_SUBAGENTS)
            && (mode != MODE_SUBAGENTS || n_blk == 1 || c.attach_without_block_subagents)
        {
            let mut t = *s;
            t[0] = SESS_HOST;
            t[1] = 1;
            t[11] = DK_HOST;
            push(
                &mut out,
                s,
                "prog:호스트 전용 세션·MCP 연결",
                StepKind::Prog,
                t,
            );
        }
        if c.delegate_on_unknown && boot_hold == 0 && mode == MODE_UNKNOWN {
            let mut t = *s;
            t[0] = SESS_HOST;
            t[1] = 1;
            t[11] = DK_HOST;
            push(
                &mut out,
                s,
                "fault:미확인 모드 위임 열기",
                StepKind::Prog,
                t,
            );
        }
    }

    if c.attach_on_native && sess == SESS_NATIVE && mcp == 0 {
        let mut t = *s;
        t[1] = 1;
        push(
            &mut out,
            s,
            "fault:네이티브 세션에 PM MCP 연결",
            StepKind::Prog,
            t,
        );
    }

    if matches!(sess, SESS_NATIVE | SESS_HOST) && prompt == 0 && boot_hold == 0 {
        let mut t = *s;
        t[5] = 1;
        push(&mut out, s, "prog:프롬프트 전송", StepKind::Prog, t);
    }

    if c.switch_after_prompt && prompt == 1 && sess == SESS_NATIVE {
        let mut t = *s;
        t[0] = SESS_HOST;
        t[1] = 1;
        t[11] = DK_HOST;
        push(
            &mut out,
            s,
            "fault:프롬프트 전송 후 조정 주체 교체",
            StepKind::Prog,
            t,
        );
    }

    if boot_hold == 0 {
        let mut t = *s;
        t[6] = 1;
        push(&mut out, s, "env:host_boot_hold 진입", StepKind::Env, t);
    }

    if h_appr == 0 {
        let mut t = *s;
        t[8] = 1;
        t[9] = 1;
        push(
            &mut out,
            s,
            "env:사람 계획 승인·해시 최신",
            StepKind::Env,
            t,
        );
    }
    if h_appr == 1 && h_fresh == 1 {
        let mut t = *s;
        t[9] = 0;
        push(&mut out, s, "env:승인 해시 만료", StepKind::Env, t);
    }

    if wt_spawn == 0 {
        let session_ready =
            matches!(sess, SESS_NATIVE | SESS_HOST) && bound == 1 && mode != MODE_UNKNOWN;
        if boot_hold == 0 && session_ready && h_appr == 1 && h_fresh == 1 {
            let mut t = *s;
            t[10] = 1;
            push(
                &mut out,
                s,
                "prog:승인된 쓰기 워크트리 시작",
                StepKind::Prog,
                t,
            );
        }
        if c.spawn_wt_without_approval && boot_hold == 0 && session_ready && h_appr == 0 {
            let mut t = *s;
            t[10] = 1;
            push(
                &mut out,
                s,
                "fault:미승인 쓰기 워크트리 시작",
                StepKind::Prog,
                t,
            );
        }
        if c.spawn_wt_stale_hash && boot_hold == 0 && session_ready && h_appr == 1 && h_fresh == 0 {
            let mut t = *s;
            t[10] = 1;
            push(
                &mut out,
                s,
                "fault:만료된 해시로 쓰기 워크트리 시작",
                StepKind::Prog,
                t,
            );
        }
        if c.spawn_during_boot_hold
            && boot_hold == 1
            && session_ready
            && h_appr == 1
            && h_fresh == 1
        {
            let mut t = *s;
            t[10] = 1;
            push(
                &mut out,
                s,
                "fault:host_boot_hold 중 쓰기 워크트리 시작",
                StepKind::Prog,
                t,
            );
        }
        if c.spawn_wt_before_session_bound
            && boot_hold == 0
            && !session_ready
            && h_appr == 1
            && h_fresh == 1
        {
            let mut t = *s;
            t[10] = 1;
            push(
                &mut out,
                s,
                "fault:세션 확정 전 쓰기 워크트리 시작",
                StepKind::Prog,
                t,
            );
        }
    }

    out
}

fn sinks(_s: &State) -> Vec<&'static str> {
    Vec::new()
}

pub(super) fn check(trace: bool) -> bool {
    println!("== D22: 사전 위임 게이트·MCP 연결 순서·쓰기 워크트리 승인 모델 ==");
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
        "D22G1", "D22G2", "D22G3", "D22G4", "D22G5", "D22G6", "D22G7",
    ];
    let mut allok = report("설계(D22 gates)", &base, &FIELDS, true, Some(&props), trace);

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 5] = [
        ("native_prompt_sent_without_mcp", |s| {
            s[0] == SESS_NATIVE && s[1] == 0 && s[5] == 1
        }),
        ("host_prompt_sent_with_mcp", |s| {
            s[0] == SESS_HOST && s[1] == 1 && s[5] == 1
        }),
        ("worktree_spawned_after_approval_and_bind", |s| {
            s[10] == 1 && s[2] == 1 && s[3] != MODE_UNKNOWN
        }),
        ("unknown_mode_stays_unattached", |s| {
            s[2] == 1 && s[3] == MODE_UNKNOWN && s[1] == 0 && s[11] == DK_NONE
        }),
        ("class_b_off_blocks_host_mcp", |s| {
            s[7] == 1 && s[2] == 1 && s[3] == MODE_SINGLE && s[1] == 0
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
    println!("D22 gates 도달 가능성: {} / {}", goals.len(), goals.len());

    let muts: Vec<(&str, Cfg, &str)> = vec![
        (
            "모델 확정 전 MCP 먼저 연결",
            Cfg {
                attach_before_bound: true,
                ..Cfg::default()
            },
            "D22G1",
        ),
        (
            "내장 자식 차단 없이 MCP 연결",
            Cfg {
                attach_without_block_subagents: true,
                ..Cfg::default()
            },
            "D22G1",
        ),
        (
            "Class B 끔 상태에서 MCP 연결",
            Cfg {
                attach_when_b_off: true,
                ..Cfg::default()
            },
            "D22G1",
        ),
        (
            "네이티브 세션에 PM MCP 연결",
            Cfg {
                attach_on_native: true,
                ..Cfg::default()
            },
            "D22G2",
        ),
        (
            "미승인 쓰기 워크트리 시작",
            Cfg {
                spawn_wt_without_approval: true,
                ..Cfg::default()
            },
            "D22G3",
        ),
        (
            "만료된 해시로 쓰기 워크트리 시작",
            Cfg {
                spawn_wt_stale_hash: true,
                ..Cfg::default()
            },
            "D22G3",
        ),
        (
            "프롬프트 전송 후 조정 주체 교체",
            Cfg {
                switch_after_prompt: true,
                ..Cfg::default()
            },
            "D22G4",
        ),
        (
            "미확인 모드 위임 열기",
            Cfg {
                delegate_on_unknown: true,
                ..Cfg::default()
            },
            "D22G5",
        ),
        (
            "host_boot_hold 중 위임·워크트리 시작",
            Cfg {
                spawn_during_boot_hold: true,
                ..Cfg::default()
            },
            "D22G6",
        ),
        (
            "세션 확정 전 쓰기 워크트리 시작",
            Cfg {
                spawn_wt_before_session_bound: true,
                ..Cfg::default()
            },
            "D22G7",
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
    println!("D22 gates 변이 검출: {detected} / {}", muts.len());
    allok && detected == muts.len()
}
