use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use af_sandbox::cgroup::Root as CgroupRoot;
use af_sandbox::supervise::start_time_of;
use rustix::fs::{AtFlags, FlockOperation, Mode, OFlags, flock, fstat, open, openat, unlinkat};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Outcome;
use crate::board::{self, GenesisProbe};
use crate::control;
use crate::principal;
use crate::reconcile;
use crate::registry::{self, EffectiveHold, GlobalHoldState};
use crate::runsel;
use crate::scope;
use crate::seams;

pub const HOLD_GUARD_LOCK: &str = "hold-guard.lock";
pub const HOLD_GUARD_PID: &str = "hold-guard.pid";

const PER_REPO_BUDGET: Duration = Duration::from_secs(10);
const DRAIN_LOCK_WAIT: Duration = Duration::from_secs(5);
const GUARD_INTERVAL: Duration = Duration::from_secs(2);
const GUARD_TTL: Duration = Duration::from_secs(120);
const HOLD_LOCK_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlobalHoldOpts {
    pub pause: bool,
    pub cancel: bool,
    pub clear: bool,
}

pub fn cancel_covers(desired: &str) -> bool {
    !seams::disabled("hold_obligation")
        && match desired {
            "live" | "held" => true,
            "paused" => !seams::disabled("obligation_paused"),
            _ => false,
        }
}

