use af_design_model::{Outcome, Step, StepKind, explore};

const MAX_RETURNS: u8 = 3;
const MAX_RESTARTS: u8 = 1;

const EV_USER: u32 = 1 << 0;
const EV_CANCEL: u32 = 1 << 1;
const EV_ESTOP: u32 = 1 << 2;
const EV_ESTOP_CLEAR: u32 = 1 << 3;
const EV_PAUSE: u32 = 1 << 4;
const EV_PAUSE_UNREC: u32 = 1 << 5;
const EV_PROV_DISABLED: u32 = 1 << 6;
const EV_USAGE_LIMIT: u32 = 1 << 7;
const EV_POLICY_DENIED: u32 = 1 << 8;
const EV_APPROVAL: u32 = 1 << 9;
const EV_PERM: u32 = 1 << 10;
const EV_OTHER: u32 = 1 << 11;
const EV_B_OFF: u32 = 1 << 12;
const EV_B_OFF_CLEAR: u32 = 1 << 13;
const EV_BOOT_HOLD: u32 = 1 << 14;
const EV_BOOT_HOLD_CLEAR: u32 = 1 << 15;
const EV_NOT_WRITABLE: u32 = 1 << 16;
const EV_LIVE_REAPED: u32 = 1 << 17;
const EV_REAPED_OWN: u32 = 1 << 18;
const EV_SKIPPED_SIGNAL: u32 = 1 << 19;
const EV_UNPROVABLE_BLOCK: u32 = 1 << 20;
const EV_PURGED_ON_DISABLE: u32 = 1 << 21;
const EV_BOOT_CLOSED_B_OFF: u32 = 1 << 22;

const V_S1: u16 = 1 << 0;
const V_N1: u16 = 1 << 1;
const V_B1: u16 = 1 << 2;
const V_T1: u16 = 1 << 3;
const V_A1: u16 = 1 << 4;
const V_E1: u16 = 1 << 5;
const V_P1: u16 = 1 << 6;
const V_C1: u16 = 1 << 7;
const V_G1: u16 = 1 << 8;
const V_H1: u16 = 1 << 9;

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
    ProviderDisabled,
    UsageLimit,
    PolicyDenied,
    ApprovalChanged,
    FeatureDisabled,
}

