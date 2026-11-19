//! Execution scope management, admission gate, and worker supervision
//! (CONTRACTS.md §3.2, §4.1–§4.5, §5.1, §5.3–§5.4, §6.2, §11, §14).
//!
//! Subcommands:
//! - `af scope init [--root <dir>]`: validates Grade A prerequisites and writes
//!   `<state>/scope.json`.
//! - `af scope exec --run <run> --role worker [--task <task>] --attempt <n>
//!   [--stdio inherit|pipe] [--status-fd <fd> | --status-file <path>] -- <argv...>`:
//!   runs the §5.1 7-step execution gate, admits `<argv>` inside `worker-<n>`
//!   via K2 `af_sandbox::supervise::run_admitted_in_leaf`, monitors `abort.intent`
//!   (§4.5), and cleans up strictly under `run.lock` + receipt ownership check.
//! - `af work [--run <run>] [-- <argv...>]`: resolves the run's session task and
//!   latest attempt under `run.lock`, holds the lock through the same gate, and
//!   runs interactively (`--stdio inherit`) in the run's integration worktree.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_core::ledger::Record;
use af_sandbox::cgroup::{
    GRADE_A, InitError, Leaf, Root, SCOPE_SCHEMA, Scope, ScopeJson, join_self_hint, read_scope_json,
};
use af_sandbox::supervise::{
    LeafAdmission, LeafCleanupStatus, Limits, PostCleanupReason, ProcessIdentity, StdioMode,
    interrupt_handlers, run_admitted_in_leaf, start_time_of, still_running,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::principal::{self, Principal};
use crate::store::{AppendError, RunDir, RunLock};
use crate::{Outcome, claim, line, runsel, seams, start, verify};

/// Schema version of `<run_dir>/scope/<leaf>.json` receipts (CONTRACTS.md §4.4).
pub const RECEIPT_SCHEMA: u32 = 1;

/// Schema version of `<run_dir>/abort.intent` (CONTRACTS.md §2.3).
pub const INTENT_SCHEMA: u32 = 1;

/// Gate `run.lock` acquisition deadline (CONTRACTS.md §5.1 step 1, §12).
const GATE_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// Gate step 4 wait for a live old supervisor to finish cleanup (CONTRACTS.md §5.1, §12).
const LIVE_SUPERVISOR_WAIT: Duration = Duration::from_secs(2);

/// Gate step 5 join confirmation deadline (CONTRACTS.md §5.1, §12).
const JOIN_CONFIRM_TIMEOUT: Duration = Duration::from_secs(5);

/// Supervisor `run.lock` cleanup timeout (CONTRACTS.md §4.5).
const CLEANUP_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// Leaf/scope kill confirmation timeout (CONTRACTS.md §12).
const KILL_TIMEOUT: Duration = Duration::from_secs(5);

/// Freeze confirmation timeout (CONTRACTS.md §12).
const FREEZE_TIMEOUT: Duration = Duration::from_secs(5);

/// Supervisor `abort.intent` polling interval (CONTRACTS.md §4.5: <= 0.5s).
const SUP_WATCH_INTERVAL: Duration = Duration::from_millis(100);

/// Supervisor intent takeover reconciliation cap when only lock_holder remains (§4.5, §12).
const SUP_RECONCILE_CAP: Duration = Duration::from_secs(60);

/// Safe long-running timeout for interactive worker supervision (~365 days).
const WORKER_RUN_TIMEOUT: Duration = Duration::from_secs(365 * 24 * 3600);

/// SIGINT/SIGTERM/SIGHUP grace window before supervisor cleans up leaf (§4.5).
const WORKER_SIGNAL_GRACE: Duration = Duration::from_secs(2);

/// Pipe mode capture limit per stream (4 MiB).
const PIPE_OUTPUT_LIMIT: usize = 4 * 1024 * 1024;

// --- CLI parsing ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
pub enum ScopeCommand {
    Init { root: Option<PathBuf> },
    Exec(ScopeExecOpts),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusTarget {
    Fd(u32),
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeExecOpts {
    pub run: String,
    pub role: String,
    pub task: Option<String>,
    pub attempt: u64,
    pub stdio: StdioMode,
    pub status: Option<StatusTarget>,
    pub argv: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkOpts {
    pub run: Option<String>,
    pub argv: Vec<String>,
}

pub fn parse(args: &[&str]) -> Option<ScopeCommand> {
    match args {
        ["init", rest @ ..] => parse_init(rest),
        ["exec", rest @ ..] => parse_exec(rest).map(ScopeCommand::Exec),
        _ => None,
    }
}

fn parse_init(rest: &[&str]) -> Option<ScopeCommand> {
    let mut root = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--root" => {
                let val = *rest.get(i + 1)?;
                if val.is_empty() || val.starts_with("--") || root.is_some() {
                    return None;
                }
                root = Some(PathBuf::from(val));
                i += 2;
            }
            _ => return None,
        }
    }
    Some(ScopeCommand::Init { root })
}

fn parse_exec(rest: &[&str]) -> Option<ScopeExecOpts> {
    let mut run: Option<String> = None;
    let mut role: Option<String> = None;
    let mut task: Option<String> = None;
    let mut attempt: Option<u64> = None;
    let mut stdio = StdioMode::Inherit;
    let mut stdio_set = false;
    let mut status: Option<StatusTarget> = None;
    let mut argv: Vec<String> = Vec::new();
    let mut saw_sep = false;

    let mut i = 0;
    while i < rest.len() {
        if rest[i] == "--" {
            saw_sep = true;
            argv = rest[i + 1..].iter().map(|s| (*s).to_owned()).collect();
            break;
        }
        match rest[i] {
            "--run" => {
                let val = *rest.get(i + 1)?;
                if !runsel::is_uuidv7(val) || run.is_some() {
                    return None;
                }
                run = Some(val.to_owned());
                i += 2;
            }
            "--role" => {
                let val = *rest.get(i + 1)?;
                if val != "worker" || role.is_some() {
                    return None;
                }
                role = Some(val.to_owned());
                i += 2;
            }
            "--task" => {
                let val = *rest.get(i + 1)?;
                if val.is_empty() || val.starts_with("--") || task.is_some() {
                    return None;
                }
                task = Some(val.to_owned());
                i += 2;
            }
            "--attempt" => {
                let val = *rest.get(i + 1)?;
                if attempt.is_some() {
                    return None;
                }
                let parsed = val.parse::<u64>().ok()?;
                attempt = Some(parsed);
                i += 2;
            }
            "--stdio" => {
                let val = *rest.get(i + 1)?;
                if stdio_set {
                    return None;
                }
                stdio = match val {
                    "inherit" => StdioMode::Inherit,
                    "pipe" => StdioMode::Pipe,
                    _ => return None,
                };
                stdio_set = true;
                i += 2;
            }
            "--status-fd" => {
                let val = *rest.get(i + 1)?;
                if status.is_some() {
                    return None;
                }
                let fd = val.parse::<u32>().ok()?;
                status = Some(StatusTarget::Fd(fd));
                i += 2;
            }
            "--status-file" => {
                let val = *rest.get(i + 1)?;
                if val.is_empty() || val.starts_with("--") || status.is_some() {
                    return None;
                }
                status = Some(StatusTarget::File(PathBuf::from(val)));
                i += 2;
            }
            _ => return None,
        }
    }

    if !saw_sep || argv.is_empty() || argv[0].is_empty() {
        return None;
    }
    Some(ScopeExecOpts {
        run: run?,
        role: role?,
        task,
        attempt: attempt?,
        stdio,
        status,
        argv,
    })
}

pub fn parse_work(args: &[&str]) -> Option<WorkOpts> {
    let mut run: Option<String> = None;
    let mut argv: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--" {
            argv = args[i + 1..].iter().map(|s| (*s).to_owned()).collect();
            if argv.is_empty() || argv[0].is_empty() {
                return None;
            }
            break;
        }
        match args[i] {
            "--run" => {
                let val = *args.get(i + 1)?;
                if !runsel::is_uuidv7(val) || run.is_some() {
                    return None;
                }
                run = Some(val.to_owned());
                i += 2;
            }
            _ => return None,
        }
    }
    Some(WorkOpts { run, argv })
}