pub fn effective_hold_for_control(
    common: &Path,
) -> Result<Option<EffectiveHold>, control::ControlError> {
    let repo_hold = control::check_held(common)?;
    let global = registry::read_global_hold_for_repo(common)
        .map_err(|(msg, _)| control::ControlError::Io(io::Error::other(msg)))?
        .map(|(_, st)| st);
    Ok(registry::combine_holds(
        repo_hold.as_ref().map(|h| (h.mode.as_str(), h.r#gen)),
        global.as_ref(),
    ))
}

pub fn effective_hold_as_hold_set(common: &Path) -> Option<control::HoldSet> {
    effective_hold_for_control(common)
        .ok()
        .flatten()
        .map(|eff| control::HoldSet {
            r#gen: eff.r#gen,
            mode: eff.mode,
            by: "human".to_owned(),
        })
}

#[derive(Serialize, Deserialize, Debug)]
struct HoldGuardPid {
    schema: u32,
    pid: u32,
    start_time: Option<u64>,
}

fn open_state_dirfd(state_root: &Path, create: bool) -> io::Result<OwnedFd> {
    if create {
        fs::create_dir_all(state_root)?;
    }
    open(
        state_root,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)
}

fn open_guard_lock(dir_fd: &OwnedFd) -> io::Result<OwnedFd> {
    let fd = openat(
        dir_fd,
        HOLD_GUARD_LOCK,
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(io::Error::from)?;
    let st = fstat(&fd).map_err(io::Error::from)?;
    if (st.st_mode & 0o170000) != 0o100000 {
        return Err(io::Error::other("hold-guard.lock is not a regular file"));
    }
    Ok(fd)
}

fn guard_lock_is_held(state_root: &Path) -> bool {
    let Ok(dir_fd) = open_state_dirfd(state_root, false) else {
        return false;
    };
    let Ok(fd) = openat(
        &dir_fd,
        HOLD_GUARD_LOCK,
        OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    match flock(&fd, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => {
            let _ = flock(&fd, FlockOperation::Unlock);
            false
        }
        Err(_) => true,
    }
}

fn write_guard_pid(state_root: &Path) -> io::Result<()> {
    let pid = std::process::id();
    let rec = HoldGuardPid {
        schema: 1,
        pid,
        start_time: start_time_of(pid),
    };
    let bytes = serde_json::to_vec(&rec).map_err(io::Error::other)?;
    let tmp = state_root.join(format!("{HOLD_GUARD_PID}.tmp.{pid}"));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, state_root.join(HOLD_GUARD_PID))?;
    Ok(())
}

fn valid_live_guard_present(state_root: &Path) -> bool {
    if !guard_lock_is_held(state_root) {
        return false;
    }
    let pid_path = state_root.join(HOLD_GUARD_PID);
    let Ok(bytes) = fs::read(&pid_path) else {
        return true;
    };
    let Ok(rec) = serde_json::from_slice::<HoldGuardPid>(&bytes) else {
        return true;
    };
    let Some(live_start) = start_time_of(rec.pid) else {
        return false;
    };
    rec.start_time.is_none_or(|st| st == live_start)
}

#[cfg(target_os = "linux")]
fn arm_global_timer_platform(state_root: &Path, deadline: Instant) -> bool {
    arm_global_timer_linux(state_root, deadline)
}

#[cfg(not(target_os = "linux"))]
fn arm_global_timer_platform(_state_root: &Path, _deadline: Instant) -> bool {
    false
}

pub fn arm_global_timer(state_root: &Path, deadline: Instant) -> bool {
    if seams::disabled("timer") {
        return false;
    }
    arm_global_timer_platform(state_root, deadline)
}

#[cfg(target_os = "linux")]
fn arm_global_timer_linux(state_root: &Path, deadline: Instant) -> bool {
    if !control::systemd_user_timer_available() || Instant::now() >= deadline {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let abs_exe = fs::canonicalize(&exe).unwrap_or(exe);
    let unit = "afdesk-reconcile-global";
    let _ = run_bounded_cmd(
        {
            let mut c = Command::new("systemctl");
            c.args(["--user", "stop", &format!("{unit}.timer")]);
            c
        },
        deadline.min(Instant::now() + Duration::from_secs(1)),
    );
    let _ = run_bounded_cmd(
        {
            let mut c = Command::new("systemctl");
            c.args(["--user", "reset-failed", &format!("{unit}.service")]);
            c
        },
        deadline.min(Instant::now() + Duration::from_secs(1)),
    );
    let mut cmd = Command::new("systemd-run");
    cmd.args([
        "--user",
        "--on-active=30s",
        "--timer-property=AccuracySec=1s",
        "--collect",
        &format!("--unit={unit}"),
        &format!("--setenv=AGENT_FLOW_STATE_ROOT={}", state_root.display()),
    ]);
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        cmd.arg(format!("--setenv=HOME={home}"));
    }
    cmd.arg("--")
        .arg(abs_exe)
        .args(["reconcile", "--all", "--rearm"]);
    run_bounded_cmd(cmd, deadline)
}

#[cfg(target_os = "linux")]
fn run_bounded_cmd(mut cmd: Command, deadline: Instant) -> bool {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let now = Instant::now();
    if now >= deadline {
        return false;
    }
    let wait_dl = deadline.min(now + Duration::from_secs(2));
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return st.success(),
            Ok(None) => {
                let remaining = wait_dl.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                std::thread::sleep(remaining.min(Duration::from_millis(15)));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

pub fn ensure_global_hold_guard(state_root: &Path) -> bool {
    if seams::disabled("global_guard") {
        return false;
    }
    if valid_live_guard_present(state_root) {
        return true;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let abs_exe = fs::canonicalize(&exe).unwrap_or(exe);
    let mut cmd = Command::new(abs_exe);
    cmd.args(["reconcile", "--all", "--internal-hold-guard"])
        .env("AGENT_FLOW_STATE_ROOT", state_root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut env_pairs = Vec::new();
    for key in [
        "PATH",
        "HOME",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
    ] {
        if let Ok(val) = std::env::var(key) {
            env_pairs.push((key, val));
        }
    }
    #[cfg(feature = "test-seams")]
    for key in [
        "AF_TEST_DISABLE",
        "AF_TEST_FAULT_LOG",
        "AF_TEST_LOCK_DEADLINE_S",
    ] {
        if let Ok(val) = std::env::var(key) {
            env_pairs.push((key, val));
        }
    }
    for (k, v) in env_pairs {
        cmd.env(k, v);
    }
    let Ok(_child) = af_sandbox::spawn_detached(&mut cmd) else {
        return false;
    };
    let wait_until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < wait_until {
        if guard_lock_is_held(state_root) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    guard_lock_is_held(state_root)
}

fn repo_run_ids(common: &Path, deadline: Option<Instant>) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(common.join("agent-flow").join("runs")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut runs = BTreeSet::new();
    for entry in entries {
        if deadline.is_some_and(|dl| Instant::now() >= dl) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "run enumeration deadline elapsed",
            ));
        }
        let entry = entry?;
        if let Some(name) = entry.file_name().to_str()
            && runsel::is_uuidv7(name)
        {
            runs.insert(name.to_owned());
        }
    }
    Ok(runs.into_iter().collect())
}

fn run_needs_global_cancel(common: &Path, run: &str) -> Result<bool, String> {
    match scope::aborted_marker_for_recovery(common, run) {
        Ok(scope::AbortedMarker::Valid) => return Ok(false),
        Ok(_) => {}
        Err(e) => return Err(format!("run {run} aborted.json is invalid: {e}")),
    }
    match board::probe_genesis_ro(common, run) {
        GenesisProbe::Absent => Ok(false),
        GenesisProbe::Unreadable => Err(format!("run {run} genesis is unreadable")),
        GenesisProbe::Present => match board::run_desired_ro(common, run) {
            "unknown" => Err(format!("run {run} state is unknown")),
            desired => Ok(cancel_covers(desired)),
        },
    }
}

pub(crate) fn publish_global_cancel_obligation_for_repo(
    common: &Path,
    run: &str,
    generation: u64,
    deadline: Instant,
) -> Result<crate::hold::CancelObligation, String> {
    let published = scope::publish_abort_intent_if(
        common,
        run,
        af_core::record::AbortCause::Hold,
        Some("human"),
        Some(deadline),
        || {
            if !run_needs_global_cancel(common, run).map_err(io::Error::other)? {
                return Ok(false);
            }
            let global = registry::read_global_hold_for_repo(common)
                .map_err(|(m, _)| io::Error::other(m))?;
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "hold deadline elapsed",
                ));
            }
            Ok(global.is_some_and(|(_, st)| {
                st.active
                    .as_ref()
                    .is_some_and(|h| h.mode == "cancel" && h.r#gen == generation)
            }))
        },
    )
    .map_err(|e| format!("{e}"))?;
    let Some(published) = published else {
        return Ok(crate::hold::CancelObligation::NotApplicable);
    };
    if let Some(err) = published.post_publish_err {
        return Err(err);
    }
    Ok(crate::hold::CancelObligation::Published {
        durable: published.durable,
    })
}

pub fn publish_global_cancel_obligation(
    common: &Path,
    run: &str,
    state_root: &Path,
    generation: u64,
    deadline: Instant,
) -> Result<bool, String> {
    let published = scope::publish_abort_intent_if(
        common,
        run,
        af_core::record::AbortCause::Hold,
        Some("human"),
        Some(deadline),
        || {
            if !run_needs_global_cancel(common, run).map_err(io::Error::other)? {
                return Ok(false);
            }
            let state =
                registry::read_global_hold(state_root).map_err(|(m, _)| io::Error::other(m))?;
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "hold deadline elapsed",
                ));
            }
            Ok(state
                .active
                .as_ref()
                .is_some_and(|h| h.mode == "cancel" && h.r#gen == generation))
        },
    )
    .map_err(|e| format!("{e}"))?;
    let Some(published) = published else {
        return Ok(false);
    };
    if let Some(err) = published.post_publish_err {
        return Err(err);
    }
    Ok(published.durable)
}

fn reconcile_repo_for_global_hold(
    leader: &Path,
    common: &Path,
    state_root: &Path,
    mode: &str,
    generation: u64,
    repo_deadline: Instant,
    done_out: &mut Vec<String>,
) -> Vec<Value> {
    let mut pending = Vec::new();
    let runs = match repo_run_ids(common, Some(repo_deadline)) {
        Ok(runs) => runs,
        Err(e) => {
            pending.push(json!({"what": "runs", "why": format!("{e}")}));
            return pending;
        }
    };
    for run in runs {
        if Instant::now() >= repo_deadline {
            pending.push(json!({"run": run, "what": "reconcile", "why": "timeout"}));
            break;
        }
        if board::probe_genesis_ro(common, &run) == GenesisProbe::Absent {
            continue;
        }
        if mode == "cancel"
            && let Err(why) = publish_global_cancel_obligation(
                common,
                &run,
                state_root,
                generation,
                repo_deadline,
            )
        {
            pending.push(json!({"run": run, "what": "cancel_obligation", "why": why}));
        }
        let mut run_pending = Vec::new();
        reconcile::reconcile_one_run(
            leader,
            common,
            &run,
            false,
            repo_deadline,
            false,
            done_out,
            &mut run_pending,
        );
        for mut item in run_pending {
            item["run"] = json!(run);
            pending.push(item);
        }
    }
    pending
}

fn drain_registered_repos(
    state_root: &Path,
    generation: u64,
    deadline: Instant,
) -> (bool, Vec<Value>) {
    let mut pending = Vec::new();
    if !seams::disabled("hold_drain") {
        let registrations = match registry::resolve_registrations_for_reconcile(state_root) {
            Ok(regs) => regs,
            Err((why, _)) => {
                pending.push(json!({"what": "drain", "why": why}));
                return (false, pending);
            }
        };
        for (project_id, reg) in registrations {
            if Instant::now() >= deadline {
                pending.push(json!({
                    "project": project_id,
                    "what": "drain",
                    "why": "timeout",
                }));
                continue;
            }
            let common = match reg {
                Ok(Some(c)) => c,
                Ok(None) => continue,
                Err((why, _)) => {
                    pending.push(json!({
                        "project": project_id,
                        "what": "drain",
                        "why": why,
                    }));
                    continue;
                }
            };
            let wait = seams::lock_deadline(DRAIN_LOCK_WAIT);
            let kill_budget = if seams::disabled("lock_evidence") {
                Duration::ZERO
            } else {
                wait
            };
            let lock_dl = deadline.min(Instant::now() + wait + kill_budget);
            match control::TimedLock::acquire_until(
                &control::control_lock_path(&common),
                "hold-global-drain",
                lock_dl,
                control::HolderKillPolicy::IfStoppedOrAge(wait),
            ) {
                Ok(lock) => drop(lock),
                Err(err) => {
                    pending.push(json!({
                        "project": project_id,
                        "what": "drain",
                        "why": format!("{err}"),
                    }));
                }
            }
        }
    }
    if !pending.is_empty() {
        return (false, pending);
    }
    let lock_dl = deadline.min(Instant::now() + seams::lock_deadline(HOLD_LOCK_WAIT));
    let lock = match registry::acquire_global_lock_until(
        state_root,
        "hold-global-drained",
        lock_dl,
        control::HolderKillPolicy::AfterOwnerAge,
    ) {
        Ok(lock) => lock,
        Err((why, _)) => {
            pending.push(json!({"what": "hold_drained", "why": why}));
            return (false, pending);
        }
    };
    let state = match registry::read_global_hold(state_root) {
        Ok(st) => st,
        Err((why, _)) => {
            pending.push(json!({"what": "hold_drained", "why": why}));
            return (false, pending);
        }
    };
    if state
        .active
        .as_ref()
        .is_some_and(|h| h.r#gen == generation && state.drained_gen != Some(generation))
        && let Err((why, _)) = registry::append_global_record_under_lock(
            state_root,
            &lock,
            "hold.drained",
            json!({"gen": generation}),
        )
    {
        pending.push(json!({"what": "hold_drained", "why": why}));
        return (false, pending);
    }
    drop(lock);
    if let Err((why, _)) = seams::fault("hold.drained") {
        pending.push(json!({"what": "hold_drained", "why": why}));
        return (false, pending);
    }
    (true, pending)
}

fn check_repo_cancel_fulfilled(common: &Path, deadline: Instant) -> Result<(), (String, u8)> {
    let runs =
        repo_run_ids(common, Some(deadline)).map_err(|e| (format!("cannot list runs: {e}"), 1))?;
    for run in runs {
        if Instant::now() >= deadline {
            return Err(("hold deadline elapsed".to_owned(), 1));
        }
        match scope::valid_aborted_marker(common, &run) {
            Ok(true) => {
                scope::sync_run_dir(common, &run).map_err(|e| {
                    (
                        format!("hold_unfulfilled: run {run} aborted marker not durable: {e}"),
                        2,
                    )
                })?;
                continue;
            }
            Ok(false) => {}
            Err(e)
                if e.kind() == io::ErrorKind::InvalidData
                    && board::run_desired_ro(common, &run) == "done" => {}
            Err(e) => {
                return Err((
                    format!("hold_unfulfilled: run {run} invalid aborted.json: {e}"),
                    2,
                ));
            }
        }
        match board::probe_genesis_ro(common, &run) {
            GenesisProbe::Absent => continue,
            GenesisProbe::Unreadable => {
                return Err((
                    format!("hold_unfulfilled: run {run} genesis is unreadable"),
                    2,
                ));
            }
            GenesisProbe::Present => {}
        }
        let desired = board::run_desired_ro(common, &run);
        if desired == "unknown" {
            return Err((format!("hold_unfulfilled: run {run} state is unknown"), 2));
        }
        if cancel_covers(desired) {
            return Err((
                format!("hold_unfulfilled: run {run} has no abort intent"),
                2,
            ));
        }
        let ended_in_ledger = control::read_run_ledger_checked(common, &run)
            .ok()
            .flatten()
            .is_some_and(|bytes| {
                let read = af_core::ledger::read(&bytes, &run);
                read.error.is_none() && runsel::ended(&read.ledger.records)
            });
        if ended_in_ledger {
            scope::sync_run_dir(common, &run).map_err(|e| {
                (
                    format!("hold_unfulfilled: run {run} dir fsync failed: {e}"),
                    2,
                )
            })?;
        } else if desired == "aborted" {
            let sync_dl = deadline.min(Instant::now() + crate::store::COMMIT_GATE_TIMEOUT);
            match scope::ensure_abort_intent_durable(common, &run, Some(sync_dl)) {
                Ok(true) => {}
                Ok(false) => {
                    return Err((
                        format!("hold_unfulfilled: run {run} has no abort intent"),
                        2,
                    ));
                }
                Err(e) => {
                    return Err((
                        format!("hold_unfulfilled: run {run} abort intent not durable: {e}"),
                        2,
                    ));
                }
            }
        }
    }
    Ok(())
}

fn global_hold_needs_work(state_root: &Path, state: &GlobalHoldState) -> bool {
    let Some(active) = &state.active else {
        return false;
    };
    if !state.is_drained() {
        return true;
    }
    if !crate::roles::global_board_roles_ro(state_root).is_empty() {
        return true;
    }
    let Ok(regs) = registry::resolve_registrations_for_reconcile(state_root) else {
        return true;
    };
    let dl = Instant::now() + Duration::from_secs(2);
    for (_, reg) in regs {
        let Ok(Some(common)) = reg else {
            continue;
        };
        if !crate::roles::board_roles_for_repo_ro(&common).is_empty() {
            return true;
        }
        if active.mode == "cancel" && check_repo_cancel_fulfilled(&common, dl).is_err() {
            return true;
        }
        if let Ok(runs) = repo_run_ids(&common, Some(dl)) {
            for run in runs {
                if let scope::RunScopeLookup::Active { scope: sc, .. } =
                    scope::lookup_run_scope(&common, &run)
                    && matches!(sc.populated(), Ok(true))
                {
                    return true;
                }
            }
        }
    }
    false
}

pub fn maybe_spawn_guard_for_repo(common: &Path) {
    if seams::disabled("global_guard") {
        return;
    }
    let Ok(Some((state_root, state))) = registry::read_global_hold_for_repo(common) else {
        return;
    };
    if state.is_held() && global_hold_needs_work(&state_root, &state) {
        let _ = ensure_global_hold_guard(&state_root);
    }
}

fn fulfill_global_hold_pass(
    state_root: &Path,
    mode: &str,
    generation: u64,
    deadline: Instant,
    done_out: &mut Vec<String>,
) -> Vec<Value> {
    let mut pending = Vec::new();
    let registrations = match registry::resolve_registrations_for_reconcile(state_root) {
        Ok(regs) => regs,
        Err((why, _)) => {
            pending.push(json!({"what": "global_control_ledger", "why": why}));
            return pending;
        }
    };
    for (project_id, reg) in registrations {
        let repo_dl = deadline.min(Instant::now() + PER_REPO_BUDGET);
        match reg {
            Ok(Some(common)) => {
                let leader =
                    af_install::target::leader_of(&common).unwrap_or_else(|| common.clone());
                let repo_pending = reconcile_repo_for_global_hold(
                    &leader, &common, state_root, mode, generation, repo_dl, done_out,
                );
                for mut item in repo_pending {
                    item["project"] = json!(project_id);
                    pending.push(item);
                }
            }
            Ok(None) => {}
            Err((why, _)) => {
                pending.push(json!({
                    "project": project_id,
                    "what": "project_registration",
                    "why": why,
                }));
            }
        }
    }
    crate::roles::end_all_role_scopes_for_global_hold(
        state_root,
        deadline.min(Instant::now() + PER_REPO_BUDGET),
        done_out,
        &mut pending,
    );
    pending
}

pub fn reconcile_global_hold_in_state_root(
    state_root: &Path,
    dl: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    let state = match registry::read_global_hold(state_root) {
        Ok(st) => st,
        Err((why, _)) => {
            pending_out.push(json!({"what": "global_hold", "why": why}));
            return;
        }
    };
    let Some(active) = state.active.clone() else {
        return;
    };
    let first_pending =
        fulfill_global_hold_pass(state_root, &active.mode, active.r#gen, dl, done_out);
    let mut drain_pending = Vec::new();
    let mut drained = state.is_drained();
    if !drained {
        let (ok, dp) = drain_registered_repos(state_root, active.r#gen, dl);
        drained = ok;
        drain_pending = dp;
    }
    let second_pending = if drained {
        fulfill_global_hold_pass(state_root, &active.mode, active.r#gen, dl, done_out)
    } else {
        first_pending
    };
    pending_out.extend(drain_pending);
    pending_out.extend(second_pending);
    if !pending_out.is_empty() || !drained {
        let _ = ensure_global_hold_guard(state_root);
    }
}

pub fn run_internal_hold_guard(state_root: &Path) -> Outcome {
    let dir_fd =
        open_state_dirfd(state_root, true).map_err(|e| (format!("hold guard dir: {e}"), 1))?;
    let lock_fd = open_guard_lock(&dir_fd).map_err(|e| (format!("hold guard lock: {e}"), 1))?;
    if flock(&lock_fd, FlockOperation::NonBlockingLockExclusive).is_err() {
        return Ok((crate::line(&json!({"hold_guard": "already_running"})), 0));
    }
    let _ = write_guard_pid(state_root);
    let started = Instant::now();
    let mut timed_out = false;
    loop {
        let state = match registry::read_global_hold(state_root) {
            Ok(st) => st,
            Err(_) => {
                std::thread::sleep(GUARD_INTERVAL);
                if started.elapsed() >= GUARD_TTL {
                    timed_out = true;
                    break;
                }
                continue;
            }
        };
        if !state.is_held() {
            break;
        }
        let mut done = Vec::new();
        let mut pending = Vec::new();
        let cycle_dl = Instant::now() + Duration::from_secs(30);
        reconcile_global_hold_in_state_root(state_root, cycle_dl, &mut done, &mut pending);
        let refreshed = registry::read_global_hold(state_root).unwrap_or_default();
        if !refreshed.is_held() || (pending.is_empty() && refreshed.is_drained()) {
            break;
        }
        if started.elapsed() >= GUARD_TTL {
            timed_out = true;
            break;
        }
        std::thread::sleep(GUARD_INTERVAL);
    }
    if timed_out {
        let _ = arm_global_timer(state_root, Instant::now() + Duration::from_secs(5));
    }
    let _ = unlinkat(&dir_fd, HOLD_GUARD_PID, AtFlags::empty());
    drop(lock_fd);
    Ok((
        crate::line(&json!({"hold_guard": if timed_out { "handed_off" } else { "converged" }})),
        0,
    ))
}

fn check_caller_human_outside_scope() -> Result<(), (String, u8)> {
    if std::env::var_os("AF_ROLE").is_some_and(|v| !v.is_empty()) {
        return Err((
            "forbidden_role: global hold is forbidden inside a role scope (CONTRACTS.md §18.1)"
                .to_owned(),
            2,
        ));
    }
    let here_common = crate::lifecycle::here().ok().map(|h| h.common);
    let scope_cls = principal::classify_scope(here_common.as_deref(), None);
    if matches!(
        scope_cls,
        principal::ScopeClass::WorkerLeaf
            | principal::ScopeClass::ControlOrTaskLeaf
            | principal::ScopeClass::StartScope
            | principal::ScopeClass::RoleScope
            | principal::ScopeClass::Error
    ) {
        let code = if scope_cls == principal::ScopeClass::RoleScope {
            "forbidden_role"
        } else {
            "forbidden_in_leaf"
        };
        return Err((
            format!(
                "{code}: global hold is forbidden inside a scope/leaf (CONTRACTS.md §5.3, §18.1)"
            ),
            2,
        ));
    }
    let p = principal::derive_scoped(here_common.as_deref(), None);
    if p != principal::Principal::Human {
        return Err((
            "needs_human: global hold requires a human principal (CONTRACTS.md §5.3)".to_owned(),
            2,
        ));
    }
    Ok(())
}

pub fn run_global_hold(opts: &GlobalHoldOpts) -> Outcome {
    check_caller_human_outside_scope()?;
    let env = af_install::state_root::Env::from_process();
    let state_root =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    if opts.clear {
        return run_global_hold_clear(&state_root);
    }
    let mode = if opts.pause {
        "pause"
    } else if opts.cancel {
        "cancel"
    } else {
        return Err(("invalid_hold_mode".to_owned(), 2));
    };

    let overall_dl = Instant::now() + Duration::from_secs(120);
    let _ = ensure_global_hold_guard(&state_root);
    let _ = arm_global_timer(
        &state_root,
        overall_dl.min(Instant::now() + Duration::from_secs(3)),
    );

    let lock_dl = overall_dl.min(Instant::now() + seams::lock_deadline(HOLD_LOCK_WAIT));
    let lock = registry::acquire_global_lock_until(
        &state_root,
        "hold-global-set",
        lock_dl,
        control::HolderKillPolicy::IfStoppedOrAge(HOLD_LOCK_WAIT),
    )?;
    let state = registry::read_global_hold(&state_root)?;
    let generation = if let Some(active) = &state.active {
        if active.mode == mode {
            drop(lock);
            return Ok((
                crate::line(&json!({
                    "hold": mode,
                    "gen": active.r#gen,
                    "scope": "global",
                    "drained": state.is_drained(),
                    "already": true,
                })),
                0,
            ));
        }
        if active.mode == "cancel" {
            return Err((
                "conflict_state: cannot downgrade cancel hold to pause".to_owned(),
                2,
            ));
        }
        state.latest_gen.checked_add(1).ok_or_else(|| {
            (
                "global control ledger: hold generation exhausted".to_owned(),
                1,
            )
        })?
    } else {
        state.latest_gen.checked_add(1).ok_or_else(|| {
            (
                "global control ledger: hold generation exhausted".to_owned(),
                1,
            )
        })?
    };

    registry::append_global_record_under_lock(
        &state_root,
        &lock,
        "hold.set",
        json!({"gen": generation, "mode": mode, "by": "human"}),
    )?;
    drop(lock);

    seams::fault("hold.recorded")?;

    let mut done = Vec::new();
    let first_pending =
        fulfill_global_hold_pass(&state_root, mode, generation, overall_dl, &mut done);
    seams::fault("hold.first_pass")?;

    let (drained, drain_pending) = drain_registered_repos(&state_root, generation, overall_dl);

    let second_pending = if drained {
        fulfill_global_hold_pass(&state_root, mode, generation, overall_dl, &mut done)
    } else {
        first_pending
    };

    let mut all_pending = drain_pending;
    all_pending.extend(second_pending);

    if all_pending.is_empty() && drained {
        Ok((
            crate::line(&json!({
                "hold": mode,
                "gen": generation,
                "scope": "global",
                "drained": true,
            })),
            0,
        ))
    } else {
        let _ = ensure_global_hold_guard(&state_root);
        let _ = arm_global_timer(&state_root, Instant::now() + Duration::from_secs(3));
        Ok((
            crate::line(&json!({
                "hold": mode,
                "gen": generation,
                "scope": "global",
                "drained": drained,
                "pending": all_pending,
                "recovery": ["global_guard", "next_af_call"],
            })),
            4,
        ))
    }
}

fn run_global_hold_clear(state_root: &Path) -> Outcome {
    let dl = Instant::now() + Duration::from_secs(60);
    let lock = registry::acquire_global_lock_until(
        state_root,
        "hold-global-clear",
        dl,
        control::HolderKillPolicy::AfterOwnerAge,
    )?;
    let state = registry::read_global_hold(state_root)?;
    let Some(active) = state.active.clone() else {
        drop(lock);
        return Ok((
            crate::line(&json!({
                "cleared": true,
                "scope": "global",
                "already": true,
            })),
            0,
        ));
    };

    if active.mode == "cancel" {
        if !seams::disabled("clear_needs_drain") && !state.is_drained() {
            return Err((
                format!(
                    "hold_unfulfilled: global hold generation {} has not been drained",
                    active.r#gen
                ),
                2,
            ));
        }
        if !seams::disabled("hold_obligation") {
            let registrations = registry::resolve_registrations_for_reconcile(state_root)?;
            for (project_id, reg) in registrations {
                match reg {
                    Ok(Some(common)) => check_repo_cancel_fulfilled(&common, dl)?,
                    Ok(None) => {}
                    Err((why, _)) => {
                        return Err((
                            format!(
                                "hold_unfulfilled: registered project {project_id} unavailable: {why}"
                            ),
                            2,
                        ));
                    }
                }
            }
        }
    }

    registry::append_global_record_under_lock(
        state_root,
        &lock,
        "hold.cleared",
        json!({"gen": active.r#gen}),
    )?;
    drop(lock);

    seams::fault("hold.recorded")?;

    Ok((
        crate::line(&json!({
            "cleared": true,
            "gen": active.r#gen,
            "scope": "global",
        })),
        0,
    ))
}

fn filter_unregistered_populated_scopes(
    root_path: &Path,
    registered_runs: &BTreeSet<String>,
    candidates: impl IntoIterator<Item = (String, bool)>,
) -> Vec<Value> {
    let mut out = Vec::new();
    for (run_id, populated) in candidates {
        if !runsel::is_uuidv7(&run_id) || registered_runs.contains(&run_id) || !populated {
            continue;
        }
        out.push(json!({
            "run": run_id,
            "scope": root_path.join(format!("run-{run_id}")).display().to_string(),
            "populated": true,
        }));
    }
    af_core::sort::by(&mut out, &mut |a, b| {
        a["run"].as_str().cmp(&b["run"].as_str())
    });
    out
}

pub fn unregistered_live_scopes(state_root: &Path) -> Vec<Value> {
    let mut registered_runs: BTreeSet<String> = BTreeSet::new();
    if let Ok(regs) = registry::resolve_registrations_for_reconcile(state_root) {
        for (_, reg) in regs {
            if let Ok(Some(common)) = reg
                && let Ok(runs) = repo_run_ids(&common, None)
            {
                registered_runs.extend(runs);
            }
        }
    }
    let Ok(Some(root)) = CgroupRoot::from_template(state_root) else {
        return Vec::new();
    };
    let Ok(scopes) = root.scopes() else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    for run_id in scopes {
        if !runsel::is_uuidv7(&run_id) || registered_runs.contains(&run_id) {
            continue;
        }
        let populated = root
            .open_scope(&run_id)
            .ok()
            .flatten()
            .and_then(|sc| sc.populated().ok())
            .unwrap_or(false);
        candidates.push((run_id, populated));
    }
    filter_unregistered_populated_scopes(root.path(), &registered_runs, candidates)
}

pub fn doctor_global_json(state_root: &Path) -> Value {
    let state = registry::read_global_hold(state_root).unwrap_or_default();
    let mut unfulfilled = Vec::new();
    if let Some(active) = &state.active {
        if !state.is_drained() {
            unfulfilled.push(json!({
                "what": "hold_not_drained",
                "gen": active.r#gen,
                "mode": active.mode,
            }));
        }
        if active.mode == "cancel"
            && let Ok(regs) = registry::resolve_registrations_for_reconcile(state_root)
        {
            let dl = Instant::now() + Duration::from_secs(2);
            for (project_id, reg) in regs {
                if let Ok(Some(common)) = reg
                    && let Err((why, _)) = check_repo_cancel_fulfilled(&common, dl)
                {
                    unfulfilled.push(json!({
                        "what": "cancel_unfulfilled",
                        "project": project_id,
                        "why": why,
                    }));
                }
            }
        }
    }
    json!({
        "hold": state.to_board_json(),
        "unfulfilled": unfulfilled,
        "unregistered_live_scopes": unregistered_live_scopes(state_root),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_global_hold_requires_global_and_exactly_one_mode() {
        assert_eq!(
            crate::hold::parse(&["--global", "--pause"]),
            Some(crate::hold::HoldOpts {
                global: true,
                pause: true,
                cancel: false,
                clear: false,
            })
        );
        assert_eq!(
            crate::hold::parse(&["--cancel", "--global"]),
            Some(crate::hold::HoldOpts {
                global: true,
                pause: false,
                cancel: true,
                clear: false,
            })
        );
        assert_eq!(
            crate::hold::parse(&["--global", "--clear"]),
            Some(crate::hold::HoldOpts {
                global: true,
                pause: false,
                cancel: false,
                clear: true,
            })
        );
        assert_eq!(
            crate::hold::parse(&["--pause"]),
            Some(crate::hold::HoldOpts {
                global: false,
                pause: true,
                cancel: false,
                clear: false,
            })
        );
        assert_eq!(crate::hold::parse(&["--global"]), None);
        assert_eq!(
            crate::hold::parse(&["--global", "--pause", "--cancel"]),
            None
        );
    }

    #[test]
    fn unregistered_live_scopes_finds_populated_unregistered_run_dirs() {
        let root = Path::new("/sys/fs/cgroup/afdesk-test");
        let run_live = "0196f3a0-1111-7222-8333-888888888801";
        let run_empty = "0196f3a0-1111-7222-8333-888888888802";
        let run_registered = "0196f3a0-1111-7222-8333-888888888803";
        let mut registered = BTreeSet::new();
        registered.insert(run_registered.to_owned());

        let found = filter_unregistered_populated_scopes(
            root,
            &registered,
            [
                (run_live.to_owned(), true),
                (run_empty.to_owned(), false),
                (run_registered.to_owned(), true),
            ],
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["run"], run_live);
        assert_eq!(found[0]["populated"], true);
        assert_eq!(
            found[0]["scope"],
            format!("{}/run-{run_live}", root.display())
        );
    }

    #[test]
    fn doctor_global_json_reports_undrained_hold() {
        let base = std::env::temp_dir().join(format!("af-ghold-doc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let lock = registry::acquire_global_lock_until(
            &base,
            "test",
            Instant::now() + Duration::from_secs(5),
            control::HolderKillPolicy::Never,
        )
        .unwrap();
        registry::append_global_record_under_lock(
            &base,
            &lock,
            "hold.set",
            json!({"gen": 1, "mode": "cancel", "by": "human"}),
        )
        .unwrap();
        drop(lock);

        let doc = doctor_global_json(&base);
        assert_eq!(doc["hold"]["mode"], "cancel");
        assert_eq!(doc["hold"]["drained"], false);
        assert_eq!(doc["unfulfilled"][0]["what"], "hold_not_drained");

        let lock = registry::acquire_global_lock_until(
            &base,
            "test",
            Instant::now() + Duration::from_secs(5),
            control::HolderKillPolicy::Never,
        )
        .unwrap();
        registry::append_global_record_under_lock(&base, &lock, "hold.drained", json!({"gen": 1}))
            .unwrap();
        drop(lock);

        let doc2 = doctor_global_json(&base);
        assert_eq!(doc2["hold"]["drained"], true);
        assert!(doc2["unfulfilled"].as_array().unwrap().is_empty());

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn end_role_scope_cleans_pm_and_orchestrator_receipts() {
        let base = std::env::temp_dir().join(format!("af-ghold-roles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        for name in ["role-orchestrator-global", "role-pm-012345abcdef"] {
            let dir = base.join("scopes").join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("session-1.json"), r#"{"schema":1,"pgid":999999}"#).unwrap();
        }
        let mut done = Vec::new();
        let mut pending = Vec::new();
        crate::roles::end_all_role_scopes_for_global_hold(
            &base,
            Instant::now() + Duration::from_secs(5),
            &mut done,
            &mut pending,
        );
        assert!(pending.is_empty(), "{pending:?}");
        assert!(!base.join("scopes/role-orchestrator-global").exists());
        assert!(!base.join("scopes/role-pm-012345abcdef").exists());
        fs::remove_dir_all(&base).unwrap();
    }
}
