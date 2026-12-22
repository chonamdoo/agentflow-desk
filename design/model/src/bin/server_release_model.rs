use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore};

const PROBES_TO_CONFIRM: u8 = 3;
const NEWEST: u8 = 4;
const MAX_HOSTCTL_DEATHS: u8 = 1;
const MAX_SERVER_RESTARTS: u8 = 1;
const MAX_STOP_FAILURES: u8 = 1;

const V_D1: u32 = 1 << 0;
const V_P1: u32 = 1 << 1;
const V_R1: u32 = 1 << 2;
const V_R2: u32 = 1 << 3;
const V_M1: u32 = 1 << 4;
const V_K1: u32 = 1 << 5;
const V_C1: u32 = 1 << 6;
const V_H1: u32 = 1 << 7;
const V_H2: u32 = 1 << 8;
const V_W1: u32 = 1 << 9;
const V_B1: u32 = 1 << 10;
const V_B2: u32 = 1 << 11;
const V_B3: u32 = 1 << 12;

const D1: &str = "D1_old_release_never_opens_new_db";
const P1: &str = "P1_one_server_process";
const R1: &str = "R1_at_most_one_automatic_return";
const R2: &str = "R2_return_selects_the_release_before_the_deploy";
const M1: &str = "M1_no_automatic_return_after_db_change";
const K1: &str = "K1_only_a_human_restores_the_db";
const C1: &str = "C1_verified_means_the_selected_process_answered";
const H1: &str = "H1_no_confirm_in_boot_hold";
const H2: &str = "H2_restored_db_opens_in_boot_hold";
const W1: &str = "W1_no_switch_while_a_run_is_active";
const B1: &str = "B1_backup_before_first_start";
const B2: &str = "B2_restore_loses_no_earlier_release_write";
const B3: &str = "B3_no_restore_after_confirm";
const S1: &str = "S1_ended_deploy_selects_one_state";
const L1: &str = "L1_every_deploy_ends";
const L2: &str = "L2_selected_release_runs";