pub fn run(command: &ScopeCommand) -> Outcome {
    match command {
        ScopeCommand::Init { root } => run_init(root.as_deref()),
        ScopeCommand::Exec(opts) => run_exec(opts),
    }
}

// --- Data types (Receipts, Intent, Desired State) ------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessStamp {
    pub pid: u32,
    pub start_time: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeafReceipt {
    pub schema: u32,
    pub state: String,
    pub run: String,
    pub leaf: String,
    pub role: String,
    pub task: String,
    pub attempt: u64,
    pub supervisor: ProcessStamp,
    pub boot_id: String,
    pub created: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<ProcessStamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv0: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbortIntent {
    pub schema: u32,
    pub run: String,
    pub cause: String,
    pub ts: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesiredState {
    Aborted,
    Done,
    Live,
    Unknown,
}

#[derive(Debug)]
pub struct ResolvedScope {
    pub root: Root,
    pub json: ScopeJson,
}

// --- Boot ID & time helpers ----------------------------------------------------------------

pub fn current_boot_id() -> String {
    #[cfg(target_os = "linux")]
    {
        if let Ok(raw) = fs::read_to_string("/proc/sys/kernel/random/boot_id") {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    "unknown".to_owned()
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn self_process_stamp() -> ProcessStamp {
    let pid = std::process::id();
    let start_time = start_time_of(pid).unwrap_or(0);
    ProcessStamp { pid, start_time }
}

fn current_ppid() -> u32 {
    rustix::process::getppid().map_or(1, |p| p.as_raw_nonzero().get() as u32)
}

// --- Run scope.json pinning and resolution (CONTRACTS.md §4.2) -----------------------------

/// Pin `<state>/scope.json` into `<run_dir>/scope.json` with `state_root` during
/// `af start` genesis (under `run.lock`). Never overwrites an existing file.
pub fn pin_run_scope(common: &Path, run: &str, lock: &RunLock) -> io::Result<()> {
    let env = af_install::state_root::Env::from_process();
    let Ok(state) = af_install::state_root::state_root(&env) else {
        return Ok(());
    };
    let Some(mut sj) = read_scope_json(&state)? else {
        return Ok(());
    };
    let dir = RunDir::open(common, run)?;
    if dir.has("scope.json") {
        return Ok(());
    }
    sj.state_root = Some(state);
    let mut bytes = serde_json::to_vec(&sj).map_err(io::Error::other)?;
    bytes.push(b'\n');
    dir.write_sidecar(lock, "scope.json", &bytes)
}

/// Resolve a run's execution scope strictly from `<run_dir>/scope.json`
/// (recreating the root directory after reboot if needed via `Root::ensure_from_run`).
///
/// When `AF_TEST_DISABLE=run_scope_pin` is active (test builds only), falls back
/// to the caller's `<state>/scope.json` template so `test_scope_pinned_to_run`
/// fails when the pinning guard is disabled.
pub fn resolve_run_scope(common: &Path, run: &str) -> Result<Option<ResolvedScope>, InitError> {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    if seams::disabled("run_scope_pin") {
        let env = af_install::state_root::Env::from_process();
        let Ok(state) = af_install::state_root::state_root(&env) else {
            return Ok(None);
        };
        let Some(sj) = read_scope_json(&state).map_err(InitError::Io)? else {
            return Ok(None);
        };
        let Some(root) = Root::from_template(&state).map_err(InitError::Io)? else {
            return Ok(None);
        };
        return Ok(Some(ResolvedScope { root, json: sj }));
    }

    let Some(sj) = read_scope_json(&run_dir).map_err(InitError::Io)? else {
        return Ok(None);
    };
    let Some(root) = Root::ensure_from_run(&run_dir)? else {
        return Ok(None);
    };
    Ok(Some(ResolvedScope { root, json: sj }))
}

// --- Receipt I/O (CONTRACTS.md §4.4) -------------------------------------------------------

fn receipts_dir(common: &Path, run: &str) -> PathBuf {
    common
        .join("agent-flow")
        .join("runs")
        .join(run)
        .join("scope")
}

fn receipt_path(common: &Path, run: &str, leaf: &str) -> PathBuf {
    receipts_dir(common, run).join(format!("{leaf}.json"))
}

pub fn read_receipt(common: &Path, run: &str, leaf: &str) -> Option<LeafReceipt> {
    let bytes = fs::read(receipt_path(common, run, leaf)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn write_receipt(common: &Path, run: &str, receipt: &LeafReceipt) -> io::Result<()> {
    let dir = receipts_dir(common, run);
    if !dir.exists() {
        fs::create_dir_all(&dir)?;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let tmp = dir.join(format!("{}.json.tmp.{}", receipt.leaf, std::process::id()));
    let final_path = dir.join(format!("{}.json", receipt.leaf));
    let mut bytes = serde_json::to_vec(receipt).map_err(io::Error::other)?;
    bytes.push(b'\n');
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, &final_path)?;
    sync_dir(&dir);
    Ok(())
}

pub fn remove_receipt(common: &Path, run: &str, leaf: &str) {
    let _ = fs::remove_file(receipt_path(common, run, leaf));
}

pub fn remove_all_receipts(common: &Path, run: &str) {
    let dir = receipts_dir(common, run);
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "json")
                || path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains(".json.tmp."))
            {
                let _ = fs::remove_file(path);
            }
        }
    }
    let _ = fs::remove_dir(&dir);
}

/// Whether the supervisor recorded in `receipt` is still running on this boot
/// (reuses `af_sandbox::supervise::still_running`, which treats zombies as dead).
pub fn receipt_supervisor_alive(receipt: &LeafReceipt) -> bool {
    receipt.boot_id == current_boot_id()
        && still_running(receipt.supervisor.pid, receipt.supervisor.start_time)
}

fn sync_dir(path: &Path) {
    if let Ok(dir) = File::open(path) {
        let _ = dir.sync_all();
    }
}

// --- Abort intent & desired state (CONTRACTS.md §2.3, §2.4, §6.2, §6.5) -------------------

pub fn intent_pending(dir: &RunDir, records: &[Record]) -> bool {
    dir.has("abort.intent") && !dir.has("aborted.json") && !runsel::ended(records)
}

pub fn desired_state(dir: &RunDir, read: &af_core::ledger::Read) -> DesiredState {
    if dir.has("aborted.json") || read.ledger.records.iter().any(|r| r.kind == "run.aborted") {
        return DesiredState::Aborted;
    }
    if read.ledger.records.iter().any(|r| r.kind == "run.done") {
        return DesiredState::Done;
    }
    if dir.has("abort.intent") {
        return DesiredState::Aborted;
    }
    if read.error.is_some() {
        return DesiredState::Unknown;
    }
    DesiredState::Live
}

pub fn read_abort_intent(run_dir: &Path) -> Option<AbortIntent> {
    let bytes = fs::read(run_dir.join("abort.intent")).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Atomically publish `<run_dir>/abort.intent` via temp file + `fsync` + `hard_link`
/// + directory `fsync` (CONTRACTS.md §2.3, §6.4 step 2).
///
/// Returns `Ok(true)` if durable (`fsync` succeeded or skipped by seam), or `Ok(false)`
/// if `link()` succeeded but directory `fsync` failed (`intent_durability`).
pub fn publish_abort_intent(run_dir: &Path, run: &str, cause: &str) -> io::Result<bool> {
    let stamp = self_process_stamp();
    let intent = AbortIntent {
        schema: INTENT_SCHEMA,
        run: run.to_owned(),
        cause: cause.to_owned(),
        ts: now_unix_secs(),
        pid: Some(stamp.pid),
    };
    let mut bytes = serde_json::to_vec(&intent).map_err(io::Error::other)?;
    bytes.push(b'\n');

    let tmp_name = format!("abort.intent.{}.{}.tmp", stamp.pid, stamp.start_time);
    let tmp_path = run_dir.join(&tmp_name);
    let final_path = run_dir.join("abort.intent");

    {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        f.write_all(&bytes)?;
        f.sync_all()?;
    }

    match fs::hard_link(&tmp_path, &final_path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }
    }
    seams::fault("abort.intent_linked").map_err(|(m, _)| io::Error::other(m))?;
    let _ = fs::remove_file(&tmp_path);

    let durable = if seams::disabled("intent_fsync") {
        true
    } else {
        match File::open(run_dir).and_then(|d| d.sync_all()) {
            Ok(()) => {
                seams::fault("abort.intent_synced").map_err(|(m, _)| io::Error::other(m))?;
                true
            }
            Err(_) => false,
        }
    };
    seams::fault("abort.intent_written").map_err(|(m, _)| io::Error::other(m))?;
    Ok(durable)
}

fn aborted_promotion_record(
    run: &str,
    principal: Principal,
    cause: Option<&str>,
) -> Map<String, Value> {
    let actor = json!({"kind": "controller", "user": {"uid": rustix::process::getuid().as_raw()}});
    let mut payload = json!({
        "authorized_by": principal.authorized_by(),
        "recorded_by": {"kind": "controller"},
        "via": "promotion",
    });
    if let Some(c) = cause {
        payload["cause"] = json!(c);
    }
    let mut record = start::record("run.aborted", payload, actor, None, None);
    record.insert("run".into(), json!(run));
    record
}

/// Promote a pending `abort.intent` into `run.aborted{via: "promotion"}` while
/// holding `run.lock` (CONTRACTS.md §6.5). Callers MUST be out-of-scope.
pub fn promote_intent_locked(
    dir: &RunDir,
    common: &Path,
    run: &str,
    lock: &RunLock,
    read: &af_core::ledger::Read,
    principal: Principal,
    scope: Option<&Scope>,
) -> Result<bool, (String, u8)> {
    if !intent_pending(dir, &read.ledger.records) {
        return Ok(false);
    }
    if let Some(sc) = scope {
        let _ = sc.freeze_nowait();
        if !seams::disabled("frozen_wait") {
            let frozen = sc
                .wait_frozen(Instant::now() + FREEZE_TIMEOUT)
                .unwrap_or(false);
            if frozen {
                seams::fault("freeze.confirmed")?;
            }
        }
    }
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let cause = read_abort_intent(&run_dir).map(|i| i.cause);
    let rec = aborted_promotion_record(run, principal, cause.as_deref());
    match dir.append_locked(lock, rec, read.ledger.tail_hash()) {
        Ok(_seq) => Ok(true),
        Err(AppendError::Conflict) => Err((
            "the ledger changed under the run lock during promotion".to_owned(),
            1,
        )),
        Err(AppendError::Io(e)) => Err((format!("cannot append promoted run.aborted: {e}"), 1)),
    }
}

// --- Scope / Leaf Kill Helpers (respecting AF_TEST_DISABLE=cgroup_kill) --------------------

fn fallback_kill_direct_child(common: &Path, run: &str, leaf_name: &str) {
    if let Some(receipt) = read_receipt(common, run, leaf_name)
        && let Some(child) = receipt.child
        && let Some(pid) = rustix::process::Pid::from_raw(child.pid as i32)
    {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
    }
}

pub fn kill_leaf(leaf: &Leaf, common: &Path, run: &str, deadline: Instant) -> io::Result<bool> {
    if seams::disabled("cgroup_kill") {
        fallback_kill_direct_child(common, run, leaf.name());
        return Ok(leaf.members().map_or(true, |m| m.is_empty()));
    }
    leaf.kill(deadline)
}

pub fn kill_scope(scope: &Scope, common: &Path, run: &str, deadline: Instant) -> io::Result<bool> {
    if seams::disabled("cgroup_kill") {
        if let Ok(leaves) = scope.leaves() {
            for leaf in &leaves {
                fallback_kill_direct_child(common, run, leaf.name());
            }
        }
        return Ok(!scope.populated().unwrap_or(false));
    }
    scope.kill(deadline)
}

// --- Verify / cache / stale residue cleanup (CONTRACTS.md §6.2) ----------------------------

pub fn remove_run_verify_and_caches(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
    records: &[Record],
) {
    if !records.is_empty() {
        verify::remove_run_dirs(records, run);
    } else {
        verify::remove_run_dirs_by_id(run);
    }
    if let Some(sr) = pinned_state_root {
        let verify_base = sr.join("verify");
        if let Ok(repos) = fs::read_dir(&verify_base) {
            for repo in repos.flatten() {
                if repo.file_type().is_ok_and(|t| t.is_dir()) {
                    let target = repo.path().join(run);
                    if target.exists() {
                        let _ = fs::remove_dir_all(&target);
                    }
                }
            }
        }
        let state_cache = sr.join("cache").join(run);
        if state_cache.exists() {
            let _ = fs::remove_dir_all(&state_cache);
        }
    }
    let common_cache = common.join("agent-flow").join("cache").join(run);
    if common_cache.exists() {
        let _ = fs::remove_dir_all(&common_cache);
    }
}

pub fn remove_stale_intent_tmps(run_dir: &Path) {
    let Ok(entries) = fs::read_dir(run_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if let Some(inner) = name
            .strip_prefix("abort.intent.")
            .and_then(|s| s.strip_suffix(".tmp"))
        {
            let dead = match inner.split_once('.') {
                Some((pid_s, start_s)) => match (pid_s.parse::<u32>(), start_s.parse::<u64>()) {
                    (Ok(pid), Ok(st)) => !still_running(pid, st),
                    _ => true,
                },
                None => true,
            };
            if dead {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Converge an aborted (or intent-pending) run (CONTRACTS.md §6.2 steps 0–8).
/// Returns `Ok(true)` if converged, `Ok(false)` if work remains (e.g. lock_holder).
pub fn reconcile_aborted_run(
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: Instant,
) -> Result<bool, String> {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    if !run_dir.is_dir() {
        return Ok(true);
    }
    // Step 0: durable intent dir fsync.
    if run_dir.join("abort.intent").exists() && !seams::disabled("intent_fsync") {
        sync_dir(&run_dir);
    }

    let resolved = resolve_run_scope(common, run).ok().flatten();
    let pinned_state_root = resolved.as_ref().and_then(|r| r.json.state_root.as_deref());
    let scope = resolved
        .as_ref()
        .and_then(|r| r.root.open_scope(run).ok().flatten());

    // Step 1: lockless scope kill.
    if let Some(sc) = &scope {
        let rem = deadline.saturating_duration_since(Instant::now());
        let kill_dl = Instant::now() + rem.min(KILL_TIMEOUT);
        let _ = kill_scope(sc, common, run, kill_dl);
        seams::fault("reconcile.killed").map_err(|(m, _)| m)?;
    }

    // Step 2: acquire run.lock, promote intent if pending, confirm empty under lock, release claim.
    let dir = RunDir::open(common, run).map_err(|e| format!("open run {run}: {e}"))?;
    let lock_wait = deadline
        .saturating_duration_since(Instant::now())
        .min(GATE_LOCK_TIMEOUT);
    let lock = match dir.lock_timeout(lock_wait) {
        Ok(lock) => lock,
        Err(_) => return Ok(false),
    };

    let bytes = dir
        .read_ledger()
        .map_err(|e| format!("read ledger {run}: {e}"))?;
    let read = af_core::read(&bytes, run);
    let principal = principal::of_run_scoped(Some(common), Some(run), &read.ledger.records);

    if read.error.is_none() && intent_pending(&dir, &read.ledger.records) {
        promote_intent_locked(&dir, common, run, &lock, &read, principal, scope.as_ref())
            .map_err(|(m, _)| m)?;
        seams::fault("reconcile.promoted").map_err(|(m, _)| m)?;
    }

    let mut empty_confirmed = true;
    if let Some(sc) = &scope {
        if !seams::disabled("empty_under_lock") {
            let rem = deadline.saturating_duration_since(Instant::now());
            let kill_dl = Instant::now() + rem.min(KILL_TIMEOUT);
            empty_confirmed = kill_scope(sc, common, run, kill_dl).unwrap_or(false);
            seams::fault("reconcile.emptied").map_err(|(m, _)| m)?;
        } else {
            empty_confirmed = !sc.populated().unwrap_or(false);
        }
    }

    let _ = claim::release(leader, run);
    seams::fault("reconcile.claim").map_err(|(m, _)| m)?;
    let records_for_cleanup = read.ledger.records;
    drop(lock);

    if !empty_confirmed {
        return Ok(false);
    }

    // Step 3: verify dirs, caches, receipts.
    remove_run_verify_and_caches(common, run, pinned_state_root, &records_for_cleanup);
    remove_all_receipts(common, run);

    // Step 5: close committed start journal if still present.
    if crate::journal::exists(common, run) {
        let _ = crate::journal::close_committed(common, run);
    }

    // Step 7: remove empty leaves and scope dir.
    let mut scope_removed = true;
    if let Some(sc) = &scope {
        scope_removed = sc.remove().unwrap_or(false);
        seams::fault("reconcile.rmdir").map_err(|(m, _)| m)?;
    }

    // Step 8: stale temp files.
    remove_stale_intent_tmps(&run_dir);

    Ok(scope_removed)
}

/// Out-of-scope sweep of other runs with pending `abort.intent` (CONTRACTS.md §6.6).
/// Callers MUST verify `!principal::is_in_scope(...)` (unless `inleaf_no_sweep` is disabled).
pub fn sweep_other_runs(leader: &Path, common: &Path, skip_run: Option<&str>, budget: Duration) {
    if seams::disabled("sweep") {
        return;
    }
    let deadline = Instant::now() + budget;
    let runs_dir = common.join("agent-flow").join("runs");
    let Ok(entries) = fs::read_dir(&runs_dir) else {
        return;
    };
    let mut candidates: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_owned();
            if !runsel::is_uuidv7(&name) {
                return None;
            }
            if skip_run == Some(name.as_str()) {
                return None;
            }
            if e.path().join("abort.intent").exists() {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    candidates.sort();

    for run_id in candidates {
        if Instant::now() >= deadline {
            break;
        }
        // Only sweep runs that still have pending work (intent_pending or residue/scope).
        let Ok(dir) = RunDir::open(common, &run_id) else {
            continue;
        };
        let needs_work = match dir.read_ledger() {
            Ok(bytes) => {
                let read = af_core::read(&bytes, &run_id);
                intent_pending(&dir, &read.ledger.records)
                    || claim::exists(leader, &run_id)
                    || receipts_dir(common, &run_id).exists()
                    || resolve_run_scope(common, &run_id)
                        .ok()
                        .flatten()
                        .and_then(|r| r.root.open_scope(&run_id).ok().flatten())
                        .is_some()
            }
            Err(_) => true,
        };
        if needs_work {
            let _ = reconcile_aborted_run(leader, common, &run_id, deadline);
        }
    }
}

// --- `af scope init` -----------------------------------------------------------------------

fn run_init(root_arg: Option<&Path>) -> Outcome {
    if principal::is_in_scope(None, None) {
        return Err((
            "in_scope: cannot run `af scope init` from inside an execution scope".to_owned(),
            2,
        ));
    }
    let env = af_install::state_root::Env::from_process();
    let state = af_install::state_root::state_root(&env)
        .map_err(|e| (format!("scope init: cannot resolve state root: {e}"), 1))?;

    match Root::init_checked(&state, root_arg) {
        Ok(root) => {
            if let Some(hint) = join_self_hint(&root) {
                let _ = writeln!(io::stderr().lock(), "af: note: {hint}");
            }
            let body = json!({
                "schema": SCOPE_SCHEMA,
                "root": root.path(),
                "grade": root.grade(),
            });
            Ok((line(&body), 0))
        }
        Err(InitError::NoScope(why)) => Err((format!("no_scope: {why}"), 78)),
        Err(InitError::Io(e)) => Err((format!("scope init: {e}"), 1)),
    }
}

// --- Status line writer (CONTRACTS.md §3.2) ------------------------------------------------

fn write_status_line(target: Option<&StatusTarget>, payload: &Value) -> io::Result<()> {
    let Some(target) = target else {
        return Ok(());
    };
    let text = line(payload);
    match target {
        StatusTarget::File(path) => {
            let mut f = OpenOptions::new().create(true).append(true).open(path)?;
            f.write_all(text.as_bytes())?;
            f.flush()?;
            Ok(())
        }
        StatusTarget::Fd(fd) => {
            let mut f = OpenOptions::new()
                .write(true)
                .open(format!("/proc/self/fd/{fd}"))?;
            f.write_all(text.as_bytes())?;
            f.flush()?;
            Ok(())
        }
    }
}

fn refuse(
    status: Option<&StatusTarget>,
    code: &'static str,
    exit_code: u8,
    detail: impl Into<String>,
) -> Outcome {
    let _ = write_status_line(status, &json!({"scope": "refused", "code": code}));
    Err((format!("{code}: {}", detail.into()), exit_code))
}

// --- Session task & latest attempt helpers (M0.md K3) --------------------------------------

/// Session task = the task of the genesis `attempt.reserved` (attempt 1, cause initial).
pub fn session_task(records: &[Record]) -> Option<String> {
    records
        .iter()
        .find(|r| r.kind == "attempt.reserved" && r.attempt == Some(1))
        .or_else(|| records.iter().find(|r| r.kind == "attempt.reserved"))
        .and_then(|r| r.task.clone())
}

/// Latest reserved attempt strictly for `task` (M0.md K3: filters by `task`).
pub fn latest_attempt_for_task(records: &[Record], task: &str) -> Option<u64> {
    records
        .iter()
        .rev()
        .find(|r| r.kind == "attempt.reserved" && r.task.as_deref() == Some(task))
        .and_then(|r| r.attempt)
}

// --- Execution Gate & Supervisor (`af scope exec` & `af work`) -----------------------------

struct RepoCtx {
    leader: PathBuf,
    common: PathBuf,
    top: PathBuf,
    linked: bool,
}

fn locate_repo() -> Result<RepoCtx, (String, u8)> {
    let cwd = crate::cwd()?;
    let common =
        af_git::common_dir(&cwd).map_err(|_| ("not inside a git repository".to_owned(), 2))?;
    let leader = af_install::target::leader_of(&common)
        .ok_or_else(|| ("repository has no leader checkout".to_owned(), 2))?;
    let location = af_git::locate(&cwd).map_err(|e| (format!("git locate: {e}"), 1))?;
    Ok(RepoCtx {
        leader,
        common,
        top: location.top,
        linked: location.linked,
    })
}

fn run_exec(opts: &ScopeExecOpts) -> Outcome {
    let expected_ppid = current_ppid();
    let repo = locate_repo()?;

    if principal::is_in_scope(Some(&repo.common), Some(&opts.run)) {
        return refuse(
            opts.status.as_ref(),
            "in_scope",
            2,
            "cannot run `af scope exec` from inside an execution scope",
        );
    }

    // Resolve pinned run scope FIRST (exit 78 if started without scope.json).
    let resolved = match resolve_run_scope(&repo.common, &opts.run) {
        Ok(Some(r)) => r,
        Ok(None) => {
            return refuse(
                opts.status.as_ref(),
                "no_scope",
                78,
                format!(
                    "run {} was started without scope configuration; run `af scope init` and start a new run",
                    opts.run
                ),
            );
        }
        Err(InitError::NoScope(why)) => {
            return refuse(opts.status.as_ref(), "no_scope", 78, why);
        }
        Err(InitError::Io(e)) => {
            return Err((format!("scope exec: {e}"), 1));
        }
    };

    let dir = RunDir::open(&repo.common, &opts.run).map_err(|e| {
        let code = if e.kind() == io::ErrorKind::NotFound {
            2
        } else {
            1
        };
        (
            format!("run_not_live: cannot open run {}: {e}", opts.run),
            code,
        )
    })?;

    // Out-of-scope sweep of other runs before taking target run.lock (CONTRACTS.md §6.6).
    sweep_other_runs(
        &repo.leader,
        &repo.common,
        Some(&opts.run),
        Duration::from_secs(2),
    );

    // Gate Step 1: run.lock with 5s deadline.
    let lock = match dir.lock_timeout(GATE_LOCK_TIMEOUT) {
        Ok(lock) => lock,
        Err(_) => {
            return refuse(
                opts.status.as_ref(),
                "busy",
                3,
                format!("timed out waiting for run lock on {}", opts.run),
            );
        }
    };

    execute_gated(
        &repo,
        &dir,
        lock,
        resolved,
        GatedRequest {
            run: &opts.run,
            role: &opts.role,
            explicit_task: opts.task.as_deref(),
            explicit_attempt: Some(opts.attempt),
            stdio: opts.stdio,
            status: opts.status.as_ref(),
            argv: &opts.argv,
            child_cwd: None,
            expected_ppid,
        },
    )
}

pub fn run_work(opts: &WorkOpts) -> Outcome {
    let expected_ppid = current_ppid();
    let repo = locate_repo()?;

    let run = match &opts.run {
        Some(r) => r.clone(),
        None => {
            let views = runsel::all(&repo.leader, &repo.common);
            match runsel::implicit(&views, &repo.top, repo.linked) {
                runsel::Implicit::One(v) => v.run.clone(),
                runsel::Implicit::None => {
                    return Err((
                        "run_not_live: no active run found; pass --run <uuidv7>".to_owned(),
                        2,
                    ));
                }
                runsel::Implicit::Many(list) => {
                    return Err((
                        format!(
                            "multiple active runs; pass --run <uuidv7>:\n{}",
                            runsel::listing(&list)
                        ),
                        2,
                    ));
                }
            }
        }
    };

    if principal::is_in_scope(Some(&repo.common), Some(&run)) {
        return Err((
            "in_scope: cannot run `af work` from inside an execution scope".to_owned(),
            2,
        ));
    }

    let resolved = match resolve_run_scope(&repo.common, &run) {
        Ok(Some(r)) => r,
        Ok(None) => {
            return Err((
                format!(
                    "no_scope: run {run} was started without scope configuration; run `af scope init` and start a new run"
                ),
                78,
            ));
        }
        Err(InitError::NoScope(why)) => return Err((format!("no_scope: {why}"), 78)),
        Err(InitError::Io(e)) => return Err((format!("work: {e}"), 1)),
    };

    let argv = if opts.argv.is_empty() {
        resolve_default_work_argv(resolved.json.state_root.as_deref())?
    } else {
        opts.argv.clone()
    };

    let dir = RunDir::open(&repo.common, &run).map_err(|e| {
        let code = if e.kind() == io::ErrorKind::NotFound {
            2
        } else {
            1
        };
        (format!("run_not_live: cannot open run {run}: {e}"), code)
    })?;

    sweep_other_runs(
        &repo.leader,
        &repo.common,
        Some(&run),
        Duration::from_secs(2),
    );

    // CONTRACTS.md §3.2: acquire run.lock, read session task + latest attempt,
    // and hold THAT SAME lock through the gate.
    let lock = match dir.lock_timeout(GATE_LOCK_TIMEOUT) {
        Ok(lock) => lock,
        Err(_) => {
            return Err((format!("busy: timed out waiting for run lock on {run}"), 3));
        }
    };

    let bytes = dir
        .read_ledger()
        .map_err(|e| (format!("work: cannot read ledger: {e}"), 1))?;
    let read = af_core::read(&bytes, &run);
    let ws_path = runsel::integration_ws(&read.ledger.records)
        .map(|(_, path, _, _)| path)
        .unwrap_or_else(|| repo.top.clone());

    execute_gated(
        &repo,
        &dir,
        lock,
        resolved,
        GatedRequest {
            run: &run,
            role: "worker",
            explicit_task: None,
            explicit_attempt: None,
            stdio: StdioMode::Inherit,
            status: None,
            argv: &argv,
            child_cwd: Some(ws_path),
            expected_ppid,
        },
    )
}

fn resolve_default_work_argv(pinned_state: Option<&Path>) -> Result<Vec<String>, (String, u8)> {
    let state = match pinned_state {
        Some(p) => p.to_path_buf(),
        None => {
            let env = af_install::state_root::Env::from_process();
            af_install::state_root::state_root(&env)
                .map_err(|e| (format!("no_scope: cannot resolve state root: {e}"), 78))?
        }
    };
    let tools_path = state.join("tools.lock.json");
    let raw = fs::read_to_string(&tools_path).map_err(|_| {
        (
            "no_tools: tools.lock.json is missing; run `af tools resolve` first".to_owned(),
            78,
        )
    })?;
    let val: Value = serde_json::from_str(&raw).map_err(|e| {
        (
            format!("no_tools: invalid tools.lock.json ({e}); run `af tools resolve`"),
            78,
        )
    })?;
    let provider_path = val
        .get("providers")
        .and_then(|p| p.get("claude"))
        .and_then(|c| c.get("path"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            (
                "no_tools: claude provider is not configured in tools.lock.json; run `af tools resolve`"
                    .to_owned(),
                78,
            )
        })?;
    Ok(vec![provider_path.to_owned()])
}

struct GatedRequest<'a> {
    run: &'a str,
    role: &'a str,
    explicit_task: Option<&'a str>,
    explicit_attempt: Option<u64>,
    stdio: StdioMode,
    status: Option<&'a StatusTarget>,
    argv: &'a [String],
    child_cwd: Option<PathBuf>,
    expected_ppid: u32,
}

fn execute_gated(
    repo: &RepoCtx,
    dir: &RunDir,
    mut lock: RunLock,
    resolved: ResolvedScope,
    req: GatedRequest<'_>,
) -> Outcome {
    seams::fault("scope.locked")?;

    // Helper closure to validate step 2 (desired == live + promotion) and step 3 (task/attempt).
    let scope = resolved
        .root
        .scope(req.run)
        .map_err(|e| (format!("scope exec: cannot open scope: {e}"), 1))?;

    let (task, attempt) = {
        let mut live_sup_deadline: Option<Instant> = None;
        loop {
            // Re-read ledger under current `lock`.
            let bytes = dir
                .read_ledger()
                .map_err(|e| (format!("scope exec: cannot read ledger: {e}"), 1))?;
            let read = af_core::read(&bytes, req.run);
            let principal =
                principal::of_run_scoped(Some(&repo.common), Some(req.run), &read.ledger.records);

            // Step 2: check desired == live; promote pending intent if present.
            if !seams::disabled("spawn_gate") {
                if intent_pending(dir, &read.ledger.records) {
                    let _ = promote_intent_locked(
                        dir,
                        &repo.common,
                        req.run,
                        &lock,
                        &read,
                        principal,
                        Some(&scope),
                    );
                    drop(lock);
                    return refuse(
                        req.status,
                        "run_not_live",
                        2,
                        format!("run {} has pending abort intent (promoted)", req.run),
                    );
                }
                match desired_state(dir, &read) {
                    DesiredState::Live => {}
                    DesiredState::Aborted | DesiredState::Done | DesiredState::Unknown => {
                        drop(lock);
                        return refuse(
                            req.status,
                            "run_not_live",
                            2,
                            format!("run {} is not live", req.run),
                        );
                    }
                }
            }

            // Step 3: resolve task and verify requested attempt matches latest for that task.
            let task = match req.explicit_task {
                Some(t) => t.to_owned(),
                None => match session_task(&read.ledger.records) {
                    Some(t) => t,
                    None => {
                        drop(lock);
                        return refuse(
                            req.status,
                            "stale_attempt",
                            2,
                            format!("run {} has no reserved session task", req.run),
                        );
                    }
                },
            };
            let latest = latest_attempt_for_task(&read.ledger.records, &task);
            let attempt = match req.explicit_attempt {
                Some(a) => {
                    if latest != Some(a) {
                        drop(lock);
                        return refuse(
                            req.status,
                            "stale_attempt",
                            2,
                            format!(
                                "requested attempt {a} for task {task} does not match latest {latest:?}"
                            ),
                        );
                    }
                    a
                }
                None => match latest {
                    Some(a) => a,
                    None => {
                        drop(lock);
                        return refuse(
                            req.status,
                            "stale_attempt",
                            2,
                            format!("task {task} has no reserved attempt"),
                        );
                    }
                },
            };

            // Step 4: check existing `worker-*` leaves.
            // - Any populated leaf with live supervisor -> `already_running`.
            // - Any empty leaf with live supervisor (when `!gate_live_sup`) -> wait up to 2s
            //   (dropping `run.lock` briefly so the old supervisor can acquire `run.lock` to clean up),
            //   then re-acquire `run.lock` and re-check steps 2–4. If still live after 2s -> `already_running`.
            // - Any leaf whose supervisor is dead (or missing receipt) -> orphan -> kill & remove, re-check.
            let leaves = scope
                .leaves()
                .map_err(|e| (format!("scope exec: cannot list leaves: {e}"), 1))?;
            let mut need_wait_for_old_sup = false;
            let mut cleared_orphan = false;
            for existing in leaves {
                if !existing.name().starts_with("worker-") {
                    continue;
                }
                let populated = existing.populated().unwrap_or(false);
                let receipt = read_receipt(&repo.common, req.run, existing.name());
                let sup_alive = receipt.as_ref().is_some_and(receipt_supervisor_alive);

                if populated {
                    if sup_alive {
                        drop(lock);
                        return refuse(
                            req.status,
                            "already_running",
                            2,
                            format!("worker leaf {} already has active members", existing.name()),
                        );
                    }
                    // Populated leaf with dead/zombie/missing supervisor -> orphan! Clear it.
                    let _ = kill_leaf(
                        &existing,
                        &repo.common,
                        req.run,
                        Instant::now() + KILL_TIMEOUT,
                    );
                    let _ = existing.remove();
                    remove_receipt(&repo.common, req.run, existing.name());
                    cleared_orphan = true;
                } else if sup_alive && !seams::disabled("gate_live_sup") {
                    // Empty leaf, but old supervisor is still alive and cleaning up!
                    need_wait_for_old_sup = true;
                } else if !sup_alive {
                    // Empty orphan leaf with dead supervisor: clean up stale dir & receipt.
                    let _ = existing.remove();
                    remove_receipt(&repo.common, req.run, existing.name());
                }
            }

            if cleared_orphan {
                continue;
            }
            if need_wait_for_old_sup {
                let dl =
                    *live_sup_deadline.get_or_insert_with(|| Instant::now() + LIVE_SUPERVISOR_WAIT);
                if Instant::now() >= dl {
                    drop(lock);
                    return refuse(
                        req.status,
                        "already_running",
                        2,
                        "previous worker supervisor is still finishing cleanup",
                    );
                }
                // Release run.lock briefly so the old supervisor can acquire run.lock for §4.5 cleanup!
                drop(lock);
                std::thread::sleep(Duration::from_millis(50));
                lock = match dir.lock_timeout(GATE_LOCK_TIMEOUT) {
                    Ok(l) => l,
                    Err(_) => {
                        return refuse(
                            req.status,
                            "busy",
                            3,
                            format!("timed out re-acquiring run lock on {}", req.run),
                        );
                    }
                };
                continue;
            }
            break (task, attempt);
        }
    };

    // Step 5: create leaf `worker-<attempt>`, write `preparing` receipt, build child command.
    let leaf_name = format!("worker-{attempt}");
    let leaf = scope.leaf(&leaf_name).map_err(|e| {
        (
            format!("scope exec: cannot create leaf {leaf_name}: {e}"),
            1,
        )
    })?;

    let sup_stamp = self_process_stamp();
    let boot_id = current_boot_id();
    let created = now_unix_secs();
    let preparing = LeafReceipt {
        schema: RECEIPT_SCHEMA,
        state: "preparing".to_owned(),
        run: req.run.to_owned(),
        leaf: leaf_name.clone(),
        role: req.role.to_owned(),
        task: task.clone(),
        attempt,
        supervisor: sup_stamp,
        boot_id: boot_id.clone(),
        created,
        child: None,
        argv0: Some(req.argv[0].clone()),
    };
    write_receipt(&repo.common, req.run, &preparing).map_err(|e| {
        (
            format!("scope exec: cannot write preparing receipt: {e}"),
            1,
        )
    })?;

    let cmd = build_worker_command(
        req.argv,
        req.child_cwd.as_deref(),
        req.run,
        &leaf_name,
        &resolved.json,
    );

    // Prepare watcher thread (activated strictly inside `after_admit_byte`).
    let watch_active = Arc::new(AtomicBool::new(false));
    let watch_stop = Arc::new(AtomicBool::new(false));
    let intent_triggered = Arc::new(AtomicBool::new(false));
    let run_dir_path = repo.common.join("agent-flow").join("runs").join(req.run);

    let watcher_handle = if !seams::disabled("sup_watch") {
        let watch_leaf = leaf
            .try_clone()
            .map_err(|e| (format!("scope exec: clone leaf for watcher: {e}"), 1))?;
        let wa = Arc::clone(&watch_active);
        let ws = Arc::clone(&watch_stop);
        let it = Arc::clone(&intent_triggered);
        let intent_path = run_dir_path.join("abort.intent");
        let common_c = repo.common.clone();
        let run_c = req.run.to_owned();
        Some(std::thread::spawn(move || {
            while !ws.load(Ordering::Acquire) {
                if wa.load(Ordering::Acquire) && intent_path.exists() {
                    it.store(true, Ordering::Release);
                    let _ = kill_leaf(
                        &watch_leaf,
                        &common_c,
                        &run_c,
                        Instant::now() + KILL_TIMEOUT,
                    );
                    break;
                }
                std::thread::sleep(SUP_WATCH_INTERVAL);
            }
        }))
    } else {
        None
    };

    // Hold `run.lock` across `admit(...)` (Step 6) and release it inside `after_admit_byte` (Step 7).
    let lock_slot = Mutex::new(Some(lock));
    let refused_step6 = AtomicBool::new(false);
    let intent_seen_step6 = AtomicBool::new(false);
    let confine = !seams::disabled("landlock");

    interrupt_handlers(true);

    let mut after_admit = || {
        // CONTRACTS.md §5.1 step 7: release run.lock STRICTLY AFTER byte `1` was sent.
        if let Ok(mut guard) = lock_slot.lock() {
            let _ = guard.take();
        }
        watch_active.store(true, Ordering::Release);
    };

    let mut post_cleanup =
        |leaf_ref: &Leaf, reason: PostCleanupReason| -> io::Result<LeafCleanupStatus> {
            watch_stop.store(true, Ordering::Release);

            // Intent takeover path (§4.5): if abort.intent appeared (and sup_watch is enabled),
            // kill our leaf and drive reconciliation to convergence before exiting.
            let saw_intent = intent_triggered.load(Ordering::Acquire) || dir.has("abort.intent");
            if saw_intent && !seams::disabled("sup_watch") {
                let _ = kill_leaf(
                    leaf_ref,
                    &repo.common,
                    req.run,
                    Instant::now() + KILL_TIMEOUT,
                );
                let cap_deadline = Instant::now() + SUP_RECONCILE_CAP;
                loop {
                    match reconcile_aborted_run(&repo.leader, &repo.common, req.run, cap_deadline) {
                        Ok(true) => break,
                        Ok(false) if Instant::now() < cap_deadline => {
                            std::thread::sleep(Duration::from_millis(150));
                        }
                        _ => break,
                    }
                }
                return Ok(LeafCleanupStatus {
                    emptied: true,
                    removed: true,
                });
            }

            // Normal (no-intent) cleanup path (§4.5).
            if reason == PostCleanupReason::ChildExited {
                seams::fault("sup.child_exited").map_err(|(m, _)| io::Error::other(m))?;
            }

            if seams::disabled("sup_identity") {
                let emptied = kill_leaf(
                    leaf_ref,
                    &repo.common,
                    req.run,
                    Instant::now() + KILL_TIMEOUT,
                )
                .unwrap_or(false);
                let removed = leaf_ref.remove().unwrap_or(false);
                remove_receipt(&repo.common, req.run, leaf_ref.name());
                return Ok(LeafCleanupStatus { emptied, removed });
            }

            // Acquire run.lock (5s). If unavailable, cede cleanup cleanly without killing anything.
            let Ok(cleanup_lock) = dir.lock_timeout(CLEANUP_LOCK_TIMEOUT) else {
                return Ok(LeafCleanupStatus {
                    emptied: false,
                    removed: false,
                });
            };

            // Re-check receipt ownership under run.lock.
            let owned = read_receipt(&repo.common, req.run, leaf_ref.name())
                .is_some_and(|r| r.supervisor == sup_stamp && r.boot_id == boot_id);
            if !owned {
                drop(cleanup_lock);
                return Ok(LeafCleanupStatus {
                    emptied: true,
                    removed: true,
                });
            }

            let emptied = kill_leaf(
                leaf_ref,
                &repo.common,
                req.run,
                Instant::now() + KILL_TIMEOUT,
            )
            .unwrap_or(false);
            let removed = leaf_ref.remove().unwrap_or(false);
            remove_receipt(&repo.common, req.run, leaf_ref.name());
            drop(cleanup_lock);
            Ok(LeafCleanupStatus { emptied, removed })
        };

    let mut admit = |child: ProcessIdentity| -> io::Result<()> {
        // Step 5 completed (child PID observed in leaf.members()).
        seams::fault("scope.joined").map_err(|(m, _)| io::Error::other(m))?;

        // Step 6: re-check desired == live (including abort.intent) while STILL holding run.lock!
        if !seams::disabled("gate_recheck") && !seams::disabled("spawn_gate") {
            let bytes = dir.read_ledger()?;
            let read = af_core::read(&bytes, req.run);
            let has_intent = intent_pending(dir, &read.ledger.records);
            if has_intent || desired_state(dir, &read) != DesiredState::Live {
                refused_step6.store(true, Ordering::Release);
                intent_seen_step6.store(has_intent, Ordering::Release);
                return Err(io::Error::other("run_not_live"));
            }
        }

        // Step 6 passed: write `admitted` receipt, then flush status line BEFORE exec!
        let admitted_receipt = LeafReceipt {
            schema: RECEIPT_SCHEMA,
            state: "admitted".to_owned(),
            run: req.run.to_owned(),
            leaf: leaf_name.clone(),
            role: req.role.to_owned(),
            task: task.clone(),
            attempt,
            supervisor: sup_stamp,
            boot_id: boot_id.clone(),
            created,
            child: Some(ProcessStamp {
                pid: child.pid,
                start_time: child.start_time,
            }),
            argv0: Some(req.argv[0].clone()),
        };
        write_receipt(&repo.common, req.run, &admitted_receipt)?;
        write_status_line(
            req.status,
            &json!({
                "scope": "admitted",
                "run": req.run,
                "leaf": leaf_name,
                "pid": child.pid,
            }),
        )?;
        seams::fault("scope.admitted").map_err(|(m, _)| io::Error::other(m))?;
        Ok(())
    };

    let admission = LeafAdmission::new(&leaf, req.stdio, confine, JOIN_CONFIRM_TIMEOUT)
        .with_expected_ppid(req.expected_ppid)
        .with_after_admit_byte(&mut after_admit)
        .with_post_cleanup(&mut post_cleanup);

    let limits = Limits {
        timeout: WORKER_RUN_TIMEOUT,
        grace: WORKER_SIGNAL_GRACE,
        output_limit: PIPE_OUTPUT_LIMIT,
    };

    let run_result = run_admitted_in_leaf(cmd, limits, admission, &mut admit);

    // Ensure lock is released and watcher thread is joined on all exit paths.
    if let Ok(mut guard) = lock_slot.lock() {
        let _ = guard.take();
    }
    watch_stop.store(true, Ordering::Release);
    if let Some(handle) = watcher_handle {
        let _ = handle.join();
    }

    match run_result {
        Ok(outcome) => {
            if req.stdio == StdioMode::Pipe {
                if !outcome.stderr.is_empty() {
                    let _ = io::stderr().write_all(&outcome.stderr);
                    let _ = io::stderr().flush();
                }
                if !outcome.stdout.is_empty() {
                    let _ = io::stdout().write_all(&outcome.stdout);
                    let _ = io::stdout().flush();
                }
            }
            let code = if let Some(c) = outcome.exit_code {
                u8::try_from(c).unwrap_or(1)
            } else if let Some(sig) = outcome.signal {
                u8::try_from(128 + sig).unwrap_or(1)
            } else {
                1
            };
            Ok((String::new(), code))
        }
        Err(e) => {
            // Remove preparing receipt on pre-admission failure/refusal.
            remove_receipt(&repo.common, req.run, &leaf_name);
            if refused_step6.load(Ordering::Acquire) {
                let _ = write_status_line(
                    req.status,
                    &json!({"scope": "refused", "code": "run_not_live"}),
                );
                if intent_seen_step6.load(Ordering::Acquire) && !seams::disabled("sup_watch") {
                    let _ = reconcile_aborted_run(
                        &repo.leader,
                        &repo.common,
                        req.run,
                        Instant::now() + Duration::from_secs(10),
                    );
                }
                return Err((
                    format!("run_not_live: run {} became non-live before admit", req.run),
                    2,
                ));
            }
            Err((format!("scope exec: {e}"), 1))
        }
    }
}

/// Build the child `Command` with CONTRACTS.md §5.4 environment rules.
fn build_worker_command(
    argv: &[String],
    child_cwd: Option<&Path>,
    run: &str,
    leaf_name: &str,
    scope_json: &ScopeJson,
) -> Command {
    let mut cmd = Command::new(&argv[0]);
    if argv.len() > 1 {
        cmd.args(&argv[1..]);
    }
    if let Some(cwd) = child_cwd {
        cmd.current_dir(cwd);
    }

    // AGENT_FLOW_STATE_ROOT: pinned state_root from `<run_dir>/scope.json`.
    if let Some(sr) = &scope_json.state_root {
        cmd.env("AGENT_FLOW_STATE_ROOT", sr);
    } else {
        let env = af_install::state_root::Env::from_process();
        if let Ok(sr) = af_install::state_root::state_root(&env) {
            cmd.env("AGENT_FLOW_STATE_ROOT", sr);
        }
    }

    // PATH: supervisor executable directory prepended to scope.json path_env (or inherited PATH).
    let base_path = scope_json
        .path_env
        .clone()
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        let prefix = exe_dir.to_string_lossy();
        let combined = if base_path.is_empty() {
            prefix.into_owned()
        } else {
            format!("{prefix}:{base_path}")
        };
        cmd.env("PATH", combined);
    } else if !base_path.is_empty() {
        cmd.env("PATH", base_path);
    }

    cmd.env("AF_RUN", run);
    cmd.env("AF_SCOPE_LEAF", leaf_name);
    cmd.env_remove("DBUS_SESSION_BUS_ADDRESS");

    // Non-test-seams builds strip all `AF_TEST_*` variables (CONTRACTS.md §5.4).
    #[cfg(not(feature = "test-seams"))]
    {
        for (k, _) in std::env::vars_os() {
            if let Some(name) = k.to_str()
                && name.starts_with("AF_TEST_")
            {
                cmd.env_remove(&k);
            }
        }
    }

    cmd
}

// --- Read-only helpers for `af doctor` (CONTRACTS.md §3.10) --------------------------------

/// Build the `scope` object for `af doctor` (strictly read-only, deterministic).
pub fn doctor_scope_json(leader: &Path, common: &Path, cwd: &Path) -> Value {
    // If cwd is inside a run's checkout, read that run's pinned `<run_dir>/scope.json` first.
    let views = runsel::all(leader, common);
    let pinned_sj = runsel::by_checkout(&views, cwd).and_then(|v| {
        let run_dir = common.join("agent-flow").join("runs").join(&v.run);
        read_scope_json(&run_dir).ok().flatten()
    });
    let sj = pinned_sj.or_else(|| {
        let env = af_install::state_root::Env::from_process();
        let state = af_install::state_root::state_root(&env).ok()?;
        read_scope_json(&state).ok().flatten()
    });

    let lock_evidence = Path::new("/proc/locks").is_file();
    #[cfg(target_os = "linux")]
    let landlock_ok = matches!(
        af_sandbox::landlock::probe(),
        af_sandbox::Backend::Landlock { .. }
    );
    #[cfg(not(target_os = "linux"))]
    let landlock_ok = false;
    let containment = if landlock_ok { "landlock" } else { "none" };

    match sj {
        Some(sj) => {
            let can_freeze = sj.root.join("cgroup.freeze").exists();
            let can_kill = sj.root.join("cgroup.kill").exists();
            let grade =
                if sj.grade == GRADE_A && can_freeze && can_kill && lock_evidence && landlock_ok {
                    GRADE_A
                } else {
                    "none"
                };
            json!({
                "grade": grade,
                "root": sj.root,
                "can_freeze": can_freeze,
                "can_kill": can_kill,
                "lock_evidence": lock_evidence,
                "containment": containment,
            })
        }
        None => json!({
            "grade": "none",
            "root": Value::Null,
            "can_freeze": false,
            "can_kill": false,
            "lock_evidence": lock_evidence,
            "containment": containment,
        }),
    }
}

/// Build the `self` object (`{exe, sha256, version}`) for `af doctor`.
pub fn doctor_self_json() -> Value {
    let exe = std::env::current_exe().ok();
    let sha256 = exe
        .as_deref()
        .and_then(|p| fs::read(p).ok())
        .map(|bytes| af_core::ledger::sha256_hex(&bytes));
    json!({
        "exe": exe.map(|p| p.to_string_lossy().into_owned()),
        "sha256": sha256,
        "version": crate::VERSION,
    })
}

/// Read-only scan of runs in `common` that still have pending abort/cleanup work.
pub fn pending_cleanup_entries(leader: &Path, common: &Path) -> Vec<Value> {
    let runs_dir = common.join("agent-flow").join("runs");
    let Ok(entries) = fs::read_dir(&runs_dir) else {
        return Vec::new();
    };
    let mut run_ids: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_owned();
            runsel::is_uuidv7(&name).then_some(name)
        })
        .collect();
    run_ids.sort();

    let mut out = Vec::new();
    for run_id in run_ids {
        let Ok(dir) = RunDir::open(common, &run_id) else {
            continue;
        };
        if !dir.has("abort.intent") {
            continue;
        }
        let mut pending: Vec<String> = Vec::new();
        if let Ok(bytes) = dir.read_ledger() {
            let read = af_core::read(&bytes, &run_id);
            if intent_pending(&dir, &read.ledger.records) {
                pending.push("promote".to_owned());
            }
        }
        if claim::exists(leader, &run_id) {
            pending.push("claim".to_owned());
        }
        if receipts_dir(common, &run_id)
            .read_dir()
            .ok()
            .is_some_and(|mut it| it.any(|e| e.is_ok()))
        {
            pending.push("receipt".to_owned());
        }
        if !pending.is_empty() {
            out.push(json!({
                "run": run_id,
                "pending": pending,
                "recovery": [],
            }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RUN: &str = "0194b8c0-1234-7000-8000-000000000001";

    #[test]
    fn parse_scope_init_variants() {
        assert_eq!(parse(&["init"]), Some(ScopeCommand::Init { root: None }));
        assert_eq!(
            parse(&["init", "--root", "/sys/fs/cgroup/afdesk"]),
            Some(ScopeCommand::Init {
                root: Some(PathBuf::from("/sys/fs/cgroup/afdesk"))
            })
        );
        assert_eq!(
            parse(&["init", "--root", "relative/path"]),
            Some(ScopeCommand::Init {
                root: Some(PathBuf::from("relative/path"))
            })
        );
        for bad in [
            &[][..],
            &["exec"][..],
            &["init", "--root"][..],
            &["init", "--root", ""][..],
            &["init", "--root", "--bogus"][..],
            &["init", "--root", "/a", "--root", "/b"][..],
            &["init", "--unknown"][..],
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn parse_scope_exec_variants() {
        let parsed = parse(&[
            "exec",
            "--run",
            SAMPLE_RUN,
            "--role",
            "worker",
            "--attempt",
            "1",
            "--",
            "echo",
            "hi",
        ]);
        assert_eq!(
            parsed,
            Some(ScopeCommand::Exec(ScopeExecOpts {
                run: SAMPLE_RUN.to_owned(),
                role: "worker".to_owned(),
                task: None,
                attempt: 1,
                stdio: StdioMode::Inherit,
                status: None,
                argv: vec!["echo".to_owned(), "hi".to_owned()],
            }))
        );

        let full = parse(&[
            "exec",
            "--run",
            SAMPLE_RUN,
            "--role",
            "worker",
            "--task",
            "t1",
            "--attempt",
            "0",
            "--stdio",
            "pipe",
            "--status-file",
            "/tmp/s.jsonl",
            "--",
            "true",
        ]);
        assert_eq!(
            full,
            Some(ScopeCommand::Exec(ScopeExecOpts {
                run: SAMPLE_RUN.to_owned(),
                role: "worker".to_owned(),
                task: Some("t1".to_owned()),
                attempt: 0,
                stdio: StdioMode::Pipe,
                status: Some(StatusTarget::File(PathBuf::from("/tmp/s.jsonl"))),
                argv: vec!["true".to_owned()],
            }))
        );

        let with_fd = parse(&[
            "exec",
            "--run",
            SAMPLE_RUN,
            "--role",
            "worker",
            "--attempt",
            "2",
            "--status-fd",
            "3",
            "--",
            "true",
        ]);
        assert_eq!(
            with_fd,
            Some(ScopeCommand::Exec(ScopeExecOpts {
                run: SAMPLE_RUN.to_owned(),
                role: "worker".to_owned(),
                task: None,
                attempt: 2,
                stdio: StdioMode::Inherit,
                status: Some(StatusTarget::Fd(3)),
                argv: vec!["true".to_owned()],
            }))
        );

        for bad in [
            // Missing `--` or empty argv
            &[
                "exec",
                "--run",
                SAMPLE_RUN,
                "--role",
                "worker",
                "--attempt",
                "1",
            ][..],
            &[
                "exec",
                "--run",
                SAMPLE_RUN,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--",
            ][..],
            // Both status-fd and status-file
            &[
                "exec",
                "--run",
                SAMPLE_RUN,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--status-fd",
                "3",
                "--status-file",
                "/tmp/a",
                "--",
                "true",
            ][..],
            // Invalid role
            &[
                "exec",
                "--run",
                SAMPLE_RUN,
                "--role",
                "other",
                "--attempt",
                "1",
                "--",
                "true",
            ][..],
            // Invalid stdio
            &[
                "exec",
                "--run",
                SAMPLE_RUN,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--stdio",
                "tty",
                "--",
                "true",
            ][..],
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn parse_work_variants() {
        assert_eq!(
            parse_work(&[]),
            Some(WorkOpts {
                run: None,
                argv: vec![],
            })
        );
        assert_eq!(
            parse_work(&["--run", SAMPLE_RUN, "--", "sh", "-c", "true"]),
            Some(WorkOpts {
                run: Some(SAMPLE_RUN.to_owned()),
                argv: vec!["sh".to_owned(), "-c".to_owned(), "true".to_owned()],
            })
        );
        assert_eq!(parse_work(&["--"]), None);
        assert_eq!(parse_work(&["--run", "not-a-uuid"]), None);
    }

    #[test]
    fn leaf_receipt_roundtrips_preparing_and_admitted() {
        let prep = LeafReceipt {
            schema: RECEIPT_SCHEMA,
            state: "preparing".to_owned(),
            run: SAMPLE_RUN.to_owned(),
            leaf: "worker-1".to_owned(),
            role: "worker".to_owned(),
            task: "t1".to_owned(),
            attempt: 1,
            supervisor: ProcessStamp {
                pid: 1234,
                start_time: 567890,
            },
            boot_id: "boot-1".to_owned(),
            created: 1_700_000_000,
            child: None,
            argv0: None,
        };
        let s = serde_json::to_string(&prep).unwrap();
        assert!(!s.contains("child"));
        assert!(!s.contains("argv0"));
        assert_eq!(serde_json::from_str::<LeafReceipt>(&s).unwrap(), prep);
    }
}