const RECORDED_STOPS: [Stop; 4] = [
    Stop::UserMessage,
    Stop::Cancel,
    Stop::Estop,
    Stop::ProjectPaused,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RestartCase {
    SameBootMatch,
    DifferentBoot,
    RestoredCopy,
    SameBootWrongLstart,
    SameBootUnprovable,
}

const RESTART_CASES: [RestartCase; 5] = [
    RestartCase::SameBootMatch,
    RestartCase::DifferentBoot,
    RestartCase::RestoredCopy,
    RestartCase::SameBootWrongLstart,
    RestartCase::SameBootUnprovable,
];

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
    unattended_writable: bool,
    code: u8,
    last_turn_changed: bool,
    returned: u8,
    last_returned: Option<(u8, Sig)>,
    impl_stop: Option<Stop>,
    stop_seen: Option<Stop>,
    estop: bool,
    estop_epoch_bumped: bool,
    paused: bool,
    provider_disabled: bool,
    usage_limited: bool,
    policy_denied: bool,
    b_off_now: bool,
    boot_hold: bool,
    queued_live: bool,
    unprovable_group_alive: bool,
    events: u32,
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
    MutSkipEstopRecheck,
    MutIgnorePause,
    MutSkipPauseRecheck,
    MutIgnoreProviderBlock,
    MutSkipUsageLimitRecheck,
    MutSkipPolicyRecheck,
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
    MutKeepOpenOnBOffBoot,
    MutKeepQueuedOnBOff,
    MutUseCurrentPermission,
    MutSkipProjectLock,
    MutNoReapOnBoot,
    MutIgnoreRetryCapability,
    MutRetryWhenNotWritable,
    MutIgnoreBootHold,
    MutLiveCutLeavesChild,
    MutSignalBarePgid,
    MutIgnoreBootId,
    MutIgnoreLeaderLstart,
    MutSignalRestoredRow,
    MutSignalUnprovable,
    MutCheckBesideUnprovable,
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
        unattended_writable: true,
        code: 0,
        last_turn_changed: false,
        returned: 0,
        last_returned: None,
        impl_stop: None,
        stop_seen: None,
        estop: false,
        estop_epoch_bumped: false,
        paused: false,
        provider_disabled: false,
        usage_limited: false,
        policy_denied: false,
        b_off_now: false,
        boot_hold: false,
        queued_live: false,
        unprovable_group_alive: false,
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

fn has_unrec_blocker(s: &State) -> bool {
    s.provider_disabled
        || s.usage_limited
        || s.policy_denied
        || !s.approved
        || (s.paused && s.impl_stop.is_none())
        || ((s.estop || s.estop_epoch_bumped) && s.impl_stop.is_none())
}

fn records(m: Mutation, c: Stop) -> bool {
    match c {
        Stop::UserMessage => m != Mutation::MutIgnoreUserMessage,
        Stop::Cancel => m != Mutation::MutIgnoreCancel,
        Stop::Estop => !matches!(m, Mutation::MutIgnoreEstop | Mutation::MutEstopFlagOnly),
        Stop::ProjectPaused => m != Mutation::MutIgnorePause,
        Stop::ProviderDisabled
        | Stop::UsageLimit
        | Stop::PolicyDenied
        | Stop::ApprovalChanged
        | Stop::FeatureDisabled => false,
    }
}

fn check_blocker(s: &State, m: Mutation) -> Option<Stop> {
    if let Some(c) = s.impl_stop {
        return Some(c);
    }
    if (s.estop || s.estop_epoch_bumped)
        && !matches!(m, Mutation::MutIgnoreEstop | Mutation::MutSkipEstopRecheck)
    {
        return Some(Stop::Estop);
    }
    if s.paused && !matches!(m, Mutation::MutIgnorePause | Mutation::MutSkipPauseRecheck) {
        return Some(Stop::ProjectPaused);
    }
    if s.provider_disabled && m != Mutation::MutIgnoreProviderBlock {
        return Some(Stop::ProviderDisabled);
    }
    None
}

fn auto_turn_blocker(s: &State, m: Mutation) -> Option<Stop> {
    if let Some(c) = check_blocker(s, m) {
        return Some(c);
    }
    if s.usage_limited && m != Mutation::MutSkipUsageLimitRecheck {
        return Some(Stop::UsageLimit);
    }
    if s.policy_denied && m != Mutation::MutSkipPolicyRecheck {
        return Some(Stop::PolicyDenied);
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
    if s.viol & V_G1 != 0 {
        return Some("G1_no_signal_to_unowned_process");
    }
    if s.viol & V_H1 != 0 {
        return Some("H1_wait_during_boot_hold");
    }
    if s.orphan && matches!(s.phase, Phase::Reported | Phase::Closed) {
        return Some("A2_live_cut_kills_child");
    }
    if s.queued_live && matches!(s.phase, Phase::Reported | Phase::Closed) {
        return Some("D2_no_stale_queued_turn_after_disable");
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

fn recorded_stop_event(s: &State, m: Mutation, c: Stop, out: &mut Vec<Step<State>>) {
    let mut n = s.clone();
    let bit = match c {
        Stop::UserMessage => EV_USER,
        Stop::Cancel => EV_CANCEL,
        Stop::Estop => EV_ESTOP,
        Stop::ProjectPaused => EV_PAUSE,
        _ => 0,
    };
    n.events |= bit;
    if n.stop_seen.is_none() {
        n.stop_seen = Some(c);
    }
    match c {
        Stop::Estop => {
            n.estop = true;
            if m != Mutation::MutEstopFlagOnly {
                n.estop_epoch_bumped = true;
            }
        }
        Stop::ProjectPaused => n.paused = true,
        _ => {}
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
            n.queued_live = false;
            if m == Mutation::MutDropReportOnStop {
                n.phase = Phase::Closed;
            } else {
                finish(&mut n, chain_status(s), Reason::Stopped(c));
            }
        }
        Phase::CheckRunning if marked => {
            if m == Mutation::MutLiveCutLeavesChild {
                n.orphan = true;
            } else {
                n.events |= EV_LIVE_REAPED;
            }
            finish(&mut n, chain_status(s), Reason::Stopped(c));
            if m == Mutation::MutLateCheckResult {
                n.zombie = true;
            }
        }
        _ => {}
    }
    push(out, format!("event_{c:?}"), StepKind::Env, n);
}

fn should_signal_on_restart(case: RestartCase, m: Mutation) -> bool {
    if m == Mutation::MutSignalBarePgid {
        return true;
    }
    let boot_ok = case != RestartCase::DifferentBoot || m == Mutation::MutIgnoreBootId;
    let lstart_ok =
        case != RestartCase::SameBootWrongLstart || m == Mutation::MutIgnoreLeaderLstart;
    let not_restored = case != RestartCase::RestoredCopy || m == Mutation::MutSignalRestoredRow;
    let provable = case != RestartCase::SameBootUnprovable || m == Mutation::MutSignalUnprovable;
    boot_ok && lstart_ok && not_restored && provable
}

fn restart_check_running(
    s: &State,
    m: Mutation,
    case: RestartCase,
    b_off_boot: bool,
    out: &mut Vec<Step<State>>,
) {
    let mut n = s.clone();
    n.restarts += 1;
    n.other_running = false;
    if m == Mutation::MutCountInMemory {
        n.returned = 0;
        n.last_returned = None;
    }
    let sends_signal = should_signal_on_restart(case, m) && m != Mutation::MutNoReapOnBoot;
    match case {
        RestartCase::SameBootMatch => {
            if sends_signal {
                n.events |= EV_REAPED_OWN;
            } else {
                n.orphan = true;
            }
        }
        RestartCase::DifferentBoot
        | RestartCase::RestoredCopy
        | RestartCase::SameBootWrongLstart => {
            if sends_signal {
                n.viol |= V_G1;
            } else {
                n.events |= EV_SKIPPED_SIGNAL;
            }
        }
        RestartCase::SameBootUnprovable => {
            if sends_signal {
                n.viol |= V_G1;
            } else {
                n.events |= EV_SKIPPED_SIGNAL | EV_UNPROVABLE_BLOCK;
                n.unprovable_group_alive = true;
            }
        }
    }
    if case == RestartCase::RestoredCopy {
        n.estop = true;
        if m != Mutation::MutEstopFlagOnly {
            n.estop_epoch_bumped = true;
        }
        if n.stop_seen.is_none() {
            n.stop_seen = Some(Stop::Estop);
        }
    }
    if b_off_boot {
        n.b_off_now = true;
        n.events |= EV_B_OFF;
        if n.stop_seen.is_none() {
            n.stop_seen = Some(Stop::FeatureDisabled);
        }
        if m != Mutation::MutKeepOpenOnBOffBoot && m != Mutation::MutIgnoreBOff {
            n.events |= EV_BOOT_CLOSED_B_OFF;
            finish(
                &mut n,
                chain_status(s),
                Reason::Stopped(Stop::FeatureDisabled),
            );
            push(
                out,
                "server_restart_b_off_check_running".into(),
                StepKind::Env,
                n,
            );
            return;
        }
    }
    n.phase = if m == Mutation::MutPendingInMemory {
        Phase::Lost
    } else {
        Phase::CheckPending
    };
    push(out, format!("server_restart_{case:?}"), StepKind::Env, n);
}

fn restart(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    if s.phase == Phase::CheckRunning {
        for case in RESTART_CASES {
            restart_check_running(s, m, case, false, out);
        }
        restart_check_running(s, m, RestartCase::SameBootMatch, true, out);
        return;
    }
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

    if matches!(
        s.phase,
        Phase::CheckPending | Phase::RetryQueued | Phase::AutoTurn
    ) {
        let mut nb = s.clone();
        nb.restarts += 1;
        nb.other_running = false;
        nb.b_off_now = true;
        nb.events |= EV_B_OFF;
        if nb.stop_seen.is_none() {
            nb.stop_seen = Some(Stop::FeatureDisabled);
        }
        if m == Mutation::MutCountInMemory {
            nb.returned = 0;
            nb.last_returned = None;
        }
        if m != Mutation::MutKeepOpenOnBOffBoot && m != Mutation::MutIgnoreBOff {
            if nb.queued_live && m != Mutation::MutKeepQueuedOnBOff {
                nb.queued_live = false;
                nb.events |= EV_PURGED_ON_DISABLE;
            }
            nb.events |= EV_BOOT_CLOSED_B_OFF;
            finish(
                &mut nb,
                chain_status(s),
                Reason::Stopped(Stop::FeatureDisabled),
            );
        }
        push(out, "server_restart_b_off".into(), StepKind::Env, nb);
    }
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
        if let Some(c) = check_blocker(s, m) {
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
    if let Some(c) = check_blocker(s, m) {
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
    if s.b_off_now && m != Mutation::MutIgnoreBOff {
        finish(
            &mut n,
            chain_status(s),
            Reason::Stopped(Stop::FeatureDisabled),
        );
    } else if let Some(c) = check_blocker(s, m) {
        finish(&mut n, chain_status(s), Reason::Stopped(c));
    } else if !s.approved && m != Mutation::MutSkipApprovalCheck {
        finish(
            &mut n,
            chain_status(s),
            Reason::Stopped(Stop::ApprovalChanged),
        );
    } else {
        n.phase = Phase::CheckRunning;
        if s.boot_hold {
            n.viol |= V_H1;
        }
        if !s.approved {
            n.viol |= V_A1;
        }
        if s.other_running || s.orphan || s.unprovable_group_alive {
            n.viol |= V_C1;
        }
        if s.cfg.read_only || !s.last_turn_changed {
            n.viol |= V_N1;
        }
        if s.cfg.b_off || s.b_off_now {
            n.viol |= V_B1;
        }
        if s.impl_stop.is_some()
            || s.estop
            || s.estop_epoch_bumped
            || s.paused
            || s.provider_disabled
            || s.stop_seen == Some(Stop::FeatureDisabled)
        {
            n.viol |= V_S1;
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
                n.queued_live = true;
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
            } else if (!s.cfg.retry_capable && m != Mutation::MutIgnoreRetryCapability)
                || (!s.unattended_writable && m != Mutation::MutRetryWhenNotWritable)
            {
                finish(&mut n, Status::Failed, Reason::RetryUnavailable);
            } else if s.returned >= limit {
                finish(&mut n, Status::Failed, Reason::LimitReached);
            } else if let Some(c) = check_blocker(s, m) {
                finish(&mut n, Status::Failed, Reason::Stopped(c));
            } else if !s.approved && m != Mutation::MutIgnoreApprovalChange {
                finish(
                    &mut n,
                    Status::Failed,
                    Reason::Stopped(Stop::ApprovalChanged),
                );
            } else {
                n.returned += 1;
                n.total_returned += 1;
                n.last_returned = Some((s.code, sig));
                n.auto_enqueued += 1;
                n.queued_live = true;
                n.phase = Phase::RetryQueued;
                if same {
                    n.viol |= V_E1;
                }
                if !s.cfg.retry_capable || !s.unattended_writable {
                    n.viol |= V_T1;
                }
                if s.impl_stop.is_some()
                    || s.estop
                    || s.estop_epoch_bumped
                    || s.paused
                    || s.provider_disabled
                    || !s.approved
                    || s.stop_seen == Some(Stop::FeatureDisabled)
                {
                    n.viol |= V_S1;
                }
                if s.cfg.b_off || s.b_off_now {
                    n.viol |= V_B1;
                }
            }
        }
    }
    push(out, format!("check_finish {outcome:?}"), StepKind::Prog, n);
}

fn auto_start(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let mut n = s.clone();
    if s.b_off_now && m != Mutation::MutIgnoreBOff {
        if m != Mutation::MutKeepQueuedOnBOff {
            n.queued_live = false;
            n.events |= EV_PURGED_ON_DISABLE;
        }
        finish(
            &mut n,
            Status::Failed,
            Reason::Stopped(Stop::FeatureDisabled),
        );
    } else if let Some(c) = auto_turn_blocker(s, m) {
        n.queued_live = false;
        finish(&mut n, Status::Failed, Reason::Stopped(c));
    } else if !s.approved && m != Mutation::MutIgnoreApprovalChange {
        n.queued_live = false;
        finish(
            &mut n,
            Status::Failed,
            Reason::Stopped(Stop::ApprovalChanged),
        );
    } else if !s.unattended_writable && m != Mutation::MutRetryWhenNotWritable {
        n.queued_live = false;
        finish(&mut n, Status::Failed, Reason::RetryUnavailable);
    } else {
        n.queued_live = false;
        n.phase = Phase::AutoTurn;
        if s.boot_hold {
            n.viol |= V_H1;
        }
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
        if !s.cfg.retry_capable || !s.unattended_writable {
            n.viol |= V_T1;
        }
        if s.cfg.b_off || s.b_off_now {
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
            n.b_off_now = cfg.b_off;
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
    if s.unprovable_group_alive {
        let mut n = s.clone();
        n.unprovable_group_alive = false;
        push(&mut out, "unprovable_group_exits".into(), StepKind::Env, n);
    }
    if s.other_running {
        let mut n = s.clone();
        n.other_running = false;
        push(&mut out, "other_check_finishes".into(), StepKind::Prog, n);
    }
    if !is_open(s.phase) {
        return out;
    }

    if s.estop && s.events & EV_ESTOP_CLEAR == 0 {
        let mut n = s.clone();
        n.events |= EV_ESTOP_CLEAR;
        n.estop = false;
        push(&mut out, "estop_clear".into(), StepKind::Env, n);
    }
    if s.b_off_now && !s.cfg.b_off && s.events & EV_B_OFF_CLEAR == 0 {
        let mut n = s.clone();
        n.events |= EV_B_OFF_CLEAR;
        n.b_off_now = false;
        push(&mut out, "feature_reenabled".into(), StepKind::Env, n);
    }
    if s.boot_hold && s.events & EV_BOOT_HOLD_CLEAR == 0 {
        let mut n = s.clone();
        n.events |= EV_BOOT_HOLD_CLEAR;
        n.boot_hold = false;
        push(&mut out, "boot_hold_clear".into(), StepKind::Env, n);
    }

    if !has_unrec_blocker(s) && s.impl_stop.is_none() {
        for c in RECORDED_STOPS {
            let bit = match c {
                Stop::UserMessage => EV_USER,
                Stop::Cancel => EV_CANCEL,
                Stop::Estop => EV_ESTOP,
                Stop::ProjectPaused => EV_PAUSE,
                _ => 0,
            };
            if s.events & bit == 0 {
                recorded_stop_event(s, m, c, &mut out);
            }
        }
        if s.events & EV_PAUSE_UNREC == 0
            && matches!(s.phase, Phase::CheckPending | Phase::RetryQueued)
        {
            let mut n = s.clone();
            n.events |= EV_PAUSE_UNREC;
            n.paused = true;
            if n.stop_seen.is_none() {
                n.stop_seen = Some(Stop::ProjectPaused);
            }
            push(&mut out, "event_pause_unrecorded".into(), StepKind::Env, n);
        }
        if s.events & EV_PROV_DISABLED == 0
            && matches!(
                s.phase,
                Phase::CheckPending | Phase::CheckRunning | Phase::RetryQueued | Phase::AutoTurn
            )
        {
            let mut n = s.clone();
            n.events |= EV_PROV_DISABLED;
            n.provider_disabled = true;
            if n.stop_seen.is_none() {
                n.stop_seen = Some(Stop::ProviderDisabled);
            }
            push(&mut out, "event_provider_disabled".into(), StepKind::Env, n);
        }
        if s.events & EV_USAGE_LIMIT == 0
            && matches!(s.phase, Phase::CheckRunning | Phase::RetryQueued)
        {
            let mut n = s.clone();
            n.events |= EV_USAGE_LIMIT;
            n.usage_limited = true;
            if n.stop_seen.is_none() {
                n.stop_seen = Some(Stop::UsageLimit);
            }
            push(&mut out, "event_usage_limit".into(), StepKind::Env, n);
        }
        if s.events & EV_POLICY_DENIED == 0 && s.phase == Phase::RetryQueued {
            let mut n = s.clone();
            n.events |= EV_POLICY_DENIED;
            n.policy_denied = true;
            if n.stop_seen.is_none() {
                n.stop_seen = Some(Stop::PolicyDenied);
            }
            push(&mut out, "event_policy_denied".into(), StepKind::Env, n);
        }
        if s.approved
            && s.events & EV_APPROVAL == 0
            && matches!(
                s.phase,
                Phase::UserTurn
                    | Phase::CheckPending
                    | Phase::CheckRunning
                    | Phase::RetryQueued
                    | Phase::AutoTurn
            )
        {
            let mut n = s.clone();
            n.events |= EV_APPROVAL;
            n.approved = false;
            if n.stop_seen.is_none() {
                n.stop_seen = Some(Stop::ApprovalChanged);
            }
            push(&mut out, "event_approval_changed".into(), StepKind::Env, n);
        }
    }

    if !s.b_off_now
        && s.events & EV_B_OFF == 0
        && matches!(s.phase, Phase::CheckPending | Phase::RetryQueued)
    {
        let mut n = s.clone();
        n.events |= EV_B_OFF;
        n.b_off_now = true;
        push(&mut out, "feature_disabled".into(), StepKind::Env, n);
    }
    if !s.boot_hold
        && s.events & EV_BOOT_HOLD == 0
        && matches!(s.phase, Phase::CheckPending | Phase::RetryQueued)
    {
        let mut n = s.clone();
        n.events |= EV_BOOT_HOLD;
        n.boot_hold = true;
        push(&mut out, "boot_hold_active".into(), StepKind::Env, n);
    }
    if s.unattended_writable
        && s.events & EV_NOT_WRITABLE == 0
        && matches!(s.phase, Phase::CheckRunning | Phase::RetryQueued)
    {
        let mut n = s.clone();
        n.events |= EV_NOT_WRITABLE;
        n.unattended_writable = false;
        push(&mut out, "unattended_write_lost".into(), StepKind::Env, n);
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
            if s.unprovable_group_alive {
                let mut n = s.clone();
                finish(&mut n, chain_status(s), Reason::Interrupted);
                push(
                    &mut out,
                    "unprovable_deadline_expired".into(),
                    StepKind::Prog,
                    n,
                );
                if m == Mutation::MutCheckBesideUnprovable {
                    check_start(s, m, &mut out);
                }
            } else if (!s.other_running || m == Mutation::MutSkipProjectLock)
                && (!s.boot_hold || m == Mutation::MutIgnoreBootHold)
            {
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
        Phase::RetryQueued => {
            if !s.boot_hold || m == Mutation::MutIgnoreBootHold {
                auto_start(s, m, &mut out);
            }
        }
        Phase::Start | Phase::Reported | Phase::Closed | Phase::Lost => {}
    }
    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    if s.chain_started && s.report.is_none() && !s.boot_hold {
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
        (
            "failed:stopped:user_message",
            reported(Status::Failed, Reason::Stopped(Stop::UserMessage)),
        ),
        (
            "failed:stopped:cancel",
            reported(Status::Failed, Reason::Stopped(Stop::Cancel)),
        ),
        (
            "failed:stopped:estop",
            reported(Status::Failed, Reason::Stopped(Stop::Estop)),
        ),
        (
            "failed:stopped:project_paused",
            reported(Status::Failed, Reason::Stopped(Stop::ProjectPaused)),
        ),
        (
            "failed:stopped:provider_disabled",
            reported(Status::Failed, Reason::Stopped(Stop::ProviderDisabled)),
        ),
        (
            "failed:stopped:usage_limit",
            reported(Status::Failed, Reason::Stopped(Stop::UsageLimit)),
        ),
        (
            "failed:stopped:policy_denied",
            reported(Status::Failed, Reason::Stopped(Stop::PolicyDenied)),
        ),
        (
            "failed:stopped:approval_changed",
            reported(Status::Failed, Reason::Stopped(Stop::ApprovalChanged)),
        ),
        (
            "failed:stopped:feature_disabled",
            reported(Status::Failed, Reason::Stopped(Stop::FeatureDisabled)),
        ),
        (
            "live_cut_reaped_child",
            Box::new(|s: &State| s.events & EV_LIVE_REAPED != 0),
        ),
        (
            "queued_after_usage_limit_then_blocked",
            Box::new(|s: &State| s.phase == Phase::RetryQueued && s.usage_limited && s.queued_live),
        ),
        (
            "boot_with_b_off_closes_open_chain",
            Box::new(|s: &State| {
                s.events & EV_BOOT_CLOSED_B_OFF != 0
                    && s.report == Some((Status::Failed, Reason::Stopped(Stop::FeatureDisabled)))
            }),
        ),
        (
            "reaped_own_check_on_restart",
            Box::new(|s: &State| s.events & EV_REAPED_OWN != 0 && !s.orphan),
        ),
        (
            "skipped_signal_on_reused_or_restored",
            Box::new(|s: &State| s.events & EV_SKIPPED_SIGNAL != 0),
        ),
        (
            "unprovable_blocks_then_clears",
            Box::new(|s: &State| {
                s.events & EV_UNPROVABLE_BLOCK != 0
                    && !s.unprovable_group_alive
                    && s.phase == Phase::Reported
            }),
        ),
        (
            "unprovable_deadline_keeps_block",
            Box::new(|s: &State| {
                s.events & EV_UNPROVABLE_BLOCK != 0
                    && s.unprovable_group_alive
                    && matches!(
                        s.report,
                        Some((Status::NotRun | Status::Failed, Reason::Interrupted))
                    )
            }),
        ),
        (
            "queued_turn_purged_on_disable",
            Box::new(|s: &State| s.events & EV_PURGED_ON_DISABLE != 0 && !s.queued_live),
        ),
        (
            "unattended_non_writable_skips_auto_turn",
            Box::new(|s: &State| {
                !s.unattended_writable
                    && s.report == Some((Status::Failed, Reason::RetryUnavailable))
            }),
        ),
        (
            "three_returns_then_limit",
            Box::new(|s: &State| {
                s.total_returned == MAX_RETURNS
                    && s.report == Some((Status::Failed, Reason::LimitReached))
            }),
        ),
        (
            "count_kept_after_restart",
            Box::new(|s: &State| s.restarts == 1 && s.returned >= 1 && s.phase == Phase::AutoTurn),
        ),
        (
            "user_message_supersedes_before_check",
            Box::new(|s: &State| {
                s.phase == Phase::Closed
                    && !s.chain_started
                    && s.events & EV_USER != 0
                    && s.last_turn_changed
            }),
        ),
        (
            "no_chain_for_read_only_or_unchanged",
            Box::new(|s: &State| {
                s.phase == Phase::Closed && !s.chain_started && s.restarts == 0 && s.events == 0
            }),
        ),
    ];
    out.shrink_to_fit();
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
        (Mutation::MutSkipEstopRecheck, "S1_no_auto_turn_after_stop"),
        (Mutation::MutIgnorePause, "S1_no_auto_turn_after_stop"),
        (Mutation::MutSkipPauseRecheck, "S1_no_auto_turn_after_stop"),
        (
            Mutation::MutIgnoreProviderBlock,
            "S1_no_auto_turn_after_stop",
        ),
        (
            Mutation::MutSkipUsageLimitRecheck,
            "S1_no_auto_turn_after_stop",
        ),
        (Mutation::MutSkipPolicyRecheck, "S1_no_auto_turn_after_stop"),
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
        (
            Mutation::MutKeepOpenOnBOffBoot,
            "S1_no_auto_turn_after_stop",
        ),
        (
            Mutation::MutKeepQueuedOnBOff,
            "D2_no_stale_queued_turn_after_disable",
        ),
        (Mutation::MutUseCurrentPermission, "P1_no_wider_permission"),
        (Mutation::MutSkipProjectLock, "C1_one_check_per_project"),
        (Mutation::MutNoReapOnBoot, "C1_one_check_per_project"),
        (Mutation::MutIgnoreRetryCapability, "T1_retry_capability"),
        (Mutation::MutRetryWhenNotWritable, "T1_retry_capability"),
        (Mutation::MutIgnoreBootHold, "H1_wait_during_boot_hold"),
        (Mutation::MutLiveCutLeavesChild, "A2_live_cut_kills_child"),
        (
            Mutation::MutSignalBarePgid,
            "G1_no_signal_to_unowned_process",
        ),
        (Mutation::MutIgnoreBootId, "G1_no_signal_to_unowned_process"),
        (
            Mutation::MutIgnoreLeaderLstart,
            "G1_no_signal_to_unowned_process",
        ),
        (
            Mutation::MutSignalRestoredRow,
            "G1_no_signal_to_unowned_process",
        ),
        (
            Mutation::MutSignalUnprovable,
            "G1_no_signal_to_unowned_process",
        ),
        (
            Mutation::MutCheckBesideUnprovable,
            "C1_one_check_per_project",
        ),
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
