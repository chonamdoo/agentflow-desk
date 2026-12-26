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
    "sess", "mcp", "bound", "mode", "n_blk", "prompt", "estop", "b_off", "h_appr", "h_fresh",
    "wt_spawn", "dkind",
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
    spawn_during_estop: bool,
    attach_when_b_off: bool,
}

fn check_state(s: &State) -> Option<&'static str> {
    let [
        sess,
        mcp,
        bound,
        mode,
        n_blk,
        _prompt,
        _estop,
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
        return Some("D22G6");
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

fn push(out: &mut Vec<Step<State>>, label: &str, kind: StepKind, next: State) {
    let target = if let Some(v) = check_state(&next) {
        Outcome::Viol(v)
    } else {
        Outcome::State(next)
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
        estop,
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
            push(&mut out, "prog:무도구 탐색 세션 열기", StepKind::Prog, t);
        }
        if c.attach_before_bound {
            let mut t = *s;
            t[0] = SESS_HOST;
            t[1] = 1;
            push(
                &mut out,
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
                push(&mut out, "env:핸드셰이크 모델·모드 확정", StepKind::Env, t);
            }
        }
    }

    if sess == SESS_PROBE && bound == 1 && prompt == 0 {
        if estop == 0 && mode == MODE_NATIVE {
            let mut t = *s;
            t[0] = SESS_NATIVE;
            t[11] = DK_NATIVE;
            push(&mut out, "prog:네이티브 전용 세션 전환", StepKind::Prog, t);
        }
        if estop == 0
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
                "prog:호스트 전용 세션·MCP 연결",
                StepKind::Prog,
                t,
            );
        }
        if c.delegate_on_unknown && estop == 0 && mode == MODE_UNKNOWN {
            let mut t = *s;
            t[0] = SESS_HOST;
            t[1] = 1;
            t[11] = DK_HOST;
            push(&mut out, "fault:미확인 모드 위임 열기", StepKind::Prog, t);
        }
        if c.spawn_during_estop && estop == 1 && mode == MODE_NATIVE {
            out.push(Step {
                label: "fault:estop 중 위임 시작".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("D22G7"),
            });
        }
    }

    if c.attach_on_native && sess == SESS_NATIVE && mcp == 0 {
        let mut t = *s;
        t[1] = 1;
        push(
            &mut out,
            "fault:네이티브 세션에 PM MCP 연결",
            StepKind::Prog,
            t,
        );
    }

    if matches!(sess, SESS_NATIVE | SESS_HOST) && prompt == 0 && estop == 0 {
        let mut t = *s;
        t[5] = 1;
        push(&mut out, "prog:프롬프트 전송", StepKind::Prog, t);
    }

    if c.switch_after_prompt && prompt == 1 && sess == SESS_NATIVE {
        out.push(Step {
            label: "fault:프롬프트 전송 후 조정 주체 교체".to_string(),
            kind: StepKind::Prog,
            target: Outcome::Viol("D22G5"),
        });
    }

    if estop == 0 {
        let mut t = *s;
        t[6] = 1;
        push(&mut out, "env:estop 발동", StepKind::Env, t);
    }

    if h_appr == 0 {
        let mut t = *s;
        t[8] = 1;
        t[9] = 1;
        push(&mut out, "env:사람 계획 승인·해시 최신", StepKind::Env, t);
    }
    if h_appr == 1 && h_fresh == 1 {
        let mut t = *s;
        t[9] = 0;
        push(&mut out, "env:승인 해시 만료", StepKind::Env, t);
    }

    if wt_spawn == 0 {
        if estop == 0 && h_appr == 1 && h_fresh == 1 {
            let mut t = *s;
            t[10] = 1;
            push(
                &mut out,
                "prog:승인된 쓰기 워크트리 시작",
                StepKind::Prog,
                t,
            );
        }
        if c.spawn_wt_without_approval && estop == 0 && h_appr == 0 {
            out.push(Step {
                label: "fault:미승인 쓰기 워크트리 시작".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("D22G4"),
            });
        }
        if c.spawn_wt_stale_hash && estop == 0 && h_appr == 1 && h_fresh == 0 {
            out.push(Step {
                label: "fault:만료된 해시로 쓰기 워크트리 시작".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("D22G4"),
            });
        }
        if c.spawn_during_estop && estop == 1 && h_appr == 1 && h_fresh == 1 {
            out.push(Step {
                label: "fault:estop 중 쓰기 워크트리 시작".to_string(),
                kind: StepKind::Prog,
                target: Outcome::Viol("D22G7"),
            });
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
    let props = ["D22G1", "D22G2", "D22G4", "D22G5", "D22G6", "D22G7"];
    let mut allok = report("설계(D22 gates)", &base, &FIELDS, true, Some(&props), trace);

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
            "D22G4",
        ),
        (
            "만료된 해시로 쓰기 워크트리 시작",
            Cfg {
                spawn_wt_stale_hash: true,
                ..Cfg::default()
            },
            "D22G4",
        ),
        (
            "프롬프트 전송 후 조정 주체 교체",
            Cfg {
                switch_after_prompt: true,
                ..Cfg::default()
            },
            "D22G5",
        ),
        (
            "미확인 모드 위임 열기",
            Cfg {
                delegate_on_unknown: true,
                ..Cfg::default()
            },
            "D22G6",
        ),
        (
            "estop 중 위임·워크트리 시작",
            Cfg {
                spawn_during_estop: true,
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
