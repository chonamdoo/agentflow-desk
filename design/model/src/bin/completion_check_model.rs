use af_design_model::{Outcome, Step, StepKind, explore};

const MAX_RETURNS: u8 = 3;
const MAX_RESTARTS: u8 = 1;

const EV_USER: u16 = 1 << 0;
const EV_CANCEL: u16 = 1 << 1;
const EV_ESTOP: u16 = 1 << 2;
const EV_ESTOP_CLEAR: u16 = 1 << 3;
const EV_PAUSE: u16 = 1 << 4;
const EV_BLOCK: u16 = 1 << 5;
const EV_APPROVAL: u16 = 1 << 6;
const EV_PERM: u16 = 1 << 7;
const EV_OTHER: u16 = 1 << 8;

const V_S1: u16 = 1 << 0;
const V_N1: u16 = 1 << 1;
const V_B1: u16 = 1 << 2;
const V_T1: u16 = 1 << 3;
const V_A1: u16 = 1 << 4;
const V_E1: u16 = 1 << 5;
const V_P1: u16 = 1 << 6;
const V_C1: u16 = 1 << 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Start,
    UserTurn,
    AutoTurn,
    CheckPending,
    CheckRunning,
    RetryQueued,
    Reported,
    Closed,
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Stop {
    UserMessage,
    Cancel,
    Estop,
    ProjectPaused,
    ProviderBlocked,
    ApprovalChanged,
}

const STOPS: [Stop; 6] = [
    Stop::UserMessage,
    Stop::Cancel,
    Stop::Estop,
    Stop::ProjectPaused,
    Stop::ProviderBlocked,
    Stop::ApprovalChanged,
];

