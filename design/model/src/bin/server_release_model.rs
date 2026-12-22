use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore};

const PROBES_TO_CONFIRM: u8 = 3;
const MAX_HOSTCTL_DEATHS: u8 = 1;
const MAX_REBOOTS: u8 = 2;
const MAX_SERVER_RESTARTS: u8 = 1;
const MAX_FOLLOW_UPS: u8 = 1;

const V_D1: u16 = 1 << 0;
const V_P1: u16 = 1 << 1;
const V_R1: u16 = 1 << 2;
const V_M1: u16 = 1 << 3;
const V_K1: u16 = 1 << 4;
const V_C1: u16 = 1 << 5;
const V_H1: u16 = 1 << 6;
const V_W1: u16 = 1 << 7;
const V_B1: u16 = 1 << 8;
const V_B2: u16 = 1 << 9;

const NAMES: [(u16, &str); 10] = [
    (V_D1, "D1_old_release_never_opens_new_db"),
    (V_P1, "P1_one_server_process"),
    (V_R1, "R1_at_most_one_automatic_return"),
    (V_M1, "M1_no_automatic_return_after_db_change"),
    (V_K1, "K1_only_a_human_restores_the_db"),
    (V_C1, "C1_confirm_only_the_selected_process"),
    (V_H1, "H1_no_confirm_in_boot_hold"),
    (V_W1, "W1_no_switch_while_a_run_is_active"),
    (V_B1, "B1_backup_before_first_start"),
    (V_B2, "B2_restore_loses_no_base_write"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Release {
    Base,
    Next,
    Fix,
}

impl Release {
    fn bit(self) -> u8 {
        match self {
            Release::Base => 1,
            Release::Next => 2,
            Release::Fix => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Change {
    None,
    Declared,
    Undeclared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Db {
    Old,
    New,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Backup {
    None,
    Current,
    Stale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Deploy,
    DeployFromHalted,
    Rollback,
    RestoreDb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Settled,
    Prepared,
    Stopping,
    BackedUp,
    Starting,
    Returning,
    Halted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Finish {
    None,
    Confirmed,
    Cancelled,
    RolledBack,
    RolledBackUnverified,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct State {
    phase: Phase,
    kind: Kind,
    change: Change,
    base: Release,
    target: Release,
    link: Release,
    hold: bool,
    procs: u8,
    ready: bool,
    probes: u8,
    tainted: bool,
    db: Db,
    backup: Backup,
    boot_hold: bool,
    booting: bool,
    hostctl: bool,
    cancelling: bool,
    foreign: bool,
    run_active: bool,
    returns: u8,
    finish: Finish,
    deployed: bool,
    follow_ups: u8,
    deaths: u8,
    reboots: u8,
    restarts: u8,
    viol: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    MutIgnoreSchemaDiff,
    MutIgnoreMigrationList,
    MutStartBeforeIntent,
    MutRecoverTreatsStartingAsCancel,
    MutRollbackSkipsDbCheck,
    MutRollbackChecksDbBeforeStop,
    MutFixCancelStartsBase,
    MutAutoRestoreDb,
    MutSkipStopWait,
    MutNoHold,
    MutHaltWithoutHold,
    MutReturnTwice,
    MutReturnAfterRollback,
    MutCountAcrossRestarts,
    MutAcceptForeignAnswer,
    MutConfirmInBootHold,
    MutSkipRunRecheck,
    MutSkipBackup,
    MutBackupBeforeStop,
    MutRestoreUnchangedDb,
    MutNoRecover,
    MutNeverReturn,
    MutNeverConfirm,
    MutRefuseEveryRollback,
}

fn init_state() -> State {
    State {
        phase: Phase::Settled,
        kind: Kind::Deploy,
        change: Change::None,
        base: Release::Base,
        target: Release::Base,
        link: Release::Base,
        hold: false,
        procs: Release::Base.bit(),
        ready: true,
        probes: 0,
        tainted: false,
        db: Db::Old,
        backup: Backup::None,
        boot_hold: false,
        booting: false,
        hostctl: true,
        cancelling: false,
        foreign: false,
        run_active: false,
        returns: 0,
        finish: Finish::None,
        deployed: false,
        follow_ups: 0,
        deaths: 0,
        reboots: 0,
        restarts: 0,
        viol: 0,
    }
}

fn violated(s: &State) -> Option<&'static str> {
    for (bit, name) in NAMES {
        if s.viol & bit != 0 {
            return Some(name);
        }
    }
    if s.hostctl && s.phase == Phase::Halted && (s.procs != 0 || !s.hold) {
        return Some("S1_ended_deploy_selects_one_state");
    }
    if s.hostctl && s.phase == Phase::Settled {
        let selected = match s.finish {
            Finish::None | Finish::Cancelled => s.base,
            Finish::RolledBack | Finish::RolledBackUnverified => s.base,
            Finish::Confirmed => s.target,
        };
        if s.hold || s.link != selected {
            return Some("S1_ended_deploy_selects_one_state");
        }
    }
    None
}

fn push(out: &mut Vec<Step<State>>, label: &str, kind: StepKind, next: State) {
    let target = match violated(&next) {
        Some(name) => Outcome::Viol(name),
        None => Outcome::State(next),
    };
    out.push(Step {
        label: label.to_string(),
        kind,
        target,
    });
}

fn start_server(n: &mut State) {
    if n.procs != 0 {
        n.viol |= V_P1;
    }
    if n.link == Release::Base && n.db == Db::New {
        n.viol |= V_D1;
    }
    if n.link != Release::Base && n.backup == Backup::None {
        n.viol |= V_B1;
    }
    n.procs |= n.link.bit();
    n.ready = false;
}

fn stop_server(n: &mut State) {
    n.procs = 0;
    n.ready = false;
    n.probes = 0;
    n.tainted = false;
}

fn halt(n: &mut State, m: Mutation) {
    stop_server(n);
    n.phase = Phase::Halted;
    n.finish = Finish::None;
    n.hold = m != Mutation::MutHaltWithoutHold;
}

fn cancel(n: &mut State, m: Mutation) {
    if n.kind == Kind::DeployFromHalted && m != Mutation::MutFixCancelStartsBase {
        halt(n, m);
        return;
    }
    n.link = n.base;
    n.hold = false;
    n.cancelling = true;
}

fn begin_return(n: &mut State) {
    n.returns += 1;
    if n.returns > 1 || matches!(n.kind, Kind::Rollback | Kind::DeployFromHalted) {
        n.viol |= V_R1;
    }
    if n.change == Change::Declared || n.db == Db::New {
        n.viol |= V_M1;
    }
    n.phase = Phase::Returning;
    n.hold = true;
}

fn attempt_failed(n: &mut State, m: Mutation) {
    let was_returning = n.phase == Phase::Returning;
    stop_server(n);
    n.hold = true;
    if was_returning {
        if m == Mutation::MutReturnTwice && n.kind == Kind::Deploy && n.returns == 1 {
            std::mem::swap(&mut n.base, &mut n.target);
            begin_return(n);
        } else {
            halt(n, m);
        }
        return;
    }
    if m == Mutation::MutAutoRestoreDb && n.db == Db::New && n.backup != Backup::None {
        n.db = Db::Old;
        n.viol |= V_K1;
    }
    let kind_allows = n.kind == Kind::Deploy
        || (m == Mutation::MutReturnAfterRollback && n.kind == Kind::Rollback);
    let list_allows = n.change != Change::Declared || m == Mutation::MutIgnoreMigrationList;
    let schema_allows = n.db == Db::Old || m == Mutation::MutIgnoreSchemaDiff;
    if kind_allows && list_allows && schema_allows && m != Mutation::MutNeverReturn {
        begin_return(n);
    } else {
        halt(n, m);
    }
}

fn recover(s: &State, m: Mutation) -> State {
    let mut n = s.clone();
    n.hostctl = true;
    n.booting = false;
    match s.phase {
        Phase::Settled => n.hold = false,
        Phase::Prepared | Phase::Stopping | Phase::BackedUp => cancel(&mut n, m),
        Phase::Starting => {
            if m == Mutation::MutRecoverTreatsStartingAsCancel {
                stop_server(&mut n);
                cancel(&mut n, m);
            } else if m != Mutation::MutConfirmInBootHold || !s.boot_hold {
                attempt_failed(&mut n, m);
            }
        }
        Phase::Returning => {
            stop_server(&mut n);
            n.hold = true;
        }
        Phase::Halted => n.hold = m != Mutation::MutHaltWithoutHold,
    }
    n
}

fn human_steps(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let idle = s.hostctl && !s.booting && !s.cancelling;
    if !idle {
        return;
    }
    if s.phase == Phase::Settled && !s.deployed && !s.boot_hold && !s.run_active {
        for change in [Change::None, Change::Declared, Change::Undeclared] {
            let mut n = s.clone();
            n.deployed = true;
            n.kind = Kind::Deploy;
            n.change = change;
            n.target = Release::Next;
            n.phase = Phase::Prepared;
            if m == Mutation::MutBackupBeforeStop {
                n.backup = Backup::Current;
            }
            push(out, &format!("deploy({change:?})"), StepKind::Env, n);
        }
    }
    if s.follow_ups >= MAX_FOLLOW_UPS {
        return;
    }
    if s.phase == Phase::Settled
        && s.finish == Finish::Confirmed
        && s.kind == Kind::Deploy
        && !s.boot_hold
        && !s.run_active
        && (s.db == Db::Old || m == Mutation::MutRollbackSkipsDbCheck)
        && m != Mutation::MutRefuseEveryRollback
    {
        let mut n = s.clone();
        n.follow_ups += 1;
        n.kind = Kind::Rollback;
        n.base = s.target;
        n.target = s.base;
        n.finish = Finish::None;
        n.returns = 0;
        n.probes = 0;
        n.phase = Phase::Prepared;
        push(out, "rollback(confirmed)", StepKind::Env, n);
    }
    if s.phase != Phase::Halted {
        return;
    }
    if s.backup != Backup::None && (s.db == Db::New || m == Mutation::MutRestoreUnchangedDb) {
        let mut n = s.clone();
        n.follow_ups += 1;
        n.kind = Kind::RestoreDb;
        n.db = Db::Old;
        n.boot_hold = true;
        if s.backup == Backup::Stale {
            n.viol |= V_B2;
        }
        let mut interrupted = n.clone();
        interrupted.follow_ups = s.follow_ups;
        interrupted.kind = s.kind;
        interrupted.hostctl = false;
        n.phase = Phase::Returning;
        push(out, "rollback(--restore-db)", StepKind::Env, n);
        push(
            out,
            "rollback(--restore-db) dies after db replace",
            StepKind::Env,
            interrupted,
        );
    }
    if s.db == Db::Old {
        let mut n = s.clone();
        n.follow_ups += 1;
        n.kind = Kind::Rollback;
        n.phase = Phase::Returning;
        push(out, "rollback(halted, db unchanged)", StepKind::Env, n);
    }
    if !s.boot_hold && !s.run_active {
        let mut n = s.clone();
        n.follow_ups += 1;
        n.kind = Kind::DeployFromHalted;
        n.target = Release::Fix;
        n.returns = 0;
        n.phase = Phase::Stopping;
        push(out, "deploy(fix, from halted)", StepKind::Env, n);
    }
}

fn environment_steps(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let active = !matches!(s.phase, Phase::Settled | Phase::Halted);
    if s.hostctl && s.deaths < MAX_HOSTCTL_DEATHS && active {
        let mut n = s.clone();
        n.deaths += 1;
        n.hostctl = false;
        n.cancelling = false;
        push(out, "hostctl_dies", StepKind::Env, n);
    }
    if s.reboots < MAX_REBOOTS && s.deployed && !s.booting {
        let mut n = s.clone();
        stop_server(&mut n);
        n.reboots += 1;
        n.hostctl = false;
        n.cancelling = false;
        n.booting = true;
        n.boot_hold = true;
        n.foreign = false;
        n.run_active = false;
        push(out, "host_reboots", StepKind::Env, n);
    }
    if s.boot_hold && !s.booting && s.hostctl && !active {
        let mut n = s.clone();
        n.boot_hold = false;
        push(out, "human_resumes_host", StepKind::Env, n);
    }
    if !s.run_active && matches!(s.phase, Phase::Prepared | Phase::Stopping) && !s.boot_hold {
        let mut n = s.clone();
        n.run_active = true;
        push(out, "run_starts", StepKind::Env, n);
    }
    if s.run_active && matches!(s.phase, Phase::Settled | Phase::Halted) {
        let mut n = s.clone();
        n.run_active = false;
        push(out, "run_ends", StepKind::Env, n);
    }
    if !s.foreign
        && s.procs == 0
        && matches!(s.phase, Phase::Stopping | Phase::BackedUp | Phase::Starting)
        && !s.boot_hold
    {
        let mut n = s.clone();
        n.foreign = true;
        push(out, "foreign_process_takes_port", StepKind::Env, n);
    }
    let migrated = s.change != Change::Declared || s.db == Db::New;
    let opened = s.procs & Release::Base.bit() != 0 || migrated;
    if s.procs != 0 && !s.ready && !s.foreign && opened {
        let mut n = s.clone();
        n.ready = true;
        push(out, "server_becomes_ready", StepKind::Env, n);
    }
    if s.procs != 0
        && s.restarts < MAX_SERVER_RESTARTS
        && matches!(s.phase, Phase::Starting | Phase::Returning)
    {
        let mut n = s.clone();
        n.restarts += 1;
        n.ready = false;
        if m == Mutation::MutCountAcrossRestarts {
            n.tainted = s.tainted || s.probes > 0;
        } else {
            n.probes = 0;
            n.tainted = false;
        }
        push(out, "server_crashes_and_restarts", StepKind::Env, n);
    }
    if s.procs & Release::Base.bit() != 0 && s.backup == Backup::Current && s.db == Db::Old {
        let mut n = s.clone();
        n.backup = Backup::Stale;
        push(out, "base_writes_after_backup", StepKind::Env, n);
    }
}

fn server_steps(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let held = s.hold && m != Mutation::MutNoHold;
    if !s.booting && !held && s.procs == 0 {
        let mut n = s.clone();
        start_server(&mut n);
        push(out, "systemd_starts_selected", StepKind::Prog, n);
    }
    if s.procs & (Release::Next.bit() | Release::Fix.bit()) != 0
        && s.change != Change::None
        && s.db == Db::Old
    {
        let mut n = s.clone();
        n.db = Db::New;
        push(out, "new_release_changes_db", StepKind::Prog, n);
    }
}

fn select(s: &State, label: &str, release: Release, out: &mut Vec<Step<State>>) {
    let mut n = s.clone();
    n.link = release;
    push(out, &format!("{label}:link"), StepKind::Prog, n.clone());
    if s.link == release {
        n.hold = false;
        out.pop();
        push(out, &format!("{label}:release_hold"), StepKind::Prog, n);
    }
}

fn probe_steps(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let selected = if s.phase == Phase::Returning {
        s.base
    } else {
        s.target
    };
    let own_answer = s.ready && s.procs == selected.bit();
    let mode_allows = !s.boot_hold || m == Mutation::MutConfirmInBootHold;
    let foreign_answer = s.foreign && m == Mutation::MutAcceptForeignAnswer;
    if s.probes < PROBES_TO_CONFIRM && ((own_answer && mode_allows) || foreign_answer) {
        let mut n = s.clone();
        n.probes += 1;
        n.tainted = s.tainted || !own_answer;
        push(out, "probe_ok", StepKind::Prog, n);
    }
    if s.probes == PROBES_TO_CONFIRM && m != Mutation::MutNeverConfirm {
        let mut n = s.clone();
        n.finish = if s.phase == Phase::Returning {
            Finish::RolledBack
        } else {
            Finish::Confirmed
        };
        n.phase = Phase::Settled;
        n.probes = 0;
        if s.tainted {
            n.viol |= V_C1;
        }
        if s.boot_hold {
            n.viol |= V_H1;
        }
        push(out, "confirm", StepKind::Prog, n);
    }
    let mut n = s.clone();
    attempt_failed(&mut n, m);
    push(out, "deadline_or_failure", StepKind::Prog, n);
}

fn hostctl_steps(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    if !s.hostctl {
        if m == Mutation::MutNoRecover {
            if s.booting {
                let mut n = s.clone();
                n.booting = false;
                push(out, "boot_without_recover", StepKind::Prog, n);
            }
        } else {
            push(out, "recover", StepKind::Prog, recover(s, m));
        }
        return;
    }
    if s.cancelling {
        let mut n = s.clone();
        n.cancelling = false;
        n.phase = Phase::Settled;
        n.finish = Finish::Cancelled;
        push(out, "record_cancelled", StepKind::Prog, n);
        return;
    }
    match s.phase {
        Phase::Settled | Phase::Halted => {}
        Phase::Prepared => {
            let mut n = s.clone();
            n.phase = Phase::Stopping;
            n.hold = true;
            push(out, "record_stopping_and_hold", StepKind::Prog, n);
        }
        Phase::Stopping => {
            if s.procs != 0 && m != Mutation::MutSkipStopWait {
                let mut n = s.clone();
                stop_server(&mut n);
                push(out, "server_stopped", StepKind::Prog, n);
            } else if s.run_active && m != Mutation::MutSkipRunRecheck {
                let mut n = s.clone();
                cancel(&mut n, m);
                push(out, "run_found_after_stop", StepKind::Prog, n);
            } else if s.kind == Kind::Rollback
                && s.db == Db::New
                && !matches!(
                    m,
                    Mutation::MutRollbackSkipsDbCheck | Mutation::MutRollbackChecksDbBeforeStop
                )
            {
                let mut n = s.clone();
                cancel(&mut n, m);
                push(out, "db_changed_before_stop", StepKind::Prog, n);
            } else {
                let mut n = s.clone();
                n.phase = Phase::BackedUp;
                if s.run_active {
                    n.viol |= V_W1;
                }
                let keep = s.db == Db::New || m == Mutation::MutBackupBeforeStop;
                if !keep && m != Mutation::MutSkipBackup {
                    n.backup = Backup::Current;
                }
                push(out, "backup_verified", StepKind::Prog, n);
            }
        }
        Phase::BackedUp => {
            let mut n = s.clone();
            if m == Mutation::MutStartBeforeIntent && s.link != s.target {
                n.link = s.target;
                n.hold = false;
                push(out, "start_without_intent", StepKind::Prog, n);
            } else {
                n.phase = Phase::Starting;
                push(out, "record_starting", StepKind::Prog, n);
            }
        }
        Phase::Starting => {
            if m == Mutation::MutSkipStopWait && s.link != s.target {
                let mut n = s.clone();
                n.link = s.target;
                n.hold = false;
                start_server(&mut n);
                push(out, "start_without_stop", StepKind::Prog, n);
            } else if s.link != s.target || s.hold {
                select(s, "select_target", s.target, out);
            } else {
                probe_steps(s, m, out);
            }
        }
        Phase::Returning => {
            if s.link != s.base || s.hold {
                select(s, "select_base", s.base, out);
            } else if s.boot_hold {
                let mut n = s.clone();
                n.phase = Phase::Settled;
                n.finish = Finish::RolledBackUnverified;
                push(out, "record_unverified_return", StepKind::Prog, n);
            } else {
                probe_steps(s, m, out);
            }
        }
    }
}

fn transitions(s: &State, m: &Mutation) -> Vec<Step<State>> {
    let mut out = Vec::new();
    human_steps(s, *m, &mut out);
    environment_steps(s, *m, &mut out);
    server_steps(s, *m, &mut out);
    hostctl_steps(s, *m, &mut out);
    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let ended = matches!(s.phase, Phase::Settled | Phase::Halted) && s.hostctl;
    let mut out = Vec::new();
    if !ended {
        out.push("L1_every_deploy_ends");
    }
    if s.phase == Phase::Settled && s.procs != s.link.bit() {
        out.push("L2_selected_release_runs");
    }
    out
}

type Reach = (&'static str, fn(&State) -> bool);

fn reachable() -> Vec<Reach> {
    vec![
        ("confirmed_without_db_change", |s| {
            s.finish == Finish::Confirmed && s.kind == Kind::Deploy && s.db == Db::Old
        }),
        ("confirmed_with_db_change", |s| {
            s.finish == Finish::Confirmed && s.kind == Kind::Deploy && s.db == Db::New
        }),
        ("automatic_return_verified", |s| {
            s.finish == Finish::RolledBack && s.kind == Kind::Deploy && s.returns == 1
        }),
        ("automatic_return_after_reboot_unverified", |s| {
            s.finish == Finish::RolledBackUnverified && s.kind == Kind::Deploy && s.reboots > 0
        }),
        ("halted_on_declared_migration", |s| {
            s.phase == Phase::Halted && s.change == Change::Declared && s.returns == 0
        }),
        ("halted_on_declared_migration_not_applied", |s| {
            s.phase == Phase::Halted && s.change == Change::Declared && s.db == Db::Old
        }),
        ("halted_on_undeclared_db_change", |s| {
            s.phase == Phase::Halted && s.change == Change::Undeclared && s.db == Db::New
        }),
        ("halted_after_failed_return", |s| {
            s.phase == Phase::Halted && s.returns == 1
        }),
        ("cancelled_and_base_runs", |s| {
            s.finish == Finish::Cancelled && s.procs == Release::Base.bit()
        }),
        ("cancelled_because_a_run_started", |s| {
            s.finish == Finish::Cancelled && s.run_active && s.deaths == 0 && s.reboots == 0
        }),
        ("cancelled_fix_stays_halted", |s| {
            s.phase == Phase::Halted && s.kind == Kind::DeployFromHalted && s.db == Db::New
        }),
        ("confirmed_fix_after_halt", |s| {
            s.finish == Finish::Confirmed && s.kind == Kind::DeployFromHalted
        }),
        ("human_rollback_confirmed", |s| {
            s.finish == Finish::Confirmed && s.kind == Kind::Rollback
        }),
        ("human_rollback_refused_after_late_db_change", |s| {
            s.finish == Finish::Cancelled
                && s.kind == Kind::Rollback
                && s.db == Db::New
                && s.procs == Release::Next.bit()
        }),
        ("failed_human_rollback_halts", |s| {
            s.phase == Phase::Halted && s.kind == Kind::Rollback && s.base == Release::Next
        }),
        ("human_restore_runs_base", |s| {
            s.kind == Kind::RestoreDb
                && s.finish == Finish::RolledBackUnverified
                && s.procs == Release::Base.bit()
        }),
        ("restore_interrupted_then_base_selected", |s| {
            s.kind == Kind::Rollback
                && s.phase == Phase::Settled
                && s.change != Change::None
                && s.returns == 0
                && s.db == Db::Old
                && s.procs == Release::Base.bit()
        }),
    ]
}

fn run(m: Mutation) -> ExploreResult<State> {
    let no_class: Option<fn(&State) -> &'static str> = None;
    let no_terminal: Option<fn(&State) -> bool> = None;
    explore(
        init_state(),
        &m,
        false,
        transitions,
        sinks,
        no_class,
        no_terminal,
    )
}

fn missing(res: &ExploreResult<State>) -> Vec<&'static str> {
    reachable()
        .into_iter()
        .filter(|(_, hit)| !res.state_table.iter().any(hit))
        .map(|(name, _)| name)
        .collect()
}

fn print_trace(res: &ExploreResult<State>, name: &str) {
    if let Some((_, sid, label)) = res.viol.get(name) {
        let mut steps = af_design_model::trace(&res.parent, *sid);
        steps.push(label.clone());
        println!("    반례: {}", steps.join(" -> "));
    } else if let Some((_, sid)) = res.bad.get(name) {
        let steps = af_design_model::trace(&res.parent, *sid);
        println!("    끝 상태: {}", steps.join(" -> "));
    }
}

fn main() {
    let trace = std::env::args().any(|a| a == "--trace");
    let base = run(Mutation::None);
    for name in base.viol.keys().chain(base.bad.keys()) {
        println!("설계 반례: {name}");
        print_trace(&base, name);
    }
    assert!(base.viol.is_empty() && base.bad.is_empty(), "design fails");
    assert!(base.cycle.is_none(), "design has a progress cycle");
    println!(
        "서버 판 배치와 자동 복귀 모델 #2575  상태 {}  전이 {}  반례 0  순환 0",
        base.states, base.transitions
    );

    let lost = missing(&base);
    assert!(lost.is_empty(), "unreachable: {lost:?}");
    for (name, _) in reachable() {
        println!("  도달 {name}");
    }
    println!("도달 가능성: {0} / {0}", reachable().len());

    let unsafe_mutations = [
        (
            Mutation::MutIgnoreSchemaDiff,
            "M1_no_automatic_return_after_db_change",
        ),
        (
            Mutation::MutStartBeforeIntent,
            "D1_old_release_never_opens_new_db",
        ),
        (
            Mutation::MutRecoverTreatsStartingAsCancel,
            "D1_old_release_never_opens_new_db",
        ),
        (
            Mutation::MutRollbackSkipsDbCheck,
            "D1_old_release_never_opens_new_db",
        ),
        (
            Mutation::MutRollbackChecksDbBeforeStop,
            "D1_old_release_never_opens_new_db",
        ),
        (
            Mutation::MutFixCancelStartsBase,
            "D1_old_release_never_opens_new_db",
        ),
        (Mutation::MutSkipStopWait, "P1_one_server_process"),
        (Mutation::MutNoHold, "S1_ended_deploy_selects_one_state"),
        (
            Mutation::MutHaltWithoutHold,
            "S1_ended_deploy_selects_one_state",
        ),
        (Mutation::MutReturnTwice, "R1_at_most_one_automatic_return"),
        (
            Mutation::MutReturnAfterRollback,
            "R1_at_most_one_automatic_return",
        ),
        (
            Mutation::MutIgnoreMigrationList,
            "M1_no_automatic_return_after_db_change",
        ),
        (
            Mutation::MutAutoRestoreDb,
            "K1_only_a_human_restores_the_db",
        ),
        (
            Mutation::MutCountAcrossRestarts,
            "C1_confirm_only_the_selected_process",
        ),
        (
            Mutation::MutAcceptForeignAnswer,
            "C1_confirm_only_the_selected_process",
        ),
        (Mutation::MutConfirmInBootHold, "H1_no_confirm_in_boot_hold"),
        (
            Mutation::MutSkipRunRecheck,
            "W1_no_switch_while_a_run_is_active",
        ),
        (Mutation::MutSkipBackup, "B1_backup_before_first_start"),
        (
            Mutation::MutBackupBeforeStop,
            "B2_restore_loses_no_base_write",
        ),
        (
            Mutation::MutRestoreUnchangedDb,
            "B2_restore_loses_no_base_write",
        ),
        (Mutation::MutNoRecover, "L1_every_deploy_ends"),
    ];
    for (mutation, expected) in unsafe_mutations {
        let res = run(mutation);
        assert!(
            res.viol.contains_key(expected) || res.bad.contains_key(expected),
            "{mutation:?} did not break {expected}: viol={:?} bad={:?}",
            res.viol.keys().collect::<Vec<_>>(),
            res.bad.keys().collect::<Vec<_>>()
        );
        println!("  {mutation:?} -> {expected}");
        if trace {
            print_trace(&res, expected);
        }
    }

    let blocking_mutations = [
        (Mutation::MutNeverReturn, "automatic_return_verified"),
        (Mutation::MutNeverConfirm, "confirmed_without_db_change"),
        (Mutation::MutRefuseEveryRollback, "human_rollback_confirmed"),
    ];
    for (mutation, expected) in blocking_mutations {
        let lost = missing(&run(mutation));
        assert!(
            lost.contains(&expected),
            "{mutation:?} still reaches {expected}"
        );
        println!("  {mutation:?} -> 도달 불가 {expected}");
    }
    let total = unsafe_mutations.len() + blocking_mutations.len();
    println!("변이 검출: {total} / {total}");
    println!("결과: 기대대로");
}