const NAMES: [(u32, &str); 13] = [
    (V_D1, D1),
    (V_P1, P1),
    (V_R1, R1),
    (V_R2, R2),
    (V_M1, M1),
    (V_K1, K1),
    (V_C1, C1),
    (V_H1, H1),
    (V_H2, H2),
    (V_W1, W1),
    (V_B1, B1),
    (V_B2, B2),
    (V_B3, B3),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Change {
    Unset,
    None,
    Declared,
    Undeclared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Backup {
    None,
    Current,
    Stale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Review {
    None,
    Pending,
    Accepted,
    Opened,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Deploy,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Fallback {
    release: u8,
    db: u8,
    backup: Backup,
}

const NO_FALLBACK: Fallback = Fallback {
    release: 0,
    db: 0,
    backup: Backup::None,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct State {
    phase: Phase,
    kind: Kind,
    from_halted: bool,
    changes: [Change; NEWEST as usize + 1],
    origin: u8,
    target: u8,
    fallback: Fallback,
    pending: Backup,
    link: u8,
    hold: bool,
    unit_off: bool,
    procs: u8,
    ready: bool,
    stuck: bool,
    probes: u8,
    tainted: bool,
    db: u8,
    boot_hold: bool,
    review: Review,
    booting: bool,
    hostctl: bool,
    cancelling: bool,
    foreign: bool,
    run_active: bool,
    returns: u8,
    finish: Finish,
    verified: bool,
    actions: u8,
    deaths: u8,
    reboots: u8,
    restarts: u8,
    stop_failures: u8,
    viol: u32,
}

#[derive(Clone, Copy)]
struct Bounds {
    actions: u8,
    reboots: u8,
}

const LONG_HISTORY: Bounds = Bounds {
    actions: 3,
    reboots: 1,
};
const TWO_REBOOTS: Bounds = Bounds {
    actions: 2,
    reboots: 2,
};
const SHORT: Bounds = Bounds {
    actions: 2,
    reboots: 1,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mutation {
    None,
    MutIgnoreSchemaDiff,
    MutIgnoreMigrationList,
    MutStartBeforeIntent,
    MutRecoverTreatsStartingAsCancel,
    MutRollbackSkipsDbCheck,
    MutRollbackChecksDbBeforeStop,
    MutCancelFromHaltedStarts,
    MutFallbackKeepsOldRelease,
    MutFallbackNotUpdated,
    MutFixRefreshesChangedDb,
    MutReturnKeepsBackup,
    MutDeployOlderRelease,
    MutReturningBeforeRestore,
    MutBootHoldAfterRestore,
    MutHaltedReturnKeepsMode,
    MutResumeDuringDeploy,
    MutConfirmKeepsBackup,
    MutUnusableRecordKeepsFallback,
    MutAutoRestoreDb,
    MutSkipStopWait,
    MutTrustUnprovedStop,
    MutNoHold,
    MutHaltWithoutHold,
    MutReturnTwice,
    MutCountAcrossRestarts,
    MutAcceptForeignAnswer,
    MutCancelAlwaysVerified,
    MutConfirmInBootHold,
    MutSkipRunRecheck,
    MutSkipBackup,
    MutBackupBeforeStop,
    MutNoRecover,
    MutForgetStart,
    MutNeverReturn,
    MutNeverConfirm,
    MutRefuseEveryRollback,
}

fn bit(release: u8) -> u8 {
    1 << release
}

fn init_state() -> State {
    State {
        phase: Phase::Settled,
        kind: Kind::Deploy,
        from_halted: false,
        changes: [Change::Unset; NEWEST as usize + 1],
        origin: 1,
        target: 1,
        fallback: NO_FALLBACK,
        pending: Backup::None,
        link: 1,
        hold: false,
        unit_off: false,
        procs: bit(1),
        ready: true,
        stuck: false,
        probes: 0,
        tainted: false,
        db: 0,
        boot_hold: false,
        review: Review::None,
        booting: false,
        hostctl: true,
        cancelling: false,
        foreign: false,
        run_active: false,
        returns: 0,
        finish: Finish::None,
        verified: true,
        actions: 0,
        deaths: 0,
        reboots: 0,
        restarts: 0,
        stop_failures: 0,
        viol: 0,
    }
}

fn violated(s: &State) -> Option<&'static str> {
    for (flag, name) in NAMES {
        if s.viol & flag != 0 {
            return Some(name);
        }
    }
    if s.hostctl && s.phase == Phase::Halted && ((s.procs != 0 && !s.stuck) || !s.hold) {
        return Some(S1);
    }
    if s.hostctl && s.phase == Phase::Settled {
        let selected = match s.finish {
            Finish::None | Finish::Cancelled => s.origin,
            Finish::RolledBack => s.fallback.release,
            Finish::Confirmed => s.target,
        };
        let halted_was_left = s.finish == Finish::Cancelled && s.from_halted;
        if s.hold || s.link != selected || halted_was_left {
            return Some(S1);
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

fn declares_between(s: &State, older: u8, newer: u8) -> bool {
    (older + 1..=newer).any(|r| s.changes[r as usize] == Change::Declared)
}

fn unapplied(s: &State, release: u8, declared_only: bool) -> u8 {
    (1..=release)
        .filter(|r| match s.changes[*r as usize] {
            Change::Declared => true,
            Change::Undeclared => !declared_only,
            Change::Unset | Change::None => false,
        })
        .map(bit)
        .filter(|b| s.db & b == 0)
        .sum()
}

fn start_server(n: &mut State) {
    if n.db >= bit(n.link + 1) {
        n.viol |= V_D1;
    }
    if n.phase == Phase::Starting && n.fallback.backup == Backup::None {
        n.viol |= V_B1;
    }
    let fallback_opens = n.phase == Phase::Returning && n.review == Review::Accepted;
    if (n.review == Review::Pending || fallback_opens) && !n.boot_hold {
        n.viol |= V_H2;
    }
    if n.review != Review::None {
        n.review = Review::Opened;
    }
    n.procs |= bit(n.link);
    n.ready = false;
}

fn stop_server(n: &mut State) {
    n.procs = 0;
    n.ready = false;
    n.stuck = false;
    n.probes = 0;
    n.tainted = false;
    n.unit_off = true;
}

fn stop_unproved(n: &mut State, hangs: bool) {
    if hangs {
        n.unit_off = true;
        n.probes = 0;
        n.tainted = false;
        n.stop_failures += 1;
        n.stuck = true;
    } else {
        stop_server(n);
    }
}

fn halt(n: &mut State, m: Mutation) {
    n.phase = Phase::Halted;
    n.finish = Finish::None;
    n.pending = Backup::None;
    n.unit_off = true;
    n.hold = m != Mutation::MutHaltWithoutHold;
}

fn cancel(n: &mut State, m: Mutation) {
    n.pending = Backup::None;
    if n.from_halted && m != Mutation::MutCancelFromHaltedStarts {
        halt(n, m);
        return;
    }
    n.hold = false;
    n.cancelling = true;
}

fn begin_return(n: &mut State, m: Mutation) {
    n.returns += 1;
    if n.returns > 1 {
        n.viol |= V_R1;
    }
    if !n.from_halted && n.fallback.release != n.origin {
        n.viol |= V_R2;
    }
    if declares_between(n, n.fallback.release, n.target) || n.db != n.fallback.db {
        n.viol |= V_M1;
    }
    record_returning(n, m);
}

fn record_returning(n: &mut State, m: Mutation) {
    n.phase = Phase::Returning;
    if m != Mutation::MutReturnKeepsBackup {
        n.fallback.backup = Backup::None;
    }
}

fn replace_db(n: &mut State) {
    if n.kind != Kind::RestoreDb {
        n.viol |= V_K1;
    }
    if !n.from_halted {
        n.viol |= V_B3;
    }
    if n.fallback.backup == Backup::Stale {
        n.viol |= V_B2;
    }
    n.db = n.fallback.db;
    n.review = Review::Pending;
}

fn failed_after_stop(n: &mut State, m: Mutation) {
    if n.phase == Phase::Returning {
        if m == Mutation::MutReturnTwice && n.kind == Kind::Deploy {
            begin_return(n, m);
        } else {
            halt(n, m);
        }
        return;
    }
    if m == Mutation::MutAutoRestoreDb && n.db != n.fallback.db {
        replace_db(n);
    }
    let list_allows =
        !declares_between(n, n.fallback.release, n.target) || m == Mutation::MutIgnoreMigrationList;
    let db_allows = n.db == n.fallback.db || m == Mutation::MutIgnoreSchemaDiff;
    if list_allows && db_allows && m != Mutation::MutNeverReturn {
        begin_return(n, m);
    } else {
        halt(n, m);
    }
}

fn attempt_failed(s: &State, label: &str, m: Mutation, out: &mut Vec<Step<State>>) {
    let mut base = s.clone();
    base.hostctl = true;
    base.booting = false;
    base.hold = true;
    let may_hang = s.procs != 0 && s.stop_failures < MAX_STOP_FAILURES;
    if may_hang || s.foreign {
        let mut n = base.clone();
        stop_unproved(&mut n, may_hang);
        if m == Mutation::MutTrustUnprovedStop {
            failed_after_stop(&mut n, m);
        } else {
            halt(&mut n, m);
        }
        push(out, &format!("{label}:stop_not_proved"), StepKind::Prog, n);
    }
    if !s.foreign {
        stop_server(&mut base);
        failed_after_stop(&mut base, m);
        push(out, label, StepKind::Prog, base);
    }
}

fn recover_unusable_record(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    if !s.booting || s.phase == Phase::Settled {
        return;
    }
    let mut n = s.clone();
    n.hostctl = true;
    n.booting = false;
    halt(&mut n, m);
    if m != Mutation::MutUnusableRecordKeepsFallback {
        n.fallback = NO_FALLBACK;
    } else if n.fallback.backup != Backup::None {
        n.fallback.backup = Backup::Stale;
    }
    push(out, "recover:record_unreadable", StepKind::Prog, n.clone());
    n.review = Review::None;
    n.db = 0;
    n.db = unapplied(&n, n.link, false);
    push(out, "recover:data_volume_changed", StepKind::Prog, n);
}

fn recover(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    recover_unusable_record(s, m, out);
    let mut n = s.clone();
    n.hostctl = true;
    n.booting = false;
    match s.phase {
        Phase::Settled => n.hold = false,
        Phase::Prepared | Phase::Stopping | Phase::BackedUp => cancel(&mut n, m),
        Phase::Starting => {
            if m == Mutation::MutRecoverTreatsStartingAsCancel {
                cancel(&mut n, m);
            } else if m != Mutation::MutConfirmInBootHold || !s.boot_hold {
                attempt_failed(s, "recover", m, out);
                return;
            }
        }
        Phase::Returning => {
            n.probes = 0;
            n.tainted = false;
        }
        Phase::Halted => n.hold = m != Mutation::MutHaltWithoutHold,
    }
    push(out, "recover", StepKind::Prog, n);
}

fn begin(s: &State, kind: Kind, phase: Phase) -> State {
    let mut n = s.clone();
    n.actions += 1;
    n.kind = kind;
    n.phase = phase;
    n.from_halted = s.phase == Phase::Halted;
    n.origin = s.link;
    n.returns = 0;
    n.finish = Finish::None;
    n.verified = false;
    n.probes = 0;
    n.tainted = false;
    n
}

fn human_steps(s: &State, m: Mutation, b: Bounds, out: &mut Vec<Step<State>>) {
    let ended = matches!(s.phase, Phase::Settled | Phase::Halted);
    if !s.hostctl || s.booting || s.cancelling || !ended {
        return;
    }
    if s.actions >= b.actions || s.run_active {
        return;
    }
    let halted = s.phase == Phase::Halted;
    if !s.boot_hold {
        for target in 2..=NEWEST {
            let newer = target > s.link || (halted && target == s.link);
            if !newer && m != Mutation::MutDeployOlderRelease {
                continue;
            }
            let seen = s.changes[target as usize];
            let options: &[Change] = if seen == Change::Unset {
                &[Change::None, Change::Declared, Change::Undeclared]
            } else {
                std::slice::from_ref(&seen)
            };
            for change in options {
                let mut n = begin(s, Kind::Deploy, Phase::Prepared);
                n.target = target;
                n.changes[target as usize] = *change;
                if m == Mutation::MutBackupBeforeStop {
                    n.pending = Backup::Current;
                }
                push(
                    out,
                    &format!("deploy(v{target}, {change:?})"),
                    StepKind::Env,
                    n,
                );
            }
        }
    }
    let has_fallback = s.fallback.release != 0 && (halted || s.fallback.release != s.link);
    if !has_fallback || (s.boot_hold && !halted) {
        return;
    }
    let same_db = s.db == s.fallback.db;
    if (same_db || m == Mutation::MutRollbackSkipsDbCheck) && m != Mutation::MutRefuseEveryRollback
    {
        let mut n = begin(s, Kind::Rollback, Phase::Stopping);
        n.hold = true;
        push(out, "rollback", StepKind::Env, n);
    }
    if s.fallback.backup != Backup::None {
        let mut n = begin(s, Kind::RestoreDb, Phase::Stopping);
        n.hold = true;
        push(out, "rollback(--restore-db)", StepKind::Env, n);
    }
}

fn environment_steps(s: &State, m: Mutation, b: Bounds, out: &mut Vec<Step<State>>) {
    let active = !matches!(s.phase, Phase::Settled | Phase::Halted);
    if s.hostctl && s.deaths < MAX_HOSTCTL_DEATHS && active {
        let mut n = s.clone();
        n.deaths += 1;
        n.hostctl = false;
        n.cancelling = false;
        push(out, "hostctl_dies", StepKind::Env, n);
    }
    if s.reboots < b.reboots && s.actions > 0 && !s.booting {
        let mut n = s.clone();
        stop_server(&mut n);
        n.unit_off = false;
        n.reboots += 1;
        n.hostctl = false;
        n.cancelling = false;
        n.booting = true;
        n.boot_hold = true;
        n.foreign = false;
        n.run_active = false;
        push(out, "host_reboots", StepKind::Env, n);
    }
    let deploy_ended = s.hostctl && !active;
    let may_resume = deploy_ended || m == Mutation::MutResumeDuringDeploy;
    if s.boot_hold && !s.booting && may_resume {
        let mut n = s.clone();
        n.boot_hold = false;
        n.review = match s.review {
            _ if s.phase == Phase::Settled => Review::None,
            Review::Pending => Review::Accepted,
            other => other,
        };
        push(out, "human_resumes_host", StepKind::Env, n);
    }
    if !s.run_active && matches!(s.phase, Phase::Prepared | Phase::Stopping) && !s.boot_hold {
        let mut n = s.clone();
        n.run_active = true;
        push(out, "run_starts", StepKind::Env, n);
    }
    if s.run_active && !active {
        let mut n = s.clone();
        n.run_active = false;
        push(out, "run_ends", StepKind::Env, n);
    }
    if !s.foreign && s.procs == 0 && active && !s.boot_hold {
        let mut n = s.clone();
        n.foreign = true;
        push(out, "foreign_process_takes_port", StepKind::Env, n);
    }
    if s.foreign && !active {
        let mut n = s.clone();
        n.foreign = false;
        push(out, "foreign_process_leaves", StepKind::Env, n);
    }
    if s.stuck {
        let mut n = s.clone();
        stop_server(&mut n);
        n.unit_off = s.unit_off;
        push(out, "stuck_server_exits", StepKind::Env, n);
    }
    let running = s.procs != 0 && !s.stuck;
    let opened = s.procs != 0 && unapplied(s, s.procs.trailing_zeros() as u8, true) == 0;
    if running && !s.ready && !s.foreign && opened {
        let mut n = s.clone();
        n.ready = true;
        push(out, "server_becomes_ready", StepKind::Env, n);
    }
    if running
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
    let writes_past_pending = s.pending == Backup::Current && s.procs != 0;
    let writes_past_fallback = s.fallback.backup == Backup::Current
        && s.fallback.release != 0
        && s.fallback.release != s.target
        && s.procs & bit(s.fallback.release) != 0;
    if writes_past_pending || writes_past_fallback {
        let mut n = s.clone();
        if writes_past_pending {
            n.pending = Backup::Stale;
        }
        if writes_past_fallback {
            n.fallback.backup = Backup::Stale;
        }
        push(out, "earlier_release_writes", StepKind::Env, n);
    }
}

fn server_steps(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let held = s.hold && m != Mutation::MutNoHold;
    if !s.booting && !held && !s.unit_off && s.procs == 0 {
        let mut n = s.clone();
        start_server(&mut n);
        push(out, "systemd_starts_selected", StepKind::Prog, n);
    }
    if s.procs != 0 {
        let release = s.procs.trailing_zeros() as u8;
        let added = unapplied(s, release, false);
        if added != 0 {
            let mut n = s.clone();
            n.db |= added;
            push(out, "release_changes_db", StepKind::Prog, n);
        }
    }
}

fn select(s: &State, release: u8, m: Mutation, out: &mut Vec<Step<State>>) -> bool {
    let mut n = s.clone();
    if s.link != release {
        n.link = release;
        push(out, "switch_link", StepKind::Prog, n);
        return true;
    }
    let needs_mode = s.phase == Phase::Returning
        && s.from_halted
        && !s.boot_hold
        && m != Mutation::MutHaltedReturnKeepsMode;
    if s.hold && needs_mode {
        n.boot_hold = true;
        push(out, "write_boot_hold", StepKind::Prog, n);
        return true;
    }
    if s.hold {
        n.hold = false;
        push(out, "release_hold", StepKind::Prog, n);
        return true;
    }
    false
}

fn start_unit(s: &State, m: Mutation, out: &mut Vec<Step<State>>) -> bool {
    if !s.unit_off || m == Mutation::MutForgetStart {
        return false;
    }
    let mut n = s.clone();
    n.unit_off = false;
    if s.procs & !bit(s.link) != 0 {
        n.viol |= V_P1;
    }
    push(out, "start_unit", StepKind::Prog, n);
    true
}

fn own_answer(s: &State) -> bool {
    s.ready && s.procs == bit(s.link) && !s.foreign
}

fn probe_steps(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let own = own_answer(s);
    let mode_allows = !s.boot_hold || m == Mutation::MutConfirmInBootHold;
    let foreign_answer = s.foreign && m == Mutation::MutAcceptForeignAnswer;
    if s.probes < PROBES_TO_CONFIRM && ((own && mode_allows) || foreign_answer) {
        let mut n = s.clone();
        n.probes += 1;
        n.tainted = s.tainted || !own;
        push(out, "probe_ok", StepKind::Prog, n);
    }
    if s.probes == PROBES_TO_CONFIRM && m != Mutation::MutNeverConfirm {
        let mut n = s.clone();
        n.finish = if s.phase == Phase::Returning {
            Finish::RolledBack
        } else {
            if m != Mutation::MutConfirmKeepsBackup {
                n.fallback.backup = Backup::None;
            }
            Finish::Confirmed
        };
        n.phase = Phase::Settled;
        n.verified = true;
        n.probes = 0;
        if s.tainted {
            n.viol |= V_C1;
        }
        if s.boot_hold {
            n.viol |= V_H1;
        }
        push(out, "confirm", StepKind::Prog, n);
    }
    attempt_failed(s, "deadline_or_failure", m, out);
}

fn stopping_steps(s: &State, m: Mutation, out: &mut Vec<Step<State>>) {
    let mut n = s.clone();
    let may_hang = s.procs != 0 && s.stop_failures < MAX_STOP_FAILURES;
    if s.foreign || may_hang {
        let mut unproved = s.clone();
        stop_unproved(&mut unproved, may_hang);
        cancel(&mut unproved, m);
        push(out, "stop_not_proved", StepKind::Prog, unproved);
        if s.foreign {
            return;
        }
    }
    if s.procs != 0 && m != Mutation::MutSkipStopWait {
        stop_server(&mut n);
        push(out, "server_stopped", StepKind::Prog, n);
        return;
    }
    n.unit_off = true;
    if s.run_active && m != Mutation::MutSkipRunRecheck {
        cancel(&mut n, m);
        push(out, "run_found_after_stop", StepKind::Prog, n);
        return;
    }
    if s.run_active {
        n.viol |= V_W1;
    }
    if s.kind == Kind::Deploy {
        n.phase = Phase::BackedUp;
        if m != Mutation::MutSkipBackup && m != Mutation::MutBackupBeforeStop {
            n.pending = Backup::Current;
        }
        push(out, "backup_verified", StepKind::Prog, n);
        return;
    }
    let same_db = s.db == s.fallback.db;
    let restoring = s.kind == Kind::RestoreDb && s.review != Review::Pending;
    if restoring && m == Mutation::MutReturningBeforeRestore {
        n.phase = Phase::Returning;
        push(out, "record_returning_before_restore", StepKind::Prog, n);
    } else if restoring && !s.boot_hold && m != Mutation::MutBootHoldAfterRestore {
        n.boot_hold = true;
        push(out, "write_boot_hold", StepKind::Prog, n);
    } else if restoring {
        replace_db(&mut n);
        push(out, "restore_db", StepKind::Prog, n);
    } else if s.kind == Kind::RestoreDb && !s.boot_hold && m == Mutation::MutBootHoldAfterRestore {
        n.boot_hold = true;
        push(out, "write_boot_hold", StepKind::Prog, n);
    } else if same_db
        || matches!(
            m,
            Mutation::MutRollbackSkipsDbCheck | Mutation::MutRollbackChecksDbBeforeStop
        )
    {
        record_returning(&mut n, m);
        push(out, "record_returning", StepKind::Prog, n);
    } else {
        cancel(&mut n, m);
        push(out, "db_changed_before_stop", StepKind::Prog, n);
    }
}

fn record_fallback(n: &mut State, m: Mutation) {
    let taken = Fallback {
        release: n.link,
        db: n.db,
        backup: n.pending,
    };
    n.pending = Backup::None;
    let earlier = n.fallback;
    let open_attempt = earlier.backup != Backup::None;
    match m {
        Mutation::MutFixRefreshesChangedDb if open_attempt => n.fallback.db = n.db,
        Mutation::MutFallbackNotUpdated if earlier.release != 0 => {}
        _ if open_attempt => {}
        _ => n.fallback = taken,
    }
    if m == Mutation::MutFallbackKeepsOldRelease && earlier.release != 0 {
        n.fallback.release = earlier.release;
    }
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
            recover(s, m, out);
        }
        return;
    }
    if s.cancelling {
        if start_unit(s, m, out) {
            return;
        }
        let mut n = s.clone();
        n.cancelling = false;
        n.phase = Phase::Settled;
        n.finish = Finish::Cancelled;
        let answered = own_answer(s) && !s.boot_hold;
        if answered {
            let mut verified = n.clone();
            verified.verified = true;
            push(out, "record_cancelled", StepKind::Prog, verified);
        }
        if m == Mutation::MutCancelAlwaysVerified {
            n.verified = true;
            if !answered {
                n.viol |= V_C1;
            }
        }
        push(out, "record_cancelled_unverified", StepKind::Prog, n);
        return;
    }
    let mut n = s.clone();
    match s.phase {
        Phase::Settled | Phase::Halted => {}
        Phase::Prepared => {
            n.phase = Phase::Stopping;
            n.hold = true;
            push(out, "record_stopping_and_hold", StepKind::Prog, n);
        }
        Phase::Stopping => stopping_steps(s, m, out),
        Phase::BackedUp => {
            if m == Mutation::MutStartBeforeIntent && s.link != s.target {
                n.link = s.target;
                n.hold = false;
                n.unit_off = false;
                push(out, "start_without_intent", StepKind::Prog, n);
            } else {
                record_fallback(&mut n, m);
                n.phase = Phase::Starting;
                push(out, "record_starting", StepKind::Prog, n);
            }
        }
        Phase::Starting => {
            if !select(s, s.target, m, out) && !start_unit(s, m, out) {
                probe_steps(s, m, out);
            }
        }
        Phase::Returning => {
            let first_try = s.deaths == 0 && s.reboots == 0;
            if m == Mutation::MutReturningBeforeRestore
                && s.kind == Kind::RestoreDb
                && s.db != s.fallback.db
                && first_try
            {
                n.boot_hold = true;
                replace_db(&mut n);
                push(out, "restore_db", StepKind::Prog, n);
            } else if select(s, s.fallback.release, m, out) || start_unit(s, m, out) {
            } else if s.boot_hold {
                n.phase = Phase::Settled;
                n.finish = Finish::RolledBack;
                push(out, "record_unverified_return", StepKind::Prog, n);
            } else {
                probe_steps(s, m, out);
            }
        }
    }
}

fn transitions(s: &State, ctx: &(Mutation, Bounds)) -> Vec<Step<State>> {
    let mut out = Vec::new();
    let (m, b) = *ctx;
    human_steps(s, m, b, &mut out);
    environment_steps(s, m, b, &mut out);
    server_steps(s, m, &mut out);
    hostctl_steps(s, m, &mut out);
    out
}

fn sinks(s: &State) -> Vec<&'static str> {
    let ended = matches!(s.phase, Phase::Settled | Phase::Halted) && s.hostctl;
    let mut out = Vec::new();
    if !ended {
        out.push(L1);
    }
    if s.phase == Phase::Settled && s.procs != bit(s.link) {
        out.push(L2);
    }
    out
}

type Reach = (&'static str, fn(&State) -> bool);

fn reachable() -> Vec<Reach> {
    vec![
        ("confirmed_without_db_change", |s| {
            s.finish == Finish::Confirmed && s.db == 0
        }),
        ("confirmed_with_db_change", |s| {
            s.finish == Finish::Confirmed && s.db & bit(s.target) != 0
        }),
        ("automatic_return_verified", |s| {
            s.finish == Finish::RolledBack && s.kind == Kind::Deploy && s.verified
        }),
        ("automatic_return_after_reboot_unverified", |s| {
            s.finish == Finish::RolledBack && s.kind == Kind::Deploy && !s.verified
        }),
        ("automatic_return_to_second_release", |s| {
            s.finish == Finish::RolledBack && s.kind == Kind::Deploy && s.link == 2
        }),
        ("automatic_return_after_failed_fix", |s| {
            s.finish == Finish::RolledBack && s.kind == Kind::Deploy && s.from_halted
        }),
        ("halted_on_declared_migration_not_applied", |s| {
            s.phase == Phase::Halted
                && s.kind == Kind::Deploy
                && s.changes[s.target as usize] == Change::Declared
                && s.db == s.fallback.db
                && s.returns == 0
                && s.link == s.target
                && !s.stuck
                && !s.from_halted
        }),
        ("halted_on_undeclared_db_change", |s| {
            s.phase == Phase::Halted
                && s.changes[s.target as usize] == Change::Undeclared
                && s.db != s.fallback.db
        }),
        ("halted_after_failed_return", |s| {
            s.phase == Phase::Halted && s.returns == 1
        }),
        ("halted_because_stop_was_not_proved", |s| {
            s.phase == Phase::Halted && s.stuck && s.procs != 0
        }),
        ("cancelled_and_earlier_release_runs", |s| {
            s.finish == Finish::Cancelled && s.verified && s.procs == bit(1)
        }),
        ("cancelled_because_stop_was_not_proved", |s| {
            s.finish == Finish::Cancelled && s.stuck && s.procs == bit(s.link)
        }),
        ("cancelled_unverified_while_port_is_taken", |s| {
            s.finish == Finish::Cancelled && !s.verified && s.foreign
        }),
        ("cancelled_because_a_run_started", |s| {
            s.finish == Finish::Cancelled && s.run_active && s.deaths == 0 && s.reboots == 0
        }),
        ("cancelled_fix_stays_halted", |s| {
            s.phase == Phase::Halted && s.kind == Kind::Deploy && s.from_halted
        }),
        ("confirmed_fix_after_halt", |s| {
            s.finish == Finish::Confirmed && s.from_halted
        }),
        ("rollback_from_confirmed", |s| {
            s.finish == Finish::RolledBack
                && s.kind == Kind::Rollback
                && s.verified
                && !s.from_halted
        }),
        ("rollback_from_halted", |s| {
            s.finish == Finish::RolledBack && s.kind == Kind::Rollback && s.from_halted
        }),
        ("rollback_refused_after_late_db_change", |s| {
            s.finish == Finish::Cancelled && s.kind == Kind::Rollback && s.db != s.fallback.db
        }),
        ("failed_rollback_halts", |s| {
            s.phase == Phase::Halted && s.kind == Kind::Rollback && s.link == s.fallback.release
        }),
        ("restore_runs_earlier_release_in_boot_hold", |s| {
            s.kind == Kind::RestoreDb
                && s.finish == Finish::RolledBack
                && s.boot_hold
                && s.procs == bit(s.fallback.release)
        }),
        ("confirmed_fix_after_unusable_record", |s| {
            s.finish == Finish::Confirmed && s.from_halted && s.fallback.release == s.link
        }),
        ("interrupted_restore_then_rollback", |s| {
            s.kind == Kind::Rollback && s.finish == Finish::RolledBack && s.review == Review::Opened
        }),
    ]
}

fn run(m: Mutation, bounds: Bounds) -> ExploreResult<State> {
    let no_class: Option<fn(&State) -> &'static str> = None;
    let no_terminal: Option<fn(&State) -> bool> = None;
    explore(
        init_state(),
        &(m, bounds),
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

fn check_design(label: &str, bounds: Bounds) -> ExploreResult<State> {
    let res = run(Mutation::None, bounds);
    for name in res.viol.keys().chain(res.bad.keys()) {
        println!("설계 반례: {name}");
        print_trace(&res, name);
    }
    assert!(res.viol.is_empty() && res.bad.is_empty(), "design fails");
    assert!(res.cycle.is_none(), "design has a progress cycle");
    println!(
        "서버 판 배치와 자동 복귀 모델 #2575 ({label})  상태 {}  전이 {}  반례 0  순환 0",
        res.states, res.transitions
    );
    res
}

fn main() {
    let trace = std::env::args().any(|a| a == "--trace");
    check_design("재부팅 2회", TWO_REBOOTS);
    let base = check_design("사람의 조작 3회", LONG_HISTORY);
    let lost = missing(&base);
    assert!(lost.is_empty(), "unreachable: {lost:?}");
    for (name, _) in reachable() {
        println!("  도달 {name}");
    }
    println!("도달 가능성: {0} / {0}", reachable().len());

    let unsafe_mutations = [
        (Mutation::MutRollbackSkipsDbCheck, D1),
        (Mutation::MutRollbackChecksDbBeforeStop, D1),
        (Mutation::MutFallbackKeepsOldRelease, D1),
        (Mutation::MutFixRefreshesChangedDb, D1),
        (Mutation::MutDeployOlderRelease, D1),
        (Mutation::MutReturningBeforeRestore, D1),
        (Mutation::MutFallbackNotUpdated, R2),
        (Mutation::MutReturnTwice, R1),
        (Mutation::MutIgnoreSchemaDiff, M1),
        (Mutation::MutIgnoreMigrationList, M1),
        (Mutation::MutSkipStopWait, P1),
        (Mutation::MutTrustUnprovedStop, P1),
        (Mutation::MutStartBeforeIntent, S1),
        (Mutation::MutRecoverTreatsStartingAsCancel, S1),
        (Mutation::MutCancelFromHaltedStarts, S1),
        (Mutation::MutNoHold, S1),
        (Mutation::MutHaltWithoutHold, S1),
        (Mutation::MutAutoRestoreDb, K1),
        (Mutation::MutCountAcrossRestarts, C1),
        (Mutation::MutAcceptForeignAnswer, C1),
        (Mutation::MutCancelAlwaysVerified, C1),
        (Mutation::MutConfirmInBootHold, H1),
        (Mutation::MutBootHoldAfterRestore, H2),
        (Mutation::MutHaltedReturnKeepsMode, H2),
        (Mutation::MutResumeDuringDeploy, H2),
        (Mutation::MutSkipRunRecheck, W1),
        (Mutation::MutSkipBackup, B1),
        (Mutation::MutBackupBeforeStop, B2),
        (Mutation::MutReturnKeepsBackup, B2),
        (Mutation::MutUnusableRecordKeepsFallback, B2),
        (Mutation::MutConfirmKeepsBackup, B3),
        (Mutation::MutNoRecover, L1),
        (Mutation::MutForgetStart, L2),
    ];
    for (mutation, expected) in unsafe_mutations {
        let bounds = match mutation {
            Mutation::MutFallbackKeepsOldRelease
            | Mutation::MutBootHoldAfterRestore
            | Mutation::MutHaltedReturnKeepsMode => LONG_HISTORY,
            _ => SHORT,
        };
        let res = run(mutation, bounds);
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
        (Mutation::MutRefuseEveryRollback, "rollback_from_confirmed"),
    ];
    for (mutation, expected) in blocking_mutations {
        let lost = missing(&run(mutation, SHORT));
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