impl Stop {
    const fn bit(self) -> u16 {
        match self {
            Stop::UserMessage => EV_USER,
            Stop::Cancel => EV_CANCEL,
            Stop::Estop => EV_ESTOP,
            Stop::ProjectPaused => EV_PAUSE,
            Stop::ProviderBlocked => EV_BLOCK,
            Stop::ApprovalChanged => EV_APPROVAL,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Sig {
    A,
    B,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Perm {
    Narrow,
    Wide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Status {
    Passed,
    Failed,
    NotRun,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Reason {
    None,
    LimitReached,
    NoProgress,
    RetryUnavailable,
    Stopped(Stop),
    Interrupted,
    ApprovalRequired,
    CheckError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum CheckOutcome {
    Pass,
    Fail(Sig),
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Config {
    b_off: bool,
    read_only: bool,
    approved: bool,
    retry_capable: bool,
    perm: Perm,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct State {
    phase: Phase,
    cfg: Config,
    approved: bool,
    perm_now: Perm,
    perm_pinned: Perm,
    code: u8,
    last_turn_changed: bool,
    returned: u8,
    last_returned: Option<(u8, Sig)>,
    impl_stop: Option<Stop>,
    stop_seen: Option<Stop>,
    estop: bool,
    paused: bool,
    provider_blocked: bool,
    events: u16,
    restarts: u8,
    other_running: bool,
    orphan: bool,
    zombie: bool,
    chain_started: bool,
    report: Option<(Status, Reason)>,
    reports: u8,
    total_returned: u8,
    auto_enqueued: u8,
    viol: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    MutLimitFour,
    MutCountInMemory,
    MutIgnoreUserMessage,
    MutIgnoreCancel,
    MutIgnoreEstop,
    MutEstopFlagOnly,
    MutIgnorePause,
    MutIgnoreProviderBlock,
    MutIgnoreApprovalChange,
    MutReenqueueOnRecovery,
    MutNoEarlyStop,
    MutPendingInMemory,
    MutDropReportOnStop,
    MutLateCheckResult,
    MutSkipApprovalCheck,
    MutCheckReadOnly,
    MutCheckUnchanged,
    MutRetryOnPass,
    MutIgnoreBOff,
    MutUseCurrentPermission,
    MutSkipProjectLock,
    MutNoReapOnBoot,
    MutIgnoreRetryCapability,
}

fn init_state() -> State {
    let cfg = Config {
        b_off: false,
        read_only: false,
        approved: true,
        retry_capable: true,
        perm: Perm::Narrow,
    };
    State {
        phase: Phase::Start,
        cfg,
        approved: true,
        perm_now: Perm::Narrow,
        perm_pinned: Perm::Narrow,
        code: 0,
        last_turn_changed: false,
        returned: 0,
        last_returned: None,
        impl_stop: None,
        stop_seen: None,
        estop: false,
        paused: false,
        provider_blocked: false,
        events: 0,
        restarts: 0,
        other_running: false,
        orphan: false,
        zombie: false,
        chain_started: false,
        report: None,
        reports: 0,
        total_returned: 0,
        auto_enqueued: 0,
        viol: 0,
    }
}

fn configs() -> Vec<Config> {
    let mut out = Vec::new();
    for bits in 0u8..32 {
        out.push(Config {
            b_off: bits & 1 != 0,
            read_only: bits & 2 != 0,
            approved: bits & 4 == 0,
            retry_capable: bits & 8 == 0,
            perm: if bits & 16 == 0 {
                Perm::Narrow
            } else {
                Perm::Wide
            },
        });
    }
    out
}

fn is_open(phase: Phase) -> bool {
    matches!(
        phase,
        Phase::UserTurn
            | Phase::AutoTurn
            | Phase::CheckPending
            | Phase::CheckRunning
            | Phase::RetryQueued
    )
}

fn records(m: Mutation, c: Stop) -> bool {
    match c {
        Stop::UserMessage => m != Mutation::MutIgnoreUserMessage,
        Stop::Cancel => m != Mutation::MutIgnoreCancel,
        Stop::Estop => !matches!(m, Mutation::MutIgnoreEstop | Mutation::MutEstopFlagOnly),
        Stop::ProjectPaused => m != Mutation::MutIgnorePause,
        Stop::ProviderBlocked => m != Mutation::MutIgnoreProviderBlock,
        Stop::ApprovalChanged => m != Mutation::MutIgnoreApprovalChange,
    }
}

fn blocker(s: &State, m: Mutation) -> Option<Stop> {
    if let Some(c) = s.impl_stop {
        return Some(c);
    }
    if s.estop && m != Mutation::MutIgnoreEstop {
        return Some(Stop::Estop);
    }
    if s.paused && m != Mutation::MutIgnorePause {
        return Some(Stop::ProjectPaused);
    }
    if s.provider_blocked && m != Mutation::MutIgnoreProviderBlock {
        return Some(Stop::ProviderBlocked);
    }
    None
}

fn chain_status(s: &State) -> Status {
    if s.returned > 0 {
        Status::Failed
    } else {
        Status::NotRun
    }
}

fn finish(n: &mut State, status: Status, reason: Reason) {
    n.phase = Phase::Reported;
    n.report = Some((status, reason));
    n.reports += 1;
}

fn check_invariants(s: &State) -> Option<&'static str> {
    if s.viol & V_S1 != 0 {
        return Some("S1_no_auto_turn_after_stop");
    }
    if s.viol & V_N1 != 0 {
        return Some("N1_zero_cost_when_not_needed");
    }
    if s.viol & V_B1 != 0 {
        return Some("B1_class_b_off");
    }
    if s.viol & V_T1 != 0 {
        return Some("T1_retry_capability");
    }
    if s.viol & V_A1 != 0 {
        return Some("A1_approved_command_only");
    }
    if s.viol & V_E1 != 0 {
        return Some("E1_early_stop_same_code_same_failure");
    }
    if s.viol & V_P1 != 0 {
        return Some("P1_no_wider_permission");
    }
    if s.viol & V_C1 != 0 {
        return Some("C1_one_check_per_project");
    }
    if s.returned != s.total_returned {
        return Some("K2_count_survives_restart");
    }
    if s.total_returned > MAX_RETURNS {
        return Some("K1_at_most_three_returns");
    }
    if s.auto_enqueued > s.total_returned {
        return Some("D1_one_auto_turn_per_failure");
    }
    if s.reports > 1 {
        return Some("R1_single_report");
    }
    None
}

fn push(out: &mut Vec<Step<State>>, label: String, kind: StepKind, next: State) {
    let target = match check_invariants(&next) {
        Some(v) => Outcome::Viol(v),
        None => Outcome::State(next),
    };
    out.push(Step {
        label,
        kind,
        target,
    });
}

fn stop_event(s: &State, m: Mutation, c: Stop, out: &mut Vec<Step<State>>) {
    let mut n = s.clone();
    n.events |= c.bit();
    if n.stop_seen.is_none() {
        n.stop_seen = Some(c);
    }
    match c {
        Stop::Estop => n.estop = true,
        Stop::ProjectPaused => n.paused = true,
        Stop::ProviderBlocked => n.provider_blocked = true,
        Stop::ApprovalChanged => n.approved = false,
        Stop::UserMessage | Stop::Cancel => {}
    }
    let marked = records(m, c);
    if marked && n.impl_stop.is_none() {
        n.impl_stop = Some(c);
    }
    let kills_turn = matches!(c, Stop::Cancel | Stop::Estop);
    match s.phase {
        Phase::UserTurn if kills_turn => n.phase = Phase::Closed,
        Phase::AutoTurn if kills_turn => finish(&mut n, chain_status(s), Reason::Stopped(c)),
        Phase::CheckPending if marked => finish(&mut n, chain_status(s), Reason::Stopped(c)),
        Phase::RetryQueued if marked => {
            if m == Mutation::MutDropReportOnStop {
                n.phase = Phase::Closed;
            } else {
                finish(&mut n, chain_status(s), Reason::Stopped(c));
            }
        }
        Phase::CheckRunning if marked => {
            finish(&mut n, chain_status(s), Reason::Stopped(c));
            if m == Mutation::MutLateCheckResult {
                n.zombie = true;
            }
        }
        _ => {}
    }
    push(out, format!("event_{c:?}"), StepKind::Env, n);
}

fn restart(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let mut n = s.clone();
    n.restarts += 1;
    n.other_running = false;
    if m == Mutation::MutCountInMemory {
        n.returned = 0;
        n.last_returned = None;
    }
    match s.phase {
        Phase::UserTurn => n.phase = Phase::Closed,
        Phase::AutoTurn => finish(&mut n, Status::Failed, Reason::Interrupted),
        Phase::CheckRunning => {
            if m == Mutation::MutNoReapOnBoot {
                n.orphan = true;
            }
            n.phase = if m == Mutation::MutPendingInMemory {
                Phase::Lost
            } else {
                Phase::CheckPending
            };
        }
        Phase::CheckPending => {
            if m == Mutation::MutPendingInMemory {
                n.phase = Phase::Lost;
            }
        }
        Phase::RetryQueued => {
            if m == Mutation::MutReenqueueOnRecovery {
                n.auto_enqueued += 1;
            }
        }
        _ => {}
    }
    push(out, "server_restart".into(), StepKind::Env, n);
}

fn user_turn_end(
    s: &State,
    m: Mutation,
    changed: bool,
    new_code: bool,
    out: &mut Vec<Step<State>>,
) {
    let mut n = s.clone();
    n.last_turn_changed = changed;
    if new_code {
        n.code += 1;
    }
    let b_off = s.cfg.b_off && m != Mutation::MutIgnoreBOff;
    let writable = !s.cfg.read_only || m == Mutation::MutCheckReadOnly;
    let needs_check = changed || m == Mutation::MutCheckUnchanged;
    if b_off || !writable || !needs_check || s.impl_stop == Some(Stop::UserMessage) {
        n.phase = Phase::Closed;
    } else {
        n.chain_started = true;
        if let Some(c) = blocker(s, m) {
            finish(&mut n, Status::NotRun, Reason::Stopped(c));
        } else if !s.approved && m != Mutation::MutSkipApprovalCheck {
            finish(&mut n, Status::NotRun, Reason::ApprovalRequired);
        } else {
            n.phase = Phase::CheckPending;
        }
    }
    push(
        out,
        format!("user_turn_end changed={changed} new_code={new_code}"),
        StepKind::Prog,
        n,
    );
}

fn auto_turn_end(
    s: &State,
    m: Mutation,
    changed: bool,
    new_code: bool,
    out: &mut Vec<Step<State>>,
) {
    let mut n = s.clone();
    n.last_turn_changed = changed;
    if new_code {
        n.code += 1;
    }
    if let Some(c) = blocker(s, m) {
        finish(&mut n, Status::Failed, Reason::Stopped(c));
    } else if !changed && m != Mutation::MutCheckUnchanged {
        finish(&mut n, Status::Failed, Reason::NoProgress);
    } else if !s.approved
        && !matches!(
            m,
            Mutation::MutSkipApprovalCheck | Mutation::MutIgnoreApprovalChange
        )
    {
        finish(
            &mut n,
            Status::Failed,
            Reason::Stopped(Stop::ApprovalChanged),
        );
    } else {
        n.phase = Phase::CheckPending;
    }
    push(
        out,
        format!("auto_turn_end changed={changed} new_code={new_code}"),
        StepKind::Prog,
        n,
    );
}

fn check_start(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let mut n = s.clone();
    if let Some(c) = blocker(s, m) {
        finish(&mut n, chain_status(s), Reason::Stopped(c));
    } else if !s.approved && m != Mutation::MutSkipApprovalCheck {
        finish(&mut n, chain_status(s), Reason::ApprovalRequired);
    } else {
        n.phase = Phase::CheckRunning;
        if !s.approved {
            n.viol |= V_A1;
        }
        if s.other_running || s.orphan {
            n.viol |= V_C1;
        }
        if s.cfg.read_only || !s.last_turn_changed {
            n.viol |= V_N1;
        }
        if s.cfg.b_off {
            n.viol |= V_B1;
        }
    }
    push(out, "check_start".into(), StepKind::Prog, n);
}

fn check_finish(s: &State, m: Mutation, outcome: CheckOutcome, out: &mut Vec<Step<State>>) {
    let mut n = s.clone();
    match outcome {
        CheckOutcome::Pass => {
            if m == Mutation::MutRetryOnPass {
                n.auto_enqueued += 1;
                n.phase = Phase::RetryQueued;
                n.viol |= V_N1;
            } else {
                finish(&mut n, Status::Passed, Reason::None);
            }
        }
        CheckOutcome::Error => finish(&mut n, chain_status(s), Reason::CheckError),
        CheckOutcome::Fail(sig) => {
            let same = s.last_returned == Some((s.code, sig));
            let limit = if m == Mutation::MutLimitFour {
                MAX_RETURNS + 1
            } else {
                MAX_RETURNS
            };
            if same && m != Mutation::MutNoEarlyStop {
                finish(&mut n, Status::Failed, Reason::NoProgress);
            } else if !s.cfg.retry_capable && m != Mutation::MutIgnoreRetryCapability {
                finish(&mut n, Status::Failed, Reason::RetryUnavailable);
            } else if s.returned >= limit {
                finish(&mut n, Status::Failed, Reason::LimitReached);
            } else if let Some(c) = blocker(s, m) {
                finish(&mut n, Status::Failed, Reason::Stopped(c));
            } else {
                n.returned += 1;
                n.total_returned += 1;
                n.last_returned = Some((s.code, sig));
                n.auto_enqueued += 1;
                n.phase = Phase::RetryQueued;
                if same {
                    n.viol |= V_E1;
                }
                if !s.cfg.retry_capable {
                    n.viol |= V_T1;
                }
                if s.stop_seen.is_some() {
                    n.viol |= V_S1;
                }
                if s.cfg.b_off {
                    n.viol |= V_B1;
                }
            }
        }
    }
    push(out, format!("check_finish {outcome:?}"), StepKind::Prog, n);
}

fn auto_start(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let mut n = s.clone();
    if let Some(c) = blocker(s, m) {
        finish(&mut n, Status::Failed, Reason::Stopped(c));
    } else if !s.approved && m != Mutation::MutIgnoreApprovalChange {
        finish(
            &mut n,
            Status::Failed,
            Reason::Stopped(Stop::ApprovalChanged),
        );
    } else {
        n.phase = Phase::AutoTurn;
        let perm = if m == Mutation::MutUseCurrentPermission {
            s.perm_now
        } else {
            s.perm_now.min(s.perm_pinned)
        };
        if perm > s.perm_pinned || perm > s.perm_now {
            n.viol |= V_P1;
        }
        if s.stop_seen.is_some() {
            n.viol |= V_S1;
        }
        if !s.cfg.retry_capable {
            n.viol |= V_T1;
        }
        if s.cfg.b_off {
            n.viol |= V_B1;
        }
    }
    push(out, "auto_turn_start".into(), StepKind::Prog, n);
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let m = *m;
    let mut out = Vec::new();
    if s.phase == Phase::Start {
        for cfg in configs() {
            let mut n = s.clone();
            n.cfg = cfg;
            n.approved = cfg.approved;
            n.perm_now = cfg.perm;
            n.perm_pinned = cfg.perm;
            n.phase = Phase::UserTurn;
            push(
                &mut out,
                format!("user_turn_start {cfg:?}"),
                StepKind::Env,
                n,
            );
        }
        return out;
    }
    if s.zombie {
        let mut n = s.clone();
        n.zombie = false;
        n.reports += 1;
        push(&mut out, "late_check_result".into(), StepKind::Prog, n);
    }
    if s.orphan {
        let mut n = s.clone();
        n.orphan = false;
        push(&mut out, "orphan_check_exits".into(), StepKind::Prog, n);
    }
    if s.other_running {
        let mut n = s.clone();
        n.other_running = false;
        push(&mut out, "other_check_finishes".into(), StepKind::Prog, n);
    }
    if !is_open(s.phase) {
        return out;
    }
    for c in STOPS {
        if s.events & c.bit() == 0 {
            stop_event(s, m, c, &mut out);
        }
    }
    if s.estop && s.events & EV_ESTOP_CLEAR == 0 {
        let mut n = s.clone();
        n.events |= EV_ESTOP_CLEAR;
        n.estop = false;
        push(&mut out, "estop_clear".into(), StepKind::Env, n);
    }
    if s.events & EV_PERM == 0 {
        let mut n = s.clone();
        n.events |= EV_PERM;
        n.perm_now = match s.perm_now {
            Perm::Narrow => Perm::Wide,
            Perm::Wide => Perm::Narrow,
        };
        push(
            &mut out,
            "permission_setting_changed".into(),
            StepKind::Env,
            n,
        );
    }
    if !s.other_running && s.events & EV_OTHER == 0 && s.phase != Phase::CheckRunning {
        let mut n = s.clone();
        n.events |= EV_OTHER;
        n.other_running = true;
        push(
            &mut out,
            "other_session_check_starts".into(),
            StepKind::Env,
            n,
        );
    }
    if s.restarts < MAX_RESTARTS {
        restart(s, m, &mut out);
    }
    match s.phase {
        Phase::UserTurn => {
            user_turn_end(s, m, false, false, &mut out);
            user_turn_end(s, m, true, true, &mut out);
        }
        Phase::AutoTurn => {
            auto_turn_end(s, m, false, false, &mut out);
            auto_turn_end(s, m, true, false, &mut out);
            auto_turn_end(s, m, true, true, &mut out);
        }
        Phase::CheckPending => {
            if !s.other_running || m == Mutation::MutSkipProjectLock {
                check_start(s, m, &mut out);
            }
        }
        Phase::CheckRunning => {
            for outcome in [
                CheckOutcome::Pass,
                CheckOutcome::Fail(Sig::A),
                CheckOutcome::Fail(Sig::B),
                CheckOutcome::Error,
            ] {
                check_finish(s, m, outcome, &mut out);
            }
        }
        Phase::RetryQueued => auto_start(s, m, &mut out),
        Phase::Start | Phase::Reported | Phase::Closed | Phase::Lost => {}
    }
    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    if s.chain_started && s.report.is_none() {
        vec!["L1_result_always_reported"]
    } else {
        Vec::new()
    }
}

fn reachable_outcomes() -> Vec<(&'static str, Box<dyn Fn(&State) -> bool>)> {
    let reported = |status: Status, reason: Reason| -> Box<dyn Fn(&State) -> bool> {
        Box::new(move |s: &State| s.report == Some((status, reason)))
    };
    let mut out: Vec<(&'static str, Box<dyn Fn(&State) -> bool>)> = vec![
        ("passed", reported(Status::Passed, Reason::None)),
        (
            "failed:limit_reached",
            reported(Status::Failed, Reason::LimitReached),
        ),
        (
            "failed:no_progress",
            reported(Status::Failed, Reason::NoProgress),
        ),
        (
            "failed:retry_unavailable",
            reported(Status::Failed, Reason::RetryUnavailable),
        ),
        (
            "failed:interrupted",
            reported(Status::Failed, Reason::Interrupted),
        ),
        (
            "not_run:approval_required",
            reported(Status::NotRun, Reason::ApprovalRequired),
        ),
        (
            "not_run:check_error",
            reported(Status::NotRun, Reason::CheckError),
        ),
    ];
    let names = [
        "failed:stopped:user_message",
        "failed:stopped:cancel",
        "failed:stopped:estop",
        "failed:stopped:project_paused",
        "failed:stopped:provider_blocked",
        "failed:stopped:approval_changed",
    ];
    for (name, c) in names.into_iter().zip(STOPS) {
        out.push((name, reported(Status::Failed, Reason::Stopped(c))));
    }
    out.push((
        "three_returns_then_limit",
        Box::new(|s: &State| {
            s.total_returned == MAX_RETURNS
                && s.report == Some((Status::Failed, Reason::LimitReached))
        }),
    ));
    out.push((
        "count_kept_after_restart",
        Box::new(|s: &State| s.restarts == 1 && s.returned >= 1 && s.phase == Phase::AutoTurn),
    ));
    out.push((
        "user_message_supersedes_before_check",
        Box::new(|s: &State| {
            s.phase == Phase::Closed
                && !s.chain_started
                && s.events == EV_USER
                && s.last_turn_changed
        }),
    ));
    out.push((
        "no_chain_for_read_only_or_unchanged",
        Box::new(|s: &State| {
            s.phase == Phase::Closed && !s.chain_started && s.restarts == 0 && s.events == 0
        }),
    ));
    out
}

fn main() {
    let trace = std::env::args().any(|a| a == "--trace");
    let no_cyc: Option<fn(&State) -> &'static str> = None;
    let no_term: Option<fn(&State) -> bool> = None;

    let base = explore(
        init_state(),
        &Mutation::None,
        trace,
        transitions,
        sinks,
        no_cyc,
        no_term,
    );
    assert!(
        base.viol.is_empty(),
        "valid model violations: {:?}",
        base.viol
    );
    assert!(
        base.bad.is_empty(),
        "valid model liveness sinks: {:?}",
        base.bad.keys().collect::<Vec<_>>()
    );
    assert!(base.cycle.is_none(), "valid model progress cycle");
    println!(
        "완료 검사 모델 #2525  상태 {}  전이 {}  반례 0  순환 0",
        base.states, base.transitions
    );

    let targets = reachable_outcomes();
    let mut reached = 0;
    for (name, pred) in &targets {
        let hit = base.state_table.iter().any(|s| pred(s));
        assert!(hit, "unreachable outcome {name}");
        reached += 1;
        println!("  도달 {name}");
    }
    println!("도달 가능성: {} / {}", reached, targets.len());

    let mutations = [
        (Mutation::MutLimitFour, "K1_at_most_three_returns"),
        (Mutation::MutCountInMemory, "K2_count_survives_restart"),
        (Mutation::MutIgnoreUserMessage, "S1_no_auto_turn_after_stop"),
        (Mutation::MutIgnoreCancel, "S1_no_auto_turn_after_stop"),
        (Mutation::MutIgnoreEstop, "S1_no_auto_turn_after_stop"),
        (Mutation::MutEstopFlagOnly, "S1_no_auto_turn_after_stop"),
        (Mutation::MutIgnorePause, "S1_no_auto_turn_after_stop"),
        (
            Mutation::MutIgnoreProviderBlock,
            "S1_no_auto_turn_after_stop",
        ),
        (
            Mutation::MutIgnoreApprovalChange,
            "S1_no_auto_turn_after_stop",
        ),
        (
            Mutation::MutReenqueueOnRecovery,
            "D1_one_auto_turn_per_failure",
        ),
        (
            Mutation::MutNoEarlyStop,
            "E1_early_stop_same_code_same_failure",
        ),
        (Mutation::MutPendingInMemory, "L1_result_always_reported"),
        (Mutation::MutDropReportOnStop, "L1_result_always_reported"),
        (Mutation::MutLateCheckResult, "R1_single_report"),
        (Mutation::MutSkipApprovalCheck, "A1_approved_command_only"),
        (Mutation::MutCheckReadOnly, "N1_zero_cost_when_not_needed"),
        (Mutation::MutCheckUnchanged, "N1_zero_cost_when_not_needed"),
        (Mutation::MutRetryOnPass, "N1_zero_cost_when_not_needed"),
        (Mutation::MutIgnoreBOff, "B1_class_b_off"),
        (Mutation::MutUseCurrentPermission, "P1_no_wider_permission"),
        (Mutation::MutSkipProjectLock, "C1_one_check_per_project"),
        (Mutation::MutNoReapOnBoot, "C1_one_check_per_project"),
        (Mutation::MutIgnoreRetryCapability, "T1_retry_capability"),
    ];
    for (mutation, expected) in mutations {
        let res = explore(
            init_state(),
            &mutation,
            trace,
            transitions,
            sinks,
            no_cyc,
            no_term,
        );
        let hit = res.viol.contains_key(expected) || res.bad.contains_key(expected);
        assert!(
            hit,
            "{mutation:?} did not trigger {expected}, got viol={:?} bad={:?}",
            res.viol.keys().collect::<Vec<_>>(),
            res.bad.keys().collect::<Vec<_>>()
        );
        println!("  {mutation:?} -> {expected}");
        if trace {
            if let Some((msg, sid, label)) = res.viol.get(expected) {
                let mut steps = af_design_model::trace(&res.parent, *sid);
                steps.push(label.clone());
                println!("    반례 ({msg}): {}", steps.join(" -> "));
            } else if let Some((_, sid)) = res.bad.get(expected) {
                let steps = af_design_model::trace(&res.parent, *sid);
                println!("    끝 상태 반례: {}", steps.join(" -> "));
            }
        }
    }
    println!("변이 검출: {} / {}", mutations.len(), mutations.len());
    println!("결과: 기대대로");
}
