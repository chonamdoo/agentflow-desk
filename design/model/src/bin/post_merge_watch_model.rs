use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Verifying,
    Watching,
    Failed,
    CreatingRevert,
    RevertOpen,
    NeedsHuman,
    Merged,
    Reverted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Signal {
    Pending,
    Pass,
    Fail,
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Outcome4 {
    None,
    Passed,
    Unknown,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Check {
    None,
    Exact,
    Different,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    phase: Phase,
    enabled: bool,
    signal: Signal,
    deadline: bool,
    result: Outcome4,
    paused: bool,
    stop_notices: u8,
    resumed: bool,
    blocked: bool,
    sole_cause: bool,
    gh_ready: bool,
    worker_supported: bool,
    revert_prs: u8,
    revert_known: bool,
    content_exact: bool,
    checked: Check,
    ready_notice: bool,
    revert_merged: bool,
    revert_closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    UnreadableIsPass,
    DeadlineIsPass,
    StopWithoutPause,
    StartWhilePaused,
    PauseAgainAfterResume,
    NoticeEveryPass,
    CreateWhileBlocked,
    CreateWithoutCauseRecheck,
    CreateWithoutMarkerLookup,
    NoticeBeforeCheck,
    KeepCheckAfterChange,
    MergeRevertAutomatically,
    WorkerWritesRevert,
    DropFailureWithoutPr,
    WatchWhenDisabled,
    LoseRevertAfterResume,
}

fn init() -> State {
    State {
        phase: Phase::Verifying,
        enabled: false,
        signal: Signal::Pending,
        deadline: false,
        result: Outcome4::None,
        paused: false,
        stop_notices: 0,
        resumed: false,
        blocked: false,
        sole_cause: true,
        gh_ready: true,
        worker_supported: true,
        revert_prs: 0,
        revert_known: false,
        content_exact: true,
        checked: Check::None,
        ready_notice: false,
        revert_merged: false,
        revert_closed: false,
    }
}

fn step(label: &str, kind: StepKind, target: Outcome<State>) -> Step<State> {
    Step {
        label: label.to_string(),
        kind,
        target,
    }
}

fn env(label: &str, target: State) -> Step<State> {
    step(label, StepKind::Env, Outcome::State(target))
}

fn prog(label: &str, target: State) -> Step<State> {
    step(label, StepKind::Prog, Outcome::State(target))
}

fn viol(label: &str, message: &'static str) -> Step<State> {
    step(label, StepKind::Prog, Outcome::Viol(message))
}

fn finished(s: &State) -> bool {
    matches!(s.phase, Phase::Merged | Phase::Reverted)
}

fn environment(s: &State, out: &mut Vec<Step<State>>) {
    if s.phase == Phase::Verifying {
        out.push(env(
            "켜기 전환",
            State {
                enabled: !s.enabled,
                ..*s
            },
        ));
        out.push(env(
            "작업자 미지원 프로바이더로 변경",
            State {
                worker_supported: !s.worker_supported,
                ..*s
            },
        ));
    }
    if finished(s) {
        return;
    }
    out.push(env(
        "정지 장치 전환",
        State {
            blocked: !s.blocked,
            ..*s
        },
    ));
    if s.phase == Phase::Watching && s.signal != Signal::Fail && s.signal != Signal::Pass {
        for (label, signal) in [
            ("신호 통과", Signal::Pass),
            ("신호 실패", Signal::Fail),
            ("신호 조회 불가", Signal::Unreadable),
            ("신호 대기", Signal::Pending),
        ] {
            if signal != s.signal {
                out.push(env(label, State { signal, ..*s }));
            }
        }
        if !s.deadline {
            out.push(env(
                "감시 기한",
                State {
                    deadline: true,
                    ..*s
                },
            ));
        }
    }
    if s.sole_cause && s.revert_prs == 0 {
        out.push(env(
            "다른 병합",
            State {
                sole_cause: false,
                ..*s
            },
        ));
    }
    if s.revert_prs == 0 {
        out.push(env(
            "GitHub 쓰기 전환",
            State {
                gh_ready: !s.gh_ready,
                ..*s
            },
        ));
    }
    if s.paused {
        out.push(env(
            "사람이 재개",
            State {
                paused: false,
                resumed: true,
                ..*s
            },
        ));
    }
    if s.revert_prs > 0 && !s.revert_merged && !s.revert_closed {
        out.push(env(
            "되돌리기 PR 또는 기본 브랜치 변경",
            State {
                content_exact: !s.content_exact,
                ..*s
            },
        ));
        out.push(env(
            "사람이 병합",
            State {
                revert_merged: true,
                ..*s
            },
        ));
        out.push(env(
            "사람이 닫음",
            State {
                revert_closed: true,
                ..*s
            },
        ));
    }
}

fn watch(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let passed = s.signal == Signal::Pass
        || (m == Mutation::UnreadableIsPass && s.signal == Signal::Unreadable)
        || (m == Mutation::DeadlineIsPass && s.deadline && s.signal != Signal::Fail);
    if passed {
        if s.signal != Signal::Pass {
            out.push(viol("통과로 종료", "U1_unknown_is_not_pass"));
            return;
        }
        out.push(prog(
            "통과로 종료",
            State {
                phase: Phase::Merged,
                result: Outcome4::Passed,
                ..*s
            },
        ));
    } else if s.signal == Signal::Fail {
        let paused = m != Mutation::StopWithoutPause;
        if !paused {
            out.push(viol("실패 확정", "P1_failure_pauses_factory"));
            return;
        }
        out.push(prog(
            "실패 확정과 정지",
            State {
                phase: Phase::Failed,
                result: Outcome4::Failed,
                paused,
                stop_notices: 1,
                ..*s
            },
        ));
    } else if s.deadline {
        out.push(prog(
            "확인 못 함으로 종료",
            State {
                phase: Phase::Merged,
                result: Outcome4::Unknown,
                ..*s
            },
        ));
    }
}

fn failed(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let worker_blocks = m == Mutation::WorkerWritesRevert && !s.worker_supported;
    if s.sole_cause && s.gh_ready && !worker_blocks {
        out.push(prog(
            "되돌리기 의도 저장",
            State {
                phase: Phase::CreatingRevert,
                ..*s
            },
        ));
    } else {
        if s.sole_cause && s.gh_ready {
            out.push(viol("사람 확인", "M1_same_for_every_provider"));
            return;
        }
        if m == Mutation::DropFailureWithoutPr {
            out.push(viol("조용히 종료", "L2_failure_stays_visible"));
            return;
        }
        out.push(prog(
            "사람 확인",
            State {
                phase: Phase::NeedsHuman,
                ..*s
            },
        ));
    }
}

fn create_revert(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    if s.revert_prs > 0 && m != Mutation::CreateWithoutMarkerLookup {
        out.push(prog(
            "표식으로 기존 PR 연결",
            State {
                phase: Phase::RevertOpen,
                revert_known: true,
                ..*s
            },
        ));
        return;
    }
    if !(s.sole_cause && s.gh_ready) && m != Mutation::CreateWithoutCauseRecheck {
        out.push(prog(
            "조건이 바뀌어 사람 확인",
            State {
                phase: Phase::NeedsHuman,
                ..*s
            },
        ));
        return;
    }
    if s.blocked {
        out.push(viol("되돌리기 PR 생성", "B1_no_write_while_blocked"));
        return;
    }
    if !s.sole_cause {
        out.push(viol("되돌리기 PR 생성", "C1_only_for_sole_cause"));
        return;
    }
    if s.revert_prs > 0 {
        out.push(viol("되돌리기 PR 생성", "R1_one_revert_pr"));
        return;
    }
    let created = State {
        revert_prs: 1,
        ..*s
    };
    out.push(prog(
        "되돌리기 PR 생성",
        State {
            phase: Phase::RevertOpen,
            revert_known: true,
            ..created
        },
    ));
    out.push(prog(
        "되돌리기 PR 생성 직후 종료",
        State {
            phase: Phase::CreatingRevert,
            ..created
        },
    ));
    out.push(prog(
        "생성 실패로 사람 확인",
        State {
            phase: Phase::NeedsHuman,
            ..*s
        },
    ));
}

fn revert_open(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    if s.revert_merged {
        out.push(prog(
            "되돌림 기록",
            State {
                phase: Phase::Reverted,
                ..*s
            },
        ));
        return;
    }
    if s.revert_closed {
        out.push(prog(
            "닫힌 PR 확인",
            State {
                phase: Phase::NeedsHuman,
                ..*s
            },
        ));
        return;
    }
    if m == Mutation::MergeRevertAutomatically && s.checked == Check::Exact {
        out.push(viol("자동 병합", "H1_human_merges_revert"));
    }
    if m == Mutation::LoseRevertAfterResume && s.resumed {
        out.push(viol("재개 뒤 관찰 중단", "L2_failure_stays_visible"));
    }
    let current = if s.content_exact {
        Check::Exact
    } else {
        Check::Different
    };
    let skip = m == Mutation::KeepCheckAfterChange && s.checked != Check::None;
    if s.checked != current && !skip {
        if m == Mutation::NoticeBeforeCheck && !s.ready_notice && current == Check::Different {
            out.push(viol("준비됨 알림", "E1_ready_only_when_exact"));
            return;
        }
        out.push(prog(
            "정확한 역인지 비교",
            State {
                checked: current,
                ready_notice: current == Check::Exact,
                ..*s
            },
        ));
    } else if skip && s.checked == Check::Exact && current == Check::Different {
        out.push(viol("준비됨 유지", "E1_ready_only_when_exact"));
    }
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let mut out = Vec::new();
    environment(s, &mut out);
    if s.paused {
        if m == Mutation::StartWhilePaused {
            out.push(viol("새 작업 시작", "P2_no_start_while_paused"));
        }
        if m == Mutation::NoticeEveryPass && s.stop_notices > 0 {
            out.push(viol("정지 알림 반복", "N1_one_stop_notice"));
        }
    }
    if m == Mutation::PauseAgainAfterResume && s.resumed && s.result == Outcome4::Failed {
        out.push(viol("같은 실패로 다시 정지", "P3_resume_is_respected"));
    }
    if s.blocked && !(m == Mutation::CreateWhileBlocked && s.phase == Phase::CreatingRevert) {
        return out;
    }
    match s.phase {
        Phase::Verifying => {
            if s.enabled {
                out.push(prog(
                    "병합 관측, 감시 시작",
                    State {
                        phase: Phase::Watching,
                        ..*s
                    },
                ));
            } else if m == Mutation::WatchWhenDisabled {
                out.push(viol("병합 관측, 감시 시작", "O1_off_changes_nothing"));
            } else {
                out.push(prog(
                    "병합 관측, 종료",
                    State {
                        phase: Phase::Merged,
                        ..*s
                    },
                ));
            }
        }
        Phase::Watching => watch(s, m, &mut out),
        Phase::Failed => failed(s, m, &mut out),
        Phase::CreatingRevert => create_revert(s, m, &mut out),
        Phase::RevertOpen => revert_open(s, m, &mut out),
        Phase::NeedsHuman => {
            if s.resumed {
                out.push(prog(
                    "사람 확인 뒤 종료",
                    State {
                        phase: Phase::Merged,
                        ..*s
                    },
                ));
            }
        }
        Phase::Merged | Phase::Reverted => {}
    }
    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let waiting = s.blocked
        || finished(s)
        || (s.phase == Phase::Watching && !s.deadline)
        || (s.phase == Phase::NeedsHuman && s.paused)
        || (s.phase == Phase::RevertOpen && s.checked != Check::None);
    if waiting {
        Vec::new()
    } else {
        vec!["L1_always_advances"]
    }
}

fn main() {
    let show_trace = std::env::args().any(|arg| arg == "--trace");
    let no_class: Option<fn(&State) -> &'static str> = None;
    let terminal: Option<fn(&State) -> bool> = Some(finished);
    let base = explore(
        init(),
        &Mutation::None,
        show_trace,
        transitions,
        sinks,
        no_class,
        terminal,
    );
    assert!(base.viol.is_empty(), "violations: {:?}", base.viol);
    assert!(base.bad.is_empty(), "stuck: {:?}", base.bad);
    assert!(base.cycle.is_none(), "progress cycle");
    println!(
        "병합 뒤 감시 모델 #2566  상태 {}  전이 {}  반례 0  순환 0",
        base.states, base.transitions
    );

    let goals: [(&str, fn(&State) -> bool); 10] = [
        ("꺼짐: 바로 merged", |s| {
            s.phase == Phase::Merged && s.result == Outcome4::None
        }),
        ("통과", |s| s.result == Outcome4::Passed),
        ("확인 못 함", |s| s.result == Outcome4::Unknown),
        ("정확한 되돌리기 준비", |s| {
            s.ready_notice && !s.revert_merged
        }),
        ("역이 아닌 PR", |s| s.checked == Check::Different),
        ("되돌림 완료", |s| s.phase == Phase::Reverted),
        ("생성 직후 종료 뒤 연결", |s| {
            s.phase == Phase::CreatingRevert && s.revert_prs == 1 && !s.revert_known
        }),
        ("사람 확인", |s| {
            s.phase == Phase::NeedsHuman && s.paused
        }),
        ("재개 뒤에도 PR 관찰", |s| {
            s.phase == Phase::RevertOpen && s.resumed
        }),
        ("작업자 미지원 프로바이더에서 되돌림", |s| {
            s.phase == Phase::Reverted && !s.worker_supported
        }),
    ];
    for (name, matches_goal) in &goals {
        assert!(
            base.state_table.iter().any(matches_goal),
            "unreachable: {name}"
        );
        println!("  도달 {name}");
    }
    println!("도달 가능성: {} / {}", goals.len(), goals.len());

    let mutations = [
        (Mutation::UnreadableIsPass, "U1_unknown_is_not_pass"),
        (Mutation::DeadlineIsPass, "U1_unknown_is_not_pass"),
        (Mutation::StopWithoutPause, "P1_failure_pauses_factory"),
        (Mutation::StartWhilePaused, "P2_no_start_while_paused"),
        (Mutation::PauseAgainAfterResume, "P3_resume_is_respected"),
        (Mutation::NoticeEveryPass, "N1_one_stop_notice"),
        (Mutation::CreateWhileBlocked, "B1_no_write_while_blocked"),
        (
            Mutation::CreateWithoutCauseRecheck,
            "C1_only_for_sole_cause",
        ),
        (Mutation::CreateWithoutMarkerLookup, "R1_one_revert_pr"),
        (Mutation::NoticeBeforeCheck, "E1_ready_only_when_exact"),
        (Mutation::KeepCheckAfterChange, "E1_ready_only_when_exact"),
        (Mutation::MergeRevertAutomatically, "H1_human_merges_revert"),
        (Mutation::WorkerWritesRevert, "M1_same_for_every_provider"),
        (Mutation::DropFailureWithoutPr, "L2_failure_stays_visible"),
        (Mutation::LoseRevertAfterResume, "L2_failure_stays_visible"),
        (Mutation::WatchWhenDisabled, "O1_off_changes_nothing"),
    ];
    for (mutation, expected) in mutations {
        let res = explore(
            init(),
            &mutation,
            show_trace,
            transitions,
            sinks,
            no_class,
            terminal,
        );
        let Some((_, state, label)) = res.viol.get(expected) else {
            panic!("{mutation:?} missed {expected}: {:?}", res.viol);
        };
        println!("  {mutation:?} -> {expected}");
        if show_trace {
            let mut steps = trace(&res.parent, *state);
            steps.push(label.clone());
            println!("    {}", steps.join(" -> "));
        }
    }
    println!("변이 검출: {} / {}", mutations.len(), mutations.len());
    println!("결과: 기대대로");
}
