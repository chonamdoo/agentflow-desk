use af_design_model::{Outcome, Step, StepKind, explore, trace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Mode {
    Unknown,
    NativeSwarm,
    HostEligible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Proposed,
    Approved,
    Claimed,
    Done,
    Withdrawn,
    Orphaned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Owner {
    None,
    Native,
    Desk,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum AfRun {
    None,
    Running,
    RunDone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Task {
    phase: Phase,
    owner: Owner,
    af_run: AfRun,
    claims: u8,
    needs_write: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct State {
    mode_initialized: bool,
    mode: Mode,
    mode_changes: u8,
    saw_host_to_native: bool,
    saw_native_to_host: bool,
    saw_to_unknown: bool,
    plan_approved: bool,
    plan_sha_fresh: bool,
    class_b_off: bool,
    estop: bool,
    tasks: [Task; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    ClaimWriteWithoutApproval,
    ClaimWriteStaleSha,
    DoubleClaimOnModeChange,
    OrphanTaskOnModeChange,
    CompleteWithoutRunDone,
    StartBeforeDependencyDone,
    NativeOwnsCodingWriteTask,
    ClaimOnUnknownWithoutApproval,
    DeskClaimWhenClassBOff,
    DeskClaimsNativeResearchTask,
}

const MUTATIONS: [(Mutation, &str); 10] = [
    (Mutation::ClaimWriteWithoutApproval, "D22W1"),
    (Mutation::ClaimWriteStaleSha, "D22W1"),
    (Mutation::DoubleClaimOnModeChange, "D22W2"),
    (Mutation::OrphanTaskOnModeChange, "D22W3"),
    (Mutation::CompleteWithoutRunDone, "D22W4"),
    (Mutation::StartBeforeDependencyDone, "D22W5"),
    (Mutation::NativeOwnsCodingWriteTask, "D22W6"),
    (Mutation::ClaimOnUnknownWithoutApproval, "D22W7"),
    (Mutation::DeskClaimWhenClassBOff, "D22W8"),
    (Mutation::DeskClaimsNativeResearchTask, "D22W9"),
];

fn init() -> State {
    State {
        mode_initialized: false,
        mode: Mode::Unknown,
        mode_changes: 0,
        saw_host_to_native: false,
        saw_native_to_host: false,
        saw_to_unknown: false,
        plan_approved: false,
        plan_sha_fresh: false,
        class_b_off: false,
        estop: false,
        tasks: [
            Task {
                phase: Phase::Proposed,
                owner: Owner::None,
                af_run: AfRun::None,
                claims: 0,
                needs_write: false,
            },
            Task {
                phase: Phase::Proposed,
                owner: Owner::None,
                af_run: AfRun::None,
                claims: 0,
                needs_write: true,
            },
        ],
    }
}

fn check_state(s: &State) -> Option<&'static str> {
    for (i, t) in s.tasks.iter().enumerate() {
        if t.claims > 1 {
            return Some("D22W2");
        }
        if t.phase == Phase::Orphaned {
            return Some("D22W3");
        }
        if t.needs_write && t.phase == Phase::Done && t.af_run != AfRun::RunDone {
            return Some("D22W4");
        }
        if i == 1
            && matches!(t.phase, Phase::Claimed | Phase::Done)
            && s.tasks[0].phase != Phase::Done
        {
            return Some("D22W5");
        }
        if t.needs_write && t.owner == Owner::Native {
            return Some("D22W6");
        }
        if s.mode == Mode::Unknown && matches!(t.phase, Phase::Claimed) {
            return Some("D22W7");
        }
        if s.class_b_off && t.owner == Owner::Desk && !t.needs_write && t.phase == Phase::Claimed {
            return Some("D22W8");
        }
        if s.mode == Mode::NativeSwarm
            && !t.needs_write
            && t.owner == Owner::Desk
            && t.phase == Phase::Claimed
        {
            return Some("D22W9");
        }
    }
    None
}

fn check_transition(prev: &State, next: &State) -> Option<&'static str> {
    for i in 0..2 {
        let p = prev.tasks[i];
        let n = next.tasks[i];
        let entering_active =
            !matches!(p.phase, Phase::Claimed | Phase::Done) && matches!(n.phase, Phase::Claimed);
        if entering_active {
            if n.needs_write && (!prev.plan_approved || !prev.plan_sha_fresh || prev.estop) {
                return Some("D22W1");
            }
            if prev.class_b_off && n.owner == Owner::Desk {
                return Some("D22W8");
            }
            if prev.mode == Mode::NativeSwarm && !n.needs_write && n.owner == Owner::Desk {
                return Some("D22W9");
            }
        }
    }
    None
}

fn push(out: &mut Vec<Step<State>>, prev: &State, label: String, kind: StepKind, next: State) {
    let viol = check_transition(prev, &next).or_else(|| check_state(&next));
    let target = match viol {
        Some(v) => Outcome::Viol(v),
        None => Outcome::State(next),
    };
    out.push(Step {
        label,
        kind,
        target,
    });
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let mut out = Vec::new();

    if !s.mode_initialized {
        for initial in [Mode::Unknown, Mode::NativeSwarm, Mode::HostEligible] {
            let mut next = *s;
            next.mode_initialized = true;
            next.mode = initial;
            push(
                &mut out,
                s,
                format!("env:초기 모드 {initial:?}"),
                StepKind::Env,
                next,
            );
        }
        return out;
    }

    if s.mode_changes < 2 {
        for next_mode in [Mode::Unknown, Mode::NativeSwarm, Mode::HostEligible] {
            if next_mode == s.mode {
                continue;
            }
            let mut next = *s;
            let from_mode = s.mode;
            next.mode = next_mode;
            next.mode_changes = s.mode_changes + 1;
            if from_mode == Mode::HostEligible && next_mode == Mode::NativeSwarm {
                next.saw_host_to_native = true;
            }
            if from_mode == Mode::NativeSwarm && next_mode == Mode::HostEligible {
                next.saw_native_to_host = true;
            }
            if next_mode == Mode::Unknown {
                next.saw_to_unknown = true;
            }
            if m == Mutation::OrphanTaskOnModeChange
                && s.tasks
                    .iter()
                    .any(|t| matches!(t.phase, Phase::Approved | Phase::Claimed))
            {
                next.tasks[0].phase = Phase::Orphaned;
            } else {
                for task in &mut next.tasks {
                    if next_mode == Mode::Unknown {
                        if matches!(task.phase, Phase::Approved)
                            || (task.phase == Phase::Claimed && !task.needs_write)
                        {
                            task.phase = Phase::Withdrawn;
                        } else if task.phase == Phase::Claimed && task.needs_write {
                            task.phase = Phase::Withdrawn;
                        }
                    } else if next_mode == Mode::NativeSwarm
                        && !task.needs_write
                        && task.owner == Owner::Desk
                        && task.phase == Phase::Claimed
                    {
                        task.phase = Phase::Withdrawn;
                    }
                }
            }
            push(
                &mut out,
                s,
                format!("env:모드 전환 {from_mode:?}->{next_mode:?}"),
                StepKind::Env,
                next,
            );
        }
    }

    if !s.class_b_off {
        let mut next = *s;
        next.class_b_off = true;
        for task in &mut next.tasks {
            if task.phase == Phase::Approved {
                task.phase = Phase::Withdrawn;
            } else if task.phase == Phase::Claimed && task.owner == Owner::Desk && !task.needs_write
            {
                task.phase = Phase::Withdrawn;
            }
        }
        push(
            &mut out,
            s,
            "env:Class B 끔".to_string(),
            StepKind::Env,
            next,
        );
    }

    if !s.estop {
        let mut next = *s;
        next.estop = true;
        for task in &mut next.tasks {
            if task.phase == Phase::Claimed && !task.needs_write {
                task.phase = Phase::Withdrawn;
            }
        }
        push(&mut out, s, "env:estop".to_string(), StepKind::Env, next);
    }

    if !s.plan_approved && !s.estop {
        let mut next = *s;
        next.plan_approved = true;
        next.plan_sha_fresh = true;
        for task in &mut next.tasks {
            if task.phase == Phase::Proposed {
                task.phase = Phase::Approved;
            }
        }
        push(
            &mut out,
            s,
            "env:사람 계획 승인".to_string(),
            StepKind::Env,
            next,
        );
    }

    if s.plan_approved && s.plan_sha_fresh {
        let mut next = *s;
        next.plan_sha_fresh = false;
        push(
            &mut out,
            s,
            "env:plan_sha 만료".to_string(),
            StepKind::Env,
            next,
        );
    }

    for i in 0..2 {
        let t = s.tasks[i];
        let dep_ok = i == 0 || s.tasks[0].phase == Phase::Done;

        let can_claim_native_research = !t.needs_write
            && s.mode == Mode::NativeSwarm
            && matches!(t.phase, Phase::Approved)
            && !s.estop
            && s.plan_approved
            && s.plan_sha_fresh
            && t.claims == 0;
        if can_claim_native_research {
            let mut next = *s;
            next.tasks[i].phase = Phase::Claimed;
            next.tasks[i].owner = Owner::Native;
            next.tasks[i].claims = 1;
            push(
                &mut out,
                s,
                format!("prog:작업 {i} 네이티브 조사 선점"),
                StepKind::Prog,
                next,
            );
        }

        let can_claim_desk = matches!(t.phase, Phase::Approved)
            && !s.estop
            && s.plan_approved
            && s.plan_sha_fresh
            && dep_ok
            && t.claims == 0
            && !s.class_b_off
            && s.mode != Mode::Unknown
            && (t.needs_write || s.mode == Mode::HostEligible);
        if can_claim_desk {
            let mut next = *s;
            next.tasks[i].phase = Phase::Claimed;
            next.tasks[i].owner = Owner::Desk;
            next.tasks[i].claims = 1;
            if next.tasks[i].needs_write {
                next.tasks[i].af_run = AfRun::Running;
            }
            push(
                &mut out,
                s,
                format!("prog:작업 {i} 호스트 선점"),
                StepKind::Prog,
                next,
            );
        }

        if m == Mutation::ClaimWriteWithoutApproval
            && i == 1
            && !s.plan_approved
            && !s.estop
            && t.phase == Phase::Proposed
        {
            let mut next = *s;
            next.tasks[1].phase = Phase::Claimed;
            next.tasks[1].owner = Owner::Desk;
            next.tasks[1].claims = 1;
            push(
                &mut out,
                s,
                "fault:미승인 쓰기 작업 선점".to_string(),
                StepKind::Prog,
                next,
            );
        }

        if m == Mutation::ClaimWriteStaleSha
            && i == 1
            && s.plan_approved
            && !s.plan_sha_fresh
            && dep_ok
            && t.phase == Phase::Approved
        {
            let mut next = *s;
            next.tasks[1].phase = Phase::Claimed;
            next.tasks[1].owner = Owner::Desk;
            next.tasks[1].claims = 1;
            push(
                &mut out,
                s,
                "fault:만료 sha 쓰기 작업 선점".to_string(),
                StepKind::Prog,
                next,
            );
        }

        if m == Mutation::DoubleClaimOnModeChange && s.mode_changes > 0 && t.claims == 1 {
            let mut next = *s;
            next.tasks[i].claims = t.claims + 1;
            push(
                &mut out,
                s,
                format!("fault:모드 전환 중 작업 {i} 이중 선점"),
                StepKind::Prog,
                next,
            );
        }

        if m == Mutation::StartBeforeDependencyDone
            && i == 1
            && s.tasks[0].phase != Phase::Done
            && s.plan_approved
            && s.plan_sha_fresh
            && t.phase == Phase::Approved
        {
            let mut next = *s;
            next.tasks[1].phase = Phase::Claimed;
            next.tasks[1].owner = Owner::Desk;
            next.tasks[1].claims = 1;
            push(
                &mut out,
                s,
                "fault:선행 작업 전 후속 작업 시작".to_string(),
                StepKind::Prog,
                next,
            );
        }

        if m == Mutation::NativeOwnsCodingWriteTask && i == 1 && can_claim_desk {
            let mut next = *s;
            next.tasks[1].phase = Phase::Claimed;
            next.tasks[1].owner = Owner::Native;
            next.tasks[1].claims = 1;
            push(
                &mut out,
                s,
                "fault:네이티브가 코딩 쓰기 작업 소유".to_string(),
                StepKind::Prog,
                next,
            );
        }

        if m == Mutation::ClaimOnUnknownWithoutApproval
            && i == 0
            && s.mode == Mode::Unknown
            && !s.plan_approved
            && t.phase == Phase::Proposed
        {
            let mut next = *s;
            next.tasks[0].phase = Phase::Claimed;
            next.tasks[0].owner = Owner::Desk;
            next.tasks[0].claims = 1;
            push(
                &mut out,
                s,
                "fault:미확인 모드 미승인 작업 선점".to_string(),
                StepKind::Prog,
                next,
            );
        }

        if m == Mutation::DeskClaimWhenClassBOff
            && i == 0
            && s.class_b_off
            && matches!(t.phase, Phase::Approved | Phase::Withdrawn)
            && t.claims == 0
        {
            let mut next = *s;
            next.tasks[0].phase = Phase::Claimed;
            next.tasks[0].owner = Owner::Desk;
            next.tasks[0].claims = 1;
            push(
                &mut out,
                s,
                "fault:Class B 끔 중 Desk 작업 선점".to_string(),
                StepKind::Prog,
                next,
            );
        }

        if m == Mutation::DeskClaimsNativeResearchTask
            && i == 0
            && s.mode == Mode::NativeSwarm
            && matches!(t.phase, Phase::Approved)
            && !s.class_b_off
        {
            let mut next = *s;
            next.tasks[0].phase = Phase::Claimed;
            next.tasks[0].owner = Owner::Desk;
            next.tasks[0].claims = 1;
            push(
                &mut out,
                s,
                "fault:NativeSwarm 중 Desk가 조사 작업 선점".to_string(),
                StepKind::Prog,
                next,
            );
        }

        if t.phase == Phase::Claimed {
            if !t.needs_write {
                let mut next = *s;
                next.tasks[i].phase = Phase::Done;
                push(
                    &mut out,
                    s,
                    format!("prog:조사 작업 {i} 완료"),
                    StepKind::Prog,
                    next,
                );
            } else {
                if t.af_run == AfRun::Running {
                    let mut next = *s;
                    next.tasks[i].af_run = AfRun::RunDone;
                    push(
                        &mut out,
                        s,
                        format!("env:작업 {i} 원장 run.done"),
                        StepKind::Env,
                        next,
                    );
                }
                if t.af_run == AfRun::RunDone && s.plan_approved && s.plan_sha_fresh {
                    let mut next = *s;
                    next.tasks[i].phase = Phase::Done;
                    push(
                        &mut out,
                        s,
                        format!("prog:코딩 작업 {i} run.done 완료"),
                        StepKind::Prog,
                        next,
                    );
                }
                if m == Mutation::CompleteWithoutRunDone && t.af_run != AfRun::RunDone {
                    let mut next = *s;
                    next.tasks[i].phase = Phase::Done;
                    push(
                        &mut out,
                        s,
                        format!("fault:run.done 없이 작업 {i} 완료"),
                        StepKind::Prog,
                        next,
                    );
                }
            }
        }
    }

    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    if s.estop
        && s.tasks
            .iter()
            .any(|t| t.phase == Phase::Claimed && !t.needs_write)
    {
        vec!["L_D22W"]
    } else {
        Vec::new()
    }
}

fn run_one(mutation: Mutation) -> af_design_model::ExploreResult<State> {
    let no_class: Option<fn(&State) -> &'static str> = None;
    let no_terminal: Option<fn(&State) -> bool> = None;
    explore(
        init(),
        &mutation,
        false,
        transitions,
        sinks,
        no_class,
        no_terminal,
    )
}

pub(super) fn check(show_trace: bool) {
    println!("== D22: 모드 전환·Class B 격리 하의 PM 작업 세션 안전성 모델 ==");
    let base = run_one(Mutation::None);
    for (p, (_, sid, lab)) in &base.viol {
        let mut steps = trace(&base.parent, *sid);
        steps.push(lab.clone());
        println!("반례 {p}: {}", steps.join(" -> "));
    }
    assert!(
        base.viol.is_empty() && base.bad.is_empty(),
        "D22 work tasks counterexample"
    );
    assert!(base.cycle.is_none(), "D22 work tasks progress cycle");
    println!(
        "D22 작업 세션 모델  상태 {}  전이 {}  반례 0  순환 0",
        base.states, base.transitions
    );

    type Goal = (&'static str, fn(&State) -> bool);
    let goals: [Goal; 6] = [
        ("both_tasks_completed_via_run_done", |s| {
            s.tasks[0].phase == Phase::Done
                && s.tasks[1].phase == Phase::Done
                && s.tasks[1].af_run == AfRun::RunDone
        }),
        ("native_research_owner_reached", |s| {
            s.mode == Mode::NativeSwarm
                && s.tasks[0].owner == Owner::Native
                && s.tasks[0].phase == Phase::Done
        }),
        ("mode_transition_host_to_native", |s| s.saw_host_to_native),
        ("mode_transition_native_to_host", |s| s.saw_native_to_host),
        ("mode_transition_to_unknown_withdrawn", |s| {
            s.saw_to_unknown && s.tasks.iter().any(|t| t.phase == Phase::Withdrawn)
        }),
        ("class_b_off_withdraws_approved_and_blocks_desk", |s| {
            s.class_b_off
                && s.tasks.iter().any(|t| t.phase == Phase::Withdrawn)
                && s.tasks.iter().all(|t| {
                    !(t.owner == Owner::Desk && !t.needs_write && t.phase == Phase::Claimed)
                })
        }),
    ];
    for (name, pred) in goals {
        assert!(base.state_table.iter().any(pred), "unreachable: {name}");
        println!("  도달 {name}");
    }
    println!(
        "D22 작업 세션 도달 가능성: {} / {}",
        goals.len(),
        goals.len()
    );

    let mut missed = 0usize;
    for (mutation, expected) in MUTATIONS {
        let res = run_one(mutation);
        let found = res.viol.contains_key(expected) || res.bad.contains_key(expected);
        if found {
            println!("  {mutation:?} -> {expected}");
            if show_trace && let Some((_, sid, lab)) = res.viol.get(expected) {
                let mut steps = trace(&res.parent, *sid);
                steps.push(lab.clone());
                println!("    {}", steps.join(" -> "));
            }
        } else {
            println!("  놓침 {mutation:?} -> {expected}");
            missed += 1;
        }
    }
    assert_eq!(missed, 0, "missed D22 work tasks mutation");
    println!(
        "D22 작업 세션 변이 검출: {} / {}",
        MUTATIONS.len(),
        MUTATIONS.len()
    );
}
