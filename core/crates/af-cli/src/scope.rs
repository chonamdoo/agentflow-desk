//! Execution scope management, admission gate, and worker supervision
//! (CONTRACTS.md §3.2, §4.1–§4.5, §5.1, §5.3–§5.4, §6.2, §6.4–§6.5, §11, §14).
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

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_core::ledger::Record;
pub(crate) use af_core::record::AbortCause;
use af_core::record::Payload;
use af_sandbox::cgroup::{
    GRADE_A, GRADE_C, GRADE_D, InitError, Leaf, Root, SCOPE_SCHEMA, Scope, ScopeJson,
    join_self_hint, read_scope_json, read_scope_json_in_dir,
};
use af_sandbox::groups::{
    GroupKeeperIdentity, GroupMember, PinnedProcess, ProcessGroup, ProcessOrigin, ProcessTable,
    check_deadline, pin_group_member, pin_verified_pid, process_stamp_live, retire_group_keeper,
    retire_group_keeper_if, signal_group_member,
};
use af_sandbox::supervise::{
    GroupAdmission, LeafAdmission, LeafCleanupStatus, Limits, PostCleanupReason, ProcessIdentity,
    StdioMode, dup_fd_to_file, interrupt_handlers, run_admitted_in_group, run_admitted_in_leaf,
    start_time_of,
};
use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, fstat, fsync, linkat, mkdirat, open, openat, renameat,
    statat, unlinkat,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::principal::{self, Principal};
use crate::store::{
    AppendError, COMMIT_GATE_TIMEOUT, RunDir, RunLock, check_cleanup_deadline,
    lock_commit_gate_in_with_budget,
};
use crate::{Outcome, claim, line, runsel, seams, start};

/// Schema version of `<run_dir>/scope/<leaf>.json` receipts (CONTRACTS.md §4.4).
pub const RECEIPT_SCHEMA: u32 = 1;

/// Schema version of `<run_dir>/abort.intent` (CONTRACTS.md §2.3).
pub const INTENT_SCHEMA: u32 = 1;

/// Gate `run.lock` acquisition deadline (CONTRACTS.md §5.1 step 1, §12).
pub(crate) const GATE_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// Gate step 4 wait for a live old supervisor to finish cleanup (CONTRACTS.md §5.1, §12).
pub(crate) const LIVE_SUPERVISOR_WAIT: Duration = Duration::from_secs(2);

/// Gate step 4 bounded overall deadline for orphan leaf cleanup.
const ORPHAN_CLEANUP_DEADLINE: Duration = Duration::from_secs(5);

/// Gate step 5 join confirmation deadline (CONTRACTS.md §5.1, §12).
pub(crate) const JOIN_CONFIRM_TIMEOUT: Duration = Duration::from_secs(5);

/// Supervisor `run.lock` cleanup timeout (CONTRACTS.md §4.5).
pub(crate) const CLEANUP_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// Leaf/scope kill confirmation timeout (CONTRACTS.md §12).
pub(crate) const KILL_TIMEOUT: Duration = Duration::from_secs(5);

/// Freeze confirmation timeout (CONTRACTS.md §12).
const FREEZE_TIMEOUT: Duration = Duration::from_secs(5);

/// Supervisor `abort.intent` polling interval (CONTRACTS.md §4.5: 0.5s).
const SUP_WATCH_INTERVAL: Duration = Duration::from_millis(500);

/// Supervisor intent takeover reconciliation cap when only lock_holder remains (§4.5, §12).
const SUP_RECONCILE_CAP: Duration = Duration::from_secs(60);

/// Safe long-running timeout for interactive worker supervision (~365 days).
pub(crate) const WORKER_RUN_TIMEOUT: Duration = Duration::from_secs(365 * 24 * 3600);

/// SIGINT/SIGTERM/SIGHUP grace window before supervisor cleans up leaf (§4.5).
const WORKER_SIGNAL_GRACE: Duration = Duration::from_secs(2);

/// Pipe mode capture limit per stream (4 MiB).
pub(crate) const PIPE_OUTPUT_LIMIT: usize = 4 * 1024 * 1024;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

// --- CLI parsing ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
pub enum ScopeCommand {
    Init {
        root: Option<PathBuf>,
        delegate: bool,
        grade: Option<String>,
    },
    Exec(ScopeExecOpts),
    Keeper,
    ExecRole(crate::roles::RoleExecOpts),
    EndRole {
        role: String,
        project: String,
    },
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
        ["exec", rest @ ..] => {
            if let Some(role_opts) = crate::roles::parse_exec_role(rest) {
                return Some(ScopeCommand::ExecRole(role_opts));
            }
            parse_exec(rest).map(ScopeCommand::Exec)
        }
        ["end", rest @ ..] => crate::roles::parse_end_role(rest)
            .map(|(role, project)| ScopeCommand::EndRole { role, project }),
        ["keeper"] => Some(ScopeCommand::Keeper),
        _ => None,
    }
}

fn parse_init(rest: &[&str]) -> Option<ScopeCommand> {
    let mut root = None;
    let mut delegate = false;
    let mut grade = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--root" => {
                let val = *rest.get(i + 1)?;
                if val.is_empty() || val.starts_with("--") || root.is_some() || delegate {
                    return None;
                }
                root = Some(PathBuf::from(val));
                i += 2;
            }
            "--delegate" => {
                if delegate || root.is_some() || grade.is_some() {
                    return None;
                }
                delegate = true;
                i += 1;
            }
            "--grade" => {
                let val = *rest.get(i + 1)?;
                if val.is_empty() || val.starts_with("--") || grade.is_some() || delegate {
                    return None;
                }
                grade = Some(val.to_owned());
                i += 2;
            }
            _ => return None,
        }
    }
    Some(ScopeCommand::Init {
        root,
        delegate,
        grade,
    })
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
                if !matches!(val, "worker" | "task") || role.is_some() {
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
    let role = role?;
    if role == "task" {
        let t = task.as_deref()?;
        if !is_valid_task_component(t) {
            return None;
        }
    }
    Some(ScopeExecOpts {
        run: run?,
        role,
        task,
        attempt: attempt?,
        stdio,
        status,
        argv,
    })
}

/// True if `s` is a valid task identifier component for `task-<task>-<attempt>` leaves.
pub fn is_valid_task_component(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// Parse a `task-<task>-<attempt>` leaf directory name into `(task, attempt)`.
pub fn parse_task_leaf_name(name: &str) -> Option<(&str, u64)> {
    let rest = name.strip_prefix("task-")?;
    let (task, att_str) = rest.rsplit_once('-')?;
    if !is_valid_task_component(task)
        || att_str.is_empty()
        || !att_str.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let attempt = att_str.parse::<u64>().ok()?;
    Some((task, attempt))
}

/// True if `attempt.cancelled` has been recorded for `(task, attempt)`.
pub fn attempt_cancelled(records: &[Record], task: &str, attempt: u64) -> bool {
    records.iter().any(|r| {
        matches!(
            &r.payload,
            Payload::AttemptCancelled(c) if c.task == task && c.attempt == attempt
        )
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
        ScopeCommand::Init {
            root,
            delegate,
            grade,
        } => run_init(root.as_deref(), *delegate, grade.as_deref()),
        ScopeCommand::Exec(opts) => run_exec(opts),
        ScopeCommand::Keeper => run_keeper(),
        ScopeCommand::ExecRole(opts) => crate::roles::run_exec_role(opts),
        ScopeCommand::EndRole { role, project } => crate::roles::run_end_role(role, project),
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
    pub child_unique_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pgid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pgid_leader_start_time: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv0: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader: Option<ProcessStamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader_start_time: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_keeper: Option<GroupKeeperIdentity>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub witnessed_members: BTreeSet<(u32, u64)>,
}

impl LeafReceipt {
    pub(crate) fn prepare_task(
        common: &Path,
        run: &str,
        leaf: &str,
        task: &str,
        attempt: u64,
    ) -> io::Result<Self> {
        let receipt = Self {
            schema: RECEIPT_SCHEMA,
            state: "preparing".to_owned(),
            run: run.to_owned(),
            leaf: leaf.to_owned(),
            role: if leaf.starts_with("task-") {
                "task".to_owned()
            } else {
                "worker".to_owned()
            },
            task: task.to_owned(),
            attempt,
            supervisor: self_process_stamp()?,
            boot_id: current_boot_id(),
            created: now_unix_secs(),
            child: None,
            child_unique_id: None,
            pgid: None,
            pgid_leader_start_time: None,
            worktree: None,
            argv0: None,
            leader: None,
            leader_start_time: None,
            sid: None,
            origin: None,
            group_keeper: None,
            witnessed_members: BTreeSet::new(),
        };
        write_receipt(common, run, &receipt)?;
        Ok(receipt)
    }

    pub(crate) fn admit_task_then<T>(
        &self,
        common: &Path,
        child: ProcessStamp,
        argv0: &str,
        publish: impl FnOnce(Self) -> io::Result<T>,
    ) -> io::Result<T> {
        let receipt = Self {
            state: "admitted".to_owned(),
            child: Some(child),
            argv0: safe_argv0(argv0),
            ..self.clone()
        };
        seams::fault("scope.admitted").map_err(|(m, _)| io::Error::other(m))?;
        write_receipt(common, &self.run, &receipt)?;
        publish(receipt)
    }

    fn matches_task_leaf(&self) -> bool {
        matches!(self.role.as_str(), "worker" | "task")
            && !self.task.is_empty()
            && self.attempt > 0
            && self.leaf == format!("task-{}-{}", self.task, self.attempt)
            && matches!(
                (self.state.as_str(), &self.child),
                ("preparing", None) | ("admitted", Some(_))
            )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbortIntent {
    pub schema: u32,
    pub run: String,
    pub cause: AbortCause,
    pub ts: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesiredState {
    Aborted,
    Done,
    Live,
    Paused,
    Held,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseRequest {
    pub schema: u32,
    pub run: String,
    pub leaf: String,
    pub supervisor: ProcessStamp,
    pub boot_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReconcileOutcome {
    Converged,
    LockHolderPending,
    Pending {
        items: Vec<String>,
        scope_emptied: bool,
        scope_removed: bool,
    },
}

#[derive(Debug)]
pub struct ResolvedScope {
    pub root: Option<Root>,
    pub json: ScopeJson,
}

/// Authoritative result of resolving and opening a run's execution scope
/// (never conflates missing scope with a resolution/open error).
#[derive(Debug)]
pub enum RunScopeLookup {
    /// Run pins a scope root and `run-<id>` cgroup currently exists.
    Active {
        state_root: Option<PathBuf>,
        scope: Scope,
    },
    ActiveGradeC {
        state_root: Option<PathBuf>,
    },
    /// Run pins a scope root, but the cgroup root or `run-<id>` cgroup does not exist.
    NoActiveScope {
        state_root: Option<PathBuf>,
    },
    /// Run has no pinned `scope.json` (unscoped / legacy run).
    Unscoped,
    /// Resolving `scope.json` or opening `run-<id>` failed (fail-closed!).
    Error(String),
}

impl RunScopeLookup {
    pub fn has_no_active_scope(&self) -> bool {
        matches!(self, Self::NoActiveScope { .. })
    }

    pub fn pinned_state_root(&self) -> Option<&Path> {
        match self {
            RunScopeLookup::Active { state_root, .. }
            | RunScopeLookup::ActiveGradeC { state_root, .. }
            | RunScopeLookup::NoActiveScope { state_root } => state_root.as_deref(),
            RunScopeLookup::Unscoped | RunScopeLookup::Error(_) => None,
        }
    }
}

/// Strictly READ-ONLY lookup of `run`'s scope for `abort`, `reconcile`, `sweep`,
/// and `doctor` (ZERO `fork()`, ZERO Landlock probes, ZERO `mkdir` on cgroups — #130 M2).
/// Only execution gates (`run_exec`, `run_work`) call `resolve_run_scope` (`ensure_from_run`).
pub fn lookup_run_scope(common: &Path, run: &str) -> RunScopeLookup {
    let template = seams::disabled("run_scope_pin");
    let dir = if template {
        let env = af_install::state_root::Env::from_process();
        let Ok(state) = af_install::state_root::state_root(&env) else {
            #[cfg(target_os = "macos")]
            return lookup_macos_run_scope(common, run, None, template);
            #[cfg(not(target_os = "macos"))]
            return RunScopeLookup::Unscoped;
        };
        state
    } else {
        common.join("agent-flow").join("runs").join(run)
    };
    let json = match if template {
        read_scope_json(&dir)
    } else {
        read_run_scope_json(common, run)
    } {
        Ok(json) => json,
        Err(e) if template => {
            return RunScopeLookup::Error(format!("read template scope.json: {e}"));
        }
        Err(e) => return RunScopeLookup::Error(format!("read scope.json: {e}")),
    };
    if !cfg!(target_os = "macos") && json.as_ref().is_some_and(|j| j.grade == GRADE_C) {
        return RunScopeLookup::ActiveGradeC {
            state_root: json.and_then(|j| j.state_root),
        };
    }
    #[cfg(target_os = "macos")]
    {
        lookup_macos_run_scope(common, run, json, template)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let Some(json) = json else {
            return RunScopeLookup::Unscoped;
        };
        let state_root = json.state_root;
        let root = if template {
            Root::from_template(&dir)
        } else {
            Root::from_run(&dir)
        };
        match root {
            Ok(Some(root)) => match root.open_scope(run) {
                Ok(Some(scope)) => RunScopeLookup::Active { state_root, scope },
                Ok(None) => RunScopeLookup::NoActiveScope { state_root },
                Err(e) => RunScopeLookup::Error(format!("open scope: {e}")),
            },
            Ok(None) => RunScopeLookup::Unscoped,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                RunScopeLookup::NoActiveScope { state_root }
            }
            Err(e) if template => RunScopeLookup::Error(format!("open template root: {e}")),
            Err(e) => RunScopeLookup::Error(format!("open run scope root: {e}")),
        }
    }
}

#[cfg(target_os = "macos")]
fn lookup_macos_run_scope(
    common: &Path,
    run: &str,
    json: Option<ScopeJson>,
    template: bool,
) -> RunScopeLookup {
    let has_receipts = match list_receipt_names(common, run) {
        Ok(names) => !names.is_empty(),
        Err(e) if e.kind() == io::ErrorKind::NotFound && json.is_none() => false,
        Err(e) => return RunScopeLookup::Error(format!("list scope receipts: {e}")),
    };
    let Some(json) = json else {
        return if has_receipts {
            RunScopeLookup::Error("missing scope.json with scope receipts".to_owned())
        } else {
            RunScopeLookup::Unscoped
        };
    };
    let state_root = json.state_root;
    if !template && state_root.is_none() {
        return RunScopeLookup::Error(
            "run scope.json missing required 'state_root' field".to_owned(),
        );
    }
    if json.grade != GRADE_D {
        if json.grade == "C" && !has_receipts {
            return RunScopeLookup::NoActiveScope { state_root };
        }
        return RunScopeLookup::Error(format!("unverified macOS scope grade {:?}", json.grade));
    }
    if !has_receipts {
        return RunScopeLookup::NoActiveScope { state_root };
    }
    match Root::open_existing_path(&json.root).and_then(|root| {
        root.ok_or_else(|| io::Error::other("missing Grade D scope root"))?
            .scope(run)
    }) {
        Ok(scope) => RunScopeLookup::Active { state_root, scope },
        Err(e) => RunScopeLookup::Error(format!("open scope: {e}")),
    }
}

/// Confirm `populated 0` under `run.lock` across any abort/reconcile branch,
/// returning `(empty_confirmed, canonical_§6.3_pending_items)` (CONTRACTS.md §6.2, §6.3).
pub fn confirm_empty_under_lock(
    lookup: &RunScopeLookup,
    common: &Path,
    run: &str,
    deadline: Instant,
) -> (bool, Vec<String>) {
    confirm_empty_under_lock_with_mode(lookup, common, run, deadline, GradeCKillMode::Graceful)
}

pub(crate) fn confirm_empty_under_lock_with_mode(
    lookup: &RunScopeLookup,
    common: &Path,
    run: &str,
    deadline: Instant,
    mode: GradeCKillMode<'_>,
) -> (bool, Vec<String>) {
    match lookup {
        RunScopeLookup::Active { scope: sc, .. } => {
            let empty = if !seams::disabled("empty_under_lock") {
                kill_scope(sc, common, run, deadline).unwrap_or(false)
            } else {
                !scope_populated_for_run(common, run, sc).unwrap_or(true)
            };
            if empty {
                return (true, Vec::new());
            }
            let mut items = Vec::new();
            if let Ok(leaves) = scope_leaves_for_run_ro(common, run, sc) {
                for leaf in leaves {
                    if leaf_populated_for_run(common, run, &leaf).unwrap_or(true) {
                        items.push(format!("leaf:{}", leaf.name()));
                    }
                }
            }
            if items.is_empty() {
                items.push("rmdir".to_owned());
            }
            (false, items)
        }
        RunScopeLookup::ActiveGradeC { .. } => {
            if kill_grade_c_run(common, run, deadline, mode).unwrap_or(false) {
                (true, Vec::new())
            } else {
                (false, vec!["rmdir".to_owned()])
            }
        }
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => (true, Vec::new()),
        RunScopeLookup::Error(_) => (false, vec!["rmdir".to_owned()]),
    }
}

// --- Boot ID & time helpers ----------------------------------------------------------------

fn read_current_boot_id() -> Option<String> {
    if let Some(simulated) = crate::seams::test_boot_id() {
        return Some(simulated);
    }
    #[cfg(target_os = "macos")]
    {
        af_sandbox::epoch::current().ok().map(|e| e.to_string())
    }
    #[cfg(target_os = "linux")]
    {
        let raw = fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
        None
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Some("unknown".to_owned())
    }
}

pub fn current_boot_id() -> String {
    read_current_boot_id().unwrap_or_else(|| "unknown".to_owned())
}

pub(crate) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn self_process_stamp() -> io::Result<ProcessStamp> {
    let pid = std::process::id();
    #[cfg(target_os = "linux")]
    let start_time = start_time_of(pid)
        .ok_or_else(|| io::Error::other(format!("cannot read /proc/{pid}/stat start_time")))?;
    #[cfg(not(target_os = "linux"))]
    let start_time = start_time_of(pid).unwrap_or(0);
    Ok(ProcessStamp { pid, start_time })
}

pub(crate) fn safe_argv0(argv0: &str) -> Option<String> {
    if af_core::secret::secret_shaped(argv0).is_some() {
        Some("<redacted>".to_owned())
    } else {
        Some(argv0.to_owned())
    }
}

/// Cap regular receipt/intent file reads at 1 MiB to guard against unbounded reads.
pub(crate) const MAX_SMALL_FILE_BYTES: u64 = 1 << 20;

pub(crate) fn current_ppid() -> u32 {
    rustix::process::getppid().map_or(1, |p| p.as_raw_nonzero().get() as u32)
}

pub(crate) fn next_tmp_seq() -> u64 {
    TMP_SEQ.fetch_add(1, Ordering::Relaxed)
}

// --- Dirfd no-follow helpers (CONTRACTS.md §4.4, hardened against symlink races) -----------

pub(crate) fn dir_nofollow_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

fn open_run_dirfd(common: &Path, run: &str) -> io::Result<OwnedFd> {
    open_run_dirfd_at(&open_common_dirfd(common)?, run)
}

fn open_common_dirfd(common: &Path) -> io::Result<OwnedFd> {
    open(
        common,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)
}

fn open_run_dirfd_at(common: &OwnedFd, run: &str) -> io::Result<OwnedFd> {
    if !runsel::is_uuidv7(run) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid run id",
        ));
    }
    let af_dir = openat(common, "agent-flow", dir_nofollow_flags(), Mode::empty())
        .map_err(io::Error::from)?;
    let runs_dir =
        openat(&af_dir, "runs", dir_nofollow_flags(), Mode::empty()).map_err(io::Error::from)?;
    openat(&runs_dir, run, dir_nofollow_flags(), Mode::empty()).map_err(io::Error::from)
}

pub(crate) fn read_run_scope_json(common: &Path, run: &str) -> io::Result<Option<ScopeJson>> {
    let common_fd = open_common_dirfd(common)?;
    match open_run_dirfd_at(&common_fd, run) {
        Ok(dir) => read_scope_json_in_dir(&dir, true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn open_scope_receipts_dirfd(run_fd: &OwnedFd, create: bool) -> io::Result<Option<OwnedFd>> {
    match openat(run_fd, "scope", dir_nofollow_flags(), Mode::empty()) {
        Ok(fd) => Ok(Some(fd)),
        Err(e) if io::Error::from(e).kind() == io::ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
            match mkdirat(run_fd, "scope", Mode::from_raw_mode(0o700)) {
                Ok(()) => {}
                Err(me) if io::Error::from(me).kind() == io::ErrorKind::AlreadyExists => {}
                Err(me) => return Err(io::Error::from(me)),
            }
            let fd = openat(run_fd, "scope", dir_nofollow_flags(), Mode::empty())
                .map_err(io::Error::from)?;
            fsync(run_fd).map_err(io::Error::from)?;
            Ok(Some(fd))
        }
        Err(e) => Err(io::Error::from(e)),
    }
}

pub fn valid_leaf_name(leaf: &str) -> bool {
    !leaf.is_empty() && leaf != "." && leaf != ".." && !leaf.contains('/') && !leaf.contains('\0')
}

// --- Run scope.json pinning and resolution (CONTRACTS.md §4.2) -----------------------------

/// Pin `<state>/scope.json` into `<run_dir>/scope.json` with `state_root` during
/// `af start` genesis preparation (under `run.lock`, BEFORE `write_genesis`).
/// Never overwrites an existing file.
pub fn pin_run_scope(
    common: &Path,
    run: &str,
    lock: &RunLock,
    root: Option<&str>,
    delegated: bool,
) -> io::Result<()> {
    let env = af_install::state_root::Env::from_process();
    let Ok(state) = af_install::state_root::state_root(&env) else {
        return Ok(());
    };
    let (root, grade, delegated, template_path) = match root.map(PathBuf::from) {
        Some(root) => {
            let template = read_scope_json(&state)
                .ok()
                .flatten()
                .filter(|config| config.root == root);
            let grade = template
                .as_ref()
                .map(|config| config.grade.clone())
                .unwrap_or_else(|| {
                    if cfg!(target_os = "macos") {
                        GRADE_D.to_owned()
                    } else {
                        GRADE_A.to_owned()
                    }
                });
            let template_path = template.and_then(|config| config.path_env);
            (root, grade, delegated, template_path)
        }
        None => {
            let Some(template) = read_scope_json(&state)?.filter(|c| {
                c.grade == GRADE_C || (cfg!(target_os = "macos") && c.grade == GRADE_D)
            }) else {
                return Ok(());
            };
            (template.root, template.grade, false, template.path_env)
        }
    };
    let dir = RunDir::open(common, run)?;
    if dir.has("scope.json") {
        return Ok(());
    }
    let path_env = crate::tools::resolved_path_env(&state).or(template_path);
    let sj = ScopeJson {
        schema: SCOPE_SCHEMA,
        root,
        grade,
        delegated,
        state_root: Some(state),
        path_env,
    };
    let mut bytes = serde_json::to_vec(&sj).map_err(io::Error::other)?;
    bytes.push(b'\n');
    dir.write_sidecar(lock, "scope.json", &bytes)
}

fn map_scope_json_err(e: io::Error) -> InitError {
    if e.kind() == io::ErrorKind::Unsupported {
        InitError::NoScope(e.to_string())
    } else {
        InitError::Io(e)
    }
}

/// Resolve a run's execution scope strictly from `<run_dir>/scope.json`
/// (recreating the root directory after reboot if needed via `Root::ensure_from_run`).
///
/// Unsupported grade in `scope.json` maps to `InitError::NoScope` (exit 78).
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
        let Some(sj) = read_scope_json(&state).map_err(map_scope_json_err)? else {
            return Ok(None);
        };
        let valid_grade = sj.grade == GRADE_A
            || sj.grade == GRADE_C
            || (cfg!(target_os = "macos") && sj.grade == GRADE_D);
        if !valid_grade {
            return Err(InitError::NoScope(format!(
                "unsupported scope grade {:?}",
                sj.grade
            )));
        }
        if sj.grade == GRADE_C {
            return Ok(Some(ResolvedScope {
                root: None,
                json: sj,
            }));
        }
        let Some(root) = Root::from_template(&state).map_err(map_scope_json_err)? else {
            return Ok(None);
        };
        return Ok(Some(ResolvedScope {
            root: Some(root),
            json: sj,
        }));
    }

    let Some(sj) = read_run_scope_json(common, run).map_err(map_scope_json_err)? else {
        return Ok(None);
    };
    let valid_grade = sj.grade == GRADE_A
        || sj.grade == GRADE_C
        || (cfg!(target_os = "macos") && sj.grade == GRADE_D);
    if !valid_grade {
        return Err(InitError::NoScope(format!(
            "unsupported scope grade {:?}",
            sj.grade
        )));
    }
    if sj.grade == GRADE_C {
        return Ok(Some(ResolvedScope {
            root: None,
            json: sj,
        }));
    }
    let Some(root) = Root::ensure_from_run(&run_dir)? else {
        return Ok(None);
    };
    Ok(Some(ResolvedScope {
        root: Some(root),
        json: sj,
    }))
}

// --- Receipt I/O (CONTRACTS.md §4.4, strictly dirfd + O_NOFOLLOW + fsync) ------------------

/// Read `<run_dir>/scope/<leaf>.json` without following symlinks.
/// Returns `Ok(None)` ONLY when the `scope` dir or `<leaf>.json` does not exist.
/// Returns `Err(...)` on symlink (`ELOOP`), permission/I/O error, or corrupt JSON.
pub fn read_receipt_checked(
    common: &Path,
    run: &str,
    leaf: &str,
) -> io::Result<Option<LeafReceipt>> {
    if !valid_leaf_name(leaf) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid leaf name: {leaf:?}"),
        ));
    }
    let run_fd = open_run_dirfd(common, run)?;
    let Some(scope_fd) = open_scope_receipts_dirfd(&run_fd, false)? else {
        return Ok(None);
    };
    read_receipt_at(&scope_fd, run, leaf)
}

fn read_scope_entry(scope_fd: &OwnedFd, name: &str) -> io::Result<Option<Vec<u8>>> {
    let fd = match openat(
        scope_fd,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(e) if io::Error::from(e).kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io::Error::from(e)),
    };
    let st = fstat(&fd).map_err(io::Error::from)?;
    if !FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("receipt {name} is not a regular file"),
        ));
    }
    if name.ends_with(".runtime") {
        let uid = rustix::process::geteuid().as_raw();
        let scope = fstat(scope_fd)?;
        if scope.st_uid != uid
            || scope.st_mode & 0o022 != 0
            || st.st_uid != uid
            || st.st_mode & 0o022 != 0
            || st.st_nlink != 1
            || st.st_size > MAX_SMALL_FILE_BYTES as i64
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid worker runtime sidecar ownership or size",
            ));
        }
    }
    let file = File::from(fd);
    let mut bytes = Vec::new();
    file.take(MAX_SMALL_FILE_BYTES).read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

pub(crate) fn read_receipt_at(
    scope_fd: &OwnedFd,
    run: &str,
    leaf: &str,
) -> io::Result<Option<LeafReceipt>> {
    if !valid_leaf_name(leaf) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid leaf name: {leaf:?}"),
        ));
    }
    let name = format!("{leaf}.json");
    let Some(bytes) = read_scope_entry(scope_fd, &name)? else {
        return Ok(None);
    };
    let receipt: LeafReceipt = serde_json::from_slice(&bytes).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("corrupt receipt {name}: {e}"),
        )
    })?;
    if receipt.schema != RECEIPT_SCHEMA
        || receipt.run != run
        || receipt.leaf != leaf
        || (leaf.starts_with("task-") && !receipt.matches_task_leaf())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("receipt {name} metadata mismatch"),
        ));
    }
    Ok(Some(receipt))
}

/// Atomically write `<run_dir>/scope/<leaf>.json` using dirfd + `O_CREAT|O_EXCL|O_NOFOLLOW`
/// + unique temp name + file `fsync` + `renameat` + directory `fsync`.
pub fn write_receipt(common: &Path, run: &str, receipt: &LeafReceipt) -> io::Result<()> {
    write_scope_entry(common, run, &receipt.leaf, "json", receipt)
}

fn write_scope_entry(
    common: &Path,
    run: &str,
    leaf: &str,
    suffix: &str,
    value: &impl Serialize,
) -> io::Result<()> {
    if !valid_leaf_name(leaf) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid leaf name: {leaf:?}"),
        ));
    }
    let run_fd = open_run_dirfd(common, run)?;
    let scope_fd = open_scope_receipts_dirfd(&run_fd, true)?
        .ok_or_else(|| io::Error::other("cannot open or create scope receipts dir"))?;

    let stamp = self_process_stamp()?;
    let seq = next_tmp_seq();
    let final_name = format!("{leaf}.{suffix}");
    let tmp_name = format!(
        ".{final_name}.tmp.{}.{}.{}",
        stamp.pid, stamp.start_time, seq
    );
    let mut bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_SMALL_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "scope receipt too large",
        ));
    }

    let tmp_fd = openat(
        &scope_fd,
        &tmp_name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(io::Error::from)?;
    let write_res = (|| -> io::Result<()> {
        let mut f = File::from(tmp_fd);
        f.write_all(&bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = unlinkat(&scope_fd, &tmp_name, AtFlags::empty());
        return Err(e);
    }
    if let Err(e) = renameat(&scope_fd, &tmp_name, &scope_fd, &final_name) {
        let _ = unlinkat(&scope_fd, &tmp_name, AtFlags::empty());
        return Err(io::Error::from(e));
    }
    fsync(&scope_fd).map_err(io::Error::from)?;
    Ok(())
}

/// Remove `<run_dir>/scope/<leaf>.json` via dirfd + `unlinkat` + `fsync`.
pub fn remove_receipt_checked(common: &Path, run: &str, leaf: &str) -> io::Result<()> {
    remove_receipt_checked_until(common, run, leaf, None)
}

const RECEIPT_SYNC: &str = ".receipt.cleanup-sync.pending";
const RECEIPT_DIR_SYNC: &str = "receipt-dir.cleanup-sync.pending";

pub(crate) fn receipt_cleanup_sync_pending(run_fd: &OwnedFd) -> io::Result<bool> {
    if crate::store::cleanup_sync_pending(run_fd, RECEIPT_DIR_SYNC)? {
        return Ok(true);
    }
    match open_scope_receipts_dirfd(run_fd, false)? {
        Some(fd) => crate::store::cleanup_sync_pending(&fd, RECEIPT_SYNC),
        None => Ok(false),
    }
}

pub(crate) fn finish_receipt_sync(scope_fd: &OwnedFd, deadline: Option<Instant>) -> io::Result<()> {
    crate::store::finish_cleanup_sync(
        scope_fd,
        RECEIPT_SYNC,
        || check_cleanup_deadline(deadline),
        || fsync(scope_fd).map_err(Into::into),
    )
}

pub(crate) fn retry_receipt_sync(run_fd: &OwnedFd, deadline: Instant) -> io::Result<()> {
    finish_receipt_dir_sync(run_fd, Some(deadline))?;
    if let Some(fd) = open_scope_receipts_dirfd(run_fd, false)? {
        finish_receipt_sync(&fd, Some(deadline))?;
    }
    Ok(())
}

pub(crate) fn finish_receipt_dir_sync(
    run_fd: &OwnedFd,
    deadline: Option<Instant>,
) -> io::Result<()> {
    crate::store::finish_cleanup_sync(
        run_fd,
        RECEIPT_DIR_SYNC,
        || check_cleanup_deadline(deadline),
        || fsync(run_fd).map_err(Into::into),
    )
}

pub(crate) fn remove_receipt_checked_until(
    common: &Path,
    run: &str,
    leaf: &str,
    deadline: Option<Instant>,
) -> io::Result<()> {
    check_cleanup_deadline(deadline)?;
    if !valid_leaf_name(leaf) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid leaf name: {leaf:?}"),
        ));
    }
    let run_fd = match open_run_dirfd(common, run) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    remove_receipt_in_run_dir(&run_fd, common, run, leaf, deadline)
}

pub(crate) fn remove_receipt_in_run_dir(
    run_fd: &OwnedFd,
    common: &Path,
    run: &str,
    leaf: &str,
    deadline: Option<Instant>,
) -> io::Result<()> {
    check_cleanup_deadline(deadline)?;
    let Some(scope_fd) = open_scope_receipts_dirfd(run_fd, false)? else {
        return Ok(());
    };
    remove_receipt_at(&scope_fd, common, run, leaf, deadline)
}

fn worker_runtime_parent(common: &Path, run: &str) -> PathBuf {
    common
        .join("agent-flow")
        .join("runs")
        .join(run)
        .join("scope")
}

fn unlink_scope_entry(scope_fd: &OwnedFd, name: &str) -> io::Result<()> {
    match unlinkat(scope_fd, name, AtFlags::empty()) {
        Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn remove_worker_runtime_at(
    scope_fd: &OwnedFd,
    common: &Path,
    run: &str,
    leaf: &str,
) -> io::Result<bool> {
    let runtime_name = format!("{leaf}.runtime");
    let Some(bytes) = read_scope_entry(scope_fd, &runtime_name)? else {
        return Ok(false);
    };
    let runtime: WorkerRuntimeDir = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    runtime.check_owner(common, run, leaf)?;
    runtime.cleanup()?;
    unlink_scope_entry(scope_fd, &runtime_name)?;
    Ok(true)
}

fn retire_previous_worker_runtime(common: &Path, run: &str, leaf: &str) -> io::Result<()> {
    let run_fd = open_run_dirfd(common, run)?;
    if let Some(scope_fd) = open_scope_receipts_dirfd(&run_fd, false)?
        && remove_worker_runtime_at(&scope_fd, common, run, leaf)?
    {
        fsync(&scope_fd)?;
    }
    Ok(())
}

pub(crate) fn remove_receipt_at(
    scope_fd: &OwnedFd,
    common: &Path,
    run: &str,
    leaf: &str,
    deadline: Option<Instant>,
) -> io::Result<()> {
    if !valid_leaf_name(leaf) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid leaf name: {leaf:?}"),
        ));
    }
    let name = format!("{leaf}.json");
    let has_runtime = leaf.starts_with("worker-") || leaf.starts_with("task-");
    let runtime_name = format!("{leaf}.runtime");
    if deadline.is_some() {
        finish_receipt_sync(scope_fd, deadline)?;
        let held_json = match statat(scope_fd, &name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => Some(st),
            Err(rustix::io::Errno::NOENT) => None,
            Err(e) => return Err(e.into()),
        };
        let held_runtime = if has_runtime {
            match statat(scope_fd, &runtime_name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) => Some(st),
                Err(rustix::io::Errno::NOENT) => None,
                Err(e) => return Err(e.into()),
            }
        } else {
            None
        };
        if held_json.is_none() && held_runtime.is_none() {
            return Ok(());
        }
        crate::store::arm_cleanup_sync(scope_fd, RECEIPT_SYNC, || {
            check_cleanup_deadline(deadline)
        })?;
        if let Some(held) = held_json {
            let current = statat(scope_fd, &name, AtFlags::SYMLINK_NOFOLLOW)?;
            if (current.st_dev, current.st_ino) != (held.st_dev, held.st_ino) {
                return Err(io::Error::other("receipt changed before cleanup"));
            }
        }
        if let Some(held) = held_runtime {
            let current = statat(scope_fd, &runtime_name, AtFlags::SYMLINK_NOFOLLOW)?;
            if (current.st_dev, current.st_ino) != (held.st_dev, held.st_ino) {
                return Err(io::Error::other(
                    "worker runtime sidecar changed before cleanup",
                ));
            }
        }
    }
    check_cleanup_deadline(deadline)?;
    if has_runtime {
        remove_worker_runtime_at(scope_fd, common, run, leaf)?;
    }
    check_cleanup_deadline(deadline)?;
    unlink_scope_entry(scope_fd, &name)?;
    if deadline.is_some() {
        seams::fault("cleanup.receipt_unlinked").map_err(|(msg, _)| io::Error::other(msg))?;
        return finish_receipt_sync(scope_fd, deadline);
    }
    check_cleanup_deadline(deadline)?;
    fsync(scope_fd).map_err(io::Error::from)?;
    Ok(())
}

/// Remove all receipt files under `<run_dir>/scope/` via dirfd + `O_NOFOLLOW`
/// without walking symlinks, then remove the empty `scope` directory.
pub fn remove_all_receipts_checked(
    run_fd: &OwnedFd,
    common: &Path,
    run: &str,
    deadline: Option<Instant>,
) -> io::Result<()> {
    remove_receipts_checked(run_fd, common, run, deadline, false).map(|_| ())
}

pub(crate) fn remove_paused_receipts_checked(common: &Path, run: &str) -> io::Result<bool> {
    let run_fd = match open_run_dirfd(common, run) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    remove_receipts_checked(&run_fd, common, run, None, true)
}

fn remove_receipts_checked(
    run_fd: &OwnedFd,
    common: &Path,
    run: &str,
    deadline: Option<Instant>,
    paused: bool,
) -> io::Result<bool> {
    let check_budget = || check_cleanup_deadline(deadline);
    check_budget()?;
    let finish_dir_sync = || finish_receipt_dir_sync(run_fd, deadline);
    let Some(scope_fd) = open_scope_receipts_dirfd(run_fd, false)? else {
        finish_dir_sync()?;
        return Ok(false);
    };
    finish_receipt_sync(&scope_fd, deadline)?;
    check_budget()?;
    let mut to_remove: Vec<String> = Vec::new();
    let mut kept = false;
    let dir_iter = Dir::read_from(&scope_fd).map_err(io::Error::from)?;
    for entry in dir_iter {
        check_budget()?;
        let entry = entry.map_err(io::Error::from)?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if name == "." || name == ".." {
            continue;
        }
        if paused
            && let Some(leaf) = name
                .strip_suffix(".json")
                .or_else(|| name.strip_suffix(".runtime"))
            && leaf.starts_with("task-")
            && matches!(read_receipt_checked(common, run, leaf),
                Ok(Some(r)) if r.matches_task_leaf() && r.state == "admitted"
                    && r.child.is_some() && receipt_supervisor_alive(&r))
        {
            kept = true;
            continue;
        }
        if name.ends_with(".json")
            || name.ends_with(".runtime")
            || name.contains(".json.tmp.")
            || name.contains(".runtime.tmp.")
        {
            to_remove.push(name.to_owned());
        }
    }
    crate::store::arm_cleanup_sync(run_fd, RECEIPT_DIR_SYNC, check_budget)?;
    if !to_remove.is_empty() {
        crate::store::arm_cleanup_sync(&scope_fd, RECEIPT_SYNC, check_budget)?;
    }
    for name in to_remove {
        check_budget()?;
        if let Some(leaf) = name.strip_suffix(".runtime") {
            remove_worker_runtime_at(&scope_fd, common, run, leaf)?;
            continue;
        }
        unlink_scope_entry(&scope_fd, &name)?;
    }
    finish_receipt_sync(&scope_fd, deadline)?;
    if kept {
        return Ok(true);
    }
    let held = fstat(&scope_fd)?;
    match statat(run_fd, "scope", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if (st.st_dev, st.st_ino) == (held.st_dev, held.st_ino) => {}
        Err(rustix::io::Errno::NOENT) => {
            finish_dir_sync()?;
            return Ok(false);
        }
        Ok(_) => return Err(io::Error::other("receipt directory changed before cleanup")),
        Err(e) => return Err(e.into()),
    }
    check_budget()?;
    match unlinkat(run_fd, "scope", AtFlags::REMOVEDIR) {
        Ok(()) => {}
        Err(e) if io::Error::from(e).kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io::Error::from(e)),
    }
    finish_dir_sync()?;
    Ok(false)
}

#[cfg(target_os = "linux")]
fn parse_linux_stat_state_and_start(stat: &str) -> Option<(&str, u64)> {
    let idx = stat.rfind(')')?;
    let mut fields = stat[idx + 1..].split_whitespace();
    let state = fields.next()?;
    // Field 3 is state (index 0 after ')'); field 22 (starttime) is index 19 after ')'.
    let start_time = fields.nth(18)?.parse::<u64>().ok()?;
    Some((state, start_time))
}

/// Inspect supervisor liveness from ONE `/proc/<pid>/stat` read (no second-read race!).
/// - `allow_stopped = true`: for gate Step 4 (X42), a stopped (`T`/`t`) supervisor still owns its leaf,
///   and non-ENOENT read errors fail closed (`true`, CONTRACTS.md I7).
/// - `allow_stopped = false`: for `recovery: ["supervisor"]` (§6.6), stopped (`T`/`t`) or unreadable
///   supervisors are NOT counted as active recovery.
fn receipt_supervisor_state(receipt: &LeafReceipt, allow_stopped: bool) -> bool {
    let Some(boot_id) = read_current_boot_id() else {
        return allow_stopped;
    };
    if receipt.boot_id != boot_id {
        return false;
    }
    process_stamp_alive(receipt.supervisor, allow_stopped)
}

fn process_stamp_alive(process: ProcessStamp, allow_stopped: bool) -> bool {
    #[cfg(target_os = "linux")]
    {
        match af_sandbox::supervise::read_proc_stat(process.pid) {
            Ok(stat) => {
                let Some((state, start_time)) = parse_linux_stat_state_and_start(&stat) else {
                    return allow_stopped;
                };
                if start_time != process.start_time {
                    return false;
                }
                if matches!(state, "Z" | "X" | "x") {
                    return false;
                }
                if !allow_stopped && matches!(state, "T" | "t") {
                    return false;
                }
                true
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(_) => allow_stopped,
        }
    }
    #[cfg(target_os = "macos")]
    {
        if allow_stopped {
            af_sandbox::still_running(process.pid, process.start_time)
        } else {
            let Ok(raw_pid) = i32::try_from(process.pid) else {
                return false;
            };
            af_sandbox::groups::proc_is_alive_not_stopped(raw_pid, Some(process.start_time))
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = allow_stopped;
        af_sandbox::still_running(process.pid, process.start_time)
    }
}

/// Whether the supervisor recorded in `receipt` is still alive on this boot (fail-closed, I7).
pub fn receipt_supervisor_alive(receipt: &LeafReceipt) -> bool {
    receipt_supervisor_state(receipt, true)
}

pub fn supervisor_process_alive(sup: &ProcessStamp, boot_id: &str) -> bool {
    let dummy = LeafReceipt {
        schema: RECEIPT_SCHEMA,
        state: String::new(),
        run: String::new(),
        leaf: String::new(),
        role: String::new(),
        task: String::new(),
        attempt: 0,
        supervisor: *sup,
        boot_id: boot_id.to_owned(),
        created: 0,
        child: None,
        argv0: None,
        child_unique_id: None,
        pgid: None,
        pgid_leader_start_time: None,
        worktree: None,
        leader: None,
        leader_start_time: None,
        sid: None,
        group_keeper: None,
        origin: None,
        witnessed_members: BTreeSet::new(),
    };
    receipt_supervisor_alive(&dummy)
}

pub fn receipt_supervisor_active(receipt: &LeafReceipt) -> bool {
    receipt_supervisor_state(receipt, false)
}

/// Whether ANY verified active (non-stopped, non-zombie) supervisor receipt currently exists for `run`
/// (CONTRACTS.md §6.6: stopped supervisors do NOT count as active recovery).
pub fn has_live_supervisor(common: &Path, run: &str) -> bool {
    let Ok(run_fd) = open_run_dirfd(common, run) else {
        return false;
    };
    let Ok(Some(scope_fd)) = open_scope_receipts_dirfd(&run_fd, false) else {
        return false;
    };
    let Ok(dir_iter) = Dir::read_from(&scope_fd) else {
        return false;
    };
    for entry in dir_iter.flatten() {
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        let Some(leaf) = name.strip_suffix(".json") else {
            continue;
        };
        if !valid_leaf_name(leaf) {
            continue;
        }
        if let Ok(Some(r)) = read_receipt_checked(common, run, leaf)
            && receipt_supervisor_state(&r, false)
        {
            return true;
        }
    }
    false
}

fn has_stale_intent_tmp(common: &Path, run: &str) -> bool {
    let Ok(run_fd) = open_run_dirfd(common, run) else {
        return false;
    };
    let Ok(dir_iter) = Dir::read_from(&run_fd) else {
        return false;
    };
    for entry in dir_iter.flatten() {
        if let Ok(name) = entry.file_name().to_str()
            && name.starts_with("abort.intent.")
            && name.ends_with(".tmp")
        {
            return true;
        }
    }
    false
}

pub(crate) fn has_any_receipt(common: &Path, run: &str) -> io::Result<bool> {
    let run_fd = match open_run_dirfd(common, run) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let Some(scope_fd) = open_scope_receipts_dirfd(&run_fd, false)? else {
        return Ok(false);
    };
    let dir_iter = Dir::read_from(&scope_fd).map_err(io::Error::from)?;
    for entry in dir_iter {
        let entry = entry.map_err(io::Error::from)?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if name != "." && name != ".." && (name.ends_with(".json") || name.ends_with(".runtime")) {
            return Ok(true);
        }
    }
    Ok(false)
}

// --- Abort intent & desired state (CONTRACTS.md §2.3, §2.4, §6.2, §6.5) -------------------

pub fn intent_pending_checked(dir: &RunDir, records: &[Record]) -> io::Result<bool> {
    if !dir.read_abort_intent().map(|intent| intent.is_some())? {
        return Ok(false);
    }
    if dir.aborted_marker_for_recovery()? == AbortedMarker::Valid {
        return Ok(false);
    }
    Ok(!runsel::ended(records))
}

pub fn desired_state_checked(
    dir: &RunDir,
    read: &af_core::ledger::Read,
) -> io::Result<DesiredState> {
    let has_intent = dir.read_abort_intent()?.is_some();
    if valid_aborted_marker(dir.common(), dir.run())?
        || read.ledger.records.iter().any(|r| r.kind == "run.aborted")
    {
        return Ok(DesiredState::Aborted);
    }
    if read.ledger.records.iter().any(|r| r.kind == "run.done") {
        return Ok(DesiredState::Done);
    }
    if has_intent {
        return Ok(DesiredState::Aborted);
    }
    if read.error.is_some() {
        return Ok(DesiredState::Unknown);
    }
    desired_state_without_abort(dir, read)
}

fn desired_state_without_abort(
    dir: &RunDir,
    read: &af_core::ledger::Read,
) -> io::Result<DesiredState> {
    if ledger_is_paused(&read.ledger.records) {
        return Ok(DesiredState::Paused);
    }
    match crate::global_hold::effective_hold_for_control(dir.common()) {
        Ok(Some(_)) => return Ok(DesiredState::Held),
        Ok(None) => {}
        Err(e) => return Err(io::Error::other(format!("control ledger: {e}"))),
    }
    Ok(DesiredState::Live)
}

pub(crate) fn is_run_paused(records: &[Record]) -> bool {
    ledger_is_paused(records)
}

pub fn ledger_is_paused(records: &[Record]) -> bool {
    records
        .iter()
        .rev()
        .find_map(|record| match record.payload {
            Payload::RunPaused(_) => Some(true),
            Payload::RunResumed(_) => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

pub(crate) fn check_not_held(common: &Path, run: &str) -> Result<(), (String, u8)> {
    match crate::control::check_held(common) {
        Ok(Some(_)) => Err((format!("on_hold: run {run} is on hold"), 2)),
        Ok(None) => Ok(()),
        Err(e) => Err((format!("cannot inspect control ledger: {e}"), 1)),
    }
}

pub(crate) fn check_run_live(dir: &RunDir, common: &Path, run: &str) -> Result<(), (String, u8)> {
    if dir
        .read_abort_intent()
        .map_err(|e| (format!("cannot read abort.intent: {e}"), 1))?
        .is_some()
    {
        return Err((
            format!("run_not_live: run {run} has pending abort intent"),
            2,
        ));
    }
    if dir
        .has_checked("aborted.json")
        .map_err(|e| (format!("cannot inspect aborted.json: {e}"), 1))?
    {
        return Err((format!("run_not_live: run {run} has an abort marker"), 2));
    }
    let bytes = dir
        .read_ledger()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    let read = af_core::read(&bytes, run);
    if read.error.is_some() {
        return Err(("the ledger became unreadable".to_owned(), 1));
    }
    if runsel::ended(&read.ledger.records) {
        return Err((format!("run_not_live: run {run} is terminal"), 2));
    }
    check_not_held(common, run)?;
    if ledger_is_paused(&read.ledger.records) {
        return Err((format!("run_not_live: run {run} is paused"), 2));
    }
    Ok(())
}

pub struct ObservedPauseRequest {
    pub request: PauseRequest,
    file: File,
}

pub struct SupervisedPause<'a> {
    pub request: &'a ObservedPauseRequest,
    pub receipt: &'a LeafReceipt,
    pub leaf: &'a Leaf,
}

impl SupervisedPause<'_> {
    pub fn still_owns_leaf(&self, common: &Path, run: &str) -> io::Result<bool> {
        let request = &self.request.request;
        Ok(request.leaf == self.leaf.name()
            && request.supervisor == self.receipt.supervisor
            && request.boot_id == self.receipt.boot_id
            && request.boot_id == current_boot_id()
            && read_receipt_checked(common, run, self.leaf.name())?.as_ref() == Some(self.receipt)
            && self.leaf.populated()?)
    }
}

impl ObservedPauseRequest {
    pub fn matches(&self, other: &Self) -> io::Result<bool> {
        if self.request != other.request {
            return Ok(false);
        }
        let observed = fstat(&self.file)?;
        let current = fstat(&other.file)?;
        Ok(observed.st_dev == current.st_dev && observed.st_ino == current.st_ino)
    }
}

const SCOPE_LOCK_WAIT: Duration = Duration::from_millis(100);
const PAUSE_REQUEST_LOCK: &str = "pause.request.lock";

struct ScopeLockGuard(File);

impl Drop for ScopeLockGuard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn lock_scope_file(
    run_fd: &OwnedFd,
    run_path: &Path,
    name: &str,
    deadline: Instant,
    recover_stalled: bool,
) -> io::Result<ScopeLockGuard> {
    let fd = openat(
        run_fd,
        name,
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    let locked = fstat(&fd)?;
    if !FileType::from_raw_mode(locked.st_mode).is_file() {
        return Err(io::Error::other(format!("{name} is not a regular file")));
    }
    let file = File::from(fd);
    let wait = || {
        deadline
            .saturating_duration_since(Instant::now())
            .min(SCOPE_LOCK_WAIT)
    };
    let mut evicted = false;
    while !af_sandbox::flock_exclusive_slice(&file, wait())? {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{name} is held; try again"),
            ));
        }
        if recover_stalled && !evicted {
            evicted = crate::control::kill_stalled_scope_lock_holder(
                &file,
                run_fd,
                &format!("{name}.owner"),
                &run_path.join(name),
                deadline.min(Instant::now() + Duration::from_secs(2)),
            )?;
        }
    }
    let guard = ScopeLockGuard(file);
    let current = statat(run_fd, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if locked.st_dev != current.st_dev || locked.st_ino != current.st_ino {
        return Err(io::Error::other(format!("{name} was replaced")));
    }
    Ok(guard)
}

fn scope_run_path(common: &Path, run: &str) -> PathBuf {
    common.join("agent-flow").join("runs").join(run)
}

pub(crate) fn without_abort_intent<T>(
    dir: &RunDir,
    deadline: Instant,
    mutate: impl FnOnce() -> io::Result<T>,
) -> io::Result<Option<T>> {
    let gate = dir.lock_cleanup_gate(
        deadline
            .saturating_duration_since(Instant::now())
            .min(COMMIT_GATE_TIMEOUT),
    )?;
    if let Some(gate) = &gate {
        gate.verify_inode()?;
    }
    if dir.has_checked("abort.intent")?
        || dir.has_checked("aborted.json")?
        || dir.has_checked("corrupt.aborted")?
    {
        return Ok(None);
    }
    mutate().map(Some)
}

pub struct PauseRequestLock {
    run_fd: OwnedFd,
    _lock: ScopeLockGuard,
}

impl PauseRequestLock {
    pub fn acquire(common: &Path, run: &str, deadline: Instant) -> io::Result<Self> {
        Self::acquire_inner(common, run, deadline, true)
    }

    fn acquire_inner(
        common: &Path,
        run: &str,
        deadline: Instant,
        recover_stalled: bool,
    ) -> io::Result<Self> {
        let run_fd = open_run_dirfd(common, run)?;
        let lock = lock_scope_file(
            &run_fd,
            &scope_run_path(common, run),
            PAUSE_REQUEST_LOCK,
            deadline,
            recover_stalled,
        )?;
        Ok(Self {
            run_fd,
            _lock: lock,
        })
    }

    pub fn read(&self, run: &str) -> io::Result<Option<ObservedPauseRequest>> {
        read_pause_request_fd(&self.run_fd, run)
    }

    pub fn remove_if_matching(
        &self,
        run: &str,
        expected: &ObservedPauseRequest,
    ) -> io::Result<bool> {
        let Some(actual) = self.read(run)? else {
            return Ok(false);
        };
        if !expected.matches(&actual)? {
            return Ok(false);
        }
        unlink_pause_request(&self.run_fd)
    }

    pub fn remove(&self) -> io::Result<bool> {
        unlink_pause_request(&self.run_fd)
    }
}

fn read_pause_request_fd(run_fd: &OwnedFd, run: &str) -> io::Result<Option<ObservedPauseRequest>> {
    let fd = match openat(
        run_fd,
        "pause.request",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let st = fstat(&fd)?;
    if !FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "pause.request is not a regular file",
        ));
    }
    let mut file = File::from(fd);
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_SMALL_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SMALL_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "pause.request is too large",
        ));
    }
    let request: PauseRequest = serde_json::from_slice(&bytes).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid pause.request: {e}"),
        )
    })?;
    if request.schema != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "pause.request schema mismatch",
        ));
    }
    if request.run != run {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "pause.request run mismatch",
        ));
    }
    Ok(Some(ObservedPauseRequest { request, file }))
}

pub fn read_pause_request(common: &Path, run: &str) -> io::Result<Option<ObservedPauseRequest>> {
    let run_fd = open_run_dirfd(common, run)?;
    read_pause_request_fd(&run_fd, run)
}

pub(crate) fn pause_request_is_stale(common: &Path, request: &PauseRequest) -> io::Result<bool> {
    if !valid_leaf_name(&request.leaf) {
        return Ok(true);
    }
    let Some(receipt) = read_receipt_checked(common, &request.run, &request.leaf)? else {
        return Ok(true);
    };
    Ok(!(receipt.state == "admitted"
        && receipt.supervisor == request.supervisor
        && receipt.boot_id == request.boot_id
        && receipt_supervisor_alive(&receipt)))
}

const PAUSE_REQUEST_TMP_PREFIX: &str = "pause.request.tmp.";

fn pause_request_temporaries(run_fd: &OwnedFd) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in Dir::read_from(run_fd)? {
        let entry = entry?;
        if let Ok(name) = entry.file_name().to_str()
            && name.starts_with(PAUSE_REQUEST_TMP_PREFIX)
        {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

fn has_pause_request_residue_fd(run_fd: &OwnedFd, common: &Path, run: &str) -> io::Result<bool> {
    if !pause_request_temporaries(run_fd)?.is_empty() {
        return Ok(true);
    }
    match read_pause_request_fd(run_fd, run)? {
        Some(observed) => pause_request_is_stale(common, &observed.request),
        None => Ok(false),
    }
}

pub fn has_pause_request_residue(common: &Path, run: &str) -> io::Result<bool> {
    has_pause_request_residue_fd(&open_run_dirfd(common, run)?, common, run)
}

pub fn remove_pause_request_residue(
    common: &Path,
    run: &str,
    deadline: Instant,
) -> io::Result<bool> {
    let run_fd = open_run_dirfd(common, run)?;
    if !has_pause_request_residue_fd(&run_fd, common, run)? {
        return Ok(false);
    }
    let _lock = lock_scope_file(
        &run_fd,
        &scope_run_path(common, run),
        PAUSE_REQUEST_LOCK,
        deadline,
        true,
    )?;
    let mut removed_tmp = false;
    for name in pause_request_temporaries(&run_fd)? {
        match unlinkat(&run_fd, name.as_str(), AtFlags::empty()) {
            Ok(()) => removed_tmp = true,
            Err(rustix::io::Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
    }
    if removed_tmp {
        fsync(&run_fd)?;
    }
    if !seams::disabled("req_owner_check")
        && let Some(observed) = read_pause_request_fd(&run_fd, run)?
        && pause_request_is_stale(common, &observed.request)?
    {
        return unlink_pause_request(&run_fd);
    }
    Ok(removed_tmp)
}

pub fn publish_pause_request(
    common: &Path,
    run: &str,
    leaf: &str,
    supervisor: ProcessStamp,
    boot_id: &str,
) -> io::Result<(PauseRequestLock, bool)> {
    let lock =
        PauseRequestLock::acquire_inner(common, run, Instant::now() + SCOPE_LOCK_WAIT, false)?;
    let run_fd = &lock.run_fd;
    let request = PauseRequest {
        schema: 1,
        run: run.to_owned(),
        leaf: leaf.to_owned(),
        supervisor,
        boot_id: boot_id.to_owned(),
    };
    let mut replace_stale = false;
    if let Some(existing) = lock.read(run)? {
        if existing.request == request {
            let durable = fsync(run_fd).is_ok();
            return Ok((lock, durable));
        }
        if !pause_request_is_stale(common, &existing.request)? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "pause.request already exists for another owner",
            ));
        }
        replace_stale = true;
    }
    let mut bytes = serde_json::to_vec(&request).map_err(io::Error::other)?;
    bytes.push(b'\n');
    let tmp_name = format!(
        "{PAUSE_REQUEST_TMP_PREFIX}{}.{}",
        std::process::id(),
        next_tmp_seq()
    );
    let tmp_fd = openat(
        run_fd,
        &tmp_name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o644),
    )?;
    let publish = (|| -> io::Result<()> {
        let mut file = File::from(tmp_fd);
        file.write_all(&bytes)?;
        file.sync_all()?;
        if replace_stale {
            match unlinkat(run_fd, "pause.request", AtFlags::empty()) {
                Ok(()) | Err(rustix::io::Errno::NOENT) => {}
                Err(e) => return Err(e.into()),
            }
        }
        linkat(run_fd, &tmp_name, run_fd, "pause.request", AtFlags::empty())?;
        Ok(())
    })();
    let _ = unlinkat(run_fd, &tmp_name, AtFlags::empty());
    publish?;
    let durable = seams::fault("pause.request_dir_sync").is_ok() && fsync(run_fd).is_ok();
    Ok((lock, durable))
}

pub fn remove_pause_request_if_matching(
    common: &Path,
    run: &str,
    expected: &ObservedPauseRequest,
    deadline: Instant,
) -> io::Result<bool> {
    PauseRequestLock::acquire(common, run, deadline)?.remove_if_matching(run, expected)
}

fn unlink_pause_request(run_fd: &OwnedFd) -> io::Result<bool> {
    match unlinkat(run_fd, "pause.request", AtFlags::empty()) {
        Ok(()) => {
            fsync(run_fd)?;
            Ok(true)
        }
        Err(rustix::io::Errno::NOENT) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub fn remove_pause_request(common: &Path, run: &str, deadline: Instant) -> io::Result<()> {
    PauseRequestLock::acquire(common, run, deadline)?.remove()?;
    Ok(())
}

pub fn find_inleaf_worker_identity(common: &Path, run: &str) -> io::Result<(String, LeafReceipt)> {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    if let Ok(Some(root)) = af_sandbox::cgroup::Root::from_run(&run_dir)
        && let Ok(Some((caller_run, leaf))) = af_sandbox::cgroup::self_leaf(&root)
        && caller_run == run
        && let Ok(Some(rc)) = read_receipt_checked(common, run, &leaf)
    {
        return Ok((leaf, rc));
    }
    Err(io::Error::other("cannot resolve caller leaf identity"))
}

/// Read and strictly validate `<run_dir>/abort.intent` via dirfd + `O_NOFOLLOW | O_NONBLOCK`
/// + `fstat` regular-file check. Validates `schema == 1`, `run == expected_run`, and closed `AbortCause`.
pub fn read_abort_intent(common: &Path, run: &str) -> io::Result<Option<AbortIntent>> {
    let run_fd = open_run_dirfd(common, run)?;
    read_abort_intent_in_dirfd(&run_fd, run)
}

pub(crate) fn read_abort_intent_in_dirfd(
    run_fd: &OwnedFd,
    run: &str,
) -> io::Result<Option<AbortIntent>> {
    let Some(bytes) = read_run_sidecar(run_fd, "abort.intent")? else {
        return Ok(None);
    };
    let intent: AbortIntent = serde_json::from_slice(&bytes).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid abort.intent: {e}"),
        )
    })?;
    if intent.schema != INTENT_SCHEMA || intent.run != run {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "abort.intent schema or run mismatch",
        ));
    }
    Ok(Some(intent))
}

pub fn valid_aborted_marker(common: &Path, run: &str) -> io::Result<bool> {
    open_aborted_marker_dir(common, run)?.valid_aborted_marker()
}

pub(crate) fn valid_aborted_marker_in_dirfd(run_fd: &OwnedFd, dir: &RunDir) -> io::Result<bool> {
    let run = dir.run();
    let marker_bytes = read_run_sidecar(run_fd, "aborted.json").map_err(|e| {
        if e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) {
            io::Error::new(io::ErrorKind::InvalidData, "aborted.json is a symlink")
        } else {
            e
        }
    })?;
    let Some(bytes) = marker_bytes else {
        return Ok(false);
    };
    let marker: Value = serde_json::from_slice(&bytes).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid aborted.json: {e}"),
        )
    })?;
    let Some(obj) = marker.as_object() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "aborted.json must be a JSON object",
        ));
    };
    let required_keys = [
        "run",
        "ts",
        "last_valid_hash",
        "valid_records",
        "kind",
        "corrupt",
        "archive",
        "sealed",
    ];
    let has_all_required = required_keys.iter().all(|k| obj.contains_key(*k));
    let has_only_allowed = obj
        .keys()
        .all(|k| required_keys.contains(&k.as_str()) || k == "unreadable");
    let run_ok = obj.get("run").and_then(Value::as_str) == Some(run);
    let ts_ok = obj
        .get("ts")
        .and_then(Value::as_str)
        .and_then(crate::project::epoch_seconds)
        .is_some();
    let valid_records = obj.get("valid_records").and_then(Value::as_u64);
    let kind = obj.get("kind").and_then(Value::as_str);
    let kind_matches = matches!(
        (kind, obj.get("corrupt").and_then(Value::as_bool)),
        (Some("corrupt"), Some(true)) | (Some("schema_ahead" | "aborted"), Some(false))
    );
    let last_hash = obj.get("last_valid_hash").and_then(Value::as_str);
    let hash_ok = last_hash.is_some_and(|hash| {
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    let recorded_abort = kind == Some("aborted");
    let payload_ok = if let Some(unreadable) = obj.get("unreadable") {
        unreadable.as_str().is_some()
            && kind == Some("corrupt")
            && valid_records == Some(0)
            && obj.get("last_valid_hash").is_some_and(Value::is_null)
            && obj.get("archive").is_some_and(Value::is_null)
            && obj.get("sealed").is_some_and(Value::is_null)
    } else if recorded_abort {
        valid_records.is_some_and(|n| n > 0)
            && hash_ok
            && last_hash != Some(af_core::ledger::GENESIS)
            && obj.get("archive").is_some_and(Value::is_null)
            && obj.get("sealed").is_some_and(Value::is_null)
    } else {
        valid_records.is_some()
            && hash_ok
            && (valid_records != Some(0) || last_hash == Some(af_core::ledger::GENESIS))
            && obj.get("archive").and_then(Value::as_str) == Some("ledger.corrupt.jsonl")
            && obj.get("sealed").and_then(Value::as_str).is_some()
    };
    if !has_all_required || !has_only_allowed || !run_ok || !ts_ok || !kind_matches || !payload_ok {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "aborted.json schema or run mismatch",
        ));
    }
    let matches_state = if let Some(unreadable) = obj.get("unreadable") {
        dir.ledger_not_regular()?
            .is_some_and(|kind| unreadable.as_str() == Some(kind))
    } else if recorded_abort {
        dir.ledger_not_regular()?.is_none() && {
            let read = af_core::read(&dir.read_ledger_quiet()?, run);
            read.error.is_none()
                && valid_records == u64::try_from(read.ledger.records.len()).ok()
                && read.ledger.records.last().is_some_and(|record| {
                    matches!(record.payload, af_core::record::Payload::RunAborted(_))
                        && last_hash == Some(record.hash.as_str())
                })
        }
    } else {
        aborted_archive_matches(dir, &marker)
    };
    if !matches_state {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "aborted.json does not match the ledger or sealed archive",
        ));
    }
    Ok(true)
}

fn aborted_archive_matches(dir: &RunDir, marker: &Value) -> bool {
    let Ok(Some(bytes)) = dir.read_sidecar("ledger.corrupt.jsonl") else {
        return false;
    };
    let read = af_core::read(&bytes, dir.run());
    let kind = match read.error {
        None => return false,
        Some(af_core::ReadError::SchemaAhead { .. }) => "schema_ahead",
        Some(_) => "corrupt",
    };
    if marker["kind"] != kind
        || marker["last_valid_hash"] != read.ledger.tail_hash()
        || marker["valid_records"] != read.ledger.records.len()
    {
        return false;
    }
    if !matches!(dir.read_abort_intent(), Ok(Some(_)))
        && !(matches!(dir.has_checked("ledger.jsonl"), Ok(true))
            && matches!(dir.read_ledger_quiet(), Ok(ledger) if ledger == bytes))
    {
        return false;
    }
    let Some(path) = marker["sealed"].as_str().map(Path::new) else {
        return false;
    };
    let local = dir
        .common()
        .join("agent-flow/runs")
        .join(dir.run())
        .join("archive");
    let repo_archive = || {
        let repo = af_install::repoid::read(dir.common()).ok()?;
        Some(Path::new("archive").join(repo).join(dir.run()))
    };
    if !path.is_absolute()
        || path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
        || (path != local && !repo_archive().is_some_and(|suffix| path.ends_with(suffix)))
    {
        return false;
    }
    sealed_archive_matches(path, &bytes, marker)
}

pub(crate) fn sealed_archive_matches(path: &Path, bytes: &[u8], marker: &Value) -> bool {
    let Ok(archive) = af_install::fsutil::Root::open(path) else {
        return false;
    };
    let Ok(Some(seal)) = archive.read(Path::new("seal.json")) else {
        return false;
    };
    let Ok(seal) = serde_json::from_slice::<Value>(&seal) else {
        return false;
    };
    ["run", "kind", "last_valid_hash", "valid_records"]
        .into_iter()
        .all(|key| seal[key] == marker[key])
        && seal["files"]
            == serde_json::json!([{
                "path": "ledger.jsonl",
                "sha256": af_core::ledger::sha256_hex(bytes),
                "bytes": bytes.len(),
            }])
        && matches!(archive.read(Path::new("ledger.jsonl")), Ok(Some(sealed)) if sealed == bytes)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AbortedMarker {
    Missing,
    Valid,
    Invalid,
}

pub(crate) fn aborted_marker_for_recovery(common: &Path, run: &str) -> io::Result<AbortedMarker> {
    open_aborted_marker_dir(common, run)?.aborted_marker_for_recovery()
}

fn open_aborted_marker_dir(common: &Path, run: &str) -> io::Result<RunDir> {
    if !runsel::is_uuidv7(run) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid run id",
        ));
    }
    RunDir::open(common, run)
}

fn read_run_sidecar(run_fd: &OwnedFd, name: &str) -> io::Result<Option<Vec<u8>>> {
    let fd = match openat(
        run_fd,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(io::Error::from(e)),
    };
    let st = fstat(&fd).map_err(io::Error::from)?;
    if !FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} is not a regular file"),
        ));
    }
    let mut bytes = Vec::new();
    File::from(fd)
        .take(MAX_SMALL_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SMALL_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} exceeds the size limit"),
        ));
    }
    Ok(Some(bytes))
}

/// Atomically publish `<run_dir>/abort.intent` via `commit.gate` flock, dirfd,
/// `O_CREAT|O_EXCL|O_NOFOLLOW`, file `fsync`, `linkat`, and directory `fsync`
/// (CONTRACTS.md §2.3, §6.4 step 2).
///
/// Returns `Ok(true)` if durable (`fsync` succeeded or skipped by seam), or `Ok(false)`
/// if `linkat` succeeded but directory `fsync` failed (`intent_durability`).
/// Returns `Err(TimedOut)` if `commit.gate` is held past 1s (`af abort` exits `3 busy`).
#[cfg(test)]
pub fn publish_abort_intent(common: &Path, run: &str, cause: AbortCause) -> io::Result<bool> {
    let res = publish_abort_intent_with_opts_status(common, run, cause, None, None)?;
    if let Some(err) = res.post_publish_err {
        return Err(io::Error::other(err));
    }
    Ok(res.durable)
}

#[derive(Clone, Debug)]
pub struct AbortIntentPublish {
    pub durable: bool,
    pub post_publish_err: Option<String>,
}

#[cfg(test)]
thread_local! {
    static TEST_FAIL_INTENT_DIR_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn inject_next_intent_dir_sync_failure() {
    TEST_FAIL_INTENT_DIR_SYNC.with(|c| c.set(true));
}

fn sync_run_dir_fd(run_fd: &OwnedFd) -> io::Result<()> {
    #[cfg(test)]
    if TEST_FAIL_INTENT_DIR_SYNC.with(|c| c.replace(false)) {
        return Err(io::Error::other("injected intent dir fsync EIO"));
    }
    fsync(run_fd).map_err(io::Error::from)
}

pub fn sync_run_dir(common: &Path, run: &str) -> io::Result<()> {
    let run_fd = open_run_dirfd(common, run)?;
    sync_run_dir_fd(&run_fd)
}

pub fn ensure_abort_intent_durable(
    common: &Path,
    run: &str,
    budget_deadline: Option<Instant>,
) -> io::Result<bool> {
    let run_fd = open_run_dirfd(common, run)?;
    let commit_gate =
        lock_commit_gate_in_with_budget(&run_fd, COMMIT_GATE_TIMEOUT, budget_deadline, false)?;
    let Some(_) = read_abort_intent_in_dirfd(&run_fd, run)? else {
        drop(commit_gate);
        return Ok(false);
    };
    if let Some(g) = commit_gate.as_ref() {
        g.verify_inode()?;
    }
    let intent_fd = openat(
        &run_fd,
        "abort.intent",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let st = fstat(&intent_fd).map_err(io::Error::from)?;
    if !FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "abort.intent is not a regular file",
        ));
    }
    fsync(&intent_fd).map_err(io::Error::from)?;
    sync_run_dir_fd(&run_fd)?;
    drop(commit_gate);
    Ok(true)
}

fn finish_intent_publish_post_link(
    run_fd: &OwnedFd,
    commit_gate: Option<crate::store::CommitGateLock>,
    tmp_name: Option<&str>,
) -> AbortIntentPublish {
    let mut post_err = seams::fault("abort.intent_linked").err().map(|(m, _)| m);
    if let Some(tmp) = tmp_name {
        let _ = unlinkat(run_fd, tmp, AtFlags::empty());
    }
    let durable = if seams::disabled("intent_fsync") {
        true
    } else {
        match sync_run_dir_fd(run_fd) {
            Ok(()) => {
                if post_err.is_none() {
                    post_err = seams::fault("abort.intent_synced").err().map(|(m, _)| m);
                }
                true
            }
            Err(_) => false,
        }
    };
    drop(commit_gate);
    if post_err.is_none() {
        post_err = seams::fault("abort.intent_written").err().map(|(m, _)| m);
    }
    AbortIntentPublish {
        durable,
        post_publish_err: post_err,
    }
}

fn link_abort_intent_if(
    run_fd: &OwnedFd,
    tmp_name: &str,
    deadline: Instant,
    admit: impl FnOnce() -> io::Result<bool>,
) -> io::Result<Option<(Option<crate::store::CommitGateLock>, bool)>> {
    let gate = lock_commit_gate_in_with_budget(run_fd, COMMIT_GATE_TIMEOUT, Some(deadline), true)?;
    if let Some(gate) = &gate {
        gate.verify_inode()?;
    }
    if !admit()? {
        return Ok(None);
    }
    match linkat(run_fd, tmp_name, run_fd, "abort.intent", AtFlags::empty()) {
        Ok(()) => Ok(Some((gate, true))),
        Err(rustix::io::Errno::EXIST) => Ok(Some((gate, false))),
        Err(e) => Err(e.into()),
    }
}

/// Publish `<run_dir>/abort.intent` atomically under `commit.gate` (1s + §6.5(e)
/// holder eviction + 1s, bounded by `budget_deadline`), distinguishing pre-link
/// failure (`Err`) from post-link faults or directory-sync uncertainty (`Ok`).
pub fn publish_abort_intent_with_opts_status(
    common: &Path,
    run: &str,
    cause: AbortCause,
    by: Option<&str>,
    budget_deadline: Option<Instant>,
) -> io::Result<AbortIntentPublish> {
    publish_abort_intent_if(common, run, cause, by, budget_deadline, || Ok(true))?
        .ok_or_else(|| io::Error::other("unconditional abort publication was not admitted"))
}

pub(crate) fn publish_abort_intent_if(
    common: &Path,
    run: &str,
    cause: AbortCause,
    by: Option<&str>,
    budget_deadline: Option<Instant>,
    admit: impl FnOnce() -> io::Result<bool>,
) -> io::Result<Option<AbortIntentPublish>> {
    let run_fd = open_run_dirfd(common, run)?;
    let deadline = budget_deadline
        .unwrap_or_else(|| Instant::now() + COMMIT_GATE_TIMEOUT * 2 + Duration::from_secs(2));
    match read_abort_intent_in_dirfd(&run_fd, run) {
        Ok(Some(_)) => {
            let commit_gate = lock_commit_gate_in_with_budget(
                &run_fd,
                COMMIT_GATE_TIMEOUT,
                Some(deadline),
                true,
            )?;
            if let Some(g) = commit_gate.as_ref() {
                g.verify_inode()?;
            }
            if !admit()? {
                return Ok(None);
            }
            return Ok(Some(finish_intent_publish_post_link(
                &run_fd,
                commit_gate,
                None,
            )));
        }
        Ok(None) => {}
        Err(ve) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("existing abort.intent is invalid: {ve}"),
            ));
        }
    }

    let stamp = self_process_stamp()?;
    let seq = next_tmp_seq();
    let intent = AbortIntent {
        schema: INTENT_SCHEMA,
        run: run.to_owned(),
        cause,
        ts: now_unix_secs(),
        pid: Some(stamp.pid),
        by: by.map(str::to_owned),
    };
    let mut bytes = serde_json::to_vec(&intent).map_err(io::Error::other)?;
    bytes.push(b'\n');

    let tmp_name = format!(
        "abort.intent.{}.{}.{}.tmp",
        stamp.pid, stamp.start_time, seq
    );
    let tmp_fd = openat(
        &run_fd,
        &tmp_name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(io::Error::from)?;
    let write_res = (|| -> io::Result<()> {
        let mut f = File::from(tmp_fd);
        f.write_all(&bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = unlinkat(&run_fd, &tmp_name, AtFlags::empty());
        return Err(e);
    }

    let publication = link_abort_intent_if(&run_fd, &tmp_name, deadline, admit);
    let (commit_gate, linked) = match publication {
        Ok(Some(result)) => result,
        Ok(None) => {
            let _ = unlinkat(&run_fd, &tmp_name, AtFlags::empty());
            return Ok(None);
        }
        Err(e) => {
            let _ = unlinkat(&run_fd, &tmp_name, AtFlags::empty());
            return Err(e);
        }
    };
    if !linked {
        let _ = unlinkat(&run_fd, &tmp_name, AtFlags::empty());
        match read_abort_intent_in_dirfd(&run_fd, run) {
            Ok(Some(_)) => {}
            Ok(None) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "abort.intent disappeared during EEXIST validation",
                ));
            }
            Err(ve) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("existing abort.intent is invalid: {ve}"),
                ));
            }
        }
    }
    let res =
        finish_intent_publish_post_link(&run_fd, commit_gate, linked.then_some(tmp_name.as_str()));
    Ok(Some(res))
}

/// Publish `<run_dir>/abort.intent` atomically under `commit.gate` (1s + §6.5(e)
/// holder eviction + 1s, bounded by `budget_deadline`), recording caller principal
/// kind in `by` when supplied (CONTRACTS.md §2.3, §5.3(2), §6.4 step 2).
#[cfg(test)]
pub fn publish_abort_intent_with_opts(
    common: &Path,
    run: &str,
    cause: AbortCause,
    by: Option<&str>,
    budget_deadline: Option<Instant>,
) -> io::Result<bool> {
    let res = publish_abort_intent_with_opts_status(common, run, cause, by, budget_deadline)?;
    if let Some(err) = res.post_publish_err {
        return Err(io::Error::other(err));
    }
    Ok(res.durable)
}

/// Confirm `frozen 1` on `lookup` under `run.lock` before recording `run.aborted`
/// or `aborted.json` (CONTRACTS.md §6.4 step 5, §6.5). Retries `kill_scope` + freeze
/// once on timeout, strictly bounded by `deadline`.
///
/// Returns `Ok(true)` ONLY when `frozen 1` is confirmed (or scope is `NoActiveScope`/`Unscoped`,
/// or `AF_TEST_DISABLE=frozen_wait` is active). Returns `Ok(false)` on `RunScopeLookup::Error`
/// or if freeze write fails or `frozen 1` is not reached before `deadline`.
pub fn confirm_frozen_for_abort(
    lookup: &RunScopeLookup,
    common: &Path,
    run: &str,
    deadline: Instant,
) -> Result<bool, (String, u8)> {
    let sc = match lookup {
        RunScopeLookup::Active { scope, .. } => scope,
        RunScopeLookup::ActiveGradeC { .. } => {
            return confirm_frozen_for_abort_grade_c(common, run, deadline);
        }
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => return Ok(true),
        RunScopeLookup::Error(_) => return Ok(false),
    };
    if seams::disabled("frozen_wait") {
        return Ok(true);
    }
    if freeze_scope(sc, common, run).is_err() {
        return Ok(false);
    }
    let now0 = Instant::now();
    let total_rem = deadline.saturating_duration_since(now0);
    let first_budget = total_rem
        .mul_f32(0.6)
        .max(Duration::from_millis(200))
        .min(total_rem);
    let first_dl = now0 + first_budget;
    let frozen_first = wait_scope_frozen(sc, common, run, first_dl);
    if frozen_first {
        seams::fault("freeze.confirmed")?;
        return Ok(true);
    }
    let now = Instant::now();
    if now >= deadline {
        return Ok(false);
    }
    let rem = deadline.saturating_duration_since(now);
    let kill_dl = now + rem.mul_f32(0.5).max(Duration::from_millis(100)).min(rem);
    if let Err(error) = kill_scope(sc, common, run, kill_dl) {
        eprintln!("af: cannot kill run scope during freeze retry: {error}");
    }
    if freeze_scope(sc, common, run).is_err() {
        return Ok(false);
    }
    if Instant::now() >= deadline {
        return Ok(false);
    }
    if wait_scope_frozen(sc, common, run, deadline) {
        seams::fault("freeze.confirmed")?;
        return Ok(true);
    }
    Ok(false)
}

fn confirm_frozen_for_abort_grade_c(
    common: &Path,
    run: &str,
    deadline: Instant,
) -> Result<bool, (String, u8)> {
    if seams::disabled("frozen_wait") {
        return Ok(true);
    }
    while Instant::now() < deadline {
        let frozen =
            grade_c_group_state(common, run, Some(rustix::process::Signal::STOP), deadline);
        if matches!(frozen, Ok((_, true)))
            && matches!(
                grade_c_group_state(common, run, None, deadline),
                Ok((_, true))
            )
        {
            seams::fault("freeze.confirmed")?;
            return Ok(true);
        }
        sleep_until(deadline, Duration::from_millis(25));
    }
    Ok(false)
}

pub fn list_grade_c_receipts_checked(
    common: &Path,
    run: &str,
) -> io::Result<Vec<(String, LeafReceipt)>> {
    list_grade_c_receipts_until(common, run, Instant::now() + KILL_TIMEOUT)
}

pub(crate) fn list_grade_c_receipts_until(
    common: &Path,
    run: &str,
    deadline: Instant,
) -> io::Result<Vec<(String, LeafReceipt)>> {
    check_deadline(deadline)?;
    let run_fd = match open_run_dirfd(common, run) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let Some(scope_fd) = open_scope_receipts_dirfd(&run_fd, false)? else {
        return Ok(Vec::new());
    };
    let mut leaf_names = Vec::new();
    let dir_iter = Dir::read_from(&scope_fd).map_err(io::Error::from)?;
    for entry in dir_iter {
        check_deadline(deadline)?;
        let entry = entry.map_err(io::Error::from)?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if let Some(leaf) = name.strip_suffix(".json")
            && valid_leaf_name(leaf)
        {
            leaf_names.push(leaf.to_owned());
        }
    }
    af_core::sort::ord(&mut leaf_names);
    let mut out = Vec::with_capacity(leaf_names.len());
    for lname in leaf_names {
        check_deadline(deadline)?;
        if let Some(r) = read_receipt_checked(common, run, &lname)? {
            out.push((lname, r));
        }
    }
    Ok(out)
}

fn grade_c_boot_id() -> io::Result<String> {
    read_current_boot_id()
        .filter(|boot| boot != "unknown")
        .ok_or_else(|| io::Error::other("cannot read boot ID"))
}

fn grade_c_receipt_is_current(receipt: &LeafReceipt, boot_id: &str) -> bool {
    receipt.boot_id == boot_id
}

fn grade_c_receipt_origin(receipt: &LeafReceipt) -> ProcessOrigin<'_> {
    ProcessOrigin {
        launch: receipt.origin.as_deref(),
        run: &receipt.run,
        leaf: &receipt.leaf,
    }
}

fn grade_c_receipt_group(receipt: &LeafReceipt) -> io::Result<Option<ProcessGroup<'_>>> {
    if receipt.role == "control" || receipt.leaf.starts_with("control-") {
        return Ok(None);
    }
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid worker group receipt");
    let Some(child) = receipt.child else {
        return if receipt.state == "preparing" {
            Ok(None)
        } else {
            Err(invalid())
        };
    };
    let pgid = receipt.pgid.unwrap_or(child.pid);
    let leader = receipt.leader.unwrap_or(child);
    let leader_start_time = receipt.leader_start_time.unwrap_or(leader.start_time);
    if receipt.state != "admitted"
        || pgid != child.pid
        || leader != child
        || leader_start_time != child.start_time
        || receipt.group_keeper.is_some_and(|keeper| {
            receipt.sid.is_none()
                || keeper.pid <= 1
                || keeper.pid == child.pid
                || keeper.pid == receipt.supervisor.pid
                || keeper.start_time < child.start_time
        })
    {
        return Err(invalid());
    }
    let supervisor = receipt.role == "worker"
        && receipt.pgid == Some(pgid)
        && receipt.leader == Some(child)
        && receipt.leader_start_time == Some(child.start_time)
        && receipt.supervisor.pid > 1
        && receipt.supervisor.pid != child.pid
        && receipt.supervisor.start_time > 0
        && receipt.supervisor.start_time <= child.start_time;
    Ok(Some(ProcessGroup {
        pgid,
        leader_start_time,
        sid: receipt.sid,
        supervisor: supervisor.then_some((receipt.supervisor.pid, receipt.supervisor.start_time)),
        keeper: receipt.group_keeper,
        origin: grade_c_receipt_origin(receipt),
        witnessed_members: &receipt.witnessed_members,
    }))
}

fn checkpoint_grade_c_group(
    dir: &RunDir,
    run: &str,
    leaf: &str,
    supervisor: ProcessStamp,
    child: ProcessIdentity,
) -> io::Result<()> {
    let common = dir.common();
    let Some(mut receipt) = read_receipt_checked(common, run, leaf)? else {
        return Ok(());
    };
    if receipt.supervisor != supervisor
        || receipt.boot_id != grade_c_boot_id()?
        || receipt.child
            != Some(ProcessStamp {
                pid: child.pid,
                start_time: child.start_time,
            })
    {
        return Ok(());
    }

    let Some(group) = grade_c_receipt_group(&receipt)? else {
        return Ok(());
    };
    let deadline = Instant::now() + KILL_TIMEOUT;
    let table = ProcessTable::read(deadline)?;
    let members = table.group_members(group, deadline)?.members;
    if members.is_empty() {
        return Ok(());
    }
    let _lock = dir.lock_timeout(CLEANUP_LOCK_TIMEOUT)?;
    if read_receipt_checked(common, run, leaf)?.as_ref() != Some(&receipt) {
        return Ok(());
    }
    receipt.witnessed_members.extend(
        members
            .into_iter()
            .map(|member| (member.pid, member.start_time)),
    );
    write_receipt(common, run, &receipt)
}

fn grade_c_uncertain_group() -> io::Error {
    io::Error::other("cannot verify worker group identity")
}

enum GradeCTarget<'a> {
    Group(ProcessGroup<'a>, GroupMember),
    Pid(u32, u64),
}

impl GradeCTarget<'_> {
    fn stamp(&self) -> (u32, u64) {
        match *self {
            Self::Group(_, member) => (member.pid, member.start_time),
            Self::Pid(pid, start_time) => (pid, start_time),
        }
    }

    fn pin(&self) -> Option<PinnedProcess> {
        match *self {
            Self::Group(group, member) => pin_group_member(group, member),
            Self::Pid(pid, start_time) => pin_verified_pid(pid, start_time),
        }
    }
}

#[derive(Default)]
struct GradeCTargets<'a> {
    members: Vec<GradeCTarget<'a>>,
    keepers: Vec<ProcessGroup<'a>>,
    uncertain: bool,
}

impl GradeCTargets<'_> {
    fn count(&self) -> io::Result<usize> {
        if self.uncertain {
            return Err(grade_c_uncertain_group());
        }
        Ok(self.members.len())
    }

    fn needs_cleanup(&self) -> bool {
        self.uncertain || !self.members.is_empty() || !self.keepers.is_empty()
    }

    fn retire_keepers(&self, deadline: Instant) -> io::Result<bool> {
        if self.count()? != 0 {
            return Ok(false);
        }
        for group in &self.keepers {
            if !retire_group_keeper(*group, deadline)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn grade_c_targets<'a>(
    receipts: &[&'a LeafReceipt],
    roots: &[PathBuf],
    deadline: Instant,
) -> io::Result<GradeCTargets<'a>> {
    let table = ProcessTable::read(deadline)?;
    let mut seen = BTreeSet::new();
    let mut targets = GradeCTargets::default();
    for receipt in receipts {
        check_deadline(deadline)?;
        if receipt.role == "control" || receipt.leaf.starts_with("control-") {
            if let Some(child) = receipt.child
                && receipt.role == "control"
                && receipt.leaf == format!("control-{}", child.pid)
                && child == receipt.supervisor
                && child.pid != std::process::id()
            {
                match process_stamp_live(child.pid, child.start_time) {
                    Ok(true) if seen.insert(child.pid) => targets
                        .members
                        .push(GradeCTarget::Pid(child.pid, child.start_time)),
                    Ok(_) => {}
                    Err(_) => targets.uncertain = true,
                }
            }
            continue;
        }
        let group = match grade_c_receipt_group(receipt) {
            Ok(Some(group)) => group,
            Ok(None) => continue,
            Err(_) => {
                targets.uncertain = true;
                continue;
            }
        };
        let scan = table.group_members(group, deadline)?;
        targets.uncertain |= scan.uncertain;
        if scan.keeper_live {
            targets.keepers.push(group);
        }
        for member in scan.members {
            if member.pid != receipt.supervisor.pid && seen.insert(member.pid) {
                targets.members.push(GradeCTarget::Group(group, member));
            }
        }
        let Some(child) = receipt.child else {
            continue;
        };
        for (pid, start_time) in table.worktree_descendants(
            roots,
            (child.pid, child.start_time),
            (receipt.supervisor.pid, receipt.supervisor.start_time),
            grade_c_receipt_origin(receipt),
            deadline,
        )? {
            if group
                .keeper
                .is_none_or(|keeper| keeper.pid != pid || keeper.start_time != start_time)
                && seen.insert(pid)
            {
                targets.members.push(GradeCTarget::Pid(pid, start_time));
            }
        }
    }
    Ok(targets)
}

pub(crate) fn count_grade_c_leaf_members(
    common: &Path,
    run: &str,
    receipt: &LeafReceipt,
    worktree: Option<&Path>,
    deadline: Instant,
) -> io::Result<usize> {
    grade_c_leaf_targets(common, run, receipt, worktree, deadline)?.count()
}

fn grade_c_leaf_targets<'a>(
    common: &Path,
    run: &str,
    receipt: &'a LeafReceipt,
    worktree: Option<&Path>,
    deadline: Instant,
) -> io::Result<GradeCTargets<'a>> {
    check_deadline(deadline)?;
    let boot_id = grade_c_boot_id()?;
    if !grade_c_receipt_is_current(receipt, &boot_id) {
        return Ok(GradeCTargets::default());
    }
    let roots = grade_c_search_roots(common, run, worktree);
    grade_c_targets(&[receipt], &roots, deadline)
}

fn grade_c_leaf_has_members(
    common: &Path,
    run: &str,
    wt_opt: Option<&Path>,
    receipt: &LeafReceipt,
) -> bool {
    let deadline = Instant::now() + KILL_TIMEOUT;
    grade_c_leaf_targets(common, run, receipt, wt_opt, deadline)
        .map_or(true, |targets| targets.needs_cleanup())
}

fn grade_c_search_roots(common: &Path, run: &str, worktree: Option<&Path>) -> Vec<PathBuf> {
    let mut roots: Vec<_> = worktree.map(Path::to_path_buf).into_iter().collect();
    if let Some(candidate) = common
        .parent()
        .map(|parent| parent.join(format!("int-{run}")))
        && !roots.contains(&candidate)
    {
        roots.push(candidate);
    }
    let sr = read_pinned_state_root_strict(common, run);
    if let Some(state_root) = sr.as_path()
        && let Ok(bytes) = crate::control::read_regular_file_limited(
            &common.join("agent-flow").join("repo-id"),
            128,
        )
        && let Ok(rid) = std::str::from_utf8(&bytes)
    {
        let trimmed = rid.trim();
        if !trimmed.is_empty() {
            let wt = state_root
                .join("worktrees")
                .join(trimmed)
                .join(format!("int-{run}"));
            if !roots.iter().any(|p| p == &wt) {
                roots.push(wt);
            }
            roots.push(state_root.join("verify").join(trimmed).join(run));
        }
    }
    roots
}

fn find_run_worktree_path(common: &Path, run: &str) -> Option<PathBuf> {
    if let Ok(Some(bytes)) = crate::control::read_run_ledger_checked(common, run) {
        let read = af_core::read(&bytes, run);
        if let Some((_, path, _, _)) = runsel::integration_ws(&read.ledger.records) {
            return Some(path);
        }
    }
    None
}

pub(crate) fn grade_c_group_state(
    common: &Path,
    run: &str,
    signal: Option<rustix::process::Signal>,
    deadline: Instant,
) -> io::Result<(bool, bool)> {
    check_deadline(deadline)?;
    let receipts = list_grade_c_receipts_until(common, run, deadline)?;
    let boot_id = grade_c_boot_id()?;
    let mut populated = false;
    let mut frozen = true;
    let mut uncertain = false;
    let table = ProcessTable::read(deadline)?;
    for (_, receipt) in &receipts {
        check_deadline(deadline)?;
        if !grade_c_receipt_is_current(receipt, &boot_id) {
            continue;
        }
        let group = match grade_c_receipt_group(receipt) {
            Ok(Some(group)) => group,
            Ok(None) => continue,
            Err(_) => {
                uncertain = true;
                continue;
            }
        };
        let scan = table.group_members(group, deadline)?;
        uncertain |= scan.uncertain;
        for member in scan.members {
            if member.pid == receipt.supervisor.pid {
                continue;
            }
            populated = true;
            frozen &= member.stopped;
            if let Some(sig) = signal {
                signal_group_member(group, member, sig, deadline);
            }
        }
    }
    if uncertain {
        return Err(grade_c_uncertain_group());
    }
    Ok((populated, frozen))
}

pub(crate) fn freeze_grade_c_run(common: &Path, run: &str, deadline: Instant) -> io::Result<()> {
    let confirm_dl = deadline.min(Instant::now() + Duration::from_millis(200));
    loop {
        match grade_c_group_state(common, run, Some(rustix::process::Signal::STOP), deadline)? {
            (false, _) | (true, true) => return Ok(()),
            (true, false) if Instant::now() >= confirm_dl => return Ok(()),
            (true, false) => sleep_until(confirm_dl, Duration::from_millis(10)),
        }
    }
}

pub(crate) fn is_grade_c_run_frozen(common: &Path, run: &str, deadline: Instant) -> bool {
    matches!(
        grade_c_group_state(common, run, None, deadline),
        Ok((true, true))
    )
}

pub(crate) fn thaw_grade_c_run(common: &Path, run: &str, deadline: Instant) -> io::Result<()> {
    grade_c_group_state(common, run, Some(rustix::process::Signal::CONT), deadline).map(|_| ())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GradeCKillMode<'a> {
    Graceful,
    PreRecordGraceful,
    Sweep { worktree: Option<&'a Path> },
    Interrupted { worktree: Option<&'a Path> },
}

const GRADE_C_TERM_GRACE: Duration = Duration::from_secs(2);

fn sleep_until(deadline: Instant, interval: Duration) {
    std::thread::sleep(
        deadline
            .saturating_duration_since(Instant::now())
            .min(interval),
    );
}

fn kill_grade_c_leaves(
    common: &Path,
    run: &str,
    receipts: &[&LeafReceipt],
    deadline: Instant,
    mode: GradeCKillMode<'_>,
) -> io::Result<bool> {
    use rustix::process::Signal;

    if receipts.is_empty() {
        return Ok(true);
    }
    check_deadline(deadline)?;
    let boot_id = grade_c_boot_id()?;
    let receipts: Vec<_> = receipts
        .iter()
        .copied()
        .filter(|receipt| grade_c_receipt_is_current(receipt, &boot_id))
        .collect();
    if receipts.is_empty() {
        return Ok(true);
    }
    let resolved_worktree;
    let worktree = match mode {
        GradeCKillMode::Graceful | GradeCKillMode::PreRecordGraceful => {
            resolved_worktree = find_run_worktree_path(common, run);
            resolved_worktree.as_deref()
        }
        GradeCKillMode::Sweep { worktree } | GradeCKillMode::Interrupted { worktree } => worktree,
    };
    let roots = grade_c_search_roots(common, run, worktree);
    let targets = loop {
        let targets = match grade_c_targets(&receipts, &roots, deadline) {
            Ok(targets) => targets,
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(false),
            Err(e) => return Err(e),
        };
        if !targets.members.is_empty() {
            break targets;
        }
        match targets.retire_keepers(deadline) {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(false),
            Err(e) => return Err(e),
        }
        sleep_until(deadline, Duration::from_millis(25));
    };
    let mut tracked = BTreeMap::new();
    pin_grade_c_targets(&targets, &mut tracked, deadline)?;
    if matches!(mode, GradeCKillMode::Sweep { .. })
        && Instant::now() + GRADE_C_TERM_GRACE >= deadline
    {
        return Ok(false);
    }
    for process in tracked.values() {
        check_deadline(deadline)?;
        process.signal(Signal::TERM, deadline);
        if matches!(mode, GradeCKillMode::PreRecordGraceful) {
            process.signal(Signal::CONT, deadline);
        }
    }
    let now = Instant::now();
    let term_deadline = if matches!(mode, GradeCKillMode::Interrupted { .. }) {
        let reserve = (deadline.saturating_duration_since(now) / 2).min(Duration::from_millis(600));
        (now + GRADE_C_TERM_GRACE).min(deadline - reserve)
    } else {
        now + GRADE_C_TERM_GRACE
    };

    let wait_deadline = term_deadline.min(deadline);
    while Instant::now() < wait_deadline {
        sleep_until(wait_deadline, Duration::from_millis(25));
        if Instant::now() >= wait_deadline {
            break;
        }
        match grade_c_targets(&receipts, &roots, wait_deadline) {
            Ok(current) => {
                pin_grade_c_targets(&current, &mut tracked, deadline)?;
                if current.members.is_empty()
                    && tracked.is_empty()
                    && current.retire_keepers(wait_deadline).unwrap_or(false)
                {
                    return Ok(true);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => break,
            Err(e) => return Err(e),
        }
    }
    if Instant::now() < term_deadline || Instant::now() >= deadline {
        return Ok(false);
    }

    loop {
        for process in tracked.values() {
            if Instant::now() >= deadline {
                return Ok(false);
            }
            process.signal(Signal::KILL, deadline);
        }
        sleep_until(deadline, Duration::from_millis(25));
        if Instant::now() >= deadline {
            return Ok(false);
        }
        match grade_c_targets(&receipts, &roots, deadline) {
            Ok(current) => {
                pin_grade_c_targets(&current, &mut tracked, deadline)?;
                if current.members.is_empty() && tracked.is_empty() {
                    match current.retire_keepers(deadline) {
                        Ok(true) => return Ok(true),
                        Ok(false) => {}
                        Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(false),
                        Err(e) => return Err(e),
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(false),
            Err(e) => return Err(e),
        }
    }
}

fn pin_grade_c_targets(
    targets: &GradeCTargets<'_>,
    tracked: &mut BTreeMap<(u32, u64), PinnedProcess>,
    deadline: Instant,
) -> io::Result<()> {
    tracked.retain(|_, process| process.live());
    for target in &targets.members {
        check_deadline(deadline)?;
        let stamp = target.stamp();
        if let std::collections::btree_map::Entry::Vacant(entry) = tracked.entry(stamp)
            && let Some(process) = target.pin()
        {
            entry.insert(process);
        }
    }
    Ok(())
}

pub fn kill_grade_c_leaf(
    common: &Path,
    run: &str,
    receipt: &LeafReceipt,
    deadline: Instant,
) -> io::Result<bool> {
    kill_grade_c_leaf_with_mode(common, run, receipt, deadline, GradeCKillMode::Graceful)
}

pub(crate) fn kill_grade_c_leaf_with_mode(
    common: &Path,
    run: &str,
    receipt: &LeafReceipt,
    deadline: Instant,
    mode: GradeCKillMode<'_>,
) -> io::Result<bool> {
    kill_grade_c_leaves(common, run, &[receipt], deadline, mode)
}

pub(crate) fn kill_grade_c_run(
    common: &Path,
    run: &str,
    deadline: Instant,
    mode: GradeCKillMode<'_>,
) -> io::Result<bool> {
    let pairs = list_grade_c_receipts_until(common, run, deadline)?;
    let receipts: Vec<_> = pairs.iter().map(|(_, receipt)| receipt).collect();
    kill_grade_c_leaves(common, run, &receipts, deadline, mode)
}

pub(crate) fn kill_grade_c_run_for_abort(
    common: &Path,
    run: &str,
    deadline: Instant,
) -> Result<(), (String, u8)> {
    if let Err(error) = freeze_grade_c_run(common, run, deadline) {
        eprintln!("af: cannot freeze run scope before kill: {error}");
    }
    seams::fault("abort.frozen")?;
    if let Err(error) = kill_grade_c_run(common, run, deadline, GradeCKillMode::PreRecordGraceful) {
        eprintln!("af: cannot kill run scope before reconciliation: {error}");
    }
    Ok(())
}

pub(crate) fn kit_lacks_afdesk_cap(common: &Path) -> bool {
    let Ok(common_fd) = open(
        common,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let Ok(af_fd) = openat(
        &common_fd,
        "agent-flow",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let Ok(kit_fd) = openat(
        &af_fd,
        "kit",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let Ok(file_fd) = openat(
        &kit_fd,
        "kit.json",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let Ok(st) = fstat(&file_fd) else {
        return false;
    };
    if !FileType::from_raw_mode(st.st_mode).is_file() || st.st_size < 0 || st.st_size > 256 * 1024 {
        return false;
    }
    let mut bytes = Vec::new();
    let f = fs::File::from(file_fd);
    if f.take(256 * 1024 + 1).read_to_end(&mut bytes).is_err() || bytes.len() > 256 * 1024 {
        return false;
    }
    match af_install::kitjson::KitRecord::parse(&bytes) {
        Ok(rec) => !rec.has_capability("afdesk/1"),
        Err(_) => false,
    }
}

fn aborted_promotion_record(
    run: &str,
    principal: Principal,
    cause: AbortCause,
    baseline_compat: bool,
) -> Map<String, Value> {
    let actor = json!({"kind": "controller", "user": {"uid": rustix::process::getuid().as_raw()}});
    let mut payload = json!({
        "authorized_by": principal.authorized_by(),
        "recorded_by": {"kind": "controller"},
    });
    if !baseline_compat {
        payload["via"] = json!("promotion");
        if cause != AbortCause::User {
            payload["cause"] = json!(cause);
        }
    }
    let mut record = start::record("run.aborted", payload, actor, None, None);
    record.insert("run".into(), json!(run));
    record
}

/// Outcome of promoting a pending `abort.intent` into `run.aborted`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromoteIntentOutcome {
    Promoted,
    PromotedPendingFf(String),
    FreezeTimeout,
}

pub fn promote_intent_locked_outcome(
    dir: &RunDir,
    run: &str,
    lock: &RunLock,
    read: &af_core::ledger::Read,
    principal: Principal,
    scope_lookup: &RunScopeLookup,
    deadline: Instant,
) -> Result<PromoteIntentOutcome, (String, u8)> {
    let common = dir.common();
    let pending = intent_pending_checked(dir, &read.ledger.records)
        .map_err(|e| (format!("cannot stat abort.intent: {e}"), 1))?;
    if !pending {
        return Ok(PromoteIntentOutcome::Promoted);
    }
    let ff_err =
        crate::leader_ff::reconcile_pending_for_run_until(common, run, false, Some(deadline)).err();
    let frozen_ok = confirm_frozen_for_abort(scope_lookup, common, run, deadline)?;
    if !frozen_ok {
        return Ok(PromoteIntentOutcome::FreezeTimeout);
    }
    let cause = match read_abort_intent(common, run) {
        Ok(Some(intent)) => intent.cause,
        Ok(None) => AbortCause::User,
        Err(e) => {
            return Err((format!("invalid abort.intent for run {run}: {e}"), 1));
        }
    };
    let rec = aborted_promotion_record(run, principal, cause, kit_lacks_afdesk_cap(common));
    match dir.append_locked(lock, rec, read.ledger.tail_hash()) {
        Ok(_seq) => Ok(match ff_err {
            Some(why) => PromoteIntentOutcome::PromotedPendingFf(why),
            None => PromoteIntentOutcome::Promoted,
        }),
        Err(AppendError::Conflict) | Err(AppendError::AbortedIntent) => Err((
            "the ledger changed under the run lock during promotion".to_owned(),
            1,
        )),
        Err(AppendError::Io(e)) => Err((format!("cannot append promoted run.aborted: {e}"), 1)),
        Err(AppendError::DurabilityPending(e)) => Err((
            format!("cannot sync ledger directory after promoted run.aborted: {e}"),
            1,
        )),
    }
}

pub fn promote_intent_locked(
    dir: &RunDir,
    run: &str,
    lock: &RunLock,
    read: &af_core::ledger::Read,
    principal: Principal,
    scope_lookup: &RunScopeLookup,
    deadline: Instant,
) -> Result<bool, (String, u8)> {
    match promote_intent_locked_outcome(dir, run, lock, read, principal, scope_lookup, deadline)? {
        PromoteIntentOutcome::Promoted | PromoteIntentOutcome::PromotedPendingFf(_) => Ok(true),
        PromoteIntentOutcome::FreezeTimeout => Ok(false),
    }
}

/// Authoritative under-`run.lock` `abort.intent` check for progressing verbs
/// (`continue`, `Writer::acquire`, `plan`, `verify`, `recorder`, `--command`,
/// `interp` before leader fast-forward — CONTRACTS.md §6.5).
///
/// - If `abort.intent` is absent or the run already ended (`run.aborted`/`run.done`/`aborted.json`),
///   returns `Ok(())`.
/// - If `abort.intent` is pending:
///   - out-of-scope callers resolve scope STRICTLY under `run.lock` and promote;
///   - in-scope callers never promote or touch cgroups;
///   - both return `Err(("run_not_live: ...", 2))`.
pub fn check_intent_under_lock(
    dir: &RunDir,
    common: &Path,
    run: &str,
    lock: &RunLock,
) -> Result<(), (String, u8)> {
    let has_intent = read_abort_intent(common, run)
        .map(|intent| intent.is_some())
        .map_err(|e| (format!("cannot stat abort.intent: {e}"), 1))?;
    if !has_intent {
        return Ok(());
    }
    if dir
        .aborted_marker_for_recovery()
        .map_err(|e| (format!("cannot read aborted.json: {e}"), 1))?
        == AbortedMarker::Valid
    {
        return Ok(());
    }
    let bytes = dir
        .read_ledger()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    let read = af_core::read(&bytes, run);
    if read.error.is_none() && runsel::ended(&read.ledger.records) {
        return Ok(());
    }
    if !principal::is_in_scope(Some(common), Some(run)) {
        let scope_lookup = lookup_run_scope(common, run);
        let dl = Instant::now() + FREEZE_TIMEOUT;
        if read.error.is_some() {
            let _ = crate::leader_ff::reconcile_pending_for_run_until(common, run, false, Some(dl));
            if confirm_frozen_for_abort(&scope_lookup, common, run, dl)? {
                let _ = crate::lifecycle::seal_and_write_corrupt_aborted_marker(
                    common, run, dir, lock, &bytes, &read,
                );
            }
        } else {
            let principal = principal::of_run_scoped(Some(common), Some(run), &read.ledger.records);
            let _ = promote_intent_locked(dir, run, lock, &read, principal, &scope_lookup, dl)?;
        }
    }
    Err((
        format!("run_not_live: run {run} has pending abort intent"),
        2,
    ))
}

// --- Scope / Leaf Kill Helpers (respecting AF_TEST_DISABLE=cgroup_kill) --------------------

#[cfg(any(not(target_os = "macos"), test))]
fn parse_proc_stat_pgid_verified(stat: &str, expected_start: u64) -> Option<i32> {
    let after_comm = stat.rsplit_once(") ")?.1;
    let mut fields = after_comm.split_whitespace();
    let state = fields.next()?; // 0: state
    if matches!(state, "Z" | "X" | "x") {
        return None;
    }
    let _ppid = fields.next()?; // 1: ppid
    let pgrp: i32 = fields.next()?.parse().ok()?; // 2: pgrp
    // Field 19 after `) ` (starttime, 0-indexed from state): 19 - 3 = 16 more hops -> nth(16)
    let start_time: u64 = fields.nth(16)?.parse().ok()?;
    if start_time != expected_start || pgrp <= 0 {
        return None;
    }
    Some(pgrp)
}

#[cfg(not(target_os = "macos"))]
fn proc_pgid_verified(pid: u32, expected_start: u64) -> Option<i32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_proc_stat_pgid_verified(&stat, expected_start)
}

#[cfg(not(target_os = "macos"))]
fn fallback_kill_direct_child(common: &Path, run: &str, leaf_name: &str) {
    let Some(boot_id) = read_current_boot_id() else {
        return;
    };
    if let Ok(Some(receipt)) = read_receipt_checked(common, run, leaf_name)
        && receipt.boot_id == boot_id
        && let Some(child) = receipt.child
        && let Some(raw_pgid) = proc_pgid_verified(child.pid, child.start_time)
        && let Some(pgid) = rustix::process::Pid::from_raw(raw_pgid)
        && pgid != rustix::process::getpgrp()
    {
        // CONTRACTS.md §4.3 / §13: signal strictly `-pgid` of the verified direct child
        // from a single `/proc/<pid>/stat` snapshot, NEVER falling back to single-PID kill.
        let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
    }
}

pub fn run_is_grade_d(common: &Path, run: &str) -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    if seams::disabled("run_scope_pin") {
        let env = af_install::state_root::Env::from_process();
        if let Ok(state) = af_install::state_root::state_root(&env)
            && let Ok(Some(sj)) = read_scope_json(&state)
        {
            return sj.grade == GRADE_D;
        }
        return false;
    }
    let run_dir = common.join("agent-flow").join("runs").join(run);
    matches!(read_scope_json(&run_dir), Ok(Some(sj)) if sj.grade == GRADE_D)
}

pub fn run_is_best_effort(common: &Path, run: Option<&str>) -> bool {
    if let Some(run_id) = run
        && !seams::disabled("run_scope_pin")
    {
        let run_dir = common.join("agent-flow").join("runs").join(run_id);
        if let Ok(Some(sj)) = read_scope_json(&run_dir) {
            return sj.grade == GRADE_D || sj.grade == "C";
        }
    }
    let env = af_install::state_root::Env::from_process();
    if let Ok(state) = af_install::state_root::state_root(&env)
        && let Ok(Some(sj)) = read_scope_json(&state)
    {
        return sj.grade == GRADE_D || sj.grade == "C";
    }
    false
}

pub fn list_receipt_names(common: &Path, run: &str) -> io::Result<Vec<String>> {
    let run_fd = open_run_dirfd(common, run)?;
    let Some(scope_fd) = open_scope_receipts_dirfd(&run_fd, false)? else {
        return Ok(Vec::new());
    };
    let mut names = Vec::new();
    for entry in Dir::read_from(&scope_fd)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        let Some(leaf) = name.strip_suffix(".json") else {
            continue;
        };
        if valid_leaf_name(leaf) {
            names.push(leaf.to_owned());
        }
    }
    af_core::sort::ord(&mut names);
    Ok(names)
}

fn pgid_leader_start(pgid: u32, child_pid: u32, child_start: u64) -> Option<u64> {
    if pgid == 0 {
        None
    } else if pgid == child_pid {
        Some(child_start)
    } else {
        start_time_of(pgid)
    }
}

fn child_unique_id(child: ProcessStamp) -> Option<u64> {
    #[cfg(target_os = "macos")]
    return af_sandbox::groups::child_unique_id(i32::try_from(child.pid).ok()?, child.start_time);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = child;
        None
    }
}

#[cfg(target_os = "macos")]
fn grade_d_worker_group(
    receipt: &LeafReceipt,
) -> io::Result<Option<af_sandbox::groups::WorkerGroup<'_>>> {
    if receipt.role == "control" || (receipt.state == "preparing" && receipt.child.is_none()) {
        return Ok(None);
    }
    let boot = current_boot_id();
    if boot == "unknown" || receipt.boot_id == "unknown" {
        return Err(io::Error::other("unconfirmed worker boot identity"));
    }
    if receipt.boot_id != boot {
        return Ok(None);
    }
    let group = receipt.child.zip(receipt.pgid).and_then(|(child, pgid)| {
        Some(af_sandbox::groups::WorkerGroup {
            pgid: i32::try_from(pgid).ok()?,
            child: i32::try_from(child.pid).ok()?,
            child_start: child.start_time,
            group_start: receipt.pgid_leader_start_time,
            child_unique_id: receipt.child_unique_id,
            worktree: receipt.worktree.as_deref(),
        })
    });
    group
        .map(Some)
        .ok_or_else(|| io::Error::other("missing worker group identity"))
}

#[cfg(target_os = "macos")]
fn grade_d_control_process(receipt: &LeafReceipt) -> io::Result<Option<(i32, u64)>> {
    let boot = current_boot_id();
    if boot == "unknown" || receipt.boot_id == "unknown" {
        return Err(io::Error::other("unconfirmed control boot identity"));
    }
    if boot != receipt.boot_id {
        return Ok(None);
    }
    let Some(child) = receipt.child else {
        return Err(io::Error::other("missing control process identity"));
    };
    if receipt.state != "admitted"
        || receipt.supervisor != child
        || receipt.leaf != format!("control-{}", child.pid)
    {
        return Err(io::Error::other("invalid control process identity"));
    }
    let pid = i32::try_from(child.pid).map_err(io::Error::other)?;
    Ok(
        af_sandbox::groups::process_alive_at_start(pid, child.start_time)?
            .then_some((pid, child.start_time)),
    )
}

#[cfg(target_os = "macos")]
pub fn grade_d_leaf_members(receipt: &LeafReceipt) -> io::Result<Vec<i32>> {
    if receipt.role == "control" {
        return Ok(grade_d_control_process(receipt)?
            .into_iter()
            .map(|(pid, _)| pid)
            .collect());
    }
    match grade_d_worker_group(receipt)? {
        Some(group) => group.live_members(),
        None => Ok(Vec::new()),
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn observe_grade_d_leaf_members_ro(
    receipt: &LeafReceipt,
) -> io::Result<(Vec<i32>, bool)> {
    if receipt.role == "control" {
        return grade_d_leaf_members(receipt).map(|members| (members, true));
    }
    match grade_d_worker_group(receipt)? {
        Some(group) => group.observe_members_ro(),
        None => Ok((Vec::new(), true)),
    }
}

#[cfg(target_os = "macos")]
fn verify_grade_d_scope_run(scope: &Scope, run: &str) -> io::Result<()> {
    if scope.run() == run {
        Ok(())
    } else {
        Err(io::Error::other("Grade D scope belongs to another run"))
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn scope_leaves_for_run_ro(
    common: &Path,
    run: &str,
    scope: &Scope,
) -> io::Result<Vec<Leaf>> {
    verify_grade_d_scope_run(scope, run)?;
    list_receipt_names(common, run)?
        .iter()
        .map(|name| scope.leaf(name))
        .collect()
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn scope_leaves_for_run_ro(_: &Path, _: &str, scope: &Scope) -> io::Result<Vec<Leaf>> {
    scope.leaves()
}

pub fn scope_leaf_names_for_run(
    common: &Path,
    run: &str,
    scope: &Scope,
) -> io::Result<Vec<String>> {
    Ok(scope_leaves_for_run_ro(common, run, scope)?
        .into_iter()
        .map(|l| l.name().to_owned())
        .collect())
}

#[cfg(target_os = "macos")]
pub fn leaf_populated_for_run(common: &Path, run: &str, leaf: &Leaf) -> io::Result<bool> {
    Ok(match read_receipt_checked(common, run, leaf.name())? {
        Some(r) => !grade_d_leaf_members(&r)?.is_empty(),
        None => false,
    })
}

#[cfg(not(target_os = "macos"))]
pub fn leaf_populated_for_run(_: &Path, _: &str, leaf: &Leaf) -> io::Result<bool> {
    leaf.populated()
}

#[cfg(target_os = "macos")]
pub fn scope_populated_for_run(common: &Path, run: &str, scope: &Scope) -> io::Result<bool> {
    grade_d_scope_populated(common, run, scope, None)
}

#[cfg(target_os = "macos")]
fn grade_d_scope_populated(
    common: &Path,
    run: &str,
    scope: &Scope,
    deadline: Option<Instant>,
) -> io::Result<bool> {
    verify_grade_d_scope_run(scope, run)?;
    for name in list_receipt_names(common, run)? {
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Ok(true);
        }
        if let Some(r) = read_receipt_checked(common, run, &name)?
            && !grade_d_leaf_members(&r)?.is_empty()
        {
            return Ok(true);
        }
    }
    Ok(deadline.is_some_and(|deadline| Instant::now() >= deadline))
}

#[cfg(not(target_os = "macos"))]
pub fn scope_populated_for_run(_: &Path, _: &str, scope: &Scope) -> io::Result<bool> {
    scope.populated()
}

#[cfg(target_os = "macos")]
pub fn freeze_scope(scope: &Scope, common: &Path, run: &str) -> io::Result<()> {
    verify_grade_d_scope_run(scope, run)?;
    for name in list_receipt_names(common, run)? {
        if let Some(r) = read_receipt_checked(common, run, &name)?
            && let Some(group) = grade_d_worker_group(&r)?
        {
            group.freeze()?;
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn freeze_scope(scope: &Scope, _: &Path, _: &str) -> io::Result<()> {
    scope.freeze_nowait()
}

#[cfg(target_os = "macos")]
pub fn thaw_scope(scope: &Scope, common: &Path, run: &str) -> io::Result<()> {
    verify_grade_d_scope_run(scope, run)?;
    for name in list_receipt_names(common, run)? {
        if let Some(r) = read_receipt_checked(common, run, &name)?
            && let Some(group) = grade_d_worker_group(&r)?
        {
            group.thaw()?;
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn thaw_scope(scope: &Scope, _: &Path, _: &str) -> io::Result<()> {
    scope.thaw()
}

#[cfg(target_os = "macos")]
pub fn scope_is_frozen(scope: &Scope, common: &Path, run: &str) -> bool {
    if verify_grade_d_scope_run(scope, run).is_err() {
        return false;
    }
    let Ok(names) = list_receipt_names(common, run) else {
        return false;
    };
    for name in names {
        let r = match read_receipt_checked(common, run, &name) {
            Ok(Some(r)) => r,
            Ok(None) => continue,
            Err(_) => return false,
        };
        match grade_d_worker_group(&r) {
            Ok(None) => {}
            Ok(Some(group)) if group.is_frozen() => {}
            _ => return false,
        }
    }
    true
}

#[cfg(target_os = "macos")]
fn wait_scope_frozen(scope: &Scope, common: &Path, run: &str, deadline: Instant) -> bool {
    loop {
        if scope_is_frozen(scope, common, run) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(not(target_os = "macos"))]
fn wait_scope_frozen(scope: &Scope, _: &Path, _: &str, deadline: Instant) -> bool {
    scope.wait_frozen(deadline).unwrap_or(false)
}

pub fn kill_leaf(leaf: &Leaf, common: &Path, run: &str, deadline: Instant) -> io::Result<bool> {
    #[cfg(target_os = "macos")]
    {
        if let Some(receipt) = read_receipt_checked(common, run, leaf.name())?
            && let Some(mut target) = grade_d_termination(&receipt)?
        {
            return target.wait(deadline);
        }
        Ok(true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        if seams::disabled("cgroup_kill") {
            fallback_kill_direct_child(common, run, leaf.name());
            return Ok(leaf.members()?.is_empty());
        }
        leaf.kill(deadline)
    }
}

#[cfg(target_os = "macos")]
fn grade_d_termination(
    receipt: &LeafReceipt,
) -> io::Result<Option<af_sandbox::groups::Termination<'_>>> {
    use af_sandbox::groups::Termination;
    if receipt.role == "control" {
        if let Some((pid, start)) = grade_d_control_process(receipt)? {
            return Ok(Some(Termination::control(pid, start)));
        }
        return Ok(None);
    }
    Ok(grade_d_worker_group(receipt)?.map(Termination::worker))
}

pub fn kill_scope(scope: &Scope, common: &Path, run: &str, deadline: Instant) -> io::Result<bool> {
    #[cfg(target_os = "macos")]
    {
        verify_grade_d_scope_run(scope, run)?;
        if Instant::now() >= deadline {
            return Ok(false);
        }
        let mut receipts = Vec::new();
        let mut verified = true;
        for name in list_receipt_names(common, run)? {
            if Instant::now() >= deadline {
                return Ok(false);
            }
            match read_receipt_checked(common, run, &name) {
                Ok(Some(receipt)) => receipts.push(receipt),
                Ok(None) => {}
                Err(_) => verified = false,
            }
        }
        let mut active = Vec::new();
        for receipt in &receipts {
            if Instant::now() >= deadline {
                return Ok(false);
            }
            match grade_d_termination(receipt) {
                Ok(Some(target)) => active.push(target),
                Ok(None) => {}
                Err(_) => verified = false,
            }
        }
        loop {
            active.retain_mut(|target| {
                if Instant::now() >= deadline {
                    return true;
                }
                match target.poll(deadline) {
                    Ok(empty) => !empty,
                    Err(_) => {
                        verified = false;
                        false
                    }
                }
            });
            if active.is_empty() {
                return Ok(verified
                    && Instant::now() < deadline
                    && !grade_d_scope_populated(common, run, scope, Some(deadline))?);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(25).min(remaining));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if seams::disabled("cgroup_kill") {
            for leaf in scope.leaves()? {
                fallback_kill_direct_child(common, run, leaf.name());
            }
            return Ok(!scope.populated()?);
        }
        scope.kill(deadline)
    }
}

// --- Verify / cache / stale residue cleanup (CONTRACTS.md §6.2) ----------------------------

pub(crate) const VERIFY_CLEANUP_MARKER: &str = "verify.cleanup.pending";

fn resolved_state_roots(pinned_state_root: Option<&Path>) -> io::Result<Vec<PathBuf>> {
    if let Some(sr) = pinned_state_root {
        return Ok(vec![sr.to_path_buf()]);
    }
    let env = af_install::state_root::Env::from_process();
    af_install::state_root::state_root(&env)
        .map(|sr| vec![sr])
        .map_err(|e| io::Error::other(format!("state_root: {e}")))
}

pub fn remove_run_caches_only(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
    deadline: Option<Instant>,
) -> io::Result<()> {
    check_cleanup_deadline(deadline)?;
    let mut first_err: Option<io::Error> = None;
    if let Err(e) = remove_dir_tree_nofollow_until(common, &["agent-flow", "cache"], run, deadline)
    {
        first_err.get_or_insert(e);
    }
    let state_roots = match resolved_state_roots(pinned_state_root) {
        Ok(roots) => roots,
        Err(e) => {
            first_err.get_or_insert(e);
            Vec::new()
        }
    };
    for sr in state_roots {
        if let Err(e) = remove_under_sr_fd(&sr, None, run, true, deadline) {
            first_err.get_or_insert(e);
        }
    }
    if let Some(e) = first_err {
        return Err(e);
    }
    if check_residual_cache(common, run, pinned_state_root)? {
        return Err(io::Error::other("cache residue remains"));
    }
    Ok(())
}

fn visit_verify_repo_dirs(
    sr_fd: &OwnedFd,
    repo_ids: &[String],
    mut visit: impl FnMut(&OwnedFd) -> io::Result<()>,
) -> io::Result<()> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let verify_fd = match openat(sr_fd, "verify", flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let mut first_err = None;
    if repo_ids.is_empty() {
        for entry in Dir::read_from(&verify_fd)? {
            let entry = entry?;
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            let stat = match statat(&verify_fd, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => stat,
                Err(rustix::io::Errno::NOENT) => continue,
                Err(e) => return Err(e.into()),
            };
            if FileType::from_raw_mode(stat.st_mode).is_dir()
                && let Err(e) = visit_verify_repo_dir(&verify_fd, name, flags, &mut visit)
            {
                first_err.get_or_insert(e);
            }
        }
    } else {
        for repo_id in repo_ids {
            if repo_id.is_empty() || repo_id == "." || repo_id == ".." || repo_id.contains('/') {
                continue;
            }
            if let Err(e) = visit_verify_repo_dir(&verify_fd, repo_id.as_str(), flags, &mut visit) {
                first_err.get_or_insert(e);
            }
        }
    }
    first_err.map_or(Ok(()), Err)
}

fn visit_verify_repo_dir(
    verify_fd: &OwnedFd,
    repo_id: impl rustix::path::Arg,
    flags: OFlags,
    visit: &mut impl FnMut(&OwnedFd) -> io::Result<()>,
) -> io::Result<()> {
    match openat(verify_fd, repo_id, flags, Mode::empty()) {
        Ok(repo_fd) => visit(&repo_fd),
        Err(rustix::io::Errno::NOENT) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn remove_under_sr_fd(
    sr: &Path,
    repo_ids: Option<&[String]>,
    run: &str,
    remove_caches: bool,
    deadline: Option<Instant>,
) -> io::Result<()> {
    check_cleanup_deadline(deadline)?;
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let sr_fd = match open(
        sr,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let mut first_err: Option<io::Error> = None;

    if let Some(repo_ids) = repo_ids
        && let Err(e) = visit_verify_repo_dirs(&sr_fd, repo_ids, |repo_fd| {
            check_cleanup_deadline(deadline)?;
            remove_dir_tree_from_fd(repo_fd, run, deadline)
        })
    {
        first_err.get_or_insert(e);
    }

    if remove_caches {
        check_cleanup_deadline(deadline)?;
        match openat(&sr_fd, "cache", dir_flags, Mode::empty()) {
            Ok(cache_fd) => {
                if let Err(e) = remove_dir_tree_from_fd(&cache_fd, run, deadline) {
                    first_err.get_or_insert(e);
                }
            }
            Err(rustix::io::Errno::NOENT) => {}
            Err(e) => {
                first_err.get_or_insert_with(|| e.into());
            }
        }
    }

    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn verify_repo_ids(common: &Path, records: &[Record]) -> io::Result<Vec<String>> {
    let mut repo_ids: Vec<String> = Vec::new();
    for rec in records {
        if let af_core::record::Payload::RunCreated(c) = &rec.payload
            && let Some(ref rid) = c.repo_id
            && !rid.is_empty()
            && !repo_ids.contains(rid)
        {
            repo_ids.push(rid.clone());
        }
    }
    match crate::control::read_regular_file_limited(&common.join("agent-flow").join("repo-id"), 128)
    {
        Ok(bytes) => {
            if let Ok(s) = std::str::from_utf8(&bytes) {
                let rid = s.trim();
                if !rid.is_empty() && !repo_ids.iter().any(|x| x == rid) {
                    repo_ids.push(rid.to_owned());
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    if !repo_ids.is_empty() && !repo_ids.iter().any(|x| x == "unknown") {
        repo_ids.push("unknown".to_owned());
    }
    Ok(repo_ids)
}

pub fn remove_run_verify_and_caches(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
    records: &[Record],
    deadline: Option<Instant>,
) -> io::Result<()> {
    remove_run_artifacts(common, run, pinned_state_root, records, true, deadline)
}

pub(crate) fn remove_run_verify(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
    records: &[Record],
) -> io::Result<()> {
    remove_run_artifacts(common, run, pinned_state_root, records, false, None)
}

fn remove_run_artifacts(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
    records: &[Record],
    remove_caches: bool,
    deadline: Option<Instant>,
) -> io::Result<()> {
    check_cleanup_deadline(deadline)?;
    let mut first_err: Option<io::Error> = None;
    let repo_ids = match verify_repo_ids(common, records) {
        Ok(ids) => Some(ids),
        Err(e) => {
            first_err = Some(e);
            None
        }
    };
    match resolved_state_roots(pinned_state_root) {
        Ok(roots) => {
            for sr in roots {
                if let Err(e) =
                    remove_under_sr_fd(&sr, repo_ids.as_deref(), run, remove_caches, deadline)
                {
                    first_err.get_or_insert(e);
                }
            }
        }
        Err(e) => {
            first_err.get_or_insert(e);
        }
    }
    if remove_caches
        && let Err(e) =
            remove_dir_tree_nofollow_until(common, &["agent-flow", "cache"], run, deadline)
    {
        first_err.get_or_insert(e);
    }
    if let Some(e) = first_err {
        return Err(e);
    }
    if remove_caches && check_residual_verify_or_cache(common, run, pinned_state_root, records)? {
        return Err(io::Error::other("verify or cache residue remains"));
    }
    Ok(())
}

pub(crate) fn check_residual_cache(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
) -> io::Result<bool> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut has_residual = false;
    let local = match open_base_dir_nofollow(common) {
        Ok(fd) => match openat(&fd, "agent-flow", flags | OFlags::NOFOLLOW, Mode::empty()) {
            Ok(fd) => Some(fd),
            Err(rustix::io::Errno::NOENT) => None,
            Err(e) => return Err(e.into()),
        },
        Err(rustix::io::Errno::NOENT) => None,
        Err(e) => return Err(e.into()),
    };
    let roots = resolved_state_roots(pinned_state_root)?;
    let mut dirs: Vec<OwnedFd> = local.into_iter().collect();
    for root in roots {
        match open(&root, flags, Mode::empty()) {
            Ok(fd) => dirs.push(fd),
            Err(rustix::io::Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
    }
    for fd in dirs {
        let cache = match openat(&fd, "cache", flags | OFlags::NOFOLLOW, Mode::empty()) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => continue,
            Err(e) => return Err(e.into()),
        };
        match statat(&cache, run, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => has_residual = true,
            Err(rustix::io::Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(has_residual)
}

pub(crate) fn has_residual_cache(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
) -> bool {
    check_residual_cache(common, run, pinned_state_root).unwrap_or(true)
}

pub(crate) fn check_residual_verify(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
    records: &[Record],
) -> io::Result<bool> {
    let repo_ids = verify_repo_ids(common, records)?;
    let mut has_residual = false;
    for sr in resolved_state_roots(pinned_state_root)? {
        let sr_fd = match open(
            &sr,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => continue,
            Err(e) => return Err(e.into()),
        };
        visit_verify_repo_dirs(&sr_fd, &repo_ids, |repo_fd| {
            match statat(repo_fd, run, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(_) => has_residual = true,
                Err(rustix::io::Errno::NOENT) => {}
                Err(e) => return Err(e.into()),
            }
            Ok(())
        })?;
    }
    Ok(has_residual)
}

pub(crate) fn check_residual_verify_or_cache(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
    records: &[Record],
) -> io::Result<bool> {
    if check_residual_cache(common, run, pinned_state_root)? {
        return Ok(true);
    }
    check_residual_verify(common, run, pinned_state_root, records)
}

pub(crate) fn has_residual_verify_for_run(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
    records: &[Record],
) -> bool {
    check_residual_verify(common, run, pinned_state_root, records).unwrap_or(true)
}

pub(crate) fn has_residual_verify_or_cache(
    common: &Path,
    run: &str,
    pinned_state_root: Option<&Path>,
    records: &[Record],
) -> bool {
    check_residual_verify_or_cache(common, run, pinned_state_root, records).unwrap_or(true)
}

#[cfg(test)]
pub(crate) fn has_residual_verify(run: &str, pinned_state_root: Option<&Path>) -> bool {
    let Ok(roots) = resolved_state_roots(pinned_state_root) else {
        return true;
    };
    for sr in roots {
        let repos = match fs::read_dir(sr.join("verify")) {
            Ok(repos) => repos,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return true,
        };
        for repo in repos {
            let Ok(repo) = repo else {
                return true;
            };
            match repo.file_type() {
                Ok(kind) if kind.is_dir() => {
                    if repo.path().join(run).try_exists().unwrap_or(true) {
                        return true;
                    }
                }
                Ok(_) => {}
                Err(_) => return true,
            }
        }
    }
    false
}

/// Converge an aborted (or intent-pending) run (CONTRACTS.md §6.2 steps 0–8).
/// Returns exact [`ReconcileOutcome`] distinguishing `Converged`, `LockHolderPending`
/// (eligible for 60s supervisor wait per §4.5), and `Pending { .. }`.
/// Drive aborted-run convergence (`reconcile_one_run`): retries up to 60s when
/// `LockHolderPending` (CONTRACTS.md §4.5, §12), and strictly bounds non-lock
/// retries to 10s (passing `non_lock_cap` into each non-lock attempt, #129 M8).
fn drive_intent_takeover(
    leader: &Path,
    common: &Path,
    run: &str,
    yield_for_live_abort: bool,
) -> LeafCleanupStatus {
    if af_sandbox::interrupted() {
        return LeafCleanupStatus {
            emptied: false,
            removed: false,
        };
    }
    let lock_cap = Instant::now() + SUP_RECONCILE_CAP;
    let grade_c = matches!(
        lookup_run_scope(common, run),
        RunScopeLookup::ActiveGradeC { .. }
    );
    if yield_for_live_abort
        && let Ok(Some(intent)) = read_abort_intent(common, run)
        && intent.by.as_deref() != Some("worker")
        && let Some(ab_pid) = intent.pid
        && ab_pid != std::process::id()
        && let Some(ab_start) = start_time_of(ab_pid)
    {
        let live_abort = || {
            crate::control::pid_is_alive_not_stopped(ab_pid, Some(ab_start), None)
                && crate::control::is_live_abort_holder(ab_pid, Some(ab_start), None)
        };
        let yield_dl = if grade_c {
            lock_cap
        } else {
            lock_cap.min(Instant::now() + Duration::from_secs(2))
        };
        while Instant::now() < yield_dl && !af_sandbox::interrupted() && live_abort() {
            std::thread::sleep(Duration::from_millis(20));
        }
        if grade_c && (af_sandbox::interrupted() || Instant::now() >= lock_cap) {
            return LeafCleanupStatus {
                emptied: false,
                removed: false,
            };
        }
    }
    let non_lock_cap = lock_cap.min(Instant::now() + Duration::from_secs(10));
    let mut saw_non_lock = false;
    loop {
        let attempt_dl = if saw_non_lock {
            non_lock_cap
        } else {
            lock_cap.min(Instant::now() + Duration::from_secs(10))
        };
        if grade_c
            && crate::reconcile::grade_c_terminal_cleanup_complete(leader, common, run, attempt_dl)
        {
            return LeafCleanupStatus {
                emptied: true,
                removed: true,
            };
        }
        let mut done_items = Vec::new();
        let mut pending_items = Vec::new();
        let _ = crate::reconcile::reconcile_one_run(
            leader,
            common,
            run,
            false,
            attempt_dl,
            false,
            &mut done_items,
            &mut pending_items,
        );
        let outcome: Result<ReconcileOutcome, String> = if pending_items.is_empty() {
            Ok(ReconcileOutcome::Converged)
        } else if pending_items.iter().any(|v| {
            v.as_str() == Some("lock_holder")
                || v.get("what").and_then(Value::as_str) == Some("lock_holder")
        }) {
            Ok(ReconcileOutcome::LockHolderPending)
        } else {
            let scope_lookup = lookup_run_scope(common, run);
            let scope_emptied = matches!(
                scope_lookup,
                RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped
            );
            Ok(ReconcileOutcome::Pending {
                items: pending_items
                    .iter()
                    .filter_map(|v| {
                        v.as_str()
                            .or_else(|| v.get("what").and_then(Value::as_str))
                            .map(str::to_owned)
                    })
                    .collect(),
                scope_emptied,
                scope_removed: scope_emptied,
            })
        };
        match outcome {
            Ok(ReconcileOutcome::Converged) => {
                return LeafCleanupStatus {
                    emptied: true,
                    removed: true,
                };
            }
            Ok(ReconcileOutcome::LockHolderPending) if Instant::now() < lock_cap => {
                std::thread::sleep(Duration::from_millis(150));
            }
            Ok(ReconcileOutcome::LockHolderPending) => {
                return LeafCleanupStatus {
                    emptied: false,
                    removed: false,
                };
            }
            Ok(ReconcileOutcome::Pending {
                scope_emptied,
                scope_removed,
                ..
            }) => {
                saw_non_lock = true;
                if Instant::now() < non_lock_cap {
                    std::thread::sleep(Duration::from_millis(150));
                    continue;
                }
                return LeafCleanupStatus {
                    emptied: scope_emptied,
                    removed: scope_removed,
                };
            }
            Err(_) => {
                return LeafCleanupStatus {
                    emptied: false,
                    removed: false,
                };
            }
        }
    }
}

/// Out-of-scope sweep of other runs with pending `abort.intent` (CONTRACTS.md §6.6).
/// Callers MUST verify `!principal::is_in_scope(...)` (unless `inleaf_no_sweep` is disabled).
pub fn sweep_other_runs(leader: &Path, common: &Path, skip_run: Option<&str>, budget: Duration) {
    let dl = Instant::now() + budget.min(Duration::from_secs(2));
    crate::reconcile::sweep_repo_until(leader, common, skip_run, dl);
}

// --- `af scope init` -----------------------------------------------------------------------

fn run_init(root_arg: Option<&Path>, delegate: bool, grade_arg: Option<&str>) -> Outcome {
    if let Some(g) = grade_arg
        && !matches!(g, GRADE_A | GRADE_C)
    {
        return Err((format!("no_scope: unsupported scope grade: {g}"), 78));
    }
    let env = af_install::state_root::Env::from_process();
    let state = af_install::state_root::state_root(&env)
        .map_err(|e| (format!("scope init: cannot resolve state root: {e}"), 1))?;
    if delegate {
        if grade_arg.is_some() || root_arg.is_some() {
            return Err((
                "no_scope: --delegate cannot be combined with --root or --grade".to_owned(),
                78,
            ));
        }
        run_init_delegate(&state)
    } else {
        run_init_with(
            principal::classify_scope_for_init(),
            &state,
            root_arg,
            |st, r| {
                if grade_arg == Some("C") {
                    Root::init_grade_c(st, r)
                } else {
                    let root = Root::init_checked(st, r)?;
                    let hint = join_self_hint(&root);
                    Ok((root.path().to_path_buf(), root.grade().to_owned(), hint))
                }
            },
        )
    }
}

#[cfg(target_os = "linux")]
fn systemd_user_config_dir() -> Option<PathBuf> {
    if let Ok(out) = Command::new("systemctl")
        .args(["--user", "show-environment"])
        .output()
        && out.status.success()
        && let Some(dir) = systemd_config_from_environment(&out.stdout)
    {
        return Some(dir);
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
}

#[cfg(any(target_os = "linux", test))]
fn systemd_config_from_environment(output: &[u8]) -> Option<PathBuf> {
    let path = |key: &[u8]| {
        output
            .split(|&byte| byte == b'\n')
            .find_map(|line| line.strip_prefix(key))
            .and_then(systemd_environment_path)
            .filter(|path| path.is_absolute())
    };
    path(b"XDG_CONFIG_HOME=").or_else(|| path(b"HOME=").map(|home| home.join(".config")))
}

#[cfg(any(target_os = "linux", test))]
fn systemd_environment_path(value: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;

    let quoted = value
        .strip_prefix(b"$'")
        .and_then(|value| value.strip_suffix(b"'"))
        .or_else(|| {
            value
                .strip_prefix(b"\"")
                .and_then(|value| value.strip_suffix(b"\""))
        });
    let bytes = if let Some(quoted) = quoted {
        let mut decoded = Vec::with_capacity(quoted.len());
        let mut rest = quoted.iter().copied();
        while let Some(byte) = rest.next() {
            let byte = if byte == b'\\' {
                match rest.next()? {
                    b'a' => 7,
                    b'b' => 8,
                    b'f' => 12,
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'v' => 11,
                    b'e' | b'E' => 27,
                    b'x' => {
                        let high = char::from(rest.next()?).to_digit(16)?;
                        let low = char::from(rest.next()?).to_digit(16)?;
                        (high * 16 + low) as u8
                    }
                    first @ b'0'..=b'7' => {
                        let mid = char::from(rest.next()?).to_digit(8)?;
                        let low = char::from(rest.next()?).to_digit(8)?;
                        u8::try_from(u32::from(first - b'0') * 64 + mid * 8 + low).ok()?
                    }
                    escaped @ (b'\\' | b'\'' | b'"' | b'$' | b'\x60' | b'!') => escaped,
                    _ => return None,
                }
            } else {
                byte
            };
            decoded.push(byte);
        }
        decoded
    } else {
        value
            .strip_prefix(b"'")
            .and_then(|value| value.strip_suffix(b"'"))
            .unwrap_or(value)
            .to_vec()
    };
    (!bytes.is_empty() && !bytes.contains(&0)).then(|| std::ffi::OsString::from_vec(bytes).into())
}

#[cfg(any(target_os = "linux", test))]
fn systemd_exec_path(path: &Path) -> String {
    use std::fmt::Write as _;
    use std::os::unix::ffi::OsStrExt;

    let bytes = path.as_os_str().as_bytes();
    let needs_exec_wrapper = bytes
        .iter()
        .any(|&byte| matches!(byte, b'"' | b'\'' | b'\\') || byte < b' ' || byte == 0x7f);
    let mut quoted = if needs_exec_wrapper {
        String::from("/bin/sh -c 'exec \"$@\"' sh \"")
    } else {
        String::from("\"")
    };
    for &byte in bytes {
        match byte {
            b'%' => quoted.push_str("%%"),
            b'"' => quoted.push_str("\\\""),
            b'\\' => quoted.push_str("\\\\"),
            b' '..=b'~' => quoted.push(char::from(byte)),
            _ => {
                let _ = write!(quoted, "\\x{byte:02x}");
            }
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(target_os = "linux")]
fn ready_delegate_cgroup(mount: &Path) -> Option<PathBuf> {
    let out = Command::new("systemctl")
        .args([
            "--user",
            "show",
            "afdesk-root.service",
            "-p",
            "ControlGroup",
            "-p",
            "MainPID",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let properties = std::str::from_utf8(&out.stdout).ok()?;
    let group = properties
        .lines()
        .find_map(|line| line.strip_prefix("ControlGroup="))?;
    let group = Path::new(group);
    if !group.starts_with(af_sandbox::cgroup::systemd_user_manager_path())
        || group.file_name()? != "afdesk-root.service"
    {
        return None;
    }
    let pid: u32 = properties
        .lines()
        .find_map(|line| line.strip_prefix("MainPID="))?
        .parse()
        .ok()?;
    let keeper = af_sandbox::cgroup::pid_cgroup_rel(pid).ok()?;
    let service = mount.join(group.strip_prefix("/").ok()?);
    (Path::new(&keeper) == group.join("keeper") && service.join("afdesk").is_dir())
        .then_some(service)
}

fn run_init_delegate(state: &Path) -> Outcome {
    let _ = state;
    let (cls, detail) = principal::classify_scope_for_init();
    match cls {
        principal::ScopeClass::Outside => {}
        principal::ScopeClass::Error => {
            let suffix = detail.map(|d| format!(" ({d})")).unwrap_or_default();
            return Err((
                format!("scope init: cannot verify execution scope classification{suffix}"),
                1,
            ));
        }
        _ => {
            return Err((
                "scope init: cannot run `af scope init` from inside an execution scope".to_owned(),
                2,
            ));
        }
    }

    #[cfg(target_os = "linux")]
    {
        let config_home = systemd_user_config_dir().ok_or_else(|| {
            (
                "scope init --delegate: cannot resolve user config directory".to_owned(),
                1,
            )
        })?;
        let unit_dir = config_home.join("systemd").join("user");
        fs::create_dir_all(&unit_dir).map_err(|e| {
            (
                format!("scope init --delegate: cannot create systemd user directory: {e}"),
                1,
            )
        })?;
        let unit_path = unit_dir.join("afdesk-root.service");

        let default_template = "[Unit]\nDescription=AgentFlow Desk Root Delegate Service\n\n[Service]\nType=simple\nDelegate=yes\nKillMode=control-group\nManagedOOMMemoryPressure=auto\nRestart=always\nExecStart=:<af> scope keeper\n\n[Install]\nWantedBy=default.target\n";
        let raw_template = af_install::asset_bytes("systemd/afdesk-root.service")
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or(default_template);
        let current_exe = std::env::current_exe().map_err(|e| {
            (
                format!("scope init --delegate: cannot resolve executable: {e}"),
                1,
            )
        })?;
        let content = raw_template.replace("<af>", &systemd_exec_path(&current_exe));
        fs::write(&unit_path, content.as_bytes()).map_err(|e| {
            (
                format!(
                    "scope init --delegate: cannot write {}: {e}",
                    unit_path.display()
                ),
                1,
            )
        })?;

        let oomd_before = read_systemd_oomd_snapshot();
        let reloaded = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status()
            .map_err(|e| {
                (
                    format!("scope init --delegate: systemctl daemon-reload: {e}"),
                    1,
                )
            })?;
        if !reloaded.success() {
            return Err((
                "scope init --delegate: systemctl --user daemon-reload failed".to_owned(),
                1,
            ));
        }

        let status = Command::new("systemctl")
            .args(["--user", "enable", "--now", "afdesk-root.service"])
            .status()
            .map_err(|e| {
                (
                    format!("scope init --delegate: systemctl execution failed: {e}"),
                    1,
                )
            })?;
        if !status.success() {
            return Err((
                "scope init --delegate: systemctl --user enable --now afdesk-root.service failed"
                    .to_owned(),
                1,
            ));
        }

        let mount = af_sandbox::cgroup::cgroup2_mount_point()
            .map_err(|e| (format!("scope init --delegate: {e}"), 78))?;
        let service_cgroup = (0..60)
            .find_map(|_| {
                let service = ready_delegate_cgroup(&mount);
                if service.is_none() {
                    std::thread::sleep(Duration::from_millis(50));
                }
                service
            })
            .ok_or_else(|| {
                (
                    "scope init --delegate: keeper did not become ready".to_owned(),
                    1,
                )
            })?;
        let target_root = if seams::disabled("fixed_root") {
            service_cgroup.join(format!("afdesk-unfixed-{}", std::process::id()))
        } else {
            service_cgroup.join("afdesk")
        };

        let root = Root::init_delegated(state, &target_root).map_err(|e| match e {
            InitError::NoScope(m) => (m, 78),
            InitError::Io(err) => (format!("scope init --delegate: {err}"), 1),
        })?;
        let oomd_after = read_systemd_oomd_snapshot();
        let oomd_report = evaluate_delegate_oomd_transition(&oomd_before, &oomd_after);
        let mut body = json!({
            "schema": SCOPE_SCHEMA,
            "root": root.path(),
            "grade": root.grade(),
            "delegated": true,
        });
        if oomd_report.assessment.has_data() || !oomd_report.policy_preserved {
            body["systemd_oomd"] = oomd_report.to_json();
        }
        Ok((line(&body), 0))
    }

    #[cfg(not(target_os = "linux"))]
    {
        Err((
            "scope init --delegate: systemd is only supported on Linux".to_owned(),
            78,
        ))
    }
}

#[cfg(target_os = "linux")]
fn run_keeper() -> Outcome {
    let service_cg = af_sandbox::cgroup::current_process_cgroup_path()
        .map_err(|e| (format!("scope keeper: cannot determine cgroup: {e}"), 1))?;
    if !service_cg.is_dir() {
        return Err((
            format!(
                "scope keeper: service cgroup does not exist: {}",
                service_cg.display()
            ),
            1,
        ));
    }
    let keeper_cg = service_cg.join("keeper");
    fs::create_dir_all(&keeper_cg).map_err(|e| {
        (
            format!("scope keeper: failed to create keeper cgroup: {e}"),
            1,
        )
    })?;
    fs::write(keeper_cg.join("cgroup.procs"), b"0\n").map_err(|e| {
        (
            format!("scope keeper: failed to join keeper cgroup: {e}"),
            1,
        )
    })?;

    if let Ok(controllers) = fs::read_to_string(service_cg.join("cgroup.controllers")) {
        let mut enable = String::new();
        for c in controllers.split_whitespace() {
            enable.push('+');
            enable.push_str(c);
            enable.push(' ');
        }
        let trimmed = enable.trim_end();
        if !trimmed.is_empty() {
            let _ = fs::write(
                service_cg.join("cgroup.subtree_control"),
                trimmed.as_bytes(),
            );
        }
    }

    let afdesk_dir = service_cg.join("afdesk");
    fs::create_dir_all(&afdesk_dir)
        .map_err(|e| (format!("scope keeper: failed to create scope root: {e}"), 1))?;
    if let Ok(controllers) = fs::read_to_string(afdesk_dir.join("cgroup.controllers")) {
        let mut enable = String::new();
        for c in controllers.split_whitespace() {
            enable.push('+');
            enable.push_str(c);
            enable.push(' ');
        }
        let trimmed = enable.trim_end();
        if !trimmed.is_empty() {
            let _ = fs::write(
                afdesk_dir.join("cgroup.subtree_control"),
                trimmed.as_bytes(),
            );
        }
    }

    loop {
        std::thread::sleep(Duration::from_secs(86400));
    }
}

#[cfg(not(target_os = "linux"))]
fn run_keeper() -> Outcome {
    Err(("scope keeper: only supported on Linux".to_owned(), 1))
}

fn run_init_with(
    scope_cls: (principal::ScopeClass, Option<String>),
    state: &Path,
    root_arg: Option<&Path>,
    init_fn: impl FnOnce(&Path, Option<&Path>) -> Result<(PathBuf, String, Option<String>), InitError>,
) -> Outcome {
    let (cls, detail) = scope_cls;
    match cls {
        principal::ScopeClass::Outside => {}
        principal::ScopeClass::Error => {
            let suffix = detail.map(|d| format!(" ({d})")).unwrap_or_default();
            return Err((
                format!("scope init: cannot verify execution scope classification{suffix}"),
                1,
            ));
        }
        _ => {
            return Err((
                "scope init: cannot run `af scope init` from inside an execution scope".to_owned(),
                2,
            ));
        }
    }

    match init_fn(state, root_arg) {
        Ok((root_path, grade, hint)) => {
            if let Some(hint) = hint {
                let _ = writeln!(io::stderr().lock(), "af: note: {hint}");
            }
            let mut body = json!({
                "schema": SCOPE_SCHEMA,
                "root": root_path,
                "grade": grade,
            });
            if grade == GRADE_C || grade == GRADE_D {
                body["guarantee"] = json!("best_effort");
            }
            Ok((line(&body), 0))
        }
        Err(InitError::NoScope(why)) => Err((format!("no_scope: {why}"), 78)),
        Err(InitError::Io(e)) => Err((format!("scope init: {e}"), 1)),
    }
}

// --- Status line writer (CONTRACTS.md §3.2) ------------------------------------------------

pub(crate) fn write_status_line(target: Option<&StatusTarget>, payload: &Value) -> io::Result<()> {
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
            let raw = i32::try_from(*fd).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "status fd out of range")
            })?;
            let mut f = dup_fd_to_file(raw)?;
            f.write_all(text.as_bytes())?;
            f.flush()?;
            Ok(())
        }
    }
}

pub(crate) fn refuse(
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

fn map_lock_err(status: Option<&StatusTarget>, run: &str, err: io::Error) -> (String, u8) {
    if err.kind() == io::ErrorKind::TimedOut {
        let _ = write_status_line(status, &json!({"scope": "refused", "code": "busy"}));
        (format!("busy: timed out waiting for run lock on {run}"), 3)
    } else {
        (format!("run lock on {run}: {err}"), 1)
    }
}

pub(crate) fn needs_systemd_reexec(delegated: bool) -> bool {
    #[cfg(target_os = "linux")]
    {
        delegated
            && !seams::disabled("reexec")
            && std::env::var_os("AF_SCOPE_REEXEC").as_deref() != Some(std::ffi::OsStr::new("1"))
            && rustix::process::geteuid().as_raw() != 0
            && !af_sandbox::cgroup::is_under_systemd_user_manager()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = delegated;
        false
    }
}

pub(crate) fn reexec_via_systemd(common: &Path) -> (String, u8) {
    seams::log_fault_point("reexec");
    systemd_exec(common).unwrap_err()
}

#[cfg(target_os = "linux")]
const CONTINUE_RESULT_FD: &str = "AF_CONTINUE_RESULT_FD";
#[cfg(target_os = "linux")]
const CONTINUE_TARGET: &str = "AF_CONTINUE_TARGET";

#[cfg(target_os = "linux")]
pub(crate) fn continue_result_output() -> Result<Option<(PathBuf, UnixStream)>, (String, u8)> {
    let Some(target) = std::env::var_os(CONTINUE_TARGET) else {
        return Ok(None);
    };
    let invalid = || ("invalid delegated continue result endpoint".into(), 1);
    if std::env::var_os("AF_SCOPE_REEXEC").as_deref() != Some(std::ffi::OsStr::new("1"))
        || !af_sandbox::cgroup::is_under_systemd_user_manager()
    {
        return Err(invalid());
    }
    let fd = std::env::var(CONTINUE_RESULT_FD)
        .ok()
        .and_then(|fd| fd.parse::<i32>().ok())
        .filter(|fd| *fd > 2)
        .ok_or_else(invalid)?;
    let file = af_sandbox::supervise::dup_inherited_fd_to_file(fd).map_err(|_| invalid())?;
    let mut socket = UnixStream::from(OwnedFd::from(file));
    let parent = rustix::process::getppid().ok_or_else(invalid)?;
    authorize_continue_resume(&mut socket, parent).map_err(|_| invalid())?;
    Ok(Some((PathBuf::from(target), socket)))
}

#[cfg(target_os = "linux")]
fn authorize_continue_resume(
    socket: &mut UnixStream,
    parent: rustix::process::Pid,
) -> io::Result<()> {
    use rustix::net::{AddressFamily, SocketType, sockopt};

    let own = fs::metadata("/proc/self/exe")?;
    let caller = fs::metadata(format!("/proc/{}/exe", parent.as_raw_pid()))?;
    if (own.dev(), own.ino()) != (caller.dev(), caller.ino())
        || sockopt::socket_domain(&*socket)? != AddressFamily::UNIX
        || sockopt::socket_type(&*socket)? != SocketType::STREAM
        || sockopt::socket_peercred(&*socket)?.pid != parent
    {
        return Err(io::Error::other("delegated continue parent is unavailable"));
    }
    // A fresh challenge requires the live af parent to authorize this resume.
    // The inherited endpoint identifies where to ask.
    let mut challenge = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut challenge)?;
    socket.set_write_timeout(Some(GATE_LOCK_TIMEOUT))?;
    socket.set_read_timeout(Some(GATE_LOCK_TIMEOUT))?;
    socket.write_all(&challenge)?;
    let mut reply = [0; 16];
    ContinueChannel {
        socket,
        sender: parent,
        forward_signals: false,
    }
    .read_exact(&mut reply)?;
    if reply != challenge {
        return Err(io::Error::other(
            "delegated continue parent did not authorize resume",
        ));
    }
    socket.set_write_timeout(None)?;
    Ok(())
}

#[cfg(target_os = "linux")]
struct ContinueChannel<'a> {
    socket: &'a UnixStream,
    sender: rustix::process::Pid,
    forward_signals: bool,
}

#[cfg(target_os = "linux")]
impl Read for ContinueChannel<'_> {
    fn read(&mut self, chunk: &mut [u8]) -> io::Result<usize> {
        use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
        use std::io::IoSliceMut;

        let mut ancillary =
            [std::mem::MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1))];
        loop {
            // Only the supervising parent enables forwarding. Its direct
            // child stays unreaped for the life of this channel.
            if self.forward_signals
                && let Some(signal) = af_sandbox::supervise::interrupt_signal()
            {
                let _ = rustix::process::kill_process(self.sender, signal);
                self.socket.set_read_timeout(None)?;
                self.forward_signals = false;
            }
            let mut control = RecvAncillaryBuffer::new(&mut ancillary);
            let message = match recvmsg(
                self.socket,
                &mut [IoSliceMut::new(chunk)],
                &mut control,
                RecvFlags::CMSG_CLOEXEC,
            ) {
                Err(rustix::io::Errno::INTR) => continue,
                Err(rustix::io::Errno::AGAIN) if self.forward_signals => continue,
                result => result?,
            };
            if message.bytes != 0
                && !control.drain().any(|message| {
                    matches!(message, RecvAncillaryMessage::ScmCredentials(creds) if creds.pid == self.sender)
                })
            {
                return Err(io::Error::other("unexpected delegated continue sender"));
            }
            return Ok(message.bytes);
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn delegate_continue(
    common: &Path,
    run: &str,
) -> Result<crate::lifecycle::ContinueResult, (String, u8)> {
    use std::net::Shutdown;
    use std::os::unix::process::ExitStatusExt;

    seams::log_fault_point("reexec");
    let failed = |err| (format!("delegated continue: {err}"), 1);
    let (mut cmd, _runner) = systemd_command(common)?;
    let (receiver, writer) = UnixStream::pair().map_err(failed)?;
    for socket in [&receiver, &writer] {
        rustix::net::sockopt::set_socket_passcred(socket, true)
            .map_err(|err| failed(err.into()))?;
    }
    receiver
        .set_read_timeout(Some(Duration::from_millis(100)))
        .map_err(failed)?;
    // The parent retains the prefix. The child runs the same image and can
    // only return results on this channel, whose sender the kernel identifies.
    cmd.arg(format!("/proc/{}/exe", std::process::id()))
        .args(std::env::args_os().skip(1))
        .env(CONTINUE_TARGET, common.join("agent-flow/runs").join(run))
        .env(CONTINUE_RESULT_FD, writer.as_raw_fd().to_string());
    rustix::io::fcntl_setfd(&writer, rustix::io::FdFlags::empty())
        .map_err(|err| failed(err.into()))?;
    struct InterruptGuard;
    impl Drop for InterruptGuard {
        fn drop(&mut self) {
            interrupt_handlers(false);
        }
    }
    interrupt_handlers(true);
    let _interrupt_guard = InterruptGuard;
    let child = af_sandbox::supervise::spawn_with_pdeathsig(&mut cmd);
    drop(writer);
    let mut child = child.map_err(failed)?;
    let result: io::Result<crate::lifecycle::ContinueResult> = (|| {
        let mut channel = ContinueChannel {
            socket: &receiver,
            sender: rustix::process::Pid::from_child(&child),
            forward_signals: true,
        };
        let mut challenge = [0; 16];
        channel.read_exact(&mut challenge)?;
        (&receiver).write_all(&challenge)?;
        receiver.shutdown(Shutdown::Write)?;
        serde_json::from_reader(io::BufReader::new(channel)).map_err(io::Error::other)
    })();
    drop(receiver);
    let status = child.wait().map_err(failed)?;
    let interrupted = af_sandbox::interrupted();
    let exit_code = || {
        if interrupted {
            130
        } else {
            status
                .code()
                .or_else(|| status.signal().map(|n| 128 + n))
                .and_then(|n| u8::try_from(n).ok())
                .unwrap_or(1)
        }
    };
    match result {
        Ok(mut next) => {
            if interrupted {
                next.abort_if_ok("interrupted; delegated continue stopped", 130);
            } else if !status.success() {
                next.abort_if_ok(String::new(), exit_code());
            }
            Ok(next)
        }
        Err(err) => {
            if !status.success() || interrupted {
                return Err((String::new(), exit_code()));
            }
            Err(failed(err))
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn delegate_continue(
    _: &Path,
    _: &str,
) -> Result<crate::lifecycle::ContinueResult, (String, u8)> {
    Err(("delegated continue is only supported on Linux".into(), 1))
}

#[cfg(target_os = "linux")]
fn systemd_run(common: &Path) -> io::Result<(PathBuf, File, Option<String>)> {
    use af_install::toolchain::open_systemd_run;

    let kit_path = common.join("agent-flow/kit/kit.json");
    let bytes = af_install::fsutil::read_regular(&kit_path)?
        .ok_or_else(|| io::Error::other("kit.json is missing; run af install"))?;
    let kit = af_install::kitjson::KitRecord::parse(&bytes).map_err(io::Error::other)?;
    if let Some(pin) = kit
        .value
        .get("toolchain")
        .and_then(|tools| tools.get("systemd-run"))
    {
        let path = kit
            .toolchain_path("systemd-run")
            .ok_or_else(|| io::Error::other("systemd-run is not pinned; run af install"))?;
        let digest = pin
            .get("sha256")
            .and_then(Value::as_str)
            .filter(|value| {
                value.len() == 64
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            .ok_or_else(|| io::Error::other("invalid systemd-run pin; run af install"))?;
        let file = open_systemd_run(&path)?;
        return Ok((path, file, Some(digest.to_owned())));
    }
    let path = PathBuf::from("/usr/bin/systemd-run");
    let file = open_systemd_run(&path)?;
    Ok((path, file, None))
}

#[cfg(target_os = "linux")]
fn systemd_command(common: &Path) -> Result<(Command, OwnedFd), (String, u8)> {
    use std::io::Seek;

    let runner_error = |err| (format!("systemd-run re-exec: {err}"), 1);
    let (path, mut file, installed_digest) = systemd_run(common).map_err(runner_error)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(runner_error)?;
    let digest = af_install::fsutil::sha256_hex(&bytes);
    if installed_digest.is_some_and(|installed| installed != digest) {
        eprintln!(
            "systemd-run at {} changed since install (digest observation)",
            path.display()
        );
    }
    let fd = OwnedFd::from(file);
    let probe = af_sandbox::supervise::command_from_verified_fd(&fd, &path, false)
        .env_clear()
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| {
            (
                format!("systemd-run re-exec: cannot determine version: {e}"),
                1,
            )
        })?;
    let major = std::str::from_utf8(&probe.stdout)
        .ok()
        .and_then(|text| text.split_whitespace().nth(1))
        .and_then(|number| number.parse::<u32>().ok())
        .filter(|_| probe.status.success())
        .ok_or_else(|| ("systemd-run re-exec: unrecognized version".to_owned(), 1))?;
    let mut file = File::from(fd);
    file.rewind().map_err(runner_error)?;
    bytes.clear();
    file.read_to_end(&mut bytes).map_err(runner_error)?;
    if af_install::fsutil::sha256_hex(&bytes) != digest {
        return Err(("systemd-run changed during re-exec".into(), 1));
    }
    let fd = OwnedFd::from(file);
    let mut cmd = af_sandbox::supervise::command_from_verified_fd(&fd, &path, false);
    cmd.args([
        "--user",
        "--scope",
        "--quiet",
        "--collect",
        "--description=agent-flow scope",
    ]);
    if major >= 254 {
        cmd.arg("--expand-environment=no");
    }
    cmd.arg("--");
    cmd.env("AF_SCOPE_REEXEC", "1")
        .env_remove(CONTINUE_RESULT_FD)
        .env_remove(CONTINUE_TARGET);
    for key in ["LD_PRELOAD", "LD_LIBRARY_PATH", "LD_AUDIT"] {
        cmd.env_remove(key);
    }
    crate::control::apply_xdg_runtime_fallback(&mut cmd);
    Ok((cmd, fd))
}

#[cfg(target_os = "linux")]
fn systemd_exec(common: &Path) -> Result<std::convert::Infallible, (String, u8)> {
    use std::os::unix::process::CommandExt;

    let exe = std::env::current_exe().map_err(|e| {
        (
            format!("systemd-run re-exec: cannot resolve current exe: {e}"),
            1,
        )
    })?;
    let (mut cmd, _runner) = systemd_command(common)?;
    cmd.arg(exe).args(std::env::args_os().skip(1));
    let err = cmd.exec();
    Err((format!("systemd-run re-exec failed: {err}"), 1))
}

#[cfg(not(target_os = "linux"))]
fn systemd_exec(_: &Path) -> Result<std::convert::Infallible, (String, u8)> {
    Err((
        "systemd-run re-exec is only supported on Linux".to_owned(),
        1,
    ))
}

pub(crate) fn run_uses_delegated_scope(common: &Path, run: &str) -> bool {
    let dir = common.join("agent-flow").join("runs").join(run);
    read_scope_json(&dir)
        .ok()
        .flatten()
        .is_some_and(|config| config.delegated)
}

pub(crate) fn run_needs_systemd_reexec(common: &Path, run: &str) -> bool {
    needs_systemd_reexec(run_uses_delegated_scope(common, run))
}

pub(crate) fn reexec_for_run(common: &Path, run: &str) -> Result<(), (String, u8)> {
    if run_needs_systemd_reexec(common, run) {
        match resolve_run_scope(common, run) {
            Ok(Some(resolved)) if resolved.json.delegated => {
                return Err(reexec_via_systemd(common));
            }
            Ok(_) => {}
            Err(InitError::NoScope(why)) => return Err((format!("no_scope: {why}"), 78)),
            Err(InitError::Io(e)) => return Err((format!("scope: {e}"), 1)),
        }
    }
    Ok(())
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

    // Resolve pinned run scope FIRST (exit 78 if started without scope.json or unsupported grade).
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

    if needs_systemd_reexec(resolved.json.delegated) {
        return Err(reexec_via_systemd(&repo.common));
    }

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

    // Out-of-scope sweep of all pending runs before taking target run.lock (CONTRACTS.md §6.6, #189 #16).
    sweep_other_runs(&repo.leader, &repo.common, None, Duration::from_secs(2));

    // Gate Step 1: run.lock with 5s deadline (only TimedOut -> 3 busy; other I/O -> 1).
    let lock = dir
        .lock_timeout(GATE_LOCK_TIMEOUT)
        .map_err(|e| map_lock_err(opts.status.as_ref(), &opts.run, e))?;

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
            verified_exec: None,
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
            "work: cannot run `af work` from inside an execution scope".to_owned(),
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

    if needs_systemd_reexec(resolved.json.delegated) {
        return Err(reexec_via_systemd(&repo.common));
    }

    let dir = RunDir::open(&repo.common, &run).map_err(|e| {
        let code = if e.kind() == io::ErrorKind::NotFound {
            2
        } else {
            1
        };
        (format!("run_not_live: cannot open run {run}: {e}"), code)
    })?;

    let (argv, verified_exec) = if opts.argv.is_empty() {
        let req = requested_start_for_run(&repo.common, &run)?;
        let bytes = dir
            .read_ledger()
            .map_err(|e| (format!("work: cannot read ledger: {e}"), 1))?;
        let verified = resolve_ledger_worker(&run, &bytes, req.as_ref(), |provider| {
            crate::tools::resolve_work_provider_fd(resolved.json.state_root.as_deref(), provider)
        })?;
        let path_str = verified
            .path
            .to_str()
            .ok_or_else(|| {
                (
                    format!(
                        "work: provider executable path is not valid UTF-8: {}",
                        verified.path.display()
                    ),
                    78,
                )
            })?
            .to_owned();
        (build_work_argv(path_str, req.as_ref()), Some(verified))
    } else {
        (opts.argv.clone(), None)
    };

    sweep_other_runs(&repo.leader, &repo.common, None, Duration::from_secs(2));

    // CONTRACTS.md §3.2: acquire run.lock, read session task + latest attempt,
    // and hold THAT SAME lock through the gate.
    let lock = dir
        .lock_timeout(GATE_LOCK_TIMEOUT)
        .map_err(|e| map_lock_err(None, &run, e))?;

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
            verified_exec,
            child_cwd: Some(ws_path),
            expected_ppid,
        },
    )
}

fn requested_start_for_run(
    common: &Path,
    run: &str,
) -> Result<Option<crate::control::StartRequested>, (String, u8)> {
    let ctl = crate::control::read(common)
        .map_err(|e| (format!("work: control ledger unreadable: {e}"), 1))?;
    Ok(ctl.and_then(|c| c.request_for_run(run).cloned()))
}

fn resolve_ledger_worker<T>(
    run: &str,
    bytes: &[u8],
    req: Option<&crate::control::StartRequested>,
    resolve: impl FnOnce(&str) -> Result<T, (String, u8)>,
) -> Result<T, (String, u8)> {
    let read = af_core::read(bytes, run);
    if read.error.is_some() {
        return resolve(&work_provider(&[], req)).map_err(|_| {
            (
                format!("work: ledger for run {run} is unreadable or damaged"),
                1,
            )
        });
    }
    resolve(&work_provider(&read.ledger.records, req))
}

fn work_provider(records: &[Record], req: Option<&crate::control::StartRequested>) -> String {
    crate::workers::provider_of_session(
        &af_host::launcher::WORKERS,
        records,
        req.and_then(|r| r.provider.as_deref()),
    )
}

fn build_work_argv(
    provider_path: String,
    req: Option<&crate::control::StartRequested>,
) -> Vec<String> {
    let mut argv = vec![provider_path];
    if let Some(exec_args) = req.and_then(|r| r.exec_args.as_ref()) {
        argv.extend(exec_args.iter().cloned());
    }
    argv
}

struct GatedRequest<'a> {
    run: &'a str,
    role: &'a str,
    explicit_task: Option<&'a str>,
    explicit_attempt: Option<u64>,
    stdio: StdioMode,
    status: Option<&'a StatusTarget>,
    argv: &'a [String],
    verified_exec: Option<crate::tools::VerifiedExecutable>,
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

    // Steps 2–4 MUST NOT create `run-<id>` cgroup before passing validation (#108 M7):
    // use `open_scope` (no mkdir!) until Step 5!
    let (task, attempt, run_ws) = {
        let mut live_sup_deadline: Option<Instant> = None;
        let orphan_deadline = Instant::now() + ORPHAN_CLEANUP_DEADLINE;
        loop {
            let bytes = dir
                .read_ledger()
                .map_err(|e| (format!("scope exec: cannot read ledger: {e}"), 1))?;
            let read = af_core::read(&bytes, req.run);
            let run_ws = runsel::integration_ws(&read.ledger.records).map(|(_, p, _, _)| p);
            let principal =
                principal::of_run_scoped(Some(&repo.common), Some(req.run), &read.ledger.records);

            // Step 2: check desired == live; promote pending intent if present.
            if !seams::disabled("spawn_gate") {
                let has_pending_intent = intent_pending_checked(dir, &read.ledger.records)
                    .map_err(|e| (format!("scope exec: stat abort.intent: {e}"), 1))?;
                if has_pending_intent {
                    let scope_lookup = lookup_run_scope(&repo.common, req.run);
                    let promoted = promote_intent_locked(
                        dir,
                        req.run,
                        &lock,
                        &read,
                        principal,
                        &scope_lookup,
                        Instant::now() + FREEZE_TIMEOUT,
                    )?;
                    drop(lock);
                    let detail = if promoted {
                        format!("run {} has pending abort intent (promoted)", req.run)
                    } else {
                        format!(
                            "run {} has pending abort intent (freeze unconfirmed; promotion deferred)",
                            req.run
                        )
                    };
                    return refuse(req.status, "run_not_live", 2, detail);
                }
                match desired_state_checked(dir, &read)
                    .map_err(|e| (format!("scope exec: check desired state: {e}"), 1))?
                {
                    DesiredState::Live => {}
                    DesiredState::Held => {
                        drop(lock);
                        return refuse(
                            req.status,
                            "on_hold",
                            2,
                            format!("run {} is on hold", req.run),
                        );
                    }
                    DesiredState::Paused | DesiredState::Aborted | DesiredState::Done => {
                        drop(lock);
                        return refuse(
                            req.status,
                            "run_not_live",
                            2,
                            format!("run {} is not live", req.run),
                        );
                    }
                    DesiredState::Unknown => {
                        drop(lock);
                        return Err((
                            format!(
                                "scope exec: ledger for run {} is unreadable or damaged",
                                req.run
                            ),
                            1,
                        ));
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
            if req.role == "task"
                && !seams::disabled("task_gate")
                && attempt_cancelled(&read.ledger.records, &task, attempt)
            {
                drop(lock);
                return refuse(
                    req.status,
                    "attempt_cancelled",
                    2,
                    format!("attempt {attempt} of task {task} is cancelled"),
                );
            }
            let target_leaf = if req.role == "task" {
                format!("task-{task}-{attempt}")
            } else {
                format!("worker-{attempt}")
            };

            // Step 4: inspect existing `worker-*` leaves via `open_scope` (NO mkdir!).
            let leaves = if let Some(ref rt) = resolved.root {
                if resolved.json.grade == GRADE_D {
                    let names = list_receipt_names(&repo.common, req.run)
                        .map_err(|e| (format!("scope exec: cannot list receipts: {e}"), 1))?;
                    let scope = rt
                        .scope(req.run)
                        .map_err(|e| (format!("scope exec: open scope for leaves: {e}"), 1))?;
                    names
                        .into_iter()
                        .map(|name| scope.leaf(&name))
                        .collect::<io::Result<Vec<_>>>()
                        .map_err(|e| (format!("scope exec: open receipt leaf: {e}"), 1))?
                } else {
                    let existing_scope = rt
                        .open_scope(req.run)
                        .map_err(|e| (format!("scope exec: open scope: {e}"), 1))?;
                    match &existing_scope {
                        Some(sc) => sc
                            .leaves()
                            .map_err(|e| (format!("scope exec: cannot list leaves: {e}"), 1))?,
                        None => Vec::new(),
                    }
                }
            } else {
                Vec::new()
            };

            let mut need_wait_for_old_sup = false;
            let mut cleared_orphan = false;
            if resolved.root.is_none() {
                let wt_opt = find_run_worktree_path(&repo.common, req.run);
                let receipts = list_grade_c_receipts_checked(&repo.common, req.run)
                    .map_err(|e| (format!("scope exec: cannot list receipts: {e}"), 1))?;
                for (existing_leaf_name, receipt) in receipts {
                    if !existing_leaf_name.starts_with("worker-") {
                        continue;
                    }
                    let sup_alive = receipt_supervisor_alive(&receipt);
                    let deadline = Instant::now() + KILL_TIMEOUT;
                    let scan = || {
                        grade_c_leaf_targets(
                            &repo.common,
                            req.run,
                            &receipt,
                            wt_opt.as_deref(),
                            deadline,
                        )
                    };
                    let targets = scan();
                    if sup_alive {
                        let members_absent = |targets: &GradeCTargets<'_>| {
                            matches!(targets.count(), Ok(0))
                                && receipt.child.is_none_or(|child| {
                                    matches!(
                                        process_stamp_live(child.pid, child.start_time),
                                        Ok(false)
                                    )
                                })
                        };
                        let Some(targets) = targets.ok().filter(members_absent) else {
                            drop(lock);
                            return refuse(
                                req.status,
                                "already_running",
                                2,
                                format!(
                                    "worker leaf {} already has active members",
                                    existing_leaf_name
                                ),
                            );
                        };
                        if !seams::disabled("gate_live_sup") {
                            need_wait_for_old_sup = true;
                        } else {
                            for group in targets.keepers {
                                let retired = match retire_group_keeper_if(group, deadline, || {
                                    Ok(members_absent(&scan()?))
                                }) {
                                    Ok(retired) => retired,
                                    Err(e) if e.kind() == io::ErrorKind::TimedOut => false,
                                    Err(e) => {
                                        return Err((
                                            format!("scope exec: retire old worker keeper: {e}"),
                                            1,
                                        ));
                                    }
                                };
                                if !retired {
                                    drop(lock);
                                    return refuse(
                                        req.status,
                                        "already_running",
                                        2,
                                        format!(
                                            "worker leaf {existing_leaf_name} could not retire its keeper"
                                        ),
                                    );
                                }
                            }
                        }
                        continue;
                    }
                    if targets.map_or(true, |targets| targets.needs_cleanup()) {
                        if Instant::now() >= orphan_deadline {
                            drop(lock);
                            return Err((
                                format!(
                                    "scope exec: timed out clearing orphan leaf {}",
                                    existing_leaf_name
                                ),
                                1,
                            ));
                        }
                        let rem = orphan_deadline.saturating_duration_since(Instant::now());
                        let emptied = kill_grade_c_leaf(
                            &repo.common,
                            req.run,
                            &receipt,
                            Instant::now() + rem,
                        )
                        .map_err(|e| (format!("scope exec: kill orphan leaf: {e}"), 1))?;
                        if !emptied {
                            drop(lock);
                            return Err((
                                format!(
                                    "scope exec: failed to empty orphan leaf {}",
                                    existing_leaf_name
                                ),
                                1,
                            ));
                        }
                    }
                    remove_receipt_checked(&repo.common, req.run, &existing_leaf_name)
                        .map_err(|e| (format!("scope exec: remove orphan receipt: {e}"), 1))?;
                    cleared_orphan = true;
                }
            }
            for existing in &leaves {
                let slot_matches = if req.role == "task" {
                    existing.name() == target_leaf
                } else {
                    existing.name().starts_with("worker-")
                };
                if !slot_matches {
                    continue;
                }
                // Propagate `populated()` errors rather than treating unreadable leaves as empty!
                let populated = leaf_populated_for_run(&repo.common, req.run, existing)
                    .map_err(|e| (format!("scope exec: cannot read leaf populated: {e}"), 1))?;
                let receipt = read_receipt_checked(&repo.common, req.run, existing.name())
                    .map_err(|e| (format!("scope exec: cannot read receipt: {e}"), 1))?;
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
                    if Instant::now() >= orphan_deadline {
                        drop(lock);
                        return Err((
                            format!(
                                "scope exec: timed out clearing orphan leaf {}",
                                existing.name()
                            ),
                            1,
                        ));
                    }
                    let rem = orphan_deadline.saturating_duration_since(Instant::now());
                    let emptied = kill_leaf(existing, &repo.common, req.run, Instant::now() + rem)
                        .map_err(|e| (format!("scope exec: kill orphan leaf: {e}"), 1))?;
                    let removed = if emptied {
                        match without_abort_intent(dir, orphan_deadline, || existing.remove())
                            .map_err(|e| (format!("scope exec: remove orphan leaf: {e}"), 1))?
                        {
                            Some(removed) => removed,
                            None => {
                                return refuse(req.status, "run_not_live", 2, "run is aborting");
                            }
                        }
                    } else {
                        false
                    };
                    if emptied && removed {
                        // Delete receipt ONLY AFTER leaf is confirmed empty and removed!
                        remove_receipt_checked(&repo.common, req.run, existing.name())
                            .map_err(|e| (format!("scope exec: remove orphan receipt: {e}"), 1))?;
                        cleared_orphan = true;
                    } else {
                        drop(lock);
                        return Err((
                            format!(
                                "scope exec: failed to empty/remove orphan leaf {} (emptied={emptied}, removed={removed})",
                                existing.name()
                            ),
                            1,
                        ));
                    }
                } else if sup_alive && !seams::disabled("gate_live_sup") {
                    need_wait_for_old_sup = true;
                } else if !sup_alive {
                    if Instant::now() >= orphan_deadline {
                        drop(lock);
                        return Err((
                            format!(
                                "scope exec: timed out clearing empty orphan leaf {}",
                                existing.name()
                            ),
                            1,
                        ));
                    }
                    let removed =
                        match without_abort_intent(dir, orphan_deadline, || existing.remove())
                            .map_err(|e| {
                                (format!("scope exec: remove empty orphan leaf: {e}"), 1)
                            })? {
                            Some(removed) => removed,
                            None => {
                                return refuse(req.status, "run_not_live", 2, "run is aborting");
                            }
                        };
                    if removed {
                        remove_receipt_checked(&repo.common, req.run, existing.name())
                            .map_err(|e| (format!("scope exec: remove orphan receipt: {e}"), 1))?;
                        cleared_orphan = true;
                    } else {
                        drop(lock);
                        return Err((
                            format!(
                                "scope exec: failed to remove empty orphan leaf {}",
                                existing.name()
                            ),
                            1,
                        ));
                    }
                }
            }

            let run_fd = match open_run_dirfd(&repo.common, req.run) {
                Ok(fd) => Some(fd),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => {
                    return Err((format!("cannot open run dirfd: {e}"), 1));
                }
            };
            if let Some(run_fd) = run_fd {
                let scope_fd_opt = open_scope_receipts_dirfd(&run_fd, false)
                    .map_err(|e| (format!("cannot open scope receipts dirfd: {e}"), 1))?;
                if let Some(scope_fd) = scope_fd_opt {
                    let dir_iter = Dir::read_from(&scope_fd)
                        .map_err(|e| (format!("cannot read scope receipts dir: {e}"), 1))?;
                    for entry_res in dir_iter {
                        let entry = entry_res
                            .map_err(|e| (format!("cannot read scope receipts entry: {e}"), 1))?;
                        let Ok(name) = entry.file_name().to_str() else {
                            continue;
                        };
                        let Some(lname) = name.strip_suffix(".json") else {
                            continue;
                        };
                        if !lname.starts_with("worker-") {
                            continue;
                        }
                        if leaves.iter().any(|l| l.name() == lname) {
                            continue;
                        }
                        match read_receipt_checked(&repo.common, req.run, lname) {
                            Ok(Some(r)) => {
                                if !receipt_supervisor_alive(&r) {
                                    remove_receipt_checked(&repo.common, req.run, lname).map_err(
                                        |e| {
                                            (format!("cannot remove stale receipt {lname}: {e}"), 1)
                                        },
                                    )?;
                                } else if !seams::disabled("gate_live_sup") {
                                    need_wait_for_old_sup = true;
                                }
                            }
                            Ok(None) => {}
                            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                            Err(e) => {
                                return Err((format!("cannot read receipt {lname}: {e}"), 1));
                            }
                        }
                    }
                }
            }

            if cleared_orphan {
                continue;
            }
            if need_wait_for_old_sup {
                let dl =
                    *live_sup_deadline.get_or_insert_with(|| Instant::now() + LIVE_SUPERVISOR_WAIT);
                let now = Instant::now();
                if now >= dl {
                    drop(lock);
                    return refuse(
                        req.status,
                        "already_running",
                        2,
                        "previous worker supervisor is still finishing cleanup",
                    );
                }
                // Release run.lock briefly so old supervisor can complete §4.5 cleanup,
                // capping lock re-acquisition strictly to the remaining 2s budget!
                drop(lock);
                std::thread::sleep(
                    Duration::from_millis(50).min(dl.saturating_duration_since(now)),
                );
                let rem = dl.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    return refuse(
                        req.status,
                        "already_running",
                        2,
                        "previous worker supervisor is still finishing cleanup",
                    );
                }
                lock = match dir.lock_timeout(rem) {
                    Ok(l) => l,
                    Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                        return refuse(
                            req.status,
                            "already_running",
                            2,
                            "previous worker supervisor held lock past 2s cleanup wait",
                        );
                    }
                    Err(e) => return Err((format!("run lock on {}: {e}", req.run), 1)),
                };
                continue;
            }
            break (task, attempt, run_ws);
        }
    };
    let leaf_worktree = run_ws.or_else(|| req.child_cwd.clone());

    if !seams::disabled("worker_env") {
        fs::canonicalize(std::env::temp_dir())
            .and_then(|path| open(path, dir_nofollow_flags(), Mode::empty()).map_err(Into::into))
            .map_err(|e| (format!("scope exec: worker runtime directory: {e}"), 1))?;
    }
    let leaf_name = if req.role == "task" {
        format!("task-{task}-{attempt}")
    } else {
        format!("worker-{attempt}")
    };
    retire_previous_worker_runtime(&repo.common, req.run, &leaf_name)
        .map_err(|e| (format!("scope exec: retire worker runtime: {e}"), 1))?;
    // Step 5: ONLY NOW create `run-<id>` scope and `worker-<attempt>` leaf, write `preparing` receipt.
    let leaf = if let Some(ref rt) = resolved.root {
        let scope = rt
            .scope(req.run)
            .map_err(|e| (format!("scope exec: cannot create scope: {e}"), 1))?;
        let l = scope.leaf(&leaf_name).map_err(|e| {
            (
                format!("scope exec: cannot create leaf {leaf_name}: {e}"),
                1,
            )
        })?;
        Some(l)
    } else {
        None
    };

    let sup_stamp = self_process_stamp().map_err(|e| {
        (
            format!("scope exec: cannot determine supervisor stamp: {e}"),
            1,
        )
    })?;
    let boot_id = if leaf.is_none() {
        grade_c_boot_id().map_err(|e| (format!("scope exec: {e}"), 1))?
    } else {
        current_boot_id()
    };
    let created = now_unix_secs();
    let origin = if leaf.is_none() {
        let id = seams::uuidv7().map_err(|e| (format!("cannot identify worker launch: {e}"), 1))?;
        Some(format!("{}:{}:{id}", sup_stamp.pid, sup_stamp.start_time))
    } else {
        None
    };
    let safe_argv = safe_argv0(&req.argv[0]);

    // Hold `run.lock` across Step 5 receipt write and Step 6 `admit(...)`, releasing it
    // strictly inside `after_admit_byte` (Step 7). Declare `lock_slot` BEFORE
    // `receipt_guard` so LIFO Drop removes our preparing receipt STRICTLY WHILE STILL
    // HOLDING `run.lock` on ANY error, `rename`-then-`fsync` failure, or panic unwind!
    struct PreparingReceiptGuard<'a> {
        common: &'a Path,
        run: &'a str,
        dir: &'a RunDir,
        leaf_name: &'a str,
        leaf: Option<&'a Leaf>,
        sup_stamp: ProcessStamp,
        boot_id: &'a str,
        lock_slot: &'a Mutex<Option<RunLock>>,
    }
    impl Drop for PreparingReceiptGuard<'_> {
        fn drop(&mut self) {
            let Ok(guard) = self.lock_slot.lock() else {
                return;
            };
            if guard.is_none() {
                return;
            }
            let owned = match read_receipt_checked(self.common, self.run, self.leaf_name) {
                Ok(Some(r)) => r.supervisor == self.sup_stamp && r.boot_id == self.boot_id,
                Ok(None) => true,
                Err(_) => false,
            };
            if owned
                && self.leaf.is_none_or(|l| {
                    remove_unaborted_leaf(self.dir, l, Instant::now() + CLEANUP_LOCK_TIMEOUT)
                })
            {
                let _ = remove_receipt_checked(self.common, self.run, self.leaf_name);
            }
        }
    }

    let lock_slot = Mutex::new(Some(lock));
    let receipt_guard = PreparingReceiptGuard {
        common: &repo.common,
        run: req.run,
        dir,
        leaf_name: &leaf_name,
        leaf: leaf.as_ref(),
        sup_stamp,
        boot_id: &boot_id,
        lock_slot: &lock_slot,
    };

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
        child_unique_id: None,
        pgid: None,
        pgid_leader_start_time: None,
        worktree: leaf_worktree.clone(),
        argv0: safe_argv.clone(),
        leader: None,
        leader_start_time: None,
        sid: None,
        origin: origin.clone(),
        group_keeper: None,
        witnessed_members: BTreeSet::new(),
    };
    if let Err(e) = write_receipt(&repo.common, req.run, &preparing) {
        let _ = leaf.as_ref().map(|l| l.remove());
        return Err((
            format!("scope exec: cannot write preparing receipt: {e}"),
            1,
        ));
    }

    let runtime = WorkerRuntimeDir::prepare(
        &repo.common,
        req.run,
        &leaf_name,
        &worker_runtime_parent(&repo.common, req.run),
    )
    .map_err(|e| {
        let _ = leaf.as_ref().map(|l| l.remove());
        (format!("scope exec: worker runtime directory: {e}"), 1)
    })?;

    // Re-verify pinned executable fd immediately before spawn (after sweep, `run.lock`, and gate)
    // so same-inode overwrites during lock waits are rejected (#167 B1).
    if let Some(ref verified) = req.verified_exec {
        verified.reverify()?;
    }

    let mut cmd = build_worker_command(
        req.argv,
        req.verified_exec.as_ref(),
        req.child_cwd.as_deref(),
        req.run,
        &leaf_name,
        &resolved.json,
    );
    if let Some(runtime) = &runtime {
        cmd.env_remove("DBUS_SESSION_BUS_ADDRESS");
        cmd.env("XDG_RUNTIME_DIR", runtime.alias());
    }

    // Prepare watcher thread (activated strictly inside `after_admit_byte`, 0.5s interval per §4.5,
    // Condvar-notified on exit so normal teardown never stalls waiting for the 500ms sleep).
    let watch_active = Arc::new(AtomicBool::new(false));
    let watch_stop = Arc::new((Mutex::new(false), Condvar::new()));
    let intent_triggered = Arc::new(AtomicBool::new(false));
    let run_dir_path = repo.common.join("agent-flow").join("runs").join(req.run);
    let admitted = Arc::new(OnceLock::<LeafReceipt>::new());

    let watcher_handle = if !seams::disabled("sup_watch") {
        let watch_leaf = leaf
            .as_ref()
            .map(|l| l.try_clone())
            .transpose()
            .map_err(|e| (format!("scope exec: clone leaf for watcher: {e}"), 1))?;
        let wa = Arc::clone(&watch_active);
        let ws = Arc::clone(&watch_stop);
        let it = Arc::clone(&intent_triggered);
        let _ = &run_dir_path;
        let common_c = repo.common.clone();
        let leader_c = repo.leader.clone();
        let run_c = req.run.to_owned();
        let leaf_name_c = leaf_name.clone();
        let watch_dir = RunDir::open(&repo.common, req.run).ok();
        let watch_receipt = Arc::clone(&admitted);
        Some(std::thread::spawn(move || {
            let (lock, cv) = &*ws;
            let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !*stopped {
                let intent_present = watch_dir
                    .as_ref()
                    .is_some_and(|watch_dir| matches!(watch_dir.read_abort_intent(), Ok(Some(_))));
                if wa.load(Ordering::Acquire) && intent_present {
                    it.store(true, Ordering::Release);
                    drop(stopped);
                    let emptied = if let Some(ref wl) = watch_leaf {
                        kill_leaf(wl, &common_c, &run_c, Instant::now() + KILL_TIMEOUT)
                            .unwrap_or(false)
                    } else {
                        match read_receipt_checked(&common_c, &run_c, &leaf_name_c)
                            .ok()
                            .flatten()
                        {
                            Some(rec) => kill_grade_c_leaf(
                                &common_c,
                                &run_c,
                                &rec,
                                Instant::now() + KILL_TIMEOUT,
                            )
                            .unwrap_or(false),
                            None => kill_grade_c_run(
                                &common_c,
                                &run_c,
                                Instant::now() + KILL_TIMEOUT,
                                GradeCKillMode::Graceful,
                            )
                            .unwrap_or(false),
                        }
                    };
                    if emptied {
                        break;
                    }
                    stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if *stopped {
                        break;
                    }
                }
                if wa.load(Ordering::Acquire)
                    && let Ok(Some(preq)) = read_pause_request(&common_c, &run_c)
                {
                    let cur_boot = current_boot_id();
                    let owner_match = seams::disabled("req_owner_check")
                        || (preq.request.supervisor == sup_stamp
                            && preq.request.leaf == leaf_name_c
                            && preq.request.boot_id == cur_boot);
                    if owner_match {
                        let desired = watch_dir.as_ref().and_then(|dir| {
                            let bytes = dir.read_ledger_quiet().ok()?;
                            let read = af_core::read(&bytes, &run_c);
                            desired_state_checked(dir, &read).ok()
                        });
                        if desired == Some(DesiredState::Live)
                            && let Some(receipt) = watch_receipt.get()
                            && let Some(ref wl) = watch_leaf
                        {
                            drop(stopped);
                            let _ = crate::lifecycle::perform_pause_procedure(
                                &leader_c,
                                &common_c,
                                &run_c,
                                "request",
                                Some(SupervisedPause {
                                    request: &preq,
                                    receipt,
                                    leaf: wl,
                                }),
                                Instant::now() + Duration::from_secs(20),
                            );
                            stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
                            if *stopped {
                                break;
                            }
                        } else if matches!(
                            desired,
                            Some(
                                DesiredState::Paused
                                    | DesiredState::Held
                                    | DesiredState::Done
                                    | DesiredState::Aborted
                            )
                        ) {
                            let _ = remove_pause_request_if_matching(
                                &common_c,
                                &run_c,
                                &preq,
                                Instant::now() + Duration::from_secs(3),
                            );
                        }
                    }
                }
                let (guard, _) = cv
                    .wait_timeout(stopped, SUP_WATCH_INTERVAL)
                    .unwrap_or_else(|e| e.into_inner());
                stopped = guard;
            }
        }))
    } else {
        None
    };

    let refused_step6 = AtomicBool::new(false);
    let held_step6 = AtomicBool::new(false);
    let cancelled_step6 = AtomicBool::new(false);
    let unknown_step6 = AtomicBool::new(false);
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
            {
                let (lock, cv) = &*watch_stop;
                if let Ok(mut stopped) = lock.lock() {
                    *stopped = true;
                }
                cv.notify_all();
            }

            // Fast intent takeover path (§4.5).
            let saw_intent = intent_triggered.load(Ordering::Acquire)
                || matches!(dir.read_abort_intent(), Ok(Some(_)));
            if saw_intent && !seams::disabled("sup_watch") {
                let _ = kill_leaf(
                    leaf_ref,
                    &repo.common,
                    req.run,
                    Instant::now() + KILL_TIMEOUT,
                );
                return Ok(drive_intent_takeover(
                    &repo.leader,
                    &repo.common,
                    req.run,
                    true,
                ));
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
                let removed = emptied
                    && remove_unaborted_leaf(dir, leaf_ref, Instant::now() + CLEANUP_LOCK_TIMEOUT);
                if emptied && removed {
                    let _ = remove_receipt_checked(&repo.common, req.run, leaf_ref.name());
                }
                return Ok(LeafCleanupStatus { emptied, removed });
            }

            // Acquire run.lock (5s). If unavailable, cede cleanup cleanly without killing anything.
            let Ok(cleanup_lock) = dir.lock_timeout(CLEANUP_LOCK_TIMEOUT) else {
                return Ok(LeafCleanupStatus {
                    emptied: false,
                    removed: false,
                });
            };

            // RE-CHECK `abort.intent` WHILE HOLDING `run.lock` (#108 M10) so intent published
            // right after child exit or during lock wait is never missed!
            if matches!(dir.read_abort_intent(), Ok(Some(_))) && !seams::disabled("sup_watch") {
                drop(cleanup_lock);
                let _ = kill_leaf(
                    leaf_ref,
                    &repo.common,
                    req.run,
                    Instant::now() + KILL_TIMEOUT,
                );
                return Ok(drive_intent_takeover(
                    &repo.leader,
                    &repo.common,
                    req.run,
                    true,
                ));
            }

            // Verify receipt ownership under `run.lock` (both supervisor stamp AND child stamp!).
            enum ReceiptOwner {
                Mine,
                Other,
                Error,
            }
            let expected_child = admitted.get().and_then(|receipt| receipt.child);
            let owner = match read_receipt_checked(&repo.common, req.run, leaf_ref.name()) {
                Ok(Some(r)) => {
                    let mine = r.supervisor == sup_stamp
                        && r.boot_id == boot_id
                        && match (expected_child, r.child) {
                            (Some(exp), Some(actual)) => exp == actual,
                            (Some(_), None) => false,
                            (None, _) => true,
                        };
                    if mine {
                        ReceiptOwner::Mine
                    } else {
                        ReceiptOwner::Other
                    }
                }
                Ok(None) => ReceiptOwner::Other,
                Err(_) => ReceiptOwner::Error,
            };
            match owner {
                ReceiptOwner::Other => {
                    drop(cleanup_lock);
                    return Ok(LeafCleanupStatus {
                        emptied: true,
                        removed: true,
                    });
                }
                ReceiptOwner::Error => {
                    drop(cleanup_lock);
                    return Ok(LeafCleanupStatus {
                        emptied: false,
                        removed: false,
                    });
                }
                ReceiptOwner::Mine => {}
            }

            let emptied = kill_leaf(
                leaf_ref,
                &repo.common,
                req.run,
                Instant::now() + KILL_TIMEOUT,
            )
            .unwrap_or(false);
            if !emptied {
                return Ok(LeafCleanupStatus {
                    emptied,
                    removed: false,
                });
            }
            let mut removed =
                match without_abort_intent(dir, Instant::now() + CLEANUP_LOCK_TIMEOUT, || {
                    leaf_ref.remove()
                }) {
                    Ok(Some(removed)) => removed,
                    Ok(None) => {
                        drop(cleanup_lock);
                        if !seams::disabled("sup_watch") {
                            return Ok(drive_intent_takeover(
                                &repo.leader,
                                &repo.common,
                                req.run,
                                true,
                            ));
                        }
                        return Ok(LeafCleanupStatus {
                            emptied,
                            removed: false,
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::TimedOut => false,
                    Err(e) => return Err(e),
                };
            if removed && remove_receipt_checked(&repo.common, req.run, leaf_ref.name()).is_err() {
                removed = false;
            }
            drop(cleanup_lock);
            Ok(LeafCleanupStatus { emptied, removed })
        };

    let group_cleanup_fn = |reason: PostCleanupReason| -> io::Result<LeafCleanupStatus> {
        {
            let (lock, cv) = &*watch_stop;
            if let Ok(mut stopped) = lock.lock() {
                *stopped = true;
            }
            cv.notify_all();
        }
        let kill_leaf_rec = |rec_opt: Option<&LeafReceipt>| -> bool {
            if let Some(r) = rec_opt {
                kill_grade_c_leaf(&repo.common, req.run, r, Instant::now() + KILL_TIMEOUT)
                    .unwrap_or(false)
            } else if let Ok(Some(r)) = read_receipt_checked(&repo.common, req.run, &leaf_name) {
                kill_grade_c_leaf(&repo.common, req.run, &r, Instant::now() + KILL_TIMEOUT)
                    .unwrap_or(false)
            } else {
                true
            }
        };
        let saw_intent = intent_triggered.load(Ordering::Acquire)
            || dir.has_checked("abort.intent").unwrap_or(true);
        if saw_intent && !seams::disabled("sup_watch") {
            let _ = kill_leaf_rec(None);
            return Ok(drive_intent_takeover(
                &repo.leader,
                &repo.common,
                req.run,
                true,
            ));
        }
        if reason == PostCleanupReason::ChildExited {
            seams::fault("sup.child_exited").map_err(|(m, _)| io::Error::other(m))?;
        }
        if seams::disabled("sup_identity") {
            let emptied = kill_leaf_rec(None);
            if emptied {
                let _ = remove_receipt_checked(&repo.common, req.run, &leaf_name);
            }
            return Ok(LeafCleanupStatus {
                emptied,
                removed: emptied,
            });
        }
        let Ok(cleanup_lock) = dir.lock_timeout(CLEANUP_LOCK_TIMEOUT) else {
            return Ok(LeafCleanupStatus {
                emptied: false,
                removed: false,
            });
        };
        if dir.has_checked("abort.intent").unwrap_or(true) && !seams::disabled("sup_watch") {
            drop(cleanup_lock);
            let _ = kill_leaf_rec(None);
            return Ok(drive_intent_takeover(
                &repo.leader,
                &repo.common,
                req.run,
                true,
            ));
        }
        let expected_child = admitted.get().and_then(|r| r.child);
        let rec = match read_receipt_checked(&repo.common, req.run, &leaf_name) {
            Ok(Some(r)) => {
                let mine = r.supervisor == sup_stamp
                    && r.boot_id == boot_id
                    && match (expected_child, r.child) {
                        (Some(exp), Some(actual)) => exp == actual,
                        (Some(_), None) => false,
                        (None, _) => true,
                    };
                if !mine {
                    drop(cleanup_lock);
                    return Ok(LeafCleanupStatus {
                        emptied: true,
                        removed: true,
                    });
                }
                r
            }
            Ok(None) => {
                drop(cleanup_lock);
                return Ok(LeafCleanupStatus {
                    emptied: true,
                    removed: true,
                });
            }
            Err(_) => {
                drop(cleanup_lock);
                return Ok(LeafCleanupStatus {
                    emptied: false,
                    removed: false,
                });
            }
        };
        let emptied = kill_leaf_rec(Some(&rec));
        let mut removed = emptied;
        if emptied && remove_receipt_checked(&repo.common, req.run, &leaf_name).is_err() {
            removed = false;
        }
        drop(cleanup_lock);
        Ok(LeafCleanupStatus { emptied, removed })
    };

    let mut admit = |child: ProcessIdentity| -> io::Result<()> {
        // Step 5 completed (child PID observed in leaf.members()).
        seams::fault("scope.joined").map_err(|(m, _)| io::Error::other(m))?;

        // Step 6: re-check desired == live (including abort.intent) from ONE consistent
        // snapshot while STILL holding run.lock! Any observed `abort.intent` triggers
        // standalone gate handover takeover (#129 M2).
        if !seams::disabled("gate_recheck") && !seams::disabled("spawn_gate") {
            let bytes = dir.read_ledger()?;
            let read = af_core::read(&bytes, req.run);
            let has_aborted_json = dir.has_checked("aborted.json")?;
            let has_intent_file = dir.read_abort_intent().map(|intent| intent.is_some())?;
            let ended_aborted =
                has_aborted_json || read.ledger.records.iter().any(|r| r.kind == "run.aborted");
            let ended_done = read.ledger.records.iter().any(|r| r.kind == "run.done");
            let intent_pending_now = has_intent_file && !ended_aborted && !ended_done;
            if intent_pending_now {
                refused_step6.store(true, Ordering::Release);
                intent_seen_step6.store(true, Ordering::Release);
                return Err(io::Error::other("run_not_live"));
            }
            if ended_aborted || ended_done || has_intent_file {
                refused_step6.store(true, Ordering::Release);
                if has_intent_file {
                    intent_seen_step6.store(true, Ordering::Release);
                }
                return Err(io::Error::other("run_not_live"));
            }
            if read.error.is_some() {
                unknown_step6.store(true, Ordering::Release);
                return Err(io::Error::other("ledger unreadable or damaged"));
            }
            match desired_state_without_abort(dir, &read)? {
                DesiredState::Live => {}
                DesiredState::Held => {
                    held_step6.store(true, Ordering::Release);
                    return Err(io::Error::other("on_hold"));
                }
                _ => {
                    refused_step6.store(true, Ordering::Release);
                    return Err(io::Error::other("run_not_live"));
                }
            }
            if req.role == "task"
                && !seams::disabled("task_gate")
                && attempt_cancelled(&read.ledger.records, &task, attempt)
            {
                cancelled_step6.store(true, Ordering::Release);
                return Err(io::Error::other("attempt_cancelled"));
            }
        }

        let child_stamp = ProcessStamp {
            pid: child.pid,
            start_time: child.start_time,
        };
        // Step 6 passed: write `admitted` receipt, then flush status line BEFORE exec!
        let admitted_receipt = LeafReceipt {
            state: "admitted".to_owned(),
            child: Some(child_stamp),
            child_unique_id: child_unique_id(child_stamp),
            pgid: Some(child.pgid),
            pgid_leader_start_time: pgid_leader_start(child.pgid, child.pid, child.start_time),
            worktree: leaf_worktree.clone(),
            leader: Some(child_stamp),
            leader_start_time: Some(child.start_time),
            sid: {
                if let Some(pid) = rustix::process::Pid::from_raw(child.pid as i32) {
                    rustix::process::getsid(Some(pid))
                        .ok()
                        .map(|s| s.as_raw_nonzero().get() as u32)
                } else {
                    None
                }
            },
            group_keeper: child.group_keeper,
            ..preparing.clone()
        };
        write_receipt(&repo.common, req.run, &admitted_receipt)?;
        admitted
            .set(admitted_receipt)
            .map_err(|_| io::Error::other("worker receipt already admitted"))?;
        if let Some(runtime) = &runtime {
            runtime.publish_alias()?;
        }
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

    // Only clear FD_CLOEXEC across FdSweep for `#!` scripts; ELF binaries keep FD_CLOEXEC
    // so zero extra open fd leaks past exec (#168 m6).
    let verified_exec_fd = req.verified_exec.as_ref().and_then(|v| {
        use std::os::fd::AsRawFd;
        v.is_shebang.then(|| v.fd.as_raw_fd())
    });

    if let Some(origin) = &origin {
        cmd.env("AF_RUN", req.run);
        cmd.env("AF_SCOPE_LEAF", &leaf_name);
        cmd.env("AF_SCOPE_ORIGIN", origin);
    }

    let limits = Limits {
        timeout: WORKER_RUN_TIMEOUT,
        grace: WORKER_SIGNAL_GRACE,
        output_limit: PIPE_OUTPUT_LIMIT,
    };

    let run_result = if let Some(leaf_ref) = leaf.as_ref() {
        let admission = LeafAdmission::new(leaf_ref, req.stdio, confine, JOIN_CONFIRM_TIMEOUT)
            .with_expected_ppid(req.expected_ppid)
            .with_after_admit_byte(&mut after_admit)
            .with_post_cleanup(&mut post_cleanup)
            .with_verified_exec_fd(verified_exec_fd);
        run_admitted_in_leaf(cmd, limits, admission, &mut admit)
    } else {
        let mut group_post_cleanup = group_cleanup_fn;
        let mut before_reap = |child| {
            let _ = checkpoint_grade_c_group(dir, req.run, &leaf_name, sup_stamp, child);
        };
        let admission = GroupAdmission::new(req.stdio)
            .with_join_timeout(JOIN_CONFIRM_TIMEOUT)
            .with_expected_ppid(req.expected_ppid)
            .with_after_admit_byte(&mut after_admit)
            .with_post_cleanup(&mut group_post_cleanup)
            .with_before_reap(&mut before_reap)
            .with_verified_exec_fd(verified_exec_fd);
        run_admitted_in_group(cmd, limits, admission, &mut admit)
    };

    // Drop `receipt_guard` FIRST while `lock_slot` still holds `run.lock` (removes our
    // preparing receipt on any pre-admission failure), then release `run.lock` and join watcher.
    drop(receipt_guard);
    if let Ok(mut guard) = lock_slot.lock() {
        let _ = guard.take();
    }
    {
        let (lock, cv) = &*watch_stop;
        if let Ok(mut stopped) = lock.lock() {
            *stopped = true;
        }
        cv.notify_all();
    }
    if let Some(handle) = watcher_handle {
        let _ = handle.join();
    }

    match run_result {
        Ok(outcome) => finish_child_outcome(req.stdio, &outcome),
        Err(e) => {
            if held_step6.load(Ordering::Acquire) {
                return refuse(req.status, "on_hold", 2, "repository is on hold");
            }
            if unknown_step6.load(Ordering::Acquire) {
                return Err((
                    format!(
                        "scope exec: ledger for run {} is unreadable or damaged",
                        req.run
                    ),
                    1,
                ));
            }
            if cancelled_step6.load(Ordering::Acquire) {
                let _ = write_status_line(
                    req.status,
                    &json!({"scope": "refused", "code": "attempt_cancelled"}),
                );
                return Err((
                    format!(
                        "attempt_cancelled: attempt {attempt} of task {task} was cancelled before admit"
                    ),
                    2,
                ));
            }
            if refused_step6.load(Ordering::Acquire) {
                let _ = write_status_line(
                    req.status,
                    &json!({"scope": "refused", "code": "run_not_live"}),
                );
                // CONTRACTS.md §5.1 step 6: if Step 6 saw `abort.intent`, this process
                // drives full convergence takeover cleanly (regardless of `sup_watch`!).
                if intent_seen_step6.load(Ordering::Acquire) {
                    let _ = drive_intent_takeover(&repo.leader, &repo.common, req.run, false);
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkerRuntimeDir {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<WorkerRuntimeOwner>,
    parent: PathBuf,
    parent_id: (u64, u64),
    token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerRuntimeOwner {
    run: String,
    leaf: String,
}

impl WorkerRuntimeDir {
    pub(crate) fn prepare(
        common: &Path,
        run: &str,
        leaf: &str,
        parent: &Path,
    ) -> io::Result<Option<Self>> {
        if !valid_leaf_name(leaf) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid worker runtime leaf",
            ));
        }
        let Some(mut runtime) = Self::plan(parent)? else {
            return Ok(None);
        };
        let run_fd = open_run_dirfd(common, run)?;
        let scope_fd = open_scope_receipts_dirfd(&run_fd, false)?
            .ok_or_else(|| io::Error::other("worker runtime requires a preparing receipt"))?;
        let supervisor = self_process_stamp()?;
        if read_receipt_at(&scope_fd, run, leaf)?
            .is_none_or(|receipt| receipt.state != "preparing" || receipt.supervisor != supervisor)
        {
            return Err(io::Error::other(
                "worker runtime requires a preparing receipt",
            ));
        }
        runtime.owner = Some(WorkerRuntimeOwner {
            run: run.to_owned(),
            leaf: leaf.to_owned(),
        });
        runtime.check_owner(common, run, leaf)?;
        let name = format!("{leaf}.runtime");
        if read_scope_entry(&scope_fd, &name)?.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "previous worker runtime has not been collected",
            ));
        }
        write_scope_entry(common, run, leaf, "runtime", &runtime)?;
        match runtime.create() {
            Ok(()) => {
                write_scope_entry(common, run, leaf, "runtime", &runtime)?;
                Ok(Some(runtime))
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                unlink_scope_entry(&scope_fd, &name)?;
                fsync(&scope_fd)?;
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    fn check_owner(&self, common: &Path, run: &str, leaf: &str) -> io::Result<()> {
        if self
            .owner
            .as_ref()
            .is_some_and(|owner| owner.run != run || owner.leaf != leaf)
        {
            return Err(io::Error::other(
                "worker runtime belongs to a different scope leaf",
            ));
        }
        let expected = worker_runtime_parent(common, run);
        let matches_run_parent = self.parent == fs::canonicalize(&expected).unwrap_or(expected);
        let matches = if let Some(task_leaf) = leaf.strip_prefix("task-") {
            let (task, attempt) = task_leaf
                .rsplit_once('-')
                .filter(|(task, attempt)| {
                    !task.is_empty() && attempt.parse::<u64>().is_ok_and(|n| n > 0)
                })
                .ok_or_else(|| io::Error::other("invalid managed worker runtime leaf"))?;
            let allocation = self.parent.parent().and_then(Path::file_name);
            matches_run_parent
                || (self.parent.ends_with("scratch")
                    && [
                        format!("task-{run}-{task}-g1"),
                        format!("task-{run}-{task}-g{attempt}"),
                    ]
                    .iter()
                    .any(|name| allocation == Some(std::ffi::OsStr::new(name))))
        } else {
            matches_run_parent
        };
        if !matches {
            return Err(io::Error::other(
                "worker runtime parent is outside its run allocation",
            ));
        }
        Ok(())
    }

    fn plan(parent: &Path) -> io::Result<Option<Self>> {
        if seams::disabled("worker_env") {
            return Ok(None);
        }
        if !fs::symlink_metadata(parent)?.is_dir() {
            return Err(io::Error::other("worker runtime parent is not a directory"));
        }
        let parent = fs::canonicalize(parent)?;
        let fd = open(&parent, dir_nofollow_flags(), Mode::empty())?;
        let fd = File::from(fd);
        let st = fd.metadata()?;
        if st.uid() != rustix::process::geteuid().as_raw() || st.mode() & 0o022 != 0 {
            return Err(io::Error::other(
                "worker runtime parent is not owned by this user",
            ));
        }
        let runtime = Self {
            owner: None,
            parent,
            parent_id: (st.dev(), st.ino()),
            token: start::nonce()?,
            identity: None,
        };
        match rustix::fs::statat(&fd, runtime.name(), AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => Ok(Some(runtime)),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "worker runtime reservation is already occupied",
            )),
            Err(e) => Err(e.into()),
        }
    }

    fn open_parent(&self) -> io::Result<OwnedFd> {
        if !self.parent.is_absolute()
            || self.token.len() != 32
            || !self.token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(io::Error::other("invalid worker runtime reservation"));
        }
        let fd = open(&self.parent, dir_nofollow_flags(), Mode::empty())?;
        let st = File::from(fd.try_clone()?).metadata()?;
        if self.parent_id != (st.dev(), st.ino())
            || st.uid() != rustix::process::geteuid().as_raw()
            || st.mode() & 0o022 != 0
        {
            return Err(io::Error::other("worker runtime parent changed"));
        }
        Ok(fd)
    }

    fn name(&self) -> String {
        format!("runtime-{}", self.token)
    }

    pub(crate) fn alias(&self) -> PathBuf {
        Path::new("/tmp").join(format!("af-{}", self.token))
    }

    fn create(&mut self) -> io::Result<()> {
        let parent = self.open_parent()?;
        let name = self.name();
        mkdirat(&parent, &name, Mode::from_raw_mode(0o700))?;
        let fd = openat(&parent, &name, dir_nofollow_flags(), Mode::empty())?;
        rustix::fs::fchmod(&fd, Mode::from_raw_mode(0o700))?;
        let st = File::from(fd).metadata()?;
        self.identity = Some((st.dev(), st.ino()));
        fsync(&parent)?;
        Ok(())
    }

    pub(crate) fn publish_alias(&self) -> io::Result<()> {
        if self.identity.is_none() {
            return Err(io::Error::other("worker runtime has no directory identity"));
        }
        let alias = self.alias();
        std::os::unix::fs::symlink(self.parent.join(self.name()), alias)
    }

    fn cleanup_alias(&self) -> io::Result<()> {
        let alias = self.alias();
        let initial = ignore_missing(fs::symlink_metadata(&alias))?;
        if let Some(initial) = initial
            && initial.is_symlink()
            && initial.uid() == rustix::process::geteuid().as_raw()
        {
            let target = match fs::read_link(&alias) {
                Err(e) if e.kind() == io::ErrorKind::InvalidInput => None,
                result => ignore_missing(result)?,
            };
            if target.as_ref() == Some(&self.parent.join(self.name()))
                && let Some(current) = ignore_missing(fs::symlink_metadata(&alias))?
                && current.is_symlink()
                && current.uid() == initial.uid()
                && (current.dev(), current.ino()) == (initial.dev(), initial.ino())
            {
                ignore_missing(fs::remove_file(&alias))?;
            }
        }
        let tmp = open(
            "/tmp",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        fsync(tmp)?;
        Ok(())
    }

    fn cleanup(&self) -> io::Result<()> {
        let opened = self.open_parent();
        if let Err(e) = &opened
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(io::Error::new(e.kind(), e.to_string()));
        }
        if self.identity.is_some() {
            self.cleanup_alias()?;
        }
        let Ok(parent) = opened else {
            return Ok(());
        };
        let name = self.name();
        let fd = match openat(&parent, &name, dir_nofollow_flags(), Mode::empty()) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT | rustix::io::Errno::NOTDIR | rustix::io::Errno::LOOP) => {
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        let fd = File::from(fd);
        let st = fd.metadata()?;
        if st.uid() != rustix::process::geteuid().as_raw() {
            return Ok(());
        }
        match self.identity {
            Some(id) if id == (st.dev(), st.ino()) => {
                self.remove_runtime_tree(&parent, &name, &fd)?
            }
            Some(_) => return Ok(()),
            None if self.owner.is_some() && st.mode() & 0o777 == 0o700 => {
                ignore_missing(unlinkat(&parent, &name, AtFlags::REMOVEDIR).map_err(Into::into))?;
            }
            None => {
                return Err(io::Error::other(
                    "unpublished worker runtime directory lacks a matching reservation",
                ));
            }
        }
        fsync(&parent)?;
        Ok(())
    }

    fn remove_runtime_tree(&self, parent: &OwnedFd, name: &str, dir: &File) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        let path = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        #[cfg(not(target_os = "linux"))]
        let path = self.parent.join(name);
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            if let Some(kind) = ignore_missing(entry.file_type())? {
                let remove = if kind.is_dir() {
                    fs::remove_dir_all(entry.path())
                } else {
                    fs::remove_file(entry.path())
                };
                ignore_missing(remove)?;
            }
        }
        let current = match openat(parent, name, dir_nofollow_flags(), Mode::empty()) {
            Ok(fd) => File::from(fd).metadata()?,
            Err(rustix::io::Errno::NOENT | rustix::io::Errno::NOTDIR | rustix::io::Errno::LOOP) => {
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        let owned = dir.metadata()?;
        if (current.dev(), current.ino()) == (owned.dev(), owned.ino()) {
            ignore_missing(unlinkat(parent, name, AtFlags::REMOVEDIR).map_err(Into::into))?;
        }
        Ok(())
    }
}

fn ignore_missing<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn worker_path(scope_json: &ScopeJson) -> String {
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
        if base_path.is_empty() {
            prefix.into_owned()
        } else {
            format!("{prefix}:{base_path}")
        }
    } else {
        base_path
    }
}

pub(crate) fn finish_child_outcome(stdio: StdioMode, outcome: &af_sandbox::Outcome) -> Outcome {
    if stdio == StdioMode::Pipe {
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

pub(crate) fn strip_test_seams_env(cmd: &mut Command) {
    #[cfg(feature = "test-seams")]
    let _ = cmd;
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
}

/// Build the child `Command` with CONTRACTS.md §5.4 environment rules.
fn build_worker_command(
    argv: &[String],
    verified_exec: Option<&crate::tools::VerifiedExecutable>,
    child_cwd: Option<&Path>,
    run: &str,
    leaf_name: &str,
    scope_json: &ScopeJson,
) -> Command {
    let mut cmd = if let Some(verified) = verified_exec {
        af_sandbox::supervise::command_from_verified_fd(
            &verified.fd,
            &verified.path,
            verified.is_shebang,
        )
    } else {
        Command::new(&argv[0])
    };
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
    let path = worker_path(scope_json);
    if !path.is_empty() {
        cmd.env("PATH", path);
    }

    cmd.env("AF_RUN", run);
    cmd.env("AF_SCOPE_LEAF", leaf_name);
    strip_test_seams_env(&mut cmd);

    cmd
}

// --- Read-only helpers for `af doctor` (CONTRACTS.md §3.10) --------------------------------

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemdOomdSnapshot {
    pub user_service_policy: Option<String>,
    pub root_slice_policy: Option<String>,
    pub user_service_oom_group: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemdOomdAssessment {
    pub user_service_policy: Option<String>,
    pub root_slice_policy: Option<String>,
    pub user_service_oom_group: Option<bool>,
    pub drift: bool,
    pub oom_group_risk: bool,
}

impl SystemdOomdAssessment {
    pub fn has_data(&self) -> bool {
        self.user_service_policy.is_some()
            || self.root_slice_policy.is_some()
            || self.user_service_oom_group.is_some()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "user_service_policy": self.user_service_policy,
            "root_slice_policy": self.root_slice_policy,
            "user_service_oom_group": self.user_service_oom_group,
            "drift": self.drift,
            "oom_group_risk": self.oom_group_risk,
        })
    }

    pub fn warning_message(&self) -> Option<String> {
        let mut parts = Vec::new();
        if self.drift {
            parts.push(format!(
                "systemd-oomd policy drift (systemd#43174): user@<uid>.service ManagedOOMMemoryPressure={} while user -.slice is {}; memory pressure or daemon-reload can kill the entire user manager and delegated afdesk-root.service tree",
                self.user_service_policy.as_deref().unwrap_or("unknown"),
                self.root_slice_policy.as_deref().unwrap_or("unset"),
            ));
        }
        if self.oom_group_risk {
            parts.push(
                "user@<uid>.service has memory.oom.group=1; kernel OOM can terminate the entire user manager and all active runs"
                    .to_owned(),
            );
        }
        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DelegateOomdReport {
    pub assessment: SystemdOomdAssessment,
    pub policy_preserved: bool,
    pub before_root_slice_policy: Option<String>,
    pub warning: Option<String>,
}

#[cfg(any(target_os = "linux", test))]
impl DelegateOomdReport {
    pub fn to_json(&self) -> Value {
        let mut obj = self.assessment.to_json();
        if let Some(map) = obj.as_object_mut() {
            map.insert("policy_preserved".to_owned(), json!(self.policy_preserved));
            if !self.policy_preserved {
                map.insert(
                    "before_root_slice_policy".to_owned(),
                    json!(self.before_root_slice_policy),
                );
            }
            if let Some(warning) = &self.warning {
                map.insert("warning".to_owned(), json!(warning));
            }
        }
        obj
    }
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_systemctl_property_value(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let value = line
        .strip_prefix("ManagedOOMMemoryPressure=")
        .unwrap_or(line)
        .trim()
        .to_ascii_lowercase();
    (!value.is_empty()).then_some(value)
}

#[cfg(any(target_os = "linux", test))]
pub fn parse_oom_group_value(raw: &str) -> Option<bool> {
    match raw.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

#[cfg(any(target_os = "linux", test))]
pub fn assess_systemd_oomd(snapshot: &SystemdOomdSnapshot) -> SystemdOomdAssessment {
    let drift = snapshot.user_service_policy.as_deref() == Some("kill")
        && snapshot.root_slice_policy.as_deref() == Some("auto");
    let oom_group_risk = snapshot.user_service_oom_group == Some(true);
    SystemdOomdAssessment {
        user_service_policy: snapshot.user_service_policy.clone(),
        root_slice_policy: snapshot.root_slice_policy.clone(),
        user_service_oom_group: snapshot.user_service_oom_group,
        drift,
        oom_group_risk,
    }
}

#[cfg(any(target_os = "linux", test))]
pub fn evaluate_delegate_oomd_transition(
    before: &SystemdOomdSnapshot,
    after: &SystemdOomdSnapshot,
) -> DelegateOomdReport {
    let assessment = assess_systemd_oomd(after);
    let policy_preserved =
        before.root_slice_policy.is_none() || before.root_slice_policy == after.root_slice_policy;
    let mut parts = Vec::new();
    if !policy_preserved {
        parts.push(format!(
            "systemctl --user daemon-reload changed -.slice ManagedOOMMemoryPressure from {} to {}",
            before.root_slice_policy.as_deref().unwrap_or("unset"),
            after.root_slice_policy.as_deref().unwrap_or("unset"),
        ));
    }
    if let Some(msg) = assessment.warning_message() {
        parts.push(msg);
    }
    let warning = (!parts.is_empty()).then(|| parts.join("; "));
    DelegateOomdReport {
        assessment,
        policy_preserved,
        before_root_slice_policy: before.root_slice_policy.clone(),
        warning,
    }
}

#[cfg(target_os = "linux")]
fn query_systemctl_oom_pressure(user_instance: bool, unit: &str) -> Option<String> {
    let mut cmd = Command::new("systemctl");
    if user_instance {
        cmd.arg("--user");
        crate::control::apply_xdg_runtime_fallback(&mut cmd);
    }
    cmd.args([
        "show",
        "-p",
        "ManagedOOMMemoryPressure",
        "--value",
        "--",
        unit,
    ])
    .stdin(std::process::Stdio::null());
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = std::str::from_utf8(&out.stdout).ok()?;
    parse_systemctl_property_value(text)
}

#[cfg(target_os = "linux")]
fn read_systemd_oomd_snapshot() -> SystemdOomdSnapshot {
    let uid = rustix::process::geteuid().as_raw();
    let user_unit = format!("user@{uid}.service");
    let user_service_policy = query_systemctl_oom_pressure(false, &user_unit);
    let root_slice_policy = query_systemctl_oom_pressure(true, "-.slice");
    let user_service_oom_group = af_sandbox::cgroup::cgroup2_mount_point()
        .ok()
        .and_then(|mount| {
            let rel = af_sandbox::cgroup::systemd_user_manager_path();
            let trimmed = rel.strip_prefix("/").unwrap_or(&rel);
            fs::read_to_string(mount.join(trimmed).join("memory.oom.group")).ok()
        })
        .and_then(|raw| parse_oom_group_value(&raw));
    SystemdOomdSnapshot {
        user_service_policy,
        root_slice_policy,
        user_service_oom_group,
    }
}

pub fn probe_systemd_oomd() -> Option<SystemdOomdAssessment> {
    #[cfg(target_os = "linux")]
    {
        let assessment = assess_systemd_oomd(&read_systemd_oomd_snapshot());
        assessment.has_data().then_some(assessment)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn attach_systemd_oomd(mut report: Value, oomd: Option<&SystemdOomdAssessment>) -> Value {
    if let Some(oomd) = oomd
        && oomd.has_data()
    {
        report["systemd_oomd"] = oomd.to_json();
    }
    report
}

/// Build the `scope` object for `af doctor` (strictly read-only, deterministic).
pub fn doctor_scope_json(leader: &Path, common: &Path, cwd: &Path) -> Value {
    let lock_evidence = crate::control::lock_evidence_readable();
    let systemd_oomd = probe_systemd_oomd();
    #[cfg(target_os = "linux")]
    let landlock_ok = matches!(
        af_sandbox::landlock::probe(),
        af_sandbox::Backend::Landlock { .. }
    );
    #[cfg(not(target_os = "linux"))]
    let landlock_ok = false;
    let containment = if landlock_ok { "landlock" } else { "none" };

    // If cwd is inside a run's checkout, read that run's pinned `<run_dir>/scope.json` first.
    // Surface read/parse errors explicitly instead of silently falling back to template (#130 #12).
    let views = runsel::all(leader, common);
    let mut run_scope_err: Option<String> = None;
    let pinned_sj = if let Some(v) = runsel::by_checkout(&views, cwd) {
        match read_run_scope_json(common, &v.run) {
            Ok(opt) => opt,
            Err(e) => {
                run_scope_err = Some(format!("run {} scope.json: {e}", v.run));
                None
            }
        }
    } else {
        None
    };
    if let Some(err) = run_scope_err {
        return attach_systemd_oomd(
            json!({
                "grade": "none",
                "root": Value::Null,
                "can_freeze": false,
                "can_kill": false,
                "lock_evidence": lock_evidence,
                "containment": containment,
                "error": err,
            }),
            systemd_oomd.as_ref(),
        );
    }
    let sj = pinned_sj.or_else(|| {
        let state = crate::registry::project_state_root(common).ok()?;
        read_scope_json(&state).ok().flatten()
    });

    match sj {
        Some(sj) => {
            #[cfg(target_os = "macos")]
            if sj.grade == GRADE_D {
                return attach_systemd_oomd(
                    json!({
                        "grade": GRADE_D,
                        "guarantee": "best_effort",
                        "root": sj.root,
                        "can_freeze": false,
                        "can_kill": false,
                        "lock_evidence": false,
                        "containment": "none",
                    }),
                    systemd_oomd.as_ref(),
                );
            }
            if sj.grade == GRADE_C {
                return attach_systemd_oomd(
                    json!({
                        "grade": GRADE_C,
                        "root": sj.root,
                        "can_freeze": false,
                        "can_kill": false,
                        "lock_evidence": lock_evidence,
                        "containment": containment,
                        "guarantee": "best_effort",
                    }),
                    systemd_oomd.as_ref(),
                );
            }
            #[cfg(target_os = "linux")]
            let error = Root::inspect_grade_a_root(&sj)
                .err()
                .map(|err| err.to_string());
            #[cfg(not(target_os = "linux"))]
            let error = Some("Grade A requires Linux cgroup v2".to_owned());
            let available = error.is_none();
            let mut report = json!({
                "grade": if available && lock_evidence && landlock_ok { GRADE_A } else { "none" },
                "root": sj.root,
                "can_freeze": available,
                "can_kill": available,
                "lock_evidence": lock_evidence,
                "containment": containment,
            });
            if let Some(error) = error {
                report["error"] = json!(error);
            }
            attach_systemd_oomd(report, systemd_oomd.as_ref())
        }
        None => attach_systemd_oomd(
            json!({
                "grade": "none",
                "root": Value::Null,
                "can_freeze": false,
                "can_kill": false,
                "lock_evidence": lock_evidence,
                "containment": containment,
            }),
            systemd_oomd.as_ref(),
        ),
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

/// Read-only scan of runs in `common` that still have pending abort/cleanup work,
/// including ledger I/O failures and leftover cgroup scopes (`#108` M17).
pub fn pending_cleanup_entries(leader: &Path, common: &Path) -> Vec<Value> {
    let run_ids = match runsel::directory_ids(common) {
        Ok(run_ids) => run_ids,
        Err(e) => return vec![runsel::directory_error(e)],
    };

    let mut out = Vec::new();
    for run_id in run_ids {
        let Ok(dir) = RunDir::open(common, &run_id) else {
            continue;
        };
        let mut pending: Vec<String> = Vec::new();
        match dir.read_abort_intent().map(|intent| intent.is_some()) {
            Ok(false) => {
                if !has_stale_intent_tmp(common, &run_id) {
                    continue;
                }
                pending.push("intent_durability".to_owned());
            }
            Ok(true) => {
                if has_stale_intent_tmp(common, &run_id) {
                    pending.push("intent_durability".to_owned());
                }
            }
            Err(_) => {
                pending.push("intent_durability".to_owned());
            }
        }
        let records = match dir.read_ledger_quiet() {
            Ok(bytes) => {
                let read = af_core::read(&bytes, &run_id);
                if intent_pending_checked(&dir, &read.ledger.records).unwrap_or(true) {
                    pending.push("promote".to_owned());
                }
                read.ledger.records
            }
            Err(_) => {
                pending.push("ledger_unreadable".to_owned());
                Vec::new()
            }
        };
        if !matches!(claim::exists_checked(leader, &run_id), Ok(false)) {
            pending.push("claim".to_owned());
        }
        if has_any_receipt(common, &run_id).unwrap_or(true) {
            pending.push("receipt".to_owned());
        }
        let scope_lookup = lookup_run_scope(common, &run_id);
        let pinned_state_root = scope_lookup.pinned_state_root();
        let verify_pending = if matches!(scope_lookup, RunScopeLookup::Error(_)) {
            false
        } else if matches!(scope_lookup, RunScopeLookup::Unscoped) && records.is_empty() {
            has_residual_cache(common, &run_id, pinned_state_root)
        } else {
            has_residual_verify_or_cache(common, &run_id, pinned_state_root, &records)
        };
        if verify_pending {
            pending.push("verify_dir".to_owned());
        }
        if !matches!(crate::journal::exists_checked(common, &run_id), Ok(false)) {
            pending.push("start_journal".to_owned());
        }
        match scope_lookup {
            RunScopeLookup::Active { scope: sc, .. } => {
                let d_mode = run_is_grade_d(common, &run_id);
                if scope_populated_for_run(common, &run_id, &sc).unwrap_or(true) {
                    let mut pushed = false;
                    if let Ok(leaves) = scope_leaves_for_run_ro(common, &run_id, &sc) {
                        for leaf in leaves {
                            if leaf_populated_for_run(common, &run_id, &leaf).unwrap_or(true) {
                                pending.push(format!("leaf:{}", leaf.name()));
                                pushed = true;
                            }
                        }
                    }
                    if !pushed && !d_mode {
                        pending.push("rmdir".to_owned());
                    }
                } else if !d_mode {
                    pending.push("rmdir".to_owned());
                }
            }
            RunScopeLookup::Error(_) => {
                pending.push("rmdir".to_owned());
            }
            RunScopeLookup::ActiveGradeC { .. } => {
                let wt_opt = find_run_worktree_path(common, &run_id);
                if let Ok(receipts) = list_grade_c_receipts_checked(common, &run_id) {
                    for (lname, r) in receipts {
                        if grade_c_leaf_has_members(common, &run_id, wt_opt.as_deref(), &r) {
                            pending.push(format!("leaf:{lname}"));
                        }
                    }
                }
            }
            RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => {}
        }
        if !pending.is_empty() {
            let mut recovery: Vec<&str> = Vec::new();
            if has_live_supervisor(common, &run_id) {
                recovery.push("supervisor");
            }
            recovery.push("next_af_call");
            out.push(json!({
                "run": run_id,
                "pending": pending,
                "recovery": recovery,
            }));
        }
    }
    out
}

// --- K4: Control Leaf, Per-Child Leaf Execution & Abandoned Leaf Sweep (CONTRACTS.md §5.2, §6.1) ---

fn map_run_lock_err(run: &str, e: io::Error) -> (String, u8) {
    if e.kind() == io::ErrorKind::Interrupted {
        ("interrupted; nothing was recorded".into(), 130)
    } else if e.kind() == io::ErrorKind::TimedOut {
        (format!("busy: timed out waiting for run {run} lock"), 3)
    } else {
        (format!("run lock: {e}"), 1)
    }
}

fn lock_run_bounded_inner(
    dir: &RunDir,
    run: &str,
    check_interrupted: bool,
) -> Result<crate::store::RunLock, (String, u8)> {
    if check_interrupted && af_sandbox::interrupted() {
        return Err(("interrupted; nothing was recorded".into(), 130));
    }
    let timeout = seams::lock_deadline(Duration::from_secs(60));
    let locked = if check_interrupted {
        dir.lock_timeout_with_stale_or_frozen(timeout)
    } else {
        dir.lock_timeout_with_stale_or_frozen_ignoring_interrupt(timeout)
    };
    locked.map_err(|e| map_run_lock_err(run, e))
}

pub(crate) fn lock_run_bounded(
    dir: &RunDir,
    run: &str,
) -> Result<crate::store::RunLock, (String, u8)> {
    lock_run_bounded_inner(dir, run, true)
}

pub(crate) fn lock_run_bounded_ignoring_interrupt(
    dir: &RunDir,
    run: &str,
) -> Result<crate::store::RunLock, (String, u8)> {
    lock_run_bounded_inner(dir, run, false)
}

/// Acquire non-gate `run.lock` with CONTRACTS.md §6.5 & §12's 60s ceiling (`busy`, exit 3)
/// across ALL operational runs (scoped and unscoped alike), using kernel-blocking `flock` slices
/// so `/proc/locks` waiter chains remain observable while remaining bounded (`#51` B3, `#53` B1).
pub(crate) fn acquire_run_lock(
    dir: &RunDir,
    run: &str,
) -> Result<crate::store::RunLock, (String, u8)> {
    lock_run_bounded(dir, run)
}

/// Remove a directory tree rooted at `parent_fd / child` strictly using `openat(O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)`
/// and `unlinkat`, NEVER traversing through any symlink at `child` or any descendant (`#165` B3, `#166` #3).
fn remove_dirfd_entry_nofollow(
    parent_fd: &rustix::fd::OwnedFd,
    name: &std::ffi::CStr,
    deadline: Option<Instant>,
) -> io::Result<()> {
    check_cleanup_deadline(deadline)?;
    use rustix::fs::{AtFlags, Dir, unlinkat};

    let st = match rustix::fs::statat(parent_fd, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if !FileType::from_raw_mode(st.st_mode).is_dir() {
        check_cleanup_deadline(deadline)?;
        return match unlinkat(parent_fd, name, AtFlags::empty()) {
            Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(()),
            Err(e) => Err(e.into()),
        };
    }
    let dir_fd = match openat(
        parent_fd,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let dup_fd = rustix::io::fcntl_dupfd_cloexec(&dir_fd, 0).map_err(io::Error::from)?;
    let mut entries = Vec::new();
    let mut dir = Dir::read_from(&dup_fd).map_err(io::Error::from)?;
    for entry in dir.by_ref() {
        check_cleanup_deadline(deadline)?;
        let entry = entry.map_err(io::Error::from)?;
        let cname = entry.file_name();
        if cname.to_bytes() == b"." || cname.to_bytes() == b".." {
            continue;
        }
        entries.push(cname.to_owned());
    }
    drop(dir);
    for child in entries {
        remove_dirfd_entry_nofollow(&dir_fd, &child, deadline)?;
    }
    drop(dir_fd);
    check_cleanup_deadline(deadline)?;
    match unlinkat(parent_fd, name, AtFlags::REMOVEDIR) {
        Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Traverse `components` from `base` using `O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC` at every step,
/// then remove `leaf_name` (refusing to traverse or delete if `leaf_name` itself is a symlink).
fn remove_dir_tree_from_fd(
    parent_fd: &OwnedFd,
    leaf_name: &str,
    deadline: Option<Instant>,
) -> io::Result<()> {
    check_cleanup_deadline(deadline)?;
    let c_leaf = std::ffi::CString::new(leaf_name)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul byte in path"))?;
    let st = match rustix::fs::statat(
        parent_fd,
        c_leaf.as_c_str(),
        rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Ok(st) => st,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if FileType::from_raw_mode(st.st_mode).is_symlink() {
        return Err(io::Error::other(format!(
            "refusing to remove symlinked directory {leaf_name}"
        )));
    }
    if FileType::from_raw_mode(st.st_mode).is_dir() {
        remove_dirfd_entry_nofollow(parent_fd, c_leaf.as_c_str(), deadline)
    } else {
        check_cleanup_deadline(deadline)?;
        match unlinkat(parent_fd, c_leaf.as_c_str(), AtFlags::empty()) {
            Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

fn open_base_dir_nofollow(base: &Path) -> rustix::io::Result<OwnedFd> {
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    if base.is_absolute() {
        let mut parts: Vec<&std::ffi::OsStr> = Vec::new();
        for comp in base.components() {
            match comp {
                std::path::Component::RootDir => {}
                std::path::Component::CurDir => {}
                std::path::Component::Normal(p) => parts.push(p),
                std::path::Component::ParentDir | std::path::Component::Prefix(_) => {
                    return Err(rustix::io::Errno::INVAL);
                }
            }
        }
        let Some(final_name) = parts.pop() else {
            return open(c"/", dir_flags, Mode::empty());
        };
        let mut parent = PathBuf::from("/");
        for part in parts {
            parent.push(part);
        }
        let pfd = open(
            &parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        return openat(&pfd, final_name, dir_flags, Mode::empty());
    }
    if let (Some(parent), Some(final_name)) = (base.parent(), base.file_name()) {
        if parent.as_os_str().is_empty() {
            return open(final_name, dir_flags, Mode::empty());
        }
        let pfd = open(
            parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        return openat(&pfd, final_name, dir_flags, Mode::empty());
    }
    open(base, dir_flags, Mode::empty())
}

pub(crate) fn remove_dir_tree_nofollow(
    base: &Path,
    components: &[&str],
    leaf_name: &str,
) -> io::Result<()> {
    remove_dir_tree_nofollow_until(base, components, leaf_name, None)
}

fn remove_dir_tree_nofollow_until(
    base: &Path,
    components: &[&str],
    leaf_name: &str,
    deadline: Option<Instant>,
) -> io::Result<()> {
    check_cleanup_deadline(deadline)?;
    let dir_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut cur = match open_base_dir_nofollow(base) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR) => {
            return Err(io::Error::other(format!(
                "refusing to follow symlinked base directory {}",
                base.display()
            )));
        }
        Err(e) => return Err(e.into()),
    };
    for comp in components {
        cur = match openat(&cur, *comp, dir_flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(()),
            Err(rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR) => {
                return Err(io::Error::other(format!(
                    "refusing to traverse replaced/non-directory path component {comp}"
                )));
            }
            Err(e) => return Err(e.into()),
        };
    }
    let c_leaf = std::ffi::CString::new(leaf_name)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul byte in path"))?;
    let st = match rustix::fs::statat(
        &cur,
        c_leaf.as_c_str(),
        rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Ok(st) => st,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if FileType::from_raw_mode(st.st_mode).is_symlink() {
        return Err(io::Error::other(format!(
            "refusing to remove symlinked directory {leaf_name}"
        )));
    }
    remove_dirfd_entry_nofollow(&cur, c_leaf.as_c_str(), deadline)
}

/// Result of strictly reading `<common>/agent-flow/runs/<run>/scope.json` without
/// following symlinks at any path component (`#152` B3/M4, CONTRACTS.md §4.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinnedStateRoot {
    /// Valid `scope.json` pins this exact `state_root`; callers MUST use ONLY this root.
    Pinned(PathBuf),
    /// No `scope.json` exists (unscoped run); callers may fall back to env `state_root()`.
    Unscoped,
    /// A path component was replaced (symlink/non-dir) or `scope.json` is corrupt/incomplete;
    /// callers MUST fail closed and NOT fall back to env `state_root()`.
    Invalid,
}

impl PinnedStateRoot {
    pub fn as_path(&self) -> Option<&Path> {
        match self {
            Self::Pinned(p) => Some(p.as_path()),
            Self::Unscoped | Self::Invalid => None,
        }
    }
}

/// Read `<common>/agent-flow/runs/<run>/scope.json` strictly read-only using component-wise
/// `openat(O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)` so a replaced `agent-flow`, `runs`, `<run>`,
/// or `scope.json` symlink is NEVER followed (`#152` B3/M4).
pub fn read_pinned_state_root_strict(common: &Path, run: &str) -> PinnedStateRoot {
    if seams::disabled("run_scope_pin") {
        return PinnedStateRoot::Unscoped;
    }
    match read_run_scope_json(common, run) {
        Ok(Some(ScopeJson {
            state_root: Some(root),
            ..
        })) => PinnedStateRoot::Pinned(root),
        Ok(None) => PinnedStateRoot::Unscoped,
        Ok(Some(_)) | Err(_) => PinnedStateRoot::Invalid,
    }
}

/// Symlink- and FIFO-safe reader for small regular metadata files (e.g. `ctl/owner`,
/// `ctl/reviewer-*`). Uses `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`, verifies `fstat().is_file()`,
/// and bounds reads to 4 KiB so a replaced symlink or FIFO can never hang under `run.lock`.
pub(crate) fn read_small_regular_file(path: &Path) -> Option<String> {
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let meta = fstat(&fd).ok()?;
    if !FileType::from_raw_mode(meta.st_mode).is_file() {
        return None;
    }
    let mut buf = Vec::new();
    File::from(fd).take(4096).read_to_end(&mut buf).ok()?;
    String::from_utf8(buf).ok()
}

/// Whether another live `control-*` supervisor receipt currently exists for `run`
/// (closes the Stage-3b window between `drop(lock)` and `own(&base)` without creating
/// any verify directory before `verify.unlocked`).
pub(crate) fn has_live_control_supervisor(
    common: &Path,
    run: &str,
    other_than_pid: Option<u32>,
) -> bool {
    let scope_dir = common
        .join("agent-flow")
        .join("runs")
        .join(run)
        .join("scope");
    let Ok(entries) = fs::read_dir(&scope_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(leaf) = name.strip_suffix(".json") else {
            continue;
        };
        if !leaf.starts_with("control-") {
            continue;
        }
        if let Ok(Some(receipt)) = read_receipt_checked(common, run, leaf)
            && Some(receipt.supervisor.pid) != other_than_pid
            && receipt_supervisor_alive(&receipt)
        {
            return true;
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn unescape_mountinfo_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let val =
                ((bytes[i + 1] - b'0') << 6) | ((bytes[i + 2] - b'0') << 3) | (bytes[i + 3] - b'0');
            out.push(val);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(target_os = "linux")]
fn current_cgroup_procs_path(root_path: &Path) -> Option<PathBuf> {
    let proc_cg = fs::read_to_string("/proc/self/cgroup").ok()?;
    let rel = proc_cg
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .map(str::trim)?;
    let mountinfo = fs::read_to_string("/proc/self/mountinfo").ok()?;
    let mut best_mount: Option<(usize, String, PathBuf)> = None;
    for line in mountinfo.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let mut rfields = right.split_whitespace();
        if rfields.next() != Some("cgroup2") {
            continue;
        }
        let lfields: Vec<&str> = left.split_whitespace().collect();
        if lfields.len() < 5 {
            continue;
        }
        let mnt_root = unescape_mountinfo_path(lfields[3]);
        let mnt_point = PathBuf::from(unescape_mountinfo_path(lfields[4]));
        if root_path.starts_with(&mnt_point) {
            let depth = mnt_point.as_os_str().len();
            if best_mount.as_ref().is_none_or(|(d, _, _)| depth > *d) {
                best_mount = Some((depth, mnt_root, mnt_point));
            }
        }
    }
    if let Some((_, mnt_root, mnt_point)) = best_mount {
        let suffix = if mnt_root == "/" {
            rel.trim_start_matches('/')
        } else {
            rel.strip_prefix(&mnt_root)?.trim_start_matches('/')
        };
        let candidate = if suffix.is_empty() {
            mnt_point.join("cgroup.procs")
        } else {
            mnt_point.join(suffix).join("cgroup.procs")
        };
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn write_self_to_cgroup_procs(procs_path: &Path) -> io::Result<()> {
    let fd = open(
        procs_path,
        OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let mut file = File::from(fd);
    file.write_all(b"0")
}

/// Remove a leaf strictly confirming `Ok(true)` (removed) or `Err(NotFound)` (already gone).
/// Never treats `Ok(false)` (`EBUSY` / `ENOTEMPTY` / inode mismatch) as success!
/// Record a Stage-3b verify job reservation (`job_seq` + `sha` + `stacks`) inside this
/// process's `control-<pid>.json` receipt under `run.lock` so concurrent scoped `af continue`
/// callers see both the reserved `job_seq` and busy stacks BEFORE any verify directory is
/// created after `verify.unlocked` (`#163` B1, `#165` B1).
pub(crate) fn record_control_verify_reservation(
    common: &Path,
    run: &str,
    _lock: &RunLock,
    job_seq: u64,
    sha: &str,
    stacks: &[String],
) -> io::Result<()> {
    let leaf_name = format!("control-{}", std::process::id());
    if let Ok(Some(mut receipt)) = read_receipt_checked(common, run, &leaf_name) {
        receipt.attempt = job_seq;
        receipt.task = format!("{sha}:{}", stacks.join(","));
        write_receipt(common, run, &receipt)?;
    }
    Ok(())
}

/// Read live Stage-3b verify reservations from `control-*.json` receipts:
/// returns `(max_reserved_job_seq, Vec<(sha, stacks, created_unix_secs)>)`.
pub(crate) fn live_control_verify_reservations(
    common: &Path,
    run: &str,
    exclude_pid: Option<u32>,
) -> (u64, Vec<(String, Vec<String>, u64)>) {
    let mut max_seq = 0u64;
    let mut jobs = Vec::new();
    let scope_dir = common
        .join("agent-flow")
        .join("runs")
        .join(run)
        .join("scope");
    let Ok(entries) = fs::read_dir(&scope_dir) else {
        return (0, jobs);
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(leaf) = name.strip_suffix(".json") else {
            continue;
        };
        if !leaf.starts_with("control-") {
            continue;
        }
        let Ok(Some(receipt)) = read_receipt_checked(common, run, leaf) else {
            continue;
        };
        if receipt.role != "control" || !receipt_supervisor_alive(&receipt) {
            continue;
        }
        max_seq = max_seq.max(receipt.attempt);
        if exclude_pid == Some(receipt.supervisor.pid) {
            continue;
        }
        if let Some((sha, stack_csv)) = receipt.task.split_once(':')
            && !sha.is_empty()
            && !stack_csv.is_empty()
        {
            let stacks = stack_csv
                .split(',')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            if !stacks.is_empty() {
                jobs.push((sha.to_owned(), stacks, receipt.created));
            }
        }
    }
    (max_seq, jobs)
}

pub(crate) fn remove_leaf_strict(leaf: &Leaf) -> bool {
    match leaf.remove() {
        Ok(true) => true,
        Ok(false) => false,
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

fn remove_unaborted_leaf(dir: &RunDir, leaf: &Leaf, deadline: Instant) -> bool {
    matches!(
        without_abort_intent(dir, deadline, || Ok(remove_leaf_strict(leaf))),
        Ok(Some(true))
    )
}

/// RAII guard for an outside `af` process that joined `control-<pid>` (CONTRACTS.md §5.2).
/// On drop (normal exit, refusal, or interrupt), migrates back to the original cgroup,
/// acquires `run.lock` (unless already held), confirms `leaf.remove() == Ok(true)`, and
/// ONLY THEN removes `control-<pid>.json` receipt.
pub struct ControlLeafGuard {
    leader: PathBuf,
    common: PathBuf,
    run: String,
    leaf_name: String,
    leaf: Option<Leaf>,
    #[cfg(target_os = "linux")]
    orig_cgroup_procs: Option<PathBuf>,
    #[cfg(target_os = "linux")]
    keeper_cgroup_procs: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    joined: Option<principal::JoinedControl>,
    receipt_written: bool,
    takeover_on_drop: Arc<AtomicBool>,
}

impl ControlLeafGuard {
    fn leave_and_cleanup_inner(&mut self, lock_held: bool) {
        let leaf_opt = self.leaf.take();
        if leaf_opt.is_none() && !self.receipt_written {
            return;
        }
        let migrated = if leaf_opt.is_some() {
            #[cfg(target_os = "linux")]
            let ok = self
                .orig_cgroup_procs
                .as_deref()
                .is_some_and(|p| write_self_to_cgroup_procs(p).is_ok())
                || self
                    .keeper_cgroup_procs
                    .as_deref()
                    .is_some_and(|p| write_self_to_cgroup_procs(p).is_ok());
            #[cfg(not(target_os = "linux"))]
            let ok = true;
            ok
        } else {
            true
        };

        if !migrated {
            // Still inside `control-<pid>`: cannot rmdir ourselves; keep receipt intact
            // so reconcile/next call can observe and clean up after process exit.
            return;
        }

        let interrupted = af_sandbox::interrupted();
        let lock_budget = if interrupted {
            Duration::from_millis(150)
        } else {
            Duration::from_millis(500)
        };
        let rmdir_budget = if interrupted {
            Duration::from_millis(150)
        } else {
            Duration::from_millis(500)
        };

        let dir = RunDir::open(&self.common, &self.run).ok();
        let cleanup_lock = if lock_held {
            None
        } else {
            dir.as_ref()
                .and_then(|dir| dir.lock_timeout(lock_budget).ok())
        };

        if let Some(dir) = dir.as_ref().filter(|_| lock_held || cleanup_lock.is_some()) {
            let removed = match leaf_opt {
                Some(leaf) => {
                    let deadline = Instant::now() + rmdir_budget;
                    loop {
                        match without_abort_intent(dir, deadline, || Ok(remove_leaf_strict(&leaf)))
                        {
                            Ok(Some(true)) => break true,
                            Ok(None) => {
                                self.takeover_on_drop.store(true, Ordering::Release);
                                break false;
                            }
                            Ok(Some(false)) if Instant::now() < deadline => {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            _ => break false,
                        }
                    }
                }
                None => true,
            };
            if removed && self.receipt_written {
                let _ = remove_receipt_checked(&self.common, &self.run, &self.leaf_name);
                self.receipt_written = false;
            }
        }
        drop(cleanup_lock);

        // STRICTLY AFTER migrating back outside `control-<pid>` and dropping `run.lock`:
        // even if `cleanup_lock` contended, hand off takeover unless interrupted (#163 m1, #165 M5).
        if !lock_held
            && !af_sandbox::interrupted()
            && self.takeover_on_drop.load(Ordering::Acquire)
            && !principal::is_in_scope(Some(&self.common), Some(&self.run))
        {
            let _ = drive_intent_takeover(&self.leader, &self.common, &self.run, false);
        }
    }

    /// Leave and clean up `control-<pid>` while caller already holds `run.lock`.
    pub fn leave_and_cleanup_locked(&mut self) {
        self.leave_and_cleanup_inner(true);
    }
}

impl Drop for ControlLeafGuard {
    fn drop(&mut self) {
        self.leave_and_cleanup_inner(false);
    }
}

/// Scope execution context for `verify` and `review` (CONTRACTS.md §4.3(3), §5.2).
pub enum WorkScopeContext {
    /// Legacy run without `<run_dir>/scope.json`: preserve exact baseline behavior.
    Unscoped,
    /// Caller is inside a worker/task/role/start leaf: NEVER open or write cgroup files,
    /// NEVER call `become_subreaper` or adopted-child kills, signal strictly `-pgid` only.
    InWorkerLeaf { scope_env: Vec<(String, String)> },
    PerInvocation {
        resolved: Box<ResolvedScope>,
        in_worker_leaf: bool,
        in_control_leaf: bool,
        takeover_on_drop: Option<Arc<AtomicBool>>,
        _control_guard: Option<Box<ControlLeafGuard>>,
    },
}

struct ControlScopeTarget<'a> {
    dir: &'a RunDir,
    leader: &'a Path,
    common: &'a Path,
    run: &'a str,
}

#[cfg(target_os = "linux")]
fn worker_launch_scope_env(common: &Path, run: &str) -> Option<Vec<(String, String)>> {
    use af_sandbox::supervise::proc_stat_of;

    let leaf = std::env::var("AF_SCOPE_LEAF").ok()?;
    if std::env::var("AF_RUN").ok()?.as_str() != run {
        return None;
    }
    let receipt = read_receipt_checked(common, run, &leaf).ok()??;
    let child = receipt.child?;
    let boot_id = grade_c_boot_id().ok()?;
    if receipt.state != "admitted"
        || !grade_c_receipt_is_current(&receipt, &boot_id)
        || receipt.origin.as_deref() != std::env::var("AF_SCOPE_ORIGIN").ok().as_deref()
    {
        return None;
    }
    let mut process = proc_stat_of(std::process::id())?;
    for _ in 0..64 {
        if process.pid == child.pid && process.start_time == child.start_time {
            let mut env = vec![
                ("AF_RUN".into(), receipt.run),
                ("AF_SCOPE_LEAF".into(), receipt.leaf),
            ];
            if let Some(origin) = receipt.origin {
                env.push(("AF_SCOPE_ORIGIN".into(), origin));
            }
            return Some(env);
        }
        if process.ppid <= 1 || process.ppid == process.pid {
            break;
        }
        let parent = proc_stat_of(process.ppid)?;
        if parent.start_time > process.start_time {
            break;
        }
        process = parent;
    }
    None
}

fn worker_leaf_scope_env(common: &Path, run: &str) -> Vec<(String, String)> {
    #[cfg(target_os = "linux")]
    {
        if matches!(
            lookup_run_scope(common, run),
            RunScopeLookup::ActiveGradeC { .. }
        ) {
            return worker_launch_scope_env(common, run).unwrap_or_default();
        }
        if let Ok(Some(path)) = crate::control::self_cgroup_v2_path_opt()
            && let Some(leaf) = path.rsplit('/').next()
            && std::env::var("AF_SCOPE_LEAF").is_ok_and(|hint| hint == leaf)
        {
            return vec![("AF_SCOPE_LEAF".into(), leaf.into())];
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (common, run);
    Vec::new()
}

/// Enter `control-<pid>` under an already-held `run.lock` (CONTRACTS.md §5.2 item 1).
pub fn enter_control_scope_locked(
    dir: &RunDir,
    leader: &Path,
    common: &Path,
    run: &str,
    lock: RunLock,
    emit_verify_joined: bool,
    delegate: Option<&std::cell::Cell<bool>>,
) -> Result<(WorkScopeContext, RunLock), (String, u8)> {
    let (class, owner, _) = principal::classify_scope_with_owner(Some(common), Some(run));
    enter_control_scope_locked_for_caller(
        ControlScopeTarget {
            dir,
            leader,
            common,
            run,
        },
        lock,
        emit_verify_joined,
        delegate,
        (class, owner),
    )
}

pub(crate) fn resolve_managed_launch_scope_locked(
    dir: &RunDir,
    common: &Path,
    run: &str,
    lock: RunLock,
) -> Result<(Option<ResolvedScope>, RunLock), (String, u8)> {
    let (cls, owner, _) = principal::classify_scope_with_owner(Some(common), Some(run));
    match cls {
        principal::ScopeClass::Error => Err((
            "scope_error: failed to inspect cgroup scope; refusing to proceed".to_owned(),
            1,
        )),
        principal::ScopeClass::WorkerLeaf
        | principal::ScopeClass::RoleScope
        | principal::ScopeClass::StartScope => Err((
            "forbidden_in_leaf: run afx run-tasks outside the worker leaf".to_owned(),
            2,
        )),
        principal::ScopeClass::Outside | principal::ScopeClass::ControlOrTaskLeaf => {
            if matches!(cls, principal::ScopeClass::ControlOrTaskLeaf) {
                ensure_same_run_owner(&owner, run)?;
            }
            if !seams::disabled("run_scope_pin") {
                match read_run_scope_json(common, run) {
                    Ok(None) => {
                        check_intent_under_lock(dir, common, run, &lock)?;
                        check_run_live(dir, common, run)?;
                        return Ok((None, lock));
                    }
                    Ok(Some(_)) => {}
                    Err(e) => {
                        return Err((format!("no_scope: invalid run scope.json: {e}"), 78));
                    }
                }
            }
            check_intent_under_lock(dir, common, run, &lock)?;
            let bytes = dir
                .read_ledger()
                .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
            let read = af_core::read(&bytes, run);
            if read.error.is_some() {
                return Err((
                    "the ledger became unreadable under the run lock".to_owned(),
                    1,
                ));
            }
            check_not_held(common, run)?;
            let desired = desired_state_checked(dir, &read)
                .map_err(|e| (format!("cannot inspect desired state: {e}"), 1))?;
            if desired == DesiredState::Held {
                return Err((format!("on_hold: run {run} is on hold"), 2));
            }
            if desired != DesiredState::Live {
                return Err((format!("run_not_live: run {run} is not live"), 2));
            }
            let resolved = match resolve_run_scope(common, run) {
                Ok(Some(r)) => r,
                Ok(None) => return Ok((None, lock)),
                Err(InitError::NoScope(msg)) => return Err((format!("no_scope: {msg}"), 78)),
                Err(InitError::Io(e)) => return Err((format!("scope error: {e}"), 1)),
            };
            if needs_systemd_reexec(resolved.json.delegated) {
                drop(lock);
                return Err(reexec_via_systemd(common));
            }
            Ok((Some(resolved), lock))
        }
    }
}

fn ensure_same_run_owner(owner: &principal::CallerScope, run: &str) -> Result<(), (String, u8)> {
    match owner {
        principal::CallerScope::Run(caller_run) if caller_run == run => Ok(()),
        principal::CallerScope::Run(caller_run) => Err((
            format!(
                "forbidden_in_leaf: cross-run scope reuse denied for caller run {caller_run} and target run {run}"
            ),
            2,
        )),
        _ => Err((
            format!("forbidden_in_leaf: caller scope cannot prove ownership of run {run}"),
            2,
        )),
    }
}

fn enter_control_scope_locked_for_caller(
    ControlScopeTarget {
        dir,
        leader,
        common,
        run,
    }: ControlScopeTarget<'_>,
    lock: RunLock,
    emit_verify_joined: bool,
    delegate: Option<&std::cell::Cell<bool>>,
    (cls, owner): (principal::ScopeClass, principal::CallerScope),
) -> Result<(WorkScopeContext, RunLock), (String, u8)> {
    match cls {
        principal::ScopeClass::Error => Err((
            "scope_error: failed to inspect cgroup scope; refusing to proceed".to_owned(),
            1,
        )),
        principal::ScopeClass::WorkerLeaf
        | principal::ScopeClass::RoleScope
        | principal::ScopeClass::StartScope => {
            ensure_same_run_owner(&owner, run)?;
            check_intent_under_lock(dir, common, run, &lock)?;
            check_run_live(dir, common, run)?;
            if run_is_grade_d(common, run) {
                let resolved = resolve_run_scope(common, run)
                    .map_err(|e| (format!("scope error: {e}"), 1))?
                    .ok_or_else(|| ("no_scope: missing Grade D run scope".to_owned(), 78))?;
                return Ok((
                    WorkScopeContext::PerInvocation {
                        resolved: Box::new(resolved),
                        in_worker_leaf: true,
                        in_control_leaf: false,
                        takeover_on_drop: None,
                        _control_guard: None,
                    },
                    lock,
                ));
            }
            Ok((
                WorkScopeContext::InWorkerLeaf {
                    scope_env: worker_leaf_scope_env(common, run),
                },
                lock,
            ))
        }
        principal::ScopeClass::Outside | principal::ScopeClass::ControlOrTaskLeaf => {
            if matches!(cls, principal::ScopeClass::ControlOrTaskLeaf) {
                ensure_same_run_owner(&owner, run)?;
            }
            // Fast path for legacy unscoped runs (no `<run_dir>/scope.json`).
            if !seams::disabled("run_scope_pin") {
                match read_run_scope_json(common, run) {
                    Ok(None) => {
                        check_intent_under_lock(dir, common, run, &lock)?;
                        check_run_live(dir, common, run)?;
                        return Ok((WorkScopeContext::Unscoped, lock));
                    }
                    Ok(Some(_)) => {}
                    Err(e) => {
                        return Err((format!("no_scope: invalid run scope.json: {e}"), 78));
                    }
                }
            }

            // Step 2 (pre-join): check abort.intent (promotes ONLY if still Outside!) & desired == live.
            check_intent_under_lock(dir, common, run, &lock)?;
            let bytes = dir
                .read_ledger()
                .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
            let read = af_core::read(&bytes, run);
            if read.error.is_some() {
                return Err((
                    "the ledger became unreadable under the run lock".to_owned(),
                    1,
                ));
            }
            check_not_held(common, run)?;
            let d = desired_state_checked(dir, &read)
                .map_err(|e| (format!("cannot inspect desired state: {e}"), 1))?;
            if d == DesiredState::Held {
                return Err((format!("on_hold: run {run} is on hold"), 2));
            }
            if d != DesiredState::Live {
                return Err((format!("run_not_live: run {run} is not live"), 2));
            }

            let resolved = match resolve_run_scope(common, run) {
                Ok(Some(r)) => r,
                Ok(None) => return Ok((WorkScopeContext::Unscoped, lock)),
                Err(InitError::NoScope(msg)) => return Err((format!("no_scope: {msg}"), 78)),
                Err(InitError::Io(e)) => return Err((format!("scope error: {e}"), 1)),
            };

            if needs_systemd_reexec(resolved.json.delegated) {
                drop(lock);
                if let Some(delegate) = delegate {
                    delegate.set(true);
                    return Err(("continue requires systemd delegation".into(), 1));
                }
                return Err(reexec_via_systemd(common));
            }

            // Fault point right after lock check, BEFORE joining `control-<pid>` (CONTRACTS.md §13).
            seams::fault("control.checked")?;

            if matches!(cls, principal::ScopeClass::ControlOrTaskLeaf) {
                return Ok((
                    WorkScopeContext::PerInvocation {
                        resolved: Box::new(resolved),
                        in_worker_leaf: false,
                        in_control_leaf: true,
                        takeover_on_drop: None,
                        _control_guard: None,
                    },
                    lock,
                ));
            }

            if seams::disabled("control_leaf") {
                return Ok((
                    WorkScopeContext::PerInvocation {
                        resolved: Box::new(resolved),
                        in_worker_leaf: false,
                        in_control_leaf: false,
                        takeover_on_drop: None,
                        _control_guard: None,
                    },
                    lock,
                ));
            }

            #[cfg(target_os = "linux")]
            let orig_cgroup_procs = resolved
                .root
                .as_ref()
                .and_then(|rt| current_cgroup_procs_path(rt.path()));
            #[cfg(target_os = "linux")]
            let keeper_cgroup_procs = resolved
                .root
                .as_ref()
                .filter(|_| resolved.json.delegated)
                .and_then(|rt| rt.path().parent())
                .map(|service| service.join("keeper/cgroup.procs"));
            let my_pid = std::process::id();
            let my_start = start_time_of(my_pid).unwrap_or(0);
            let leaf_name = format!("control-{my_pid}");
            let boot_id = if resolved.root.is_none() {
                if my_start == 0 {
                    return Err(("cannot determine control process start time".to_owned(), 1));
                }
                grade_c_boot_id().map_err(|e| (format!("cannot register control leaf: {e}"), 1))?
            } else {
                current_boot_id()
            };
            let registered_leaf = match resolved.root.as_ref() {
                Some(rt) => {
                    #[cfg(target_os = "linux")]
                    let orig = current_cgroup_procs_path(rt.path());
                    #[cfg(not(target_os = "linux"))]
                    let orig: Option<PathBuf> = None;
                    let sc = rt.scope(run).map_err(|e| {
                        (
                            format!("run_not_live: cannot open scope for control leaf: {e}"),
                            2,
                        )
                    })?;
                    let leaf = sc.leaf(&leaf_name).map_err(|e| {
                        (
                            format!("run_not_live: cannot create control leaf {leaf_name}: {e}"),
                            2,
                        )
                    })?;
                    if let Err(e) = leaf.join_self() {
                        let _ = remove_unaborted_leaf(
                            dir,
                            &leaf,
                            Instant::now() + CLEANUP_LOCK_TIMEOUT,
                        );
                        return Err((
                            format!("run_not_live: failed to join control leaf {leaf_name}: {e}"),
                            2,
                        ));
                    }
                    (Some(leaf), orig)
                }
                None => (None, None),
            };

            let takeover_on_drop = Arc::new(AtomicBool::new(false));
            let mut guard = ControlLeafGuard {
                leader: leader.to_path_buf(),
                common: common.to_path_buf(),
                run: run.to_owned(),
                leaf_name: leaf_name.clone(),
                leaf: registered_leaf.0,
                #[cfg(target_os = "linux")]
                orig_cgroup_procs,
                #[cfg(target_os = "linux")]
                keeper_cgroup_procs,
                #[cfg(target_os = "macos")]
                joined: None,
                receipt_written: false,
                takeover_on_drop: Arc::clone(&takeover_on_drop),
            };

            // CONTRACTS.md §5.2 item 1: post-join re-check STILL holding `run.lock`,
            // NEVER promoting `run.aborted{via: promotion}` and NEVER freezing the scope!
            // Wrap EVERY fallible step so `guard.leave_and_cleanup_locked()` ALWAYS runs
            // while caller holds `run.lock` (never letting `Drop` re-lock!, #152 M8).
            let post_setup: Result<(), (String, u8)> = (|| {
                let has_intent = read_abort_intent(common, run)
                    .map(|intent| intent.is_some())
                    .map_err(|e| (format!("cannot stat abort.intent: {e}"), 1))?;
                let has_marker = dir
                    .has_checked("aborted.json")
                    .map_err(|e| (format!("cannot stat aborted.json: {e}"), 1))?;
                if has_intent || has_marker {
                    return Err((
                        format!(
                            "run_not_live: run {run} is no longer live after joining control leaf"
                        ),
                        2,
                    ));
                }
                let post_bytes = dir
                    .read_ledger()
                    .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
                let post_read = af_core::read(&post_bytes, run);
                if post_read.error.is_some() {
                    return Err((
                        format!(
                            "run_not_live: run {run} is no longer live after joining control leaf"
                        ),
                        2,
                    ));
                }
                let post_desired = desired_state_checked(dir, &post_read)
                    .map_err(|e| (format!("cannot inspect desired state: {e}"), 1))?;
                if post_desired == DesiredState::Held {
                    return Err((format!("on_hold: run {run} is on hold"), 2));
                }
                if post_desired != DesiredState::Live {
                    return Err((
                        format!(
                            "run_not_live: run {run} is no longer live after joining control leaf"
                        ),
                        2,
                    ));
                }

                let my_stamp = ProcessStamp {
                    pid: my_pid,
                    start_time: my_start,
                };
                let receipt = LeafReceipt {
                    schema: RECEIPT_SCHEMA,
                    state: "admitted".to_owned(),
                    run: run.to_owned(),
                    leaf: leaf_name,
                    role: "control".to_owned(),
                    task: String::new(),
                    attempt: 0,
                    supervisor: my_stamp,
                    boot_id,
                    created: now_unix_secs(),
                    child: Some(my_stamp),
                    child_unique_id: None,
                    pgid: None,
                    pgid_leader_start_time: None,
                    worktree: None,
                    argv0: Some("af".to_owned()),
                    leader: None,
                    leader_start_time: None,
                    sid: None,
                    origin: None,
                    witnessed_members: BTreeSet::new(),
                    group_keeper: None,
                };
                write_receipt(common, run, &receipt)
                    .map_err(|e| (format!("cannot write control leaf receipt: {e}"), 1))?;
                guard.receipt_written = true;
                #[cfg(target_os = "macos")]
                {
                    guard.joined = Some(
                        principal::JoinedControl::enter(common, run, my_stamp)
                            .map_err(|e| (format!("cannot join Grade D control leaf: {e}"), 1))?,
                    );
                }

                if emit_verify_joined {
                    seams::fault("verify.joined")?;
                }
                if dir
                    .has_checked("abort.intent")
                    .map_err(|e| (format!("cannot stat abort.intent: {e}"), 1))?
                {
                    return Err((format!("run_not_live: run {run} has an abort intent"), 2));
                }
                Ok(())
            })();
            if let Err(err) = post_setup {
                guard.leave_and_cleanup_locked();
                return Err(err);
            }

            Ok((
                WorkScopeContext::PerInvocation {
                    resolved: Box::new(resolved),
                    in_worker_leaf: false,
                    in_control_leaf: true,
                    takeover_on_drop: Some(takeover_on_drop),
                    _control_guard: Some(Box::new(guard)),
                },
                lock,
            ))
        }
    }
}

/// Result of running a verify/provision/review child inside a Grade A per-invocation leaf.
pub enum LeafExecResult {
    Ran {
        outcome: af_sandbox::Outcome,
        leaf_cleaned: bool,
        deferred_task_cleanup: Option<Box<DeferredTaskCleanup>>,
    },
    ExecErr {
        err: af_sandbox::ExecError,
        leaf_cleaned: bool,
    },
    Refused {
        msg: String,
        code: u8,
        leaf_cleaned: bool,
    },
}

pub struct DeferredTaskCleanup {
    leaf: Leaf,
    receipt: LeafReceipt,
}

impl DeferredTaskCleanup {
    pub(crate) fn confirm(&self, lock: &RunLock, common: &Path, run: &str) -> bool {
        confirm_deferred_task_cleanup(lock, common, run, &self.receipt, || {
            self.leaf.absent_or_empty()
        })
    }
}

fn confirm_deferred_task_cleanup(
    _lock: &RunLock,
    common: &Path,
    run: &str,
    receipt: &LeafReceipt,
    absent_or_empty: impl FnOnce() -> io::Result<bool>,
) -> bool {
    matches!(read_receipt_checked(common, run, &receipt.leaf), Ok(Some(current)) if current == *receipt)
        && matches!(absent_or_empty(), Ok(true))
}

type RecordLeafAdmission<'a> =
    &'a mut (dyn FnMut(&RunLock, ProcessIdentity) -> Result<(), (String, u8)> + Send);

pub(crate) struct TaskLeafAdmission<'a> {
    pub lock: RunLock,
    pub task: &'a str,
    pub attempt: u64,
    pub runtime_parent: Option<&'a Path>,
}

pub(crate) struct LeafRunContext<'a> {
    pub dir: &'a RunDir,
    pub leader: &'a Path,
    pub common: &'a Path,
    pub run: &'a str,
    pub resolved: &'a ResolvedScope,
    pub in_control_leaf: bool,
    pub takeover_on_drop: Option<&'a Arc<AtomicBool>>,
}

pub(crate) struct LeafExecSpec<'a> {
    pub leaf_name: &'a str,
    pub role: &'a str,
    pub backend: af_sandbox::Backend,
    pub profile: &'a af_sandbox::Profile,
    pub protected_parents: &'a [PathBuf],
    pub argv: &'a [std::ffi::OsString],
    pub limits: Limits,
    pub task_admission: Option<TaskLeafAdmission<'a>>,
}

pub(crate) fn execute_in_run_leaf(
    ctx: &LeafRunContext<'_>,
    spec: LeafExecSpec<'_>,
    on_admit: RecordLeafAdmission<'_>,
) -> LeafExecResult {
    let LeafRunContext {
        dir,
        leader,
        common,
        run,
        resolved,
        in_control_leaf,
        takeover_on_drop,
    } = *ctx;
    let LeafExecSpec {
        leaf_name,
        role,
        backend,
        profile,
        protected_parents,
        argv,
        limits,
        task_admission,
    } = spec;
    let refused_clean = |msg: String, code: u8| LeafExecResult::Refused {
        msg,
        code,
        leaf_cleaned: true,
    };
    let refused_dirty = |msg: String, code: u8| LeafExecResult::Refused {
        msg,
        code,
        leaf_cleaned: false,
    };

    // Step 1: acquire run.lock (5s timeout -> busy 3).
    let is_task = task_admission.is_some();
    let receipt_role = if is_task { "worker" } else { role };
    let (lock, task, attempt, runtime_parent) = match task_admission {
        Some(admission) => (
            admission.lock,
            admission.task,
            admission.attempt,
            admission.runtime_parent,
        ),
        None => match dir.lock_timeout(GATE_LOCK_TIMEOUT) {
            Ok(lock) => (lock, "", 0, None),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                return refused_clean(
                    format!("busy: timed out waiting for run {run} lock before {role}"),
                    3,
                );
            }
            Err(e) => return refused_clean(format!("run lock on {run}: {e}"), 1),
        },
    };

    let mut leaf_worktree: Option<PathBuf> = None;
    // Step 2: check desired == live && !abort.intent && !aborted.json (only `spawn_gate` skips).
    if !seams::disabled("spawn_gate") {
        let has_intent = match dir.read_abort_intent().map(|intent| intent.is_some()) {
            Ok(v) => v,
            Err(e) => return refused_clean(format!("cannot stat abort.intent: {e}"), 1),
        };
        if has_intent {
            drop(lock);
            if in_control_leaf {
                if let Some(flag) = takeover_on_drop {
                    flag.store(true, Ordering::Release);
                }
            } else if !principal::is_in_scope(Some(common), Some(run)) {
                let _ = drive_intent_takeover(leader, common, run, false);
            }
            return refused_clean(
                format!("run_not_live: run {run} has pending abort intent"),
                2,
            );
        }
        let has_marker = match dir.has_checked("aborted.json") {
            Ok(v) => v,
            Err(e) => return refused_clean(format!("cannot stat aborted.json: {e}"), 1),
        };
        if has_marker {
            return refused_clean(format!("run_not_live: run {run} is aborted"), 2);
        }
        let bytes = match dir.read_ledger() {
            Ok(b) => b,
            Err(e) => return refused_clean(format!("cannot read ledger: {e}"), 1),
        };
        let read = af_core::read(&bytes, run);
        if read.error.is_some() {
            return refused_clean(
                "the ledger became unreadable under the run lock".to_owned(),
                1,
            );
        }
        leaf_worktree = runsel::integration_ws(&read.ledger.records).map(|(_, p, _, _)| p);
        let desired = match desired_state_checked(dir, &read) {
            Ok(d) => d,
            Err(e) => return refused_clean(format!("cannot inspect desired state: {e}"), 1),
        };
        if desired == DesiredState::Held {
            return refused_clean(format!("on_hold: run {run} is on hold"), 2);
        }
        if desired != DesiredState::Live {
            return refused_clean(format!("run_not_live: run {run} is {desired:?}"), 2);
        }
    }

    if is_task {
        let prev = match read_receipt_checked(common, run, leaf_name) {
            Ok(v) => v,
            Err(e) => {
                return refused_clean(format!("cannot read receipt for {leaf_name}: {e}"), 1);
            }
        };
        if prev
            .as_ref()
            .is_some_and(|r| receipt_supervisor_alive(r) || r.state != "preparing")
        {
            return refused_clean(
                format!("already_running: {leaf_name} has a live supervisor"),
                2,
            );
        }
    }

    // Step 5: open/create run-<id> scope and per-invocation leaf, verifying clean reuse.
    let remove_leaf = |leaf: &Option<Leaf>| {
        leaf.as_ref()
            .is_none_or(|l| remove_unaborted_leaf(dir, l, Instant::now() + CLEANUP_LOCK_TIMEOUT))
    };
    let wt_opt = find_run_worktree_path(common, run);
    let my_stamp = match self_process_stamp() {
        Ok(s) => s,
        Err(e) => return refused_clean(format!("cannot determine supervisor stamp: {e}"), 1),
    };
    let boot_id = if resolved.root.is_none() {
        match grade_c_boot_id() {
            Ok(boot_id) => boot_id,
            Err(e) => return refused_clean(format!("cannot register {leaf_name}: {e}"), 1),
        }
    } else {
        current_boot_id()
    };

    let leaf = if let Some(ref rt) = resolved.root {
        let scope = match rt.scope(run) {
            Ok(s) => s,
            Err(e) => return refused_clean(format!("cannot open scope for {run}: {e}"), 1),
        };
        let mut l = match scope.leaf(leaf_name) {
            Ok(l) => l,
            Err(e) => return refused_clean(format!("cannot create leaf {leaf_name}: {e}"), 1),
        };

        // Fail-closed check if the leaf already has live processes or an unreadable receipt.
        match leaf_populated_for_run(common, run, &l) {
            Ok(true) => {
                match read_receipt_checked(common, run, leaf_name) {
                    Ok(Some(prev)) => {
                        if prev.supervisor == my_stamp && prev.boot_id == boot_id {
                            return refused_dirty(
                                format!("leaf {leaf_name} still populated from earlier invocation"),
                                1,
                            );
                        }
                        if receipt_supervisor_alive(&prev) {
                            return refused_dirty(
                                format!(
                                    "already_running: {leaf_name} is owned by a live supervisor"
                                ),
                                2,
                            );
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        return refused_dirty(
                            format!("cannot read receipt for populated leaf {leaf_name}: {e}"),
                            1,
                        );
                    }
                }
                let emptied = match kill_leaf(&l, common, run, Instant::now() + KILL_TIMEOUT) {
                    Ok(e) => e,
                    Err(e) => {
                        return refused_dirty(
                            format!("cannot empty abandoned leaf {leaf_name}: {e}"),
                            1,
                        );
                    }
                };
                if !emptied
                    || !remove_unaborted_leaf(dir, &l, Instant::now() + CLEANUP_LOCK_TIMEOUT)
                {
                    return refused_dirty(
                        format!("abandoned leaf {leaf_name} could not be emptied and removed"),
                        1,
                    );
                }
                let _ = remove_receipt_checked(common, run, leaf_name);
                l = match scope.leaf(leaf_name) {
                    Ok(l) => l,
                    Err(e) => {
                        return refused_clean(format!("cannot recreate leaf {leaf_name}: {e}"), 1);
                    }
                };
            }
            Ok(false) => {}
            Err(e) => {
                return refused_dirty(format!("cannot inspect leaf {leaf_name}: {e}"), 1);
            }
        }
        Some(l)
    } else {
        match read_receipt_checked(common, run, leaf_name) {
            Ok(Some(prev)) => {
                if grade_c_leaf_has_members(common, run, wt_opt.as_deref(), &prev) {
                    if prev.supervisor == my_stamp && prev.boot_id == boot_id {
                        return refused_dirty(
                            format!("leaf {leaf_name} still populated from earlier invocation"),
                            1,
                        );
                    }
                    if receipt_supervisor_alive(&prev) {
                        return refused_dirty(
                            format!("already_running: {leaf_name} is owned by a live supervisor"),
                            2,
                        );
                    }
                    let emptied = match kill_grade_c_leaf(
                        common,
                        run,
                        &prev,
                        Instant::now() + KILL_TIMEOUT,
                    ) {
                        Ok(e) => e,
                        Err(e) => {
                            return refused_dirty(
                                format!("cannot empty abandoned leaf {leaf_name}: {e}"),
                                1,
                            );
                        }
                    };
                    if !emptied {
                        return refused_dirty(
                            format!("abandoned leaf {leaf_name} could not be emptied"),
                            1,
                        );
                    }
                    let _ = remove_receipt_checked(common, run, leaf_name);
                } else if !receipt_supervisor_alive(&prev) {
                    let _ = remove_receipt_checked(common, run, leaf_name);
                }
            }
            Ok(None) => {}
            Err(e) => {
                return refused_dirty(format!("cannot read receipt for leaf {leaf_name}: {e}"), 1);
            }
        }
        None
    };

    // Prepare watcher handles BEFORE admitting so watcher setup failures are fail-closed (#152 M5, #153 m7).
    let watch_setup = if !seams::disabled("sup_watch") {
        let wleaf = match leaf.as_ref().map(|l| l.try_clone()).transpose() {
            Ok(l) => l,
            Err(e) => {
                let cleaned = remove_leaf(&leaf);
                return LeafExecResult::Refused {
                    msg: format!("cannot clone leaf handle for watcher on {leaf_name}: {e}"),
                    code: 1,
                    leaf_cleaned: cleaned,
                };
            }
        };
        let wdir = match RunDir::open(common, run) {
            Ok(d) => d,
            Err(e) => {
                let cleaned = remove_leaf(&leaf);
                return LeafExecResult::Refused {
                    msg: format!("cannot open run dir for watcher on {leaf_name}: {e}"),
                    code: 1,
                    leaf_cleaned: cleaned,
                };
            }
        };
        Some((wleaf, wdir))
    } else {
        None
    };

    if resolved.json.grade == GRADE_D {
        leaf_worktree = Some(profile.cwd.clone());
    }
    let origin = if leaf.is_none() {
        match seams::uuidv7() {
            Ok(id) => Some(format!("{}:{}:{id}", my_stamp.pid, my_stamp.start_time)),
            Err(e) => return refused_clean(format!("cannot identify {leaf_name} launch: {e}"), 1),
        }
    } else {
        None
    };
    let preparing = if is_task {
        match LeafReceipt::prepare_task(common, run, leaf_name, task, attempt) {
            Ok(receipt) => receipt,
            Err(e) => {
                let cleaned = remove_leaf(&leaf);
                return LeafExecResult::Refused {
                    msg: format!("cannot write preparing receipt for {leaf_name}: {e}"),
                    code: 1,
                    leaf_cleaned: cleaned,
                };
            }
        }
    } else {
        let preparing = LeafReceipt {
            schema: RECEIPT_SCHEMA,
            state: "preparing".to_owned(),
            run: run.to_owned(),
            leaf: leaf_name.to_owned(),
            role: receipt_role.to_owned(),
            task: task.to_owned(),
            attempt,
            supervisor: my_stamp,
            boot_id: boot_id.clone(),
            created: now_unix_secs(),
            child: None,
            child_unique_id: None,
            pgid: None,
            pgid_leader_start_time: None,
            worktree: leaf_worktree.clone(),
            argv0: None,
            leader: None,
            leader_start_time: None,
            sid: None,
            origin: origin.clone(),
            group_keeper: None,
            witnessed_members: BTreeSet::new(),
        };
        if let Err(e) = write_receipt(common, run, &preparing) {
            let cleaned = remove_leaf(&leaf);
            return LeafExecResult::Refused {
                msg: format!("cannot write preparing receipt for {leaf_name}: {e}"),
                code: 1,
                leaf_cleaned: cleaned,
            };
        }
        preparing
    };
    let created = preparing.created;
    let runtime = match runtime_parent {
        Some(parent) => match WorkerRuntimeDir::prepare(common, run, leaf_name, parent) {
            Ok(rt) => rt,
            Err(e) => {
                let cleaned = remove_leaf(&leaf);
                if cleaned {
                    let _ = remove_receipt_checked(common, run, leaf_name);
                }
                return LeafExecResult::Refused {
                    msg: format!("cannot prepare runtime dir for {leaf_name}: {e}"),
                    code: 1,
                    leaf_cleaned: cleaned,
                };
            }
        },
        None => None,
    };
    let mut effective_profile = profile.clone();
    if let Some(rt) = &runtime {
        effective_profile.env.push((
            "XDG_RUNTIME_DIR".into(),
            rt.alias().to_string_lossy().into_owned(),
        ));
    }

    let lock_slot: Mutex<Option<RunLock>> = Mutex::new(Some(lock));
    let refused_slot: Mutex<Option<(String, u8)>> = Mutex::new(None);
    let admitted_task_receipt = std::sync::OnceLock::new();
    let leaf_cleaned = Arc::new(AtomicBool::new(false));
    let leaf_cleaned_post = Arc::clone(&leaf_cleaned);
    let argv0_safe = argv.first().and_then(|a| safe_argv0(&a.to_string_lossy()));

    // 0.5s `abort.intent` watcher (CONTRACTS.md §4.5, honors `AF_TEST_DISABLE=sup_watch`).
    let watch_stop = Arc::new((Mutex::new(false), Condvar::new()));
    let intent_triggered = Arc::new(AtomicBool::new(false));
    let watch_err_triggered = Arc::new(AtomicBool::new(false));
    let watcher_handle: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
    let watch_setup_slot: Mutex<Option<(Option<Leaf>, RunDir)>> = Mutex::new(watch_setup);

    let mut admit = |id: ProcessIdentity| -> io::Result<()> {
        // Fault point right after child joined leaf, BEFORE Step 6 re-check (CONTRACTS.md §13).
        if let Err((msg, code)) = seams::fault("scope.joined") {
            *refused_slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((msg.clone(), code));
            return Err(io::Error::other(msg));
        }

        // Step 6: re-check abort.intent & desired == live STILL under run.lock before admit byte.
        if !seams::disabled("gate_recheck") && !seams::disabled("spawn_gate") {
            let has_intent = dir.read_abort_intent().map(|intent| intent.is_some())?;
            let has_marker = dir.has_checked("aborted.json")?;
            if has_intent || has_marker {
                if has_intent {
                    intent_triggered.store(true, Ordering::Release);
                }
                *refused_slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((
                    format!("run_not_live: run {run} became non-live before admitting {leaf_name}"),
                    2,
                ));
                return Err(io::Error::other("run_not_live"));
            }
            let bytes = dir.read_ledger()?;
            let read = af_core::read(&bytes, run);
            if read.error.is_some() {
                *refused_slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((
                    format!(
                        "run_not_live: run {run} ledger is corrupt before admitting {leaf_name}"
                    ),
                    1,
                ));
                return Err(io::Error::other("corrupt"));
            }
            let desired = desired_state_checked(dir, &read)?;
            if desired == DesiredState::Held {
                *refused_slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some((format!("on_hold: run {run} is on hold"), 2));
                return Err(io::Error::other("on_hold"));
            }
            if desired != DesiredState::Live {
                *refused_slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((
                    format!("run_not_live: run {run} became non-live before admitting {leaf_name}"),
                    2,
                ));
                return Err(io::Error::other("run_not_live"));
            }
        }

        let mut finish_admit = |admitted: LeafReceipt| -> io::Result<()> {
            if let Some(rt) = &runtime {
                rt.publish_alias()?;
            }
            let guard = lock_slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let lock = guard
                .as_ref()
                .ok_or_else(|| io::Error::other("missing admission run lock"))?;
            if let Err((msg, code)) = on_admit(lock, id) {
                *refused_slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((msg.clone(), code));
                return Err(io::Error::other(msg));
            }
            if is_task && admitted_task_receipt.set(admitted).is_err() {
                return Err(io::Error::other("task leaf was already admitted"));
            }
            Ok(())
        };
        let child_stamp = ProcessStamp {
            pid: id.pid,
            start_time: id.start_time,
        };
        if is_task {
            let argv0_str = argv0_safe.as_deref().unwrap_or("");
            if let Err(err) =
                preparing.admit_task_then(common, child_stamp, argv0_str, finish_admit)
            {
                if refused_slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .is_none()
                {
                    *refused_slot
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some((err.to_string(), 1));
                }
                return Err(err);
            }
        } else {
            let admitted = LeafReceipt {
                schema: RECEIPT_SCHEMA,
                state: "admitted".to_owned(),
                run: run.to_owned(),
                leaf: leaf_name.to_owned(),
                role: receipt_role.to_owned(),
                task: task.to_owned(),
                attempt,
                supervisor: my_stamp,
                boot_id: boot_id.clone(),
                created,
                child: Some(child_stamp),
                child_unique_id: child_unique_id(child_stamp),
                pgid: (id.pgid > 0).then_some(id.pgid),
                pgid_leader_start_time: pgid_leader_start(id.pgid, id.pid, id.start_time),
                worktree: leaf_worktree.clone(),
                argv0: argv0_safe.clone(),
                leader: (id.pgid > 0).then_some(child_stamp),
                leader_start_time: (id.pgid > 0).then_some(id.start_time),
                sid: rustix::process::Pid::from_raw(id.pid as i32)
                    .and_then(|p| rustix::process::getsid(Some(p)).ok())
                    .map(|s| s.as_raw_nonzero().get() as u32),
                origin: origin.clone(),
                group_keeper: id.group_keeper,
                witnessed_members: BTreeSet::new(),
            };
            write_receipt(common, run, &admitted)?;
            finish_admit(admitted)?;
        }
        if task.is_empty()
            && let Err((msg, code)) = seams::fault("verify.leaf_admitted")
        {
            *refused_slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((msg.clone(), code));
            return Err(io::Error::other(msg));
        }
        Ok(())
    };

    let watch_stop_start = Arc::clone(&watch_stop);
    let intent_triggered_start = Arc::clone(&intent_triggered);
    let watch_err_start = Arc::clone(&watch_err_triggered);
    let grade_d = run_is_grade_d(common, run);
    let watch_kill_timeout = if grade_d {
        KILL_TIMEOUT
    } else {
        Duration::from_millis(600)
    };
    let interrupt_timeout = if grade_d {
        KILL_TIMEOUT
    } else {
        Duration::from_millis(800)
    };
    let watch_common = common.to_path_buf();
    let watch_run = run.to_owned();
    let watch_leaf_name = leaf_name.to_owned();
    let mut after_admit_byte = || {
        // Step 7: release run.lock strictly AFTER admit byte `1` is transmitted.
        let _ = lock_slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();

        if let Some((wleaf, wdir)) = watch_setup_slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let stop = Arc::clone(&watch_stop_start);
            let trig = Arc::clone(&intent_triggered_start);
            let werr = Arc::clone(&watch_err_start);
            let wcommon = watch_common.clone();
            let wrun = watch_run.clone();
            let wlname = watch_leaf_name.clone();
            let handle = std::thread::spawn(move || {
                let (lock, cvar) = &*stop;
                let mut done = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                while !*done {
                    let (g, _) = cvar
                        .wait_timeout(done, SUP_WATCH_INTERVAL)
                        .unwrap_or_else(|e| e.into_inner());
                    done = g;
                    if *done {
                        break;
                    }
                    // Release condvar lock before filesystem / cgroup I/O.
                    drop(done);
                    let kill_watch = || {
                        let dl = Instant::now() + watch_kill_timeout;
                        if let Some(ref wl) = wleaf {
                            let _ = kill_leaf(wl, &wcommon, &wrun, dl);
                        } else if let Ok(Some(r)) = read_receipt_checked(&wcommon, &wrun, &wlname) {
                            let _ = kill_grade_c_leaf(
                                &wcommon,
                                &wrun,
                                &r,
                                Instant::now() + KILL_TIMEOUT,
                            );
                        }
                    };
                    match wdir.has_checked("abort.intent") {
                        Ok(true) => {
                            trig.store(true, Ordering::Release);
                            kill_watch();
                            return;
                        }
                        Ok(false) => {}
                        Err(_) => {
                            werr.store(true, Ordering::Release);
                            kill_watch();
                            return;
                        }
                    }
                    done = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            });
            *watcher_handle
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(handle);
        }
    };

    let intent_triggered_post = Arc::clone(&intent_triggered);
    let watch_err_post = Arc::clone(&watch_err_triggered);
    let task_cleanup_timed_out_flag = AtomicBool::new(false);
    let run_leaf_post_cleanup = |cleanup_leaf: Option<&Leaf>,
                                 reason: PostCleanupReason|
     -> io::Result<LeafCleanupStatus> {
        let has_intent = match dir.has_checked("abort.intent") {
            Ok(true) => {
                intent_triggered_post.store(true, Ordering::Release);
                true
            }
            Ok(false) => false,
            Err(_) => {
                watch_err_post.store(true, Ordering::Release);
                true
            }
        };
        let interrupt_dl = (reason == PostCleanupReason::Interrupted
            && (cleanup_leaf.is_some() || !has_intent))
            .then(|| Instant::now() + interrupt_timeout);

        let kill_and_remove_target =
            |dl: Instant, remove_receipt: bool| -> io::Result<(bool, bool)> {
                let (emptied, removed) = if let Some(cl) = cleanup_leaf {
                    let e = kill_leaf(cl, common, run, dl)?;
                    let r = if e && remove_receipt {
                        let rem_dl =
                            interrupt_dl.unwrap_or_else(|| Instant::now() + CLEANUP_LOCK_TIMEOUT);
                        match without_abort_intent(dir, rem_dl, || cl.remove()) {
                            Ok(Some(removed)) => removed,
                            Ok(None) => {
                                intent_triggered_post.store(true, Ordering::Release);
                                false
                            }
                            Err(e) if e.kind() == io::ErrorKind::TimedOut => false,
                            Err(e) => return Err(e),
                        }
                    } else {
                        false
                    };
                    (e, r)
                } else {
                    let e = match read_receipt_checked(common, run, leaf_name)? {
                        Some(rec) => {
                            let mode = if interrupt_dl.is_some() {
                                GradeCKillMode::Interrupted {
                                    worktree: wt_opt.as_deref(),
                                }
                            } else {
                                GradeCKillMode::Graceful
                            };
                            kill_grade_c_leaf_with_mode(common, run, &rec, dl, mode)?
                        }
                        None => true,
                    };
                    (e, e)
                };
                if remove_receipt && emptied && removed {
                    let _ = remove_receipt_checked(common, run, leaf_name);
                    leaf_cleaned_post.store(true, Ordering::Release);
                }
                Ok((emptied, removed))
            };

        if has_intent {
            let kill_dl = interrupt_dl.unwrap_or_else(|| Instant::now() + KILL_TIMEOUT);
            let (emptied, removed) = kill_and_remove_target(kill_dl, cleanup_leaf.is_none())?;
            return Ok(LeafCleanupStatus { emptied, removed });
        }

        let lock_wait = match interrupt_dl {
            Some(dl) => dl
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(150)),
            None => CLEANUP_LOCK_TIMEOUT,
        };
        let _cleanup_lock = match dir.lock_timeout(lock_wait) {
            Ok(lock) => lock,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
                ) =>
            {
                if let Some(dl) = interrupt_dl {
                    let (emptied, _) = kill_and_remove_target(dl, false)?;
                    return Ok(LeafCleanupStatus {
                        emptied,
                        removed: false,
                    });
                }
                if error.kind() == io::ErrorKind::TimedOut && admitted_task_receipt.get().is_some()
                {
                    task_cleanup_timed_out_flag.store(true, Ordering::Release);
                }
                return Ok(LeafCleanupStatus {
                    emptied: false,
                    removed: false,
                });
            }
            Err(error) => return Err(error),
        };
        if !seams::disabled("sup_identity") {
            let owned_by_me = matches!(
                read_receipt_checked(common, run, leaf_name),
                Ok(Some(r)) if r.supervisor == my_stamp && r.boot_id == boot_id
                    && (!is_task || admitted_task_receipt.get() == Some(&r))
            );
            if !owned_by_me {
                return Ok(LeafCleanupStatus {
                    emptied: false,
                    removed: false,
                });
            }
        }
        let kill_dl = interrupt_dl.unwrap_or_else(|| Instant::now() + KILL_TIMEOUT);
        let (emptied, removed) = kill_and_remove_target(kill_dl, true)?;
        Ok(LeafCleanupStatus { emptied, removed })
    };

    if let Some(origin) = &origin {
        effective_profile.env.push(("AF_RUN".into(), run.into()));
        effective_profile
            .env
            .push(("AF_SCOPE_LEAF".into(), leaf_name.into()));
        effective_profile
            .env
            .push(("AF_SCOPE_ORIGIN".into(), origin.into()));
    }
    let res = if let Some(ref l) = leaf {
        let mut post_cleanup =
            |cleanup_leaf: &Leaf, reason: PostCleanupReason| -> io::Result<LeafCleanupStatus> {
                run_leaf_post_cleanup(Some(cleanup_leaf), reason)
            };
        let leaf_opts = LeafAdmission::new(l, StdioMode::Pipe, is_task, JOIN_CONFIRM_TIMEOUT)
            .with_post_cleanup(&mut post_cleanup)
            .with_after_admit_byte(&mut after_admit_byte);

        af_sandbox::execute_admitted_in_leaf(
            backend,
            &effective_profile,
            protected_parents,
            argv,
            limits,
            leaf_opts,
            &mut admit,
        )
    } else {
        let mut post_cleanup = |reason: PostCleanupReason| -> io::Result<LeafCleanupStatus> {
            run_leaf_post_cleanup(None, reason)
        };
        let mut before_reap = |child| {
            let _ = checkpoint_grade_c_group(dir, run, leaf_name, my_stamp, child);
        };
        let group_opts = GroupAdmission::new(StdioMode::Pipe)
            .with_join_timeout(JOIN_CONFIRM_TIMEOUT)
            .with_post_cleanup(&mut post_cleanup)
            .with_before_reap(&mut before_reap)
            .with_after_admit_byte(&mut after_admit_byte);

        af_sandbox::execute_admitted_in_group(
            backend,
            &effective_profile,
            protected_parents,
            argv,
            limits,
            group_opts,
            &mut admit,
        )
    };
    let task_cleanup_timed_out = task_cleanup_timed_out_flag.load(Ordering::Acquire);

    // Stop and join the 0.5s `abort.intent` watcher cleanly.
    {
        let (lock, cvar) = &*watch_stop;
        let mut done = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *done = true;
        cvar.notify_all();
    }
    if let Some(handle) = watcher_handle
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
    {
        let _ = handle.join();
    }

    // If admission failed before Step 7 released `run.lock`, clean leaf & receipt
    // WHILE STILL HOLDING `run.lock` (only set `leaf_cleaned = true` if both succeed!).
    {
        let mut guard = lock_slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_some() {
            if let Some(ref l) = leaf {
                let emptied =
                    kill_leaf(l, common, run, Instant::now() + KILL_TIMEOUT).unwrap_or_default();
                if emptied && remove_unaborted_leaf(dir, l, Instant::now() + CLEANUP_LOCK_TIMEOUT) {
                    let _ = remove_receipt_checked(common, run, leaf_name);
                    leaf_cleaned.store(true, Ordering::Release);
                }
            } else {
                let emptied = match read_receipt_checked(common, run, leaf_name) {
                    Ok(Some(rec)) => {
                        kill_grade_c_leaf(common, run, &rec, Instant::now() + KILL_TIMEOUT)
                            .unwrap_or_default()
                    }
                    Ok(None) => true,
                    Err(_) => false,
                };
                if emptied && remove_receipt_checked(common, run, leaf_name).is_ok() {
                    leaf_cleaned.store(true, Ordering::Release);
                }
            }
            let _ = guard.take();
        }
    }

    let cleaned = leaf_cleaned.load(Ordering::Acquire);

    // Hand off `abort.intent` takeover cleanly EVEN when Step 6 returned via `refused_slot` (#165 M5).
    if intent_triggered.load(Ordering::Acquire) && !af_sandbox::interrupted() {
        if in_control_leaf {
            if let Some(flag) = takeover_on_drop {
                flag.store(true, Ordering::Release);
            }
        } else if !principal::is_in_scope(Some(common), Some(run)) {
            let _ = drive_intent_takeover(leader, common, run, false);
        }
    }

    if watch_err_triggered.load(Ordering::Acquire) {
        return LeafExecResult::Refused {
            msg: format!("abort.intent watcher failed during {role} on run {run}"),
            code: 1,
            leaf_cleaned: cleaned,
        };
    }

    if let Some((msg, code)) = refused_slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
    {
        return LeafExecResult::Refused {
            msg,
            code,
            leaf_cleaned: cleaned,
        };
    }

    if intent_triggered.load(Ordering::Acquire) {
        return LeafExecResult::Refused {
            msg: format!("run_not_live: run {run} received abort.intent during {role}"),
            code: 2,
            leaf_cleaned: cleaned,
        };
    }

    match res {
        Ok(outcome) => LeafExecResult::Ran {
            outcome,
            leaf_cleaned: cleaned,
            deferred_task_cleanup: if task_cleanup_timed_out {
                match (leaf, admitted_task_receipt.into_inner()) {
                    (Some(leaf), Some(receipt)) => {
                        Some(Box::new(DeferredTaskCleanup { leaf, receipt }))
                    }
                    _ => None,
                }
            } else {
                None
            },
        },
        Err(err) => LeafExecResult::ExecErr {
            err,
            leaf_cleaned: cleaned,
        },
    }
}

pub enum TaskLeafKill {
    Unscoped,
    EmptiedAndRemoved,
    StillPopulatedOrRemaining,
}

pub fn task_leaf_exists(common: &Path, run: &str, task: &str, attempt: u64) -> bool {
    let leaf_name = format!("task-{task}-{attempt}");
    match lookup_run_scope(common, run) {
        RunScopeLookup::Active { scope, .. } => {
            matches!(scope.open_leaf(&leaf_name), Ok(Some(_)))
        }
        _ => false,
    }
}

pub fn task_leaf_has_members(
    scope_lookup: &RunScopeLookup,
    common: &Path,
    run: &str,
    task: &str,
    attempt: u64,
) -> bool {
    let leaf_name = format!("task-{task}-{attempt}");
    match scope_lookup {
        RunScopeLookup::Active { scope, .. } => match scope.open_leaf(&leaf_name) {
            Ok(Some(leaf)) => matches!(leaf.populated(), Ok(true)),
            _ => false,
        },
        RunScopeLookup::ActiveGradeC { .. } => list_grade_c_receipts_checked(common, run)
            .ok()
            .is_some_and(|receipts| {
                receipts
                    .into_iter()
                    .any(|(_, rc)| rc.leaf == leaf_name && rc.child.is_some())
            }),
        _ => false,
    }
}

pub fn task_leaf_proven_empty(
    scope_lookup: &RunScopeLookup,
    common: &Path,
    run: &str,
    task: &str,
    attempt: u64,
) -> bool {
    let leaf_name = format!("task-{task}-{attempt}");
    match scope_lookup {
        RunScopeLookup::Active { scope, .. } => match scope.open_leaf(&leaf_name) {
            Ok(Some(leaf)) => matches!(leaf.populated(), Ok(false)),
            Ok(None) => true,
            Err(_) => false,
        },
        RunScopeLookup::ActiveGradeC { .. } => list_grade_c_receipts_checked(common, run)
            .ok()
            .is_some_and(|receipts| {
                !receipts
                    .into_iter()
                    .any(|(_, rc)| rc.leaf == leaf_name && rc.child.is_some())
            }),
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => true,
        RunScopeLookup::Error(_) => false,
    }
}

/// Kill and confirm removal of a `task-<task>-<attempt>` leaf; fails closed if still populated.
pub fn kill_and_confirm_task_leaf(
    common: &Path,
    run: &str,
    task: &str,
    attempt: u64,
    deadline: Instant,
) -> Result<TaskLeafKill, (String, u8)> {
    let leaf_name = format!("task-{task}-{attempt}");
    match lookup_run_scope(common, run) {
        RunScopeLookup::Unscoped => Ok(TaskLeafKill::Unscoped),
        RunScopeLookup::NoActiveScope { .. } => {
            let _ = remove_receipt_checked(common, run, &leaf_name);
            Ok(TaskLeafKill::EmptiedAndRemoved)
        }
        RunScopeLookup::Active { scope, .. } => {
            let leaf = match scope.open_leaf(&leaf_name) {
                Ok(Some(leaf)) => leaf,
                Ok(None) => {
                    let _ = remove_receipt_checked(common, run, &leaf_name);
                    return Ok(TaskLeafKill::EmptiedAndRemoved);
                }
                Err(_) => return Ok(TaskLeafKill::StillPopulatedOrRemaining),
            };
            let emptied = kill_leaf(&leaf, common, run, deadline)
                .map_err(|e| (format!("cancel task kill leaf {leaf_name}: {e}"), 1))?;
            if emptied && remove_leaf_strict(&leaf) {
                let _ = remove_receipt_checked(common, run, &leaf_name);
                Ok(TaskLeafKill::EmptiedAndRemoved)
            } else {
                Ok(TaskLeafKill::StillPopulatedOrRemaining)
            }
        }
        RunScopeLookup::ActiveGradeC { .. } => {
            let receipt = match read_receipt_checked(common, run, &leaf_name) {
                Ok(Some(receipt)) => receipt,
                Ok(None) => return Ok(TaskLeafKill::EmptiedAndRemoved),
                Err(_) => return Ok(TaskLeafKill::StillPopulatedOrRemaining),
            };
            let emptied = kill_grade_c_leaf(common, run, &receipt, deadline)
                .map_err(|e| (format!("cancel task kill grade C leaf {leaf_name}: {e}"), 1))?;
            if emptied {
                let _ = remove_receipt_checked(common, run, &leaf_name);
                Ok(TaskLeafKill::EmptiedAndRemoved)
            } else {
                Ok(TaskLeafKill::StillPopulatedOrRemaining)
            }
        }
        RunScopeLookup::Error(_) => Ok(TaskLeafKill::StillPopulatedOrRemaining),
    }
}

fn leaf_matches_verify_dir(leaf_name: &str, dir_name: &str) -> bool {
    if !dir_name.is_empty() && dir_name.bytes().all(|b| b.is_ascii_digit()) {
        let v_exact = format!("verify-{dir_name}");
        let v_pref = format!("verify-{dir_name}-");
        let p_exact = format!("provision-{dir_name}");
        let p_pref = format!("provision-{dir_name}-");
        leaf_name == v_exact
            || leaf_name.starts_with(&v_pref)
            || leaf_name == p_exact
            || leaf_name.starts_with(&p_pref)
    } else if dir_name.starts_with("review-") {
        let r_pref = format!("{dir_name}-");
        leaf_name == dir_name || leaf_name.starts_with(&r_pref)
    } else {
        false
    }
}

fn should_skip_inscope_sweep(common: &Path, run: &str) -> bool {
    if seams::disabled("inleaf_no_sweep") {
        return false;
    }
    // Skip (fail closed -> `false`) from ANY in-scope leaf (including `ControlOrTaskLeaf`)
    // or classification `Error`; callers MUST sweep abandoned leaves BEFORE joining `control-<pid>` (#165 M4).
    !matches!(
        principal::classify_scope(Some(common), Some(run)),
        principal::ScopeClass::Outside
    )
}

fn desired_is_live_locked(dir: &RunDir, run: &str) -> bool {
    let Ok(bytes) = dir.read_ledger() else {
        return false;
    };
    let read = af_core::read(&bytes, run);
    if read.error.is_some() {
        return false;
    }
    matches!(desired_state_checked(dir, &read), Ok(DesiredState::Live))
}

/// Lock-safe leaf cleanup before `verify::sweep_scoped` deletes an abandoned verify/review
/// directory (M0.md §4 K4 #3, CONTRACTS.md §6.1).
///
/// Re-checks `desired == live` under `run.lock`, treats corrupt/unreadable receipts fail-closed,
/// requires `kill_leaf == Ok(true)` AND `Leaf::remove() == Ok(true)` (never `Ok(false)`), and
/// ONLY removes receipts after leaf removal succeeds.
pub fn sweep_abandoned_verify_leaves(
    dir: &RunDir,
    common: &Path,
    run: &str,
    dir_name: &str,
    _lock: &RunLock,
) -> bool {
    // Returning `false` when skipping in-scope sweep guarantees callers preserve abandoned
    // verify/review directories instead of deleting them while orphan leaves may still run (#152 B1, #153 M2).
    if should_skip_inscope_sweep(common, run) {
        return false;
    }
    let scope = match lookup_run_scope(common, run) {
        RunScopeLookup::Active { scope, .. } => scope,
        RunScopeLookup::ActiveGradeC { .. } => {
            return sweep_abandoned_grade_c_leaves(dir, common, run, |name| {
                leaf_matches_verify_dir(name, dir_name)
            });
        }
        RunScopeLookup::Unscoped | RunScopeLookup::NoActiveScope { .. } => return true,
        RunScopeLookup::Error(_) => return false,
    };
    if !desired_is_live_locked(dir, run) {
        return false;
    }
    let Ok(leaves) = scope_leaves_for_run_ro(common, run, &scope) else {
        return false;
    };
    let mut all_clear = true;
    for leaf in leaves {
        let name = leaf.name().to_owned();
        if !leaf_matches_verify_dir(&name, dir_name) {
            continue;
        }
        // Fail closed on live supervisor OR corrupt/unreadable receipt!
        match read_receipt_checked(common, run, &name) {
            Ok(Some(receipt)) if receipt_supervisor_alive(&receipt) => {
                all_clear = false;
                continue;
            }
            Ok(Some(_)) | Ok(None) => {}
            Err(_) => {
                all_clear = false;
                continue;
            }
        }
        let emptied =
            kill_leaf(&leaf, common, run, Instant::now() + KILL_TIMEOUT).unwrap_or_default();
        if !emptied {
            all_clear = false;
            continue;
        }
        if remove_unaborted_leaf(dir, &leaf, Instant::now() + CLEANUP_LOCK_TIMEOUT) {
            let _ = remove_receipt_checked(common, run, &name);
        } else {
            all_clear = false;
        }
    }
    all_clear
}

/// Lock-safe cleanup of abandoned `review-*` leaves before a new review job launches
/// (M0.md §4 K4, CONTRACTS.md §6.1).
pub fn sweep_abandoned_review_leaves(
    dir: &RunDir,
    common: &Path,
    run: &str,
    _lock: &RunLock,
) -> bool {
    if should_skip_inscope_sweep(common, run) {
        return false;
    }
    let scope = match lookup_run_scope(common, run) {
        RunScopeLookup::Active { scope, .. } => scope,
        RunScopeLookup::ActiveGradeC { .. } => {
            return sweep_abandoned_grade_c_leaves(dir, common, run, |name| {
                name.starts_with("review-")
            });
        }
        RunScopeLookup::Unscoped | RunScopeLookup::NoActiveScope { .. } => return true,
        RunScopeLookup::Error(_) => return false,
    };
    if !desired_is_live_locked(dir, run) {
        return false;
    }
    let Ok(leaves) = scope_leaves_for_run_ro(common, run, &scope) else {
        return false;
    };
    let mut all_clear = true;
    for leaf in leaves {
        let name = leaf.name().to_owned();
        if !name.starts_with("review-") {
            continue;
        }
        match read_receipt_checked(common, run, &name) {
            Ok(Some(receipt)) if receipt_supervisor_alive(&receipt) => {
                all_clear = false;
                continue;
            }
            Ok(Some(_)) | Ok(None) => {}
            Err(_) => {
                all_clear = false;
                continue;
            }
        }
        let emptied =
            kill_leaf(&leaf, common, run, Instant::now() + KILL_TIMEOUT).unwrap_or_default();
        if !emptied {
            all_clear = false;
            continue;
        }
        if remove_unaborted_leaf(dir, &leaf, Instant::now() + CLEANUP_LOCK_TIMEOUT) {
            let _ = remove_receipt_checked(common, run, &name);
        } else {
            all_clear = false;
        }
    }
    all_clear
}

fn sweep_abandoned_grade_c_leaves(
    dir: &RunDir,
    common: &Path,
    run: &str,
    matches_leaf: impl Fn(&str) -> bool,
) -> bool {
    if !desired_is_live_locked(dir, run) {
        return false;
    }
    let Ok(receipts) = list_grade_c_receipts_checked(common, run) else {
        return false;
    };
    let mut all_clear = true;
    for (name, receipt) in receipts {
        if !matches_leaf(&name) {
            continue;
        }
        if receipt_supervisor_alive(&receipt) {
            all_clear = false;
            continue;
        }
        let emptied = kill_grade_c_leaf(common, run, &receipt, Instant::now() + KILL_TIMEOUT)
            .unwrap_or_default();
        if emptied {
            let _ = remove_receipt_checked(common, run, &name);
        } else {
            all_clear = false;
        }
    }
    all_clear
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RUN: &str = "0194b8c0-1234-7000-8000-000000000001";

    #[cfg(target_os = "linux")]
    #[test]
    fn continue_result_reads_from_the_spawned_writer() {
        use std::process::Stdio;

        const ENDPOINT: &str = "AF_TEST_CONTINUE_CHANNEL_FD";
        let report = "continue result\n".repeat(2048);
        if let Ok(fd) = std::env::var(ENDPOINT) {
            let file =
                af_sandbox::supervise::dup_inherited_fd_to_file(fd.parse().unwrap()).unwrap();
            let mut socket = UnixStream::from(OwnedFd::from(file));
            authorize_continue_resume(&mut socket, rustix::process::getppid().unwrap()).unwrap();
            socket.write_all(report.as_bytes()).unwrap();
            return;
        }

        let (receiver, writer) = UnixStream::pair().unwrap();
        for socket in [&receiver, &writer] {
            rustix::net::sockopt::set_socket_passcred(socket, true).unwrap();
        }
        receiver.set_read_timeout(Some(GATE_LOCK_TIMEOUT)).unwrap();
        rustix::io::fcntl_setfd(&writer, rustix::io::FdFlags::empty()).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "scope::tests::continue_result_reads_from_the_spawned_writer",
            ])
            .env(ENDPOINT, writer.as_raw_fd().to_string())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        drop(writer);
        let mut channel = ContinueChannel {
            socket: &receiver,
            sender: rustix::process::Pid::from_child(&child),
            forward_signals: false,
        };
        let mut challenge = [0; 16];
        channel.read_exact(&mut challenge).unwrap();
        (&receiver).write_all(&challenge).unwrap();
        let mut actual = String::new();
        channel.read_to_string(&mut actual).unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(actual, report);
    }

    #[test]
    fn deferred_task_stop_rechecks_receipt_after_run_lock_contention() {
        let common = std::env::temp_dir().join(format!(
            "af-deferred-task-stop-{}-{}",
            std::process::id(),
            next_tmp_seq()
        ));
        let run_path = scope_run_path(&common, SAMPLE_RUN);
        fs::create_dir_all(&run_path).unwrap();
        let dir = RunDir::open(&common, SAMPLE_RUN).unwrap();
        let cleanup_dir = RunDir::open(&common, SAMPLE_RUN).unwrap();
        let reconcile_lock = dir.lock_timeout(Duration::ZERO).unwrap();
        let original = LeafReceipt {
            schema: RECEIPT_SCHEMA,
            state: "admitted".into(),
            run: SAMPLE_RUN.into(),
            leaf: "task-t1-1".into(),
            role: "worker".into(),
            task: "t1".into(),
            attempt: 1,
            supervisor: self_process_stamp().unwrap(),
            boot_id: current_boot_id(),
            created: 1,
            child: Some(ProcessStamp {
                pid: 42,
                start_time: 7,
            }),
            child_unique_id: None,
            pgid: None,
            pgid_leader_start_time: None,
            worktree: None,
            argv0: None,
            leader: None,
            leader_start_time: None,
            sid: None,
            origin: None,
            group_keeper: None,
            witnessed_members: BTreeSet::new(),
        };
        write_receipt(&common, SAMPLE_RUN, &original).unwrap();
        let error = cleanup_dir
            .lock_timeout(Duration::from_millis(20))
            .err()
            .unwrap();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(remove_paused_receipts_checked(&common, SAMPLE_RUN).unwrap());
        drop(reconcile_lock);
        let log_lock = cleanup_dir.lock_timeout(Duration::from_secs(2)).unwrap();
        let confirm = |leaf_state| {
            confirm_deferred_task_cleanup(&log_lock, &common, SAMPLE_RUN, &original, || leaf_state)
        };
        assert!(confirm(Ok(true)));
        assert!(!confirm(Ok(false)));
        assert!(!confirm(Err(io::Error::other("unreadable cgroup.events"))));
        let mut foreign = original.clone();
        foreign.supervisor.start_time += 1;
        write_receipt(&common, SAMPLE_RUN, &foreign).unwrap();
        assert!(!confirm(Ok(true)));
        remove_receipt_checked(&common, SAMPLE_RUN, &original.leaf).unwrap();
        assert!(!confirm(Ok(true)));
        fs::write(run_path.join("scope/task-t1-1.json"), b"invalid receipt").unwrap();
        assert!(!confirm(Ok(true)));
        drop(log_lock);
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn paused_verify_cleanup_preserves_both_caches_for_abort() {
        let common = std::env::temp_dir().join(format!(
            "af-paused-caches-{}-{}",
            std::process::id(),
            next_tmp_seq()
        ));
        let state = common.join("state");
        let verify = state.join("verify/repo").join(SAMPLE_RUN);
        let state_cache = state.join("cache").join(SAMPLE_RUN);
        let repo_cache = common.join("agent-flow/cache").join(SAMPLE_RUN);
        for dir in [&verify, &state_cache, &repo_cache] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("marker"), b"fixture").unwrap();
        }
        fs::write(common.join("agent-flow/repo-id"), b"repo\n").unwrap();
        remove_run_verify(&common, SAMPLE_RUN, Some(&state), &[]).unwrap();
        assert!(!has_residual_verify(SAMPLE_RUN, Some(&state)));
        for dir in [&state_cache, &repo_cache] {
            assert_eq!(fs::read(dir.join("marker")).unwrap(), b"fixture");
        }
        remove_run_verify_and_caches(&common, SAMPLE_RUN, Some(&state), &[], None).unwrap();
        assert!(!has_residual_verify_or_cache(
            &common,
            SAMPLE_RUN,
            Some(&state),
            &[],
        ));
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn paused_cleanup_keeps_only_the_live_task_supervisors_admitted_receipt() {
        let common = std::env::temp_dir().join(format!(
            "af-paused-task-receipts-{}-{}",
            std::process::id(),
            next_tmp_seq()
        ));
        fs::create_dir_all(scope_run_path(&common, SAMPLE_RUN)).unwrap();
        let dir = RunDir::open(&common, SAMPLE_RUN).unwrap();
        let lock = dir.lock_timeout(Duration::ZERO).unwrap();
        let admitted = LeafReceipt {
            schema: RECEIPT_SCHEMA,
            state: "admitted".into(),
            run: SAMPLE_RUN.into(),
            leaf: "task-t1-1".into(),
            role: "worker".into(),
            task: "t1".into(),
            attempt: 1,
            supervisor: self_process_stamp().unwrap(),
            boot_id: current_boot_id(),
            created: 1,
            child: Some(ProcessStamp {
                pid: 42,
                start_time: 7,
            }),
            child_unique_id: None,
            pgid: None,
            pgid_leader_start_time: None,
            worktree: None,
            argv0: None,
            leader: None,
            leader_start_time: None,
            sid: None,
            origin: None,
            group_keeper: None,
            witnessed_members: BTreeSet::new(),
        };
        let preparing = LeafReceipt {
            leaf: "task-t2-1".into(),
            task: "t2".into(),
            state: "preparing".into(),
            child: None,
            ..admitted.clone()
        };
        let dead = LeafReceipt {
            leaf: "task-t3-1".into(),
            task: "t3".into(),
            boot_id: "previous-boot".into(),
            ..admitted.clone()
        };
        let verify = LeafReceipt {
            leaf: "verify-7".into(),
            role: "verify".into(),
            ..admitted.clone()
        };
        for receipt in [&admitted, &preparing, &dead, &verify] {
            write_receipt(&common, SAMPLE_RUN, receipt).unwrap();
        }

        assert!(remove_paused_receipts_checked(&common, SAMPLE_RUN).unwrap());
        assert_eq!(
            read_receipt_checked(&common, SAMPLE_RUN, &admitted.leaf).unwrap(),
            Some(admitted.clone())
        );
        for leaf in [
            preparing.leaf.as_str(),
            dead.leaf.as_str(),
            verify.leaf.as_str(),
            "task-t4-1",
        ] {
            assert_eq!(
                read_receipt_checked(&common, SAMPLE_RUN, leaf).unwrap(),
                None
            );
        }
        remove_receipt_checked(&common, SAMPLE_RUN, &admitted.leaf).unwrap();
        assert!(!remove_paused_receipts_checked(&common, SAMPLE_RUN).unwrap());
        assert!(!scope_run_path(&common, SAMPLE_RUN).join("scope").exists());
        drop(lock);
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn intent_publication_and_nonterminal_cleanup_share_commit_gate() {
        let tmp = std::env::temp_dir().join(format!(
            "af-intent-cleanup-{}-{}",
            std::process::id(),
            next_tmp_seq()
        ));
        fs::create_dir_all(scope_run_path(&tmp, SAMPLE_RUN)).unwrap();
        let dir = RunDir::open(&tmp, SAMPLE_RUN).unwrap();
        let run_lock = dir.lock_timeout(Duration::ZERO).unwrap();
        let gate = dir.lock_commit_gate(Duration::ZERO).unwrap().unwrap();
        let stalled = publish_abort_intent_with_opts(
            &tmp,
            SAMPLE_RUN,
            AbortCause::User,
            None,
            Some(Instant::now()),
        );
        assert_eq!(stalled.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(read_abort_intent(&tmp, SAMPLE_RUN).unwrap().is_none());
        drop(gate);

        assert_eq!(
            without_abort_intent(&dir, Instant::now(), || {
                #[cfg(target_os = "linux")]
                assert!(!dir.has_checked("commit.gate.owner")?);
                Ok(42)
            })
            .unwrap(),
            Some(42)
        );
        assert!(publish_abort_intent(&tmp, SAMPLE_RUN, AbortCause::User).unwrap());
        assert_eq!(
            without_abort_intent(&dir, Instant::now(), || -> io::Result<()> {
                panic!("cleanup ran after abort.intent publication")
            })
            .unwrap(),
            None,
        );

        drop(run_lock);
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn pause_request_lock_serializes_publish_and_checked_delete() {
        let tmp = std::env::temp_dir().join(format!(
            "af-pause-request-{}-{}",
            std::process::id(),
            next_tmp_seq()
        ));
        fs::create_dir_all(tmp.join("agent-flow").join("runs").join(SAMPLE_RUN)).unwrap();
        let owner = ProcessStamp {
            pid: 123,
            start_time: 456,
        };
        let publish = || publish_pause_request(&tmp, SAMPLE_RUN, "worker-1", owner, "boot");
        let remove = |request: &ObservedPauseRequest| {
            remove_pause_request_if_matching(&tmp, SAMPLE_RUN, request, Instant::now())
        };

        let (publisher, durable) = publish().unwrap();
        assert!(durable);
        let old = read_pause_request(&tmp, SAMPLE_RUN).unwrap().unwrap();
        assert_eq!(remove(&old).unwrap_err().kind(), io::ErrorKind::TimedOut);
        drop(publisher);
        let (duplicate, durable) = publish().unwrap();
        assert!(durable);
        assert!(
            old.matches(&duplicate.read(SAMPLE_RUN).unwrap().unwrap())
                .unwrap()
        );
        drop(duplicate);
        let held = PauseRequestLock::acquire(&tmp, SAMPLE_RUN, Instant::now()).unwrap();
        assert_eq!(remove(&old).unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(publish().err().unwrap().kind(), io::ErrorKind::TimedOut);
        let temp = tmp
            .join("agent-flow")
            .join("runs")
            .join(SAMPLE_RUN)
            .join("pause.request.tmp.123.1");
        fs::write(&temp, b"partial").unwrap();
        assert!(has_pause_request_residue(&tmp, SAMPLE_RUN).unwrap());
        assert_eq!(
            remove_pause_request_residue(&tmp, SAMPLE_RUN, Instant::now())
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert!(temp.exists());
        drop(held);

        assert!(remove(&old).unwrap());
        assert!(has_pause_request_residue(&tmp, SAMPLE_RUN).unwrap());
        assert!(remove_pause_request_residue(&tmp, SAMPLE_RUN, Instant::now()).unwrap());
        assert!(!temp.exists());
        assert!(!has_pause_request_residue(&tmp, SAMPLE_RUN).unwrap());
        publish().unwrap();
        assert!(!remove(&old).unwrap());
        let new = read_pause_request(&tmp, SAMPLE_RUN).unwrap().unwrap();
        assert!(remove(&new).unwrap());
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn publish_pause_request_replaces_stale_owner_and_rejects_live_owner() {
        use std::os::unix::fs::MetadataExt;

        let tmp = std::env::temp_dir().join(format!(
            "af-pause-request-replace-{}-{}",
            std::process::id(),
            next_tmp_seq()
        ));
        fs::create_dir_all(tmp.join("agent-flow").join("runs").join(SAMPLE_RUN)).unwrap();

        let old_owner = ProcessStamp {
            pid: 999_999,
            start_time: 111,
        };
        let (stale_lock, _) =
            publish_pause_request(&tmp, SAMPLE_RUN, "worker-1", old_owner, "stale-boot").unwrap();
        drop(stale_lock);
        let old_ino = fs::metadata(
            tmp.join("agent-flow")
                .join("runs")
                .join(SAMPLE_RUN)
                .join("pause.request"),
        )
        .unwrap()
        .ino();

        let live_owner = self_process_stamp().unwrap();
        let boot = current_boot_id();
        write_receipt(
            &tmp,
            SAMPLE_RUN,
            &LeafReceipt {
                schema: RECEIPT_SCHEMA,
                state: "admitted".to_owned(),
                run: SAMPLE_RUN.to_owned(),
                leaf: "worker-1".to_owned(),
                role: "worker".to_owned(),
                task: "t1".to_owned(),
                attempt: 1,
                supervisor: live_owner,
                boot_id: boot.clone(),
                created: 1,
                child: Some(live_owner),
                child_unique_id: None,
                pgid: None,
                pgid_leader_start_time: None,
                worktree: None,
                argv0: Some("worker".to_owned()),
                leader: None,
                leader_start_time: None,
                sid: None,
                origin: None,
                group_keeper: None,
                witnessed_members: BTreeSet::new(),
            },
        )
        .unwrap();

        let (live_lock, durable) =
            publish_pause_request(&tmp, SAMPLE_RUN, "worker-1", live_owner, &boot).unwrap();
        assert!(durable);
        let observed = live_lock.read(SAMPLE_RUN).unwrap().unwrap();
        assert_eq!(observed.request.supervisor, live_owner);
        assert_eq!(observed.request.boot_id, boot);
        let new_ino = fs::metadata(
            tmp.join("agent-flow")
                .join("runs")
                .join(SAMPLE_RUN)
                .join("pause.request"),
        )
        .unwrap()
        .ino();
        assert_ne!(old_ino, new_ino);
        drop(live_lock);

        let third_owner = ProcessStamp {
            pid: live_owner.pid + 1,
            start_time: live_owner.start_time + 1,
        };
        let err = publish_pause_request(&tmp, SAMPLE_RUN, "worker-1", third_owner, &boot)
            .err()
            .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn worker_leaf_reuse_requires_the_target_run_owner() {
        let other_run = "0194b8c0-1234-7000-8000-000000000002";
        let common =
            std::env::temp_dir().join(format!("af-scope-leaf-owner-{}", std::process::id()));
        let enter = |run, caller| {
            let run_dir = common.join("agent-flow").join("runs").join(run);
            fs::create_dir_all(&run_dir).unwrap();
            let mut genesis = crate::start::record(
                "run.created",
                serde_json::json!({
                    "kit_version": "v",
                    "render_format": "r",
                    "pricing_digest": "p",
                    "prompt_protocol_digest": "q",
                    "providers": [],
                    "host_compat": {"host": "generic", "registered": false, "roles": []},
                    "enforcement": "none",
                    "integration_base_oid": "aaaa",
                    "cost": {"coverage": "controller_spawned_only"},
                }),
                serde_json::json!({"kind": "human"}),
                None,
                None,
            );
            genesis.insert("run".into(), serde_json::json!(run));
            let line = af_core::ledger::seal_genesis(run, genesis).unwrap();
            fs::write(run_dir.join("ledger.jsonl"), line).unwrap();
            let dir = RunDir::open(&common, run).unwrap();
            let lock = dir.lock().unwrap();
            enter_control_scope_locked_for_caller(
                ControlScopeTarget {
                    dir: &dir,
                    leader: &common,
                    common: &common,
                    run,
                },
                lock,
                false,
                None,
                caller,
            )
            .map(|(ctx, _)| ctx)
        };
        let worker = (
            principal::ScopeClass::WorkerLeaf,
            principal::CallerScope::Run(SAMPLE_RUN.to_owned()),
        );

        let same_run = enter(SAMPLE_RUN, worker.clone());
        let cross_run = enter(other_run, worker);
        let _ = fs::remove_dir_all(&common);

        assert!(matches!(
            same_run,
            Ok(WorkScopeContext::InWorkerLeaf { scope_env: _ })
        ));
        let (message, code) = cross_run
            .err()
            .expect("cross-run worker leaf must be refused");
        assert_eq!(code, 2);
        assert!(message.starts_with("forbidden_in_leaf:"));
        assert!(message.contains("cross-run"));
        assert!(message.contains(SAMPLE_RUN));
        assert!(message.contains(other_run));
    }

    #[test]
    fn control_leaf_reuse_requires_the_target_run_owner() {
        let other_run = "0194b8c0-1234-7000-8000-000000000002";
        let common =
            std::env::temp_dir().join(format!("af-scope-control-owner-{}", std::process::id()));
        let enter = |run, caller| {
            let run_dir = common.join("agent-flow").join("runs").join(run);
            fs::create_dir_all(&run_dir).unwrap();
            let mut genesis = crate::start::record(
                "run.created",
                json!({
                    "kit_version": "2.0.0-alpha.0",
                    "render_format": "1",
                    "pricing_digest": "0".repeat(64),
                    "prompt_protocol_digest": "0".repeat(64),
                    "providers": [],
                    "host_compat": {"host": "claude", "registered": false, "roles": []},
                    "enforcement": "none",
                    "integration_base_oid": "0".repeat(40),
                    "cost": {"coverage": "controller_spawned_only"},
                }),
                crate::start::controller_actor(),
                None,
                None,
            );
            genesis.insert("run".into(), json!(run));
            let ledger = af_core::ledger::seal_genesis(run, genesis).unwrap();
            fs::write(run_dir.join("ledger.jsonl"), ledger).unwrap();
            let dir = RunDir::open(&common, run).unwrap();
            let lock = dir.lock().unwrap();
            enter_control_scope_locked_for_caller(
                ControlScopeTarget {
                    dir: &dir,
                    leader: &common,
                    common: &common,
                    run,
                },
                lock,
                false,
                None,
                caller,
            )
            .map(|(ctx, _)| ctx)
        };
        let control = (
            principal::ScopeClass::ControlOrTaskLeaf,
            principal::CallerScope::Run(SAMPLE_RUN.to_owned()),
        );
        let unowned = (
            principal::ScopeClass::ControlOrTaskLeaf,
            principal::CallerScope::UnownedOrError,
        );

        let same_run = enter(SAMPLE_RUN, control.clone());
        let cross_run = enter(other_run, control);
        let unowned_err = enter(SAMPLE_RUN, unowned);
        let _ = fs::remove_dir_all(&common);

        assert!(matches!(same_run, Ok(WorkScopeContext::Unscoped)));
        let (cross_msg, cross_code) = cross_run
            .err()
            .expect("cross-run control leaf must be refused");
        assert_eq!(cross_code, 2);
        assert!(cross_msg.starts_with("forbidden_in_leaf:"));
        assert!(cross_msg.contains("cross-run"));
        assert!(cross_msg.contains(SAMPLE_RUN));
        assert!(cross_msg.contains(other_run));

        let (unowned_msg, unowned_code) = unowned_err
            .err()
            .expect("unowned control leaf must be refused");
        assert_eq!(unowned_code, 2);
        assert!(unowned_msg.starts_with("forbidden_in_leaf:"));
        assert!(unowned_msg.contains(SAMPLE_RUN));
    }

    #[test]
    fn parse_exec_supports_task_role_and_validates_task_name() {
        let parsed = parse(&[
            "exec",
            "--run",
            SAMPLE_RUN,
            "--role",
            "task",
            "--task",
            "t1-build",
            "--attempt",
            "2",
            "--",
            "/bin/true",
        ])
        .expect("task role must parse");
        assert_eq!(
            parsed,
            ScopeCommand::Exec(ScopeExecOpts {
                run: SAMPLE_RUN.to_owned(),
                role: "task".to_owned(),
                task: Some("t1-build".to_owned()),
                attempt: 2,
                stdio: StdioMode::Inherit,
                status: None,
                argv: vec!["/bin/true".to_owned()],
            })
        );
        assert_eq!(
            parse(&[
                "exec",
                "--run",
                SAMPLE_RUN,
                "--role",
                "task",
                "--attempt",
                "1",
                "--",
                "/bin/true",
            ]),
            None
        );
        assert_eq!(
            parse(&[
                "exec",
                "--run",
                SAMPLE_RUN,
                "--role",
                "task",
                "--task",
                "Bad_Task",
                "--attempt",
                "1",
                "--",
                "/bin/true",
            ]),
            None
        );
        assert_eq!(
            parse_task_leaf_name("task-t1-build-2"),
            Some(("t1-build", 2))
        );
        assert_eq!(parse_task_leaf_name("worker-1"), None);
    }

    #[test]
    fn stale_pause_request_cannot_remove_replacement() {
        let common = std::env::temp_dir().join(format!(
            "af-pause-replacement-{}-{}",
            std::process::id(),
            next_tmp_seq()
        ));
        let run_dir = common.join("agent-flow").join("runs").join(SAMPLE_RUN);
        fs::create_dir_all(&run_dir).unwrap();
        let supervisor = ProcessStamp {
            pid: std::process::id(),
            start_time: 0,
        };
        let (first_lock, _) =
            publish_pause_request(&common, SAMPLE_RUN, "worker-1", supervisor, "boot-a").unwrap();
        drop(first_lock);
        let observed = read_pause_request(&common, SAMPLE_RUN).unwrap().unwrap();
        assert!(pause_request_is_stale(&common, &observed.request).unwrap());
        let lock =
            PauseRequestLock::acquire(&common, SAMPLE_RUN, Instant::now() + Duration::from_secs(1))
                .unwrap();
        std::thread::scope(|threads| {
            let publish = threads.spawn(|| {
                publish_pause_request(&common, SAMPLE_RUN, "worker-2", supervisor, "boot-b")
            });
            let remove = threads.spawn(|| {
                remove_pause_request_if_matching(
                    &common,
                    SAMPLE_RUN,
                    &observed,
                    Instant::now() + Duration::from_millis(50),
                )
            });
            assert_eq!(
                publish.join().unwrap().err().unwrap().kind(),
                io::ErrorKind::TimedOut
            );
            assert_eq!(
                remove.join().unwrap().unwrap_err().kind(),
                io::ErrorKind::TimedOut
            );
        });
        drop(lock);
        assert_eq!(
            read_pause_request(&common, SAMPLE_RUN)
                .unwrap()
                .unwrap()
                .request,
            observed.request
        );
        let (second_lock, _) =
            publish_pause_request(&common, SAMPLE_RUN, "worker-2", supervisor, "boot-b").unwrap();
        drop(second_lock);

        assert!(
            !remove_pause_request_if_matching(
                &common,
                SAMPLE_RUN,
                &observed,
                Instant::now() + Duration::from_secs(1),
            )
            .unwrap()
        );
        let current = read_pause_request(&common, SAMPLE_RUN).unwrap().unwrap();
        assert_eq!(current.request.leaf, "worker-2");
        assert_eq!(current.request.boot_id, "boot-b");
        assert!(
            remove_pause_request_if_matching(
                &common,
                SAMPLE_RUN,
                &current,
                Instant::now() + Duration::from_secs(1),
            )
            .unwrap()
        );
        assert!(read_pause_request(&common, SAMPLE_RUN).unwrap().is_none());
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn verify_residual_check_matches_cleanup_repo_ids() {
        let base = std::env::temp_dir().join(format!(
            "af-verify-residual-{}-{}",
            std::process::id(),
            next_tmp_seq()
        ));
        let common = base.join("common");
        let state = base.join("state");
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        fs::write(common.join("agent-flow/repo-id"), b"local\n").unwrap();
        let local = state.join("verify/local").join(SAMPLE_RUN);
        let foreign = state.join("verify/foreign").join(SAMPLE_RUN);
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&foreign).unwrap();

        assert!(check_residual_verify_or_cache(&common, SAMPLE_RUN, Some(&state), &[]).unwrap());
        remove_run_verify_and_caches(&common, SAMPLE_RUN, Some(&state), &[], None).unwrap();
        assert!(!local.exists());
        assert!(foreign.is_dir());
        assert!(!check_residual_verify_or_cache(&common, SAMPLE_RUN, Some(&state), &[]).unwrap());
        fs::write(state.join("cache"), b"not a directory").unwrap();
        assert!(check_residual_verify_or_cache(&common, SAMPLE_RUN, Some(&state), &[]).is_err());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn parse_scope_init_variants() {
        assert_eq!(
            parse(&["init"]),
            Some(ScopeCommand::Init {
                root: None,
                delegate: false,
                grade: None,
            })
        );
        assert_eq!(
            parse(&["init", "--delegate"]),
            Some(ScopeCommand::Init {
                root: None,
                delegate: true,
                grade: None,
            })
        );
        assert_eq!(parse(&["keeper"]), Some(ScopeCommand::Keeper));
        assert_eq!(
            parse(&["init", "--grade", "C"]),
            Some(ScopeCommand::Init {
                root: None,
                delegate: false,
                grade: Some("C".to_owned()),
            })
        );
        assert_eq!(
            parse(&["init", "--root", "/sys/fs/cgroup/afdesk"]),
            Some(ScopeCommand::Init {
                root: Some(PathBuf::from("/sys/fs/cgroup/afdesk")),
                delegate: false,
                grade: None,
            })
        );
        assert_eq!(
            parse(&["init", "--root", "relative/path", "--grade", "C"]),
            Some(ScopeCommand::Init {
                root: Some(PathBuf::from("relative/path")),
                delegate: false,
                grade: Some("C".to_owned()),
            })
        );
        for bad in [
            &[][..],
            &["exec"][..],
            &["init", "--root"][..],
            &["init", "--root", ""][..],
            &["init", "--root", "--bogus"][..],
            &["init", "--root", "/a", "--root", "/b"][..],
            &["init", "--root", "/a", "--delegate"][..],
            &["init", "--delegate", "--root", "/a"][..],
            &["init", "--delegate", "--grade", "C"][..],
            &["init", "--grade", "C", "--delegate"][..],
            &["init", "--grade"][..],
            &["init", "--grade", ""][..],
            &["init", "--grade", "--bogus"][..],
            &["init", "--grade", "A", "--grade", "C"][..],
            &["init", "--unknown"][..],
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn systemd_environment_decodes_quoted_config_paths() {
        let output = br#"HOME=/home/user
XDG_CONFIG_HOME=$'/tmp/config with spaces/%i $\x27quote\047 "double"\\dir\tline\nnext'
"#;
        assert_eq!(
            systemd_config_from_environment(output),
            Some(PathBuf::from(
                "/tmp/config with spaces/%i $'quote' \"double\"\\dir\tline\nnext"
            ))
        );
        assert_eq!(
            systemd_config_from_environment(
                br#"HOME="/tmp/home \$literal\"quote"
XDG_CONFIG_HOME=''
"#
            ),
            Some(PathBuf::from("/tmp/home $literal\"quote/.config"))
        );
        assert_eq!(systemd_config_from_environment(b"HOME=relative\n"), None);
    }

    #[test]
    fn worker_path_prefers_the_run_pin_over_the_parent_environment() {
        let config: ScopeJson = serde_json::from_value(json!({
            "schema": 1,
            "root": "/sys/fs/cgroup/afdesk",
            "grade": "A",
            "delegated": true,
            "path_env": "/pinned tool/bin:/usr/bin"
        }))
        .unwrap();
        let executable = std::env::current_exe().unwrap();
        let expected = format!(
            "{}:/pinned tool/bin:/usr/bin",
            executable.parent().unwrap().display()
        );
        assert_eq!(worker_path(&config), expected);
        let command = build_worker_command(
            &["true".into()],
            None,
            None,
            SAMPLE_RUN,
            "worker-1",
            &config,
        );
        assert!(command.get_envs().any(|(key, value)| key == "PATH" && value == Some(std::ffi::OsStr::new(&expected))));
    }

    #[test]
    fn worker_runtime_directory_rejects_real_entries_and_symlinks() {
        use std::os::unix::fs::symlink;
        use std::os::unix::net::SocketAddr;

        let parent = std::env::temp_dir().join(start::nonce().unwrap());
        fs::create_dir(&parent).unwrap();
        let mut runtime = WorkerRuntimeDir::plan(&parent).unwrap().unwrap();
        let path = runtime.parent.join(runtime.name());
        let target = parent.join("target");
        fs::create_dir(&target).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("sentinel"), "keep").unwrap();
        assert!(runtime.create().is_err());
        assert_eq!(fs::read(path.join("sentinel")).unwrap(), b"keep");
        fs::remove_dir_all(&path).unwrap();
        symlink(&target, &path).unwrap();
        assert!(runtime.create().is_err());
        fs::remove_file(&path).unwrap();

        runtime.create().unwrap();
        assert!(fs::read_dir(&path).unwrap().next().is_none());
        runtime.publish_alias().unwrap();
        let alias = runtime.alias();
        let socket_path = alias.join("provider.sock");
        assert!(SocketAddr::from_pathname(&socket_path).is_ok());
        {
            #[cfg(target_os = "linux")]
            let _socket = std::os::unix::net::UnixListener::bind(&socket_path).unwrap();
            #[cfg(not(target_os = "linux"))]
            fs::write(&socket_path, b"runtime file").unwrap();
            assert!(path.join("provider.sock").exists());
        }
        symlink(&target, path.join("link")).unwrap();
        runtime.cleanup().unwrap();
        runtime.cleanup().unwrap();
        assert!(!alias.is_symlink());
        assert!(!path.exists());
        assert!(target.is_dir());
        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn worker_runtime_sidecar_can_cleanup_with_a_corrupt_leaf_receipt() {
        let common = std::env::temp_dir().join(start::nonce().unwrap());
        let parent = worker_runtime_parent(&common, SAMPLE_RUN);
        fs::create_dir_all(&parent).unwrap();
        LeafReceipt::prepare_task(&common, SAMPLE_RUN, "worker-1", "t1", 1).unwrap();
        let runtime = WorkerRuntimeDir::prepare(&common, SAMPLE_RUN, "worker-1", &parent)
            .unwrap()
            .unwrap();
        runtime.publish_alias().unwrap();
        fs::write(parent.join("worker-1.json"), b"corrupt").unwrap();
        let alias = runtime.alias();
        assert!(alias.is_dir());

        let run_fd = open_run_dirfd(&common, SAMPLE_RUN).unwrap();
        remove_all_receipts_checked(&run_fd, &common, SAMPLE_RUN, None).unwrap();
        assert!(!alias.is_symlink());
        assert!(!parent.exists());
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn task_scope_admission_precedes_launch_publication() {
        let common = std::env::temp_dir().join(start::nonce().unwrap());
        let scope = worker_runtime_parent(&common, SAMPLE_RUN);
        fs::create_dir_all(&scope).unwrap();
        let leaf = "task-t1-1";
        let receipt = LeafReceipt::prepare_task(&common, SAMPLE_RUN, leaf, "t1", 1).unwrap();
        let receipt_path = scope.join(format!("{leaf}.json"));
        fs::remove_file(&receipt_path).unwrap();
        fs::create_dir(&receipt_path).unwrap();
        let published = std::cell::Cell::new(false);
        let publish = |admitted| {
            assert_eq!(
                read_receipt_checked(&common, SAMPLE_RUN, leaf)?,
                Some(admitted)
            );
            published.set(true);
            Ok(())
        };
        let child = receipt.supervisor;
        assert!(
            receipt
                .admit_task_then(&common, child, "provider", publish)
                .is_err()
        );
        assert!(!published.get());

        fs::remove_dir(receipt_path).unwrap();
        receipt
            .admit_task_then(&common, child, "provider", publish)
            .unwrap();
        assert!(published.get());
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn task_runtime_can_be_reclaimed_after_the_ledger_prefix_is_lost() {
        let root = std::env::temp_dir().join(start::nonce().unwrap());
        let common = root.join("repo");
        let scope = worker_runtime_parent(&common, SAMPLE_RUN);
        fs::create_dir_all(&scope).unwrap();
        let ledger = scope.parent().unwrap().join("ledger.jsonl");
        let leaf = "task-t1-2";
        let parent = root
            .join(format!("task-{SAMPLE_RUN}-t1-g2"))
            .join("scratch");
        fs::create_dir_all(&parent).unwrap();
        LeafReceipt::prepare_task(&common, SAMPLE_RUN, leaf, "t1", 2).unwrap();
        let runtime = WorkerRuntimeDir::prepare(&common, SAMPLE_RUN, leaf, &parent)
            .unwrap()
            .unwrap();
        runtime.publish_alias().unwrap();
        let runtime_path = runtime.alias().canonicalize().unwrap();
        fs::write(runtime_path.join("owned"), b"data").unwrap();
        fs::write(ledger, b"corrupt\n").unwrap();

        let sidecar_path = scope.join(format!("{leaf}.runtime"));
        let sidecar = fs::read(&sidecar_path).unwrap();
        let mut wrong_owner: Value = serde_json::from_slice(&sidecar).unwrap();
        wrong_owner["owner"]["leaf"] = json!("task-t1-3");
        fs::write(&sidecar_path, serde_json::to_vec(&wrong_owner).unwrap()).unwrap();
        assert!(
            remove_worker_runtime_at(
                &open(&scope, dir_nofollow_flags(), Mode::empty()).unwrap(),
                &common,
                SAMPLE_RUN,
                leaf,
            )
            .is_err()
        );
        assert!(runtime_path.join("owned").exists());
        assert!(runtime.alias().is_symlink());

        fs::write(sidecar_path, sidecar).unwrap();
        let run_fd = open_run_dirfd(&common, SAMPLE_RUN).unwrap();
        remove_all_receipts_checked(&run_fd, &common, SAMPLE_RUN, None).unwrap();
        remove_all_receipts_checked(&run_fd, &common, SAMPLE_RUN, None).unwrap();
        assert!(!runtime.alias().is_symlink());
        assert!(!runtime_path.exists());
        assert!(!scope.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn worker_runtime_cleanup_preserves_replaced_paths() {
        use std::os::unix::fs::symlink;

        let parent = std::env::temp_dir().join(start::nonce().unwrap());
        fs::create_dir(&parent).unwrap();
        let mut runtime = WorkerRuntimeDir::plan(&parent).unwrap().unwrap();
        runtime.create().unwrap();
        runtime.publish_alias().unwrap();
        let alias = runtime.alias();
        let path = runtime.parent.join(runtime.name());
        fs::rename(&path, parent.join("original")).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("sentinel"), "keep").unwrap();
        fs::remove_file(&alias).unwrap();
        symlink(&parent, &alias).unwrap();

        runtime.cleanup().unwrap();
        assert_eq!(fs::read_link(&alias).unwrap(), parent);
        assert_eq!(fs::read(path.join("sentinel")).unwrap(), b"keep");
        fs::remove_file(alias).unwrap();
        fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn systemd_exec_path_escapes_and_wraps_special_executable_names() {
        assert_eq!(
            systemd_exec_path(Path::new("/usr/local/bin/af")),
            "\"/usr/local/bin/af\""
        );
        assert_eq!(
            systemd_exec_path(Path::new("/tmp/af path %i ${HOME}")),
            "\"/tmp/af path %%i ${HOME}\""
        );
        assert_eq!(
            systemd_exec_path(Path::new("/tmp/af path %i \"quoted\" ${HOME}")),
            "/bin/sh -c 'exec \"$@\"' sh \"/tmp/af path %%i \\\"quoted\\\" ${HOME}\""
        );
        assert_eq!(
            systemd_exec_path(Path::new("/tmp/af's\\bin")),
            "/bin/sh -c 'exec \"$@\"' sh \"/tmp/af's\\\\bin\""
        );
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

    #[cfg(target_os = "linux")]
    #[test]
    fn grade_c_never_signals_a_previous_boots_worker_or_control() {
        use std::os::unix::process::CommandExt;

        let mut process = Command::new("/bin/sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = process.id();
        let stamp = ProcessStamp {
            pid,
            start_time: start_time_of(pid).unwrap(),
        };
        let worker = LeafReceipt {
            schema: RECEIPT_SCHEMA,
            state: "admitted".to_owned(),
            run: SAMPLE_RUN.to_owned(),
            leaf: "worker-1".to_owned(),
            role: "worker".to_owned(),
            task: String::new(),
            attempt: 1,
            supervisor: self_process_stamp().unwrap(),
            boot_id: "previous-boot".to_owned(),
            created: 0,
            child: Some(stamp),
            child_unique_id: None,
            pgid_leader_start_time: None,
            worktree: None,
            argv0: None,
            pgid: Some(pid),
            leader: Some(stamp),
            leader_start_time: Some(stamp.start_time),
            sid: None,
            origin: None,
            group_keeper: None,
            witnessed_members: BTreeSet::new(),
        };
        let control = LeafReceipt {
            leaf: format!("control-{pid}"),
            role: "control".to_owned(),
            supervisor: stamp,
            pgid: None,
            leader: None,
            leader_start_time: None,
            ..worker.clone()
        };
        let result = kill_grade_c_leaves(
            Path::new("/nonexistent"),
            SAMPLE_RUN,
            &[&worker, &control],
            Instant::now() + KILL_TIMEOUT,
            GradeCKillMode::Graceful,
        );
        let alive = process.try_wait().unwrap().is_none();
        if alive {
            process.kill().unwrap();
            process.wait().unwrap();
        }
        assert!(result.unwrap());
        assert!(alive);
    }

    #[test]
    fn a_damaged_ledger_keeps_the_gate_reachable_and_is_named_over_a_missing_provider() {
        let asked = |provider: &str| Ok::<_, (String, u8)>(provider.to_owned());
        let missing = |_: &str| Err::<String, _>(("tools_not_resolved".to_owned(), 78));
        let damaged = b"damaged\n";
        assert_eq!(
            resolve_ledger_worker(SAMPLE_RUN, damaged, None, asked),
            Ok("claude".to_owned())
        );
        let refused = resolve_ledger_worker(SAMPLE_RUN, damaged, None, missing).unwrap_err();
        assert_eq!(refused.1, 1);
        assert!(refused.0.contains("unreadable or damaged"), "{}", refused.0);
        let mut genesis = crate::start::record(
            "run.created",
            serde_json::json!({
                "kit_version": "v",
                "render_format": "r",
                "pricing_digest": "p",
                "prompt_protocol_digest": "q",
                "providers": [],
                "host_compat": {"host": "generic", "registered": false, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "aaaa",
                "cost": {"coverage": "controller_spawned_only"},
            }),
            serde_json::json!({"kind": "human"}),
            None,
            None,
        );
        genesis.insert("run".into(), serde_json::json!(SAMPLE_RUN));
        let clean = af_core::ledger::seal_genesis(SAMPLE_RUN, genesis).unwrap();
        assert_eq!(
            resolve_ledger_worker(SAMPLE_RUN, &clean, None, missing),
            Err(("tools_not_resolved".to_owned(), 78))
        );
    }

    #[test]
    fn build_work_argv_appends_recorded_exec_args_and_defaults_provider() {
        assert_eq!(work_provider(&[], None), "claude");
        assert_eq!(
            build_work_argv("/bin/claude".to_owned(), None),
            vec!["/bin/claude".to_owned()]
        );

        let req = crate::control::StartRequested {
            request_id: "0194b8c0-1234-7000-8000-000000000001".to_owned(),
            origin: "card:demo".to_owned(),
            run: SAMPLE_RUN.to_owned(),
            title: None,
            provider: Some("codex".to_owned()),
            host: None,
            start_args: None,
            reuse_checkout: None,
            scope_root: None,
            scope_delegated: None,
            exec_args: Some(vec!["--model".to_owned(), "gpt-5.3-codex".to_owned()]),
            by: "human".to_owned(),
        };
        assert_eq!(work_provider(&[], Some(&req)), "codex");
        assert_eq!(
            build_work_argv("/bin/codex".to_owned(), Some(&req)),
            vec![
                "/bin/codex".to_owned(),
                "--model".to_owned(),
                "gpt-5.3-codex".to_owned()
            ]
        );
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
            child_unique_id: None,
            pgid: None,
            pgid_leader_start_time: None,
            worktree: None,
            argv0: None,
            leader: None,
            leader_start_time: None,
            sid: None,
            origin: None,
            group_keeper: None,
            witnessed_members: BTreeSet::new(),
        };
        let s = serde_json::to_string(&prep).unwrap();
        assert!(!s.contains("child"));
        assert!(!s.contains("argv0"));
        assert_eq!(serde_json::from_str::<LeafReceipt>(&s).unwrap(), prep);
    }

    #[test]
    fn promotion_record_omits_default_user_cause_and_sets_via_promotion() {
        let rec_user =
            aborted_promotion_record(SAMPLE_RUN, Principal::Human, AbortCause::User, false);
        assert_eq!(rec_user["payload"]["via"], json!("promotion"));
        assert!(rec_user["payload"].get("cause").is_none());

        let rec_hold =
            aborted_promotion_record(SAMPLE_RUN, Principal::Human, AbortCause::Hold, false);
        assert_eq!(rec_hold["payload"]["via"], json!("promotion"));
        assert_eq!(rec_hold["payload"]["cause"], json!("hold"));
    }

    #[test]
    fn abort_intent_rejects_unknown_cause_and_fields() {
        let bad = r#"{"schema":1,"run":"0194b8c0-1234-7000-8000-000000000001","cause":"sk-secret","ts":1}"#;
        assert!(serde_json::from_str::<AbortIntent>(bad).is_err());
        let ok =
            r#"{"schema":1,"run":"0194b8c0-1234-7000-8000-000000000001","cause":"user","ts":1}"#;
        assert_eq!(
            serde_json::from_str::<AbortIntent>(ok).unwrap().cause,
            AbortCause::User
        );
    }

    #[test]
    fn safe_argv0_redacts_secret_shaped_values() {
        assert_eq!(safe_argv0("claude"), Some("claude".to_owned()));
        assert_eq!(
            safe_argv0("sk-ant-api03-1234567890abcdef1234567890abcdef"),
            Some("<redacted>".to_owned())
        );
    }

    #[test]
    fn confirm_frozen_fails_closed_on_scope_lookup_error() {
        let err_lookup = RunScopeLookup::Error("corrupt scope.json".to_owned());
        let ok = confirm_frozen_for_abort(
            &err_lookup,
            Path::new("/nonexistent"),
            SAMPLE_RUN,
            Instant::now() + Duration::from_secs(1),
        )
        .unwrap();
        assert!(!ok, "ScopeLookup::Error MUST NOT confirm frozen!");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn grade_d_abort_requires_scope_and_process_evidence() {
        let test_id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let common = std::env::temp_dir().join(format!("af-grade-d-scope-{test_id}"));
        let run_dir = common.join("agent-flow/runs").join(SAMPLE_RUN);
        let receipts = run_dir.join("scope");
        let receipt = receipts.join("worker-1.json");
        fs::create_dir_all(&receipts).unwrap();
        assert!(matches!(
            lookup_run_scope(&common, SAMPLE_RUN),
            RunScopeLookup::Unscoped
        ));
        fs::write(&receipt, b"{}").unwrap();

        let missing = lookup_run_scope(&common, SAMPLE_RUN);
        assert!(matches!(missing, RunScopeLookup::Error(_)));
        let deadline = Instant::now() + Duration::from_secs(1);
        assert!(!confirm_frozen_for_abort(&missing, &common, SAMPLE_RUN, deadline).unwrap());
        assert!(!confirm_empty_under_lock(&missing, &common, SAMPLE_RUN, deadline).0);

        let pin = ScopeJson {
            schema: SCOPE_SCHEMA,
            grade: GRADE_D.to_owned(),
            delegated: false,
            root: common.join("scopes"),
            state_root: Some(common.join("state")),
            path_env: None,
        };
        let pinned = lookup_macos_run_scope(&common, SAMPLE_RUN, Some(pin), false);
        assert!(matches!(pinned, RunScopeLookup::Active { .. }));
        assert!(!confirm_frozen_for_abort(&pinned, &common, SAMPLE_RUN, deadline).unwrap());
        assert!(!confirm_empty_under_lock(&pinned, &common, SAMPLE_RUN, deadline).0);
        assert_eq!(fs::read(&receipt).unwrap(), b"{}");

        fs::write(run_dir.join("scope.json"), b"{}").unwrap();
        let corrupt = lookup_run_scope(&common, SAMPLE_RUN);
        assert!(matches!(corrupt, RunScopeLookup::Error(_)));
        assert!(!confirm_frozen_for_abort(&corrupt, &common, SAMPLE_RUN, deadline).unwrap());
        assert!(!confirm_empty_under_lock(&corrupt, &common, SAMPLE_RUN, deadline).0);
        assert_eq!(fs::read(&receipt).unwrap(), b"{}");
        fs::remove_dir_all(&common).unwrap();
    }

    #[cfg(target_os = "macos")]
    fn grade_d_receipt(leaf: String, role: &str, child: ProcessStamp) -> LeafReceipt {
        let pgid = (role != "control").then_some(child.pid);
        LeafReceipt {
            schema: RECEIPT_SCHEMA,
            state: "admitted".to_owned(),
            run: SAMPLE_RUN.to_owned(),
            leaf,
            role: role.to_owned(),
            task: String::new(),
            attempt: 0,
            supervisor: child,
            boot_id: current_boot_id(),
            created: now_unix_secs(),
            child: Some(child),
            child_unique_id: pgid.and_then(|_| child_unique_id(child)),
            pgid,
            pgid_leader_start_time: pgid.map(|_| child.start_time),
            worktree: None,
            argv0: None,
            leader: None,
            leader_start_time: None,
            sid: None,
            origin: None,
            group_keeper: None,
            witnessed_members: BTreeSet::new(),
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn grade_d_control_frame_requires_current_process_and_owned_receipt() {
        use crate::control;
        use principal::{CallerScope, ScopeClass};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let common = std::env::temp_dir().join(format!("af-control-frame-{nonce}"));
        fs::create_dir_all(common.join("agent-flow/runs").join(SAMPLE_RUN)).unwrap();
        let stamp = self_process_stamp().unwrap();
        let leaf = format!("control-{}", stamp.pid);
        let mut receipt = grade_d_receipt(leaf.clone(), "control", stamp);
        assert!(principal::JoinedControl::enter(&common, SAMPLE_RUN, stamp).is_err());
        write_receipt(&common, SAMPLE_RUN, &receipt).unwrap();

        let joined = principal::JoinedControl::enter(&common, SAMPLE_RUN, stamp).unwrap();
        assert_eq!(
            principal::classify_scope(Some(&common), Some(SAMPLE_RUN)),
            ScopeClass::ControlOrTaskLeaf
        );
        assert_eq!(
            principal::caller_scope(Some(&common), Some(SAMPLE_RUN)),
            CallerScope::Run(SAMPLE_RUN.to_owned())
        );
        assert_eq!(principal::derive(), Principal::Worker);
        assert_eq!(control::self_in_scope_checked(None, None, None), Ok(true));
        assert_eq!(principal::refuse_joined_control_abort().unwrap_err().1, 2);
        let abort = crate::lifecycle::abort_cmd_with_opts(
            &crate::lifecycle::Select {
                run: Some(SAMPLE_RUN.to_owned()),
                worktree: None,
            },
            None,
            None,
        );
        assert_eq!(abort.unwrap_err().1, 2);
        assert!(
            !common
                .join("agent-flow/runs")
                .join(SAMPLE_RUN)
                .join("abort.intent")
                .exists()
        );
        assert_eq!(
            principal::caller_scope(Some(&common), Some("0194b8c0-1234-7000-8000-000000000002")),
            CallerScope::UnownedOrError
        );
        assert_eq!(
            principal::caller_scope(common.parent(), Some(SAMPLE_RUN)),
            CallerScope::UnownedOrError
        );
        receipt.child.as_mut().unwrap().start_time += 1;
        write_receipt(&common, SAMPLE_RUN, &receipt).unwrap();
        assert_eq!(
            principal::classify_scope(Some(&common), Some(SAMPLE_RUN)),
            ScopeClass::Error
        );
        assert_eq!(
            principal::caller_scope(Some(&common), Some(SAMPLE_RUN)),
            CallerScope::UnownedOrError
        );
        assert!(control::self_in_scope_checked(None, None, None).is_err());
        assert_eq!(principal::refuse_joined_control_abort().unwrap_err().1, 2);
        remove_receipt_checked(&common, SAMPLE_RUN, &leaf).unwrap();
        assert_eq!(
            principal::classify_scope(Some(&common), Some(SAMPLE_RUN)),
            ScopeClass::Error
        );
        drop(joined);
        assert_eq!(
            principal::caller_scope(Some(&common), Some(SAMPLE_RUN)),
            CallerScope::Outside
        );
        fs::remove_dir_all(common).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn grade_d_ambiguous_receipt_does_not_starve_later_terms() {
        use std::os::unix::process::{CommandExt, ExitStatusExt};

        struct Sleeper(std::process::Child);

        impl Sleeper {
            fn new(group: i32) -> Self {
                Self(
                    Command::new("/bin/sleep")
                        .arg("60")
                        .process_group(group)
                        .spawn()
                        .unwrap(),
                )
            }

            fn stamp(&self) -> ProcessStamp {
                let pid = self.0.id();
                ProcessStamp {
                    pid,
                    start_time: start_time_of(pid).unwrap(),
                }
            }
        }

        impl Drop for Sleeper {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let common = std::env::temp_dir().join(format!("af-group-term-{nonce}"));
        let receipts = common
            .join("agent-flow/runs")
            .join(SAMPLE_RUN)
            .join("scope");
        fs::create_dir_all(&receipts).unwrap();
        let mut first = Sleeper::new(0);
        let mut unverified = Sleeper::new(first.0.id() as i32);
        let mut later = Sleeper::new(0);
        let mut unrelated = Sleeper::new(0);
        let first_receipt = grade_d_receipt("worker-1".to_owned(), "worker", first.stamp());
        let later_receipt = grade_d_receipt("worker-2".to_owned(), "worker", later.stamp());
        let wrong_stamp = ProcessStamp {
            start_time: unrelated.stamp().start_time + 1,
            ..unrelated.stamp()
        };
        let stale = grade_d_receipt(
            format!("control-{}", wrong_stamp.pid),
            "control",
            wrong_stamp,
        );
        for receipt in [&first_receipt, &later_receipt, &stale] {
            write_receipt(&common, SAMPLE_RUN, receipt).unwrap();
        }
        assert_eq!(
            observe_grade_d_leaf_members_ro(&first_receipt).unwrap(),
            (vec![first.0.id() as i32], false),
        );
        assert_eq!(
            observe_grade_d_leaf_members_ro(&later_receipt).unwrap(),
            (vec![later.0.id() as i32], true),
        );
        let pending = receipts.join("worker-1.json");
        let pending_bytes = fs::read(&pending).unwrap();
        let scope = Root::open_existing_path(&common)
            .unwrap()
            .unwrap()
            .scope(SAMPLE_RUN)
            .unwrap();
        let started = Instant::now();
        let deadline = started + Duration::from_millis(3300);
        let (late_signal, result) = std::thread::scope(|threads| {
            let cancel = threads.spawn(|| kill_scope(&scope, &common, SAMPLE_RUN, deadline));
            let mut signal = None;
            while started.elapsed() < Duration::from_secs(2) {
                if let Some(status) = later.0.try_wait().unwrap() {
                    signal = status.signal();
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            (signal, cancel.join().unwrap())
        });
        let term = rustix::process::Signal::TERM.as_raw();
        assert_eq!(late_signal, Some(term));
        assert!(!result.unwrap());
        assert!(started.elapsed() < Duration::from_millis(4300));
        assert_eq!(first.0.try_wait().unwrap().unwrap().signal(), Some(term));
        assert!(unverified.0.try_wait().unwrap().is_none());
        assert!(unrelated.0.try_wait().unwrap().is_none());
        assert_eq!(fs::read(&pending).unwrap(), pending_bytes);
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn sealed_archive_requires_matching_ledger_bytes() {
        let path = std::env::temp_dir().join(af_install::repoid::uuidv7().unwrap());
        fs::create_dir(&path).unwrap();
        let ledger = b"{corrupt\n";
        let seal = json!({
            "run": SAMPLE_RUN,
            "kind": "corrupt",
            "last_valid_hash": "0".repeat(64),
            "valid_records": 0,
            "files": [{
                "path": "ledger.jsonl",
                "sha256": af_core::ledger::sha256_hex(ledger),
                "bytes": ledger.len(),
            }],
        });
        fs::write(path.join("seal.json"), serde_json::to_vec(&seal).unwrap()).unwrap();
        assert!(!sealed_archive_matches(&path, ledger, &seal));
        fs::write(path.join("ledger.jsonl"), ledger).unwrap();
        assert!(sealed_archive_matches(&path, ledger, &seal));
        fs::write(path.join("ledger.jsonl"), b"{changed\n").unwrap();
        assert!(!sealed_archive_matches(&path, ledger, &seal));
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn abort_sidecars_reject_oversize_and_wrong_run() {
        let tmp = std::env::temp_dir().join(format!("af-scope-sidecars-{}", std::process::id()));
        let run_dir = tmp.join("agent-flow").join("runs").join(SAMPLE_RUN);
        fs::create_dir_all(&run_dir).unwrap();

        let intent = json!({"schema": INTENT_SCHEMA, "run": SAMPLE_RUN, "cause": "hold", "ts": 1});
        let mut bytes = serde_json::to_vec(&intent).unwrap();
        bytes.resize(MAX_SMALL_FILE_BYTES as usize + 1, b' ');
        fs::write(run_dir.join("abort.intent"), bytes).unwrap();
        assert!(read_abort_intent(&tmp, SAMPLE_RUN).is_err());

        let path = run_dir.join("aborted.json");
        let marker = json!({
            "run": "other",
            "ts": "2026-01-01T00:00:00Z",
            "last_valid_hash": "0".repeat(64),
            "valid_records": 1,
            "kind": "corrupt",
            "corrupt": true,
            "archive": "ledger.corrupt.jsonl",
            "sealed": "/tmp/sealed"
        });
        fs::write(&path, serde_json::to_vec(&marker).unwrap()).unwrap();
        assert!(valid_aborted_marker(&tmp, SAMPLE_RUN).is_err());

        let truncated = json!({"run": SAMPLE_RUN, "kind": "corrupt", "corrupt": true});
        fs::write(&path, serde_json::to_vec(&truncated).unwrap()).unwrap();
        assert!(valid_aborted_marker(&tmp, SAMPLE_RUN).is_err());

        let bad_ts = json!({
            "run": SAMPLE_RUN,
            "ts": "not-rfc3339",
            "last_valid_hash": "0".repeat(64),
            "valid_records": 1,
            "kind": "corrupt",
            "corrupt": true,
            "archive": "ledger.corrupt.jsonl",
            "sealed": "/tmp/sealed"
        });
        fs::write(&path, serde_json::to_vec(&bad_ts).unwrap()).unwrap();
        assert!(valid_aborted_marker(&tmp, SAMPLE_RUN).is_err());

        let extra_field = json!({
            "run": SAMPLE_RUN,
            "ts": "2026-01-01T00:00:00Z",
            "last_valid_hash": "0".repeat(64),
            "valid_records": 1,
            "kind": "corrupt",
            "corrupt": true,
            "archive": "ledger.corrupt.jsonl",
            "sealed": "/tmp/sealed",
            "extra": 1
        });
        fs::write(&path, serde_json::to_vec(&extra_field).unwrap()).unwrap();
        assert!(valid_aborted_marker(&tmp, SAMPLE_RUN).is_err());

        let bad_unreadable = json!({
            "run": SAMPLE_RUN,
            "ts": "2026-01-01T00:00:00Z",
            "last_valid_hash": "0".repeat(64),
            "valid_records": 0,
            "kind": "corrupt",
            "corrupt": true,
            "archive": null,
            "sealed": null,
            "unreadable": "directory"
        });
        fs::write(&path, serde_json::to_vec(&bad_unreadable).unwrap()).unwrap();
        assert!(valid_aborted_marker(&tmp, SAMPLE_RUN).is_err());

        let archive = run_dir.join("archive");
        fs::create_dir(&archive).unwrap();
        let archive_marker = |bytes: &[u8], kind: &str| {
            let mut marker = json!({
                "run": SAMPLE_RUN,
                "ts": "2026-01-01T00:00:00Z",
                "last_valid_hash": af_core::ledger::GENESIS,
                "valid_records": 0,
                "kind": kind,
            });
            let mut seal = marker.clone();
            seal["files"] = json!([{
                "path": "ledger.jsonl",
                "sha256": af_core::ledger::sha256_hex(bytes),
                "bytes": bytes.len(),
            }]);
            fs::write(run_dir.join("ledger.corrupt.jsonl"), bytes).unwrap();
            fs::write(run_dir.join("ledger.jsonl"), bytes).unwrap();
            fs::write(archive.join("ledger.jsonl"), bytes).unwrap();
            fs::write(
                archive.join("seal.json"),
                serde_json::to_vec(&seal).unwrap(),
            )
            .unwrap();
            marker["corrupt"] = json!(kind == "corrupt");
            marker["archive"] = json!("ledger.corrupt.jsonl");
            marker["sealed"] = json!(archive);
            marker
        };
        let regular = archive_marker(b"{corrupt\n", "corrupt");
        fs::write(&path, serde_json::to_vec(&regular).unwrap()).unwrap();
        assert!(valid_aborted_marker(&tmp, SAMPLE_RUN).unwrap());

        for (key, value) in [
            ("ts", json!("2026-99-99T99:99:99Z")),
            ("ts", json!("2026-02-29T00:00:00Z")),
            ("ts", json!("2026-04-31T00:00:00Z")),
            ("ts", json!("2026-01-01T24:00:00Z")),
            ("ts", json!("2026-01-01T00:60:00Z")),
            ("ts", json!("2026-01-01T00:00:60Z")),
            ("ts", json!("2026-01-01T+1:00:00Z")),
            ("last_valid_hash", json!("x")),
            ("last_valid_hash", json!("g".repeat(64))),
            ("last_valid_hash", json!("A".repeat(64))),
        ] {
            let mut invalid = regular.clone();
            invalid[key] = value;
            fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
            assert!(valid_aborted_marker(&tmp, SAMPLE_RUN).is_err(), "{invalid}");
        }
        let mut leap_day = regular;
        leap_day["ts"] = json!("2024-02-29T23:59:59Z");
        fs::write(&path, serde_json::to_vec(&leap_day).unwrap()).unwrap();
        assert!(valid_aborted_marker(&tmp, SAMPLE_RUN).unwrap());

        let schema_ahead = archive_marker(b"{\"schema\":999}\n", "schema_ahead");
        fs::write(&path, serde_json::to_vec(&schema_ahead).unwrap()).unwrap();
        assert!(valid_aborted_marker(&tmp, SAMPLE_RUN).unwrap());

        let unreadable = json!({
            "run": SAMPLE_RUN,
            "ts": "2026-01-01T00:00:00Z",
            "last_valid_hash": null,
            "valid_records": 0,
            "kind": "corrupt",
            "corrupt": true,
            "archive": null,
            "sealed": null,
            "unreadable": "directory"
        });
        fs::remove_file(run_dir.join("ledger.jsonl")).unwrap();
        fs::create_dir(run_dir.join("ledger.jsonl")).unwrap();
        fs::write(&path, serde_json::to_vec(&unreadable).unwrap()).unwrap();
        assert!(valid_aborted_marker(&tmp, SAMPLE_RUN).unwrap());

        fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn readers_and_publish_reject_fifo_and_corrupt_eexist_without_blocking() {
        let tmp = std::env::temp_dir().join(format!("af-scope-fifo-{}", std::process::id()));
        let run_dir = tmp.join("agent-flow").join("runs").join(SAMPLE_RUN);
        let scope_dir = run_dir.join("scope");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&scope_dir).unwrap();

        // Create FIFOs via `mkfifo` (no unsafe code!) to verify O_NONBLOCK + fstat rejects immediately.
        let intent_fifo = run_dir.join("abort.intent");
        let receipt_fifo = scope_dir.join("worker-1.json");
        let s1 = Command::new("mkfifo").arg(&intent_fifo).status().unwrap();
        let s2 = Command::new("mkfifo").arg(&receipt_fifo).status().unwrap();
        assert!(s1.success() && s2.success());

        assert!(read_abort_intent(&tmp, SAMPLE_RUN).is_err());
        assert!(read_receipt_checked(&tmp, SAMPLE_RUN, "worker-1").is_err());
        // publish_abort_intent hitting EEXIST on a FIFO MUST fail (not blindly accept)!
        assert!(publish_abort_intent(&tmp, SAMPLE_RUN, AbortCause::User).is_err());

        // Replace with corrupt regular file -> EEXIST MUST also reject!
        fs::remove_file(&intent_fifo).unwrap();
        fs::write(&intent_fifo, b"not-json").unwrap();
        assert!(publish_abort_intent(&tmp, SAMPLE_RUN, AbortCause::User).is_err());

        // Remove corrupt file -> fresh publish + second EEXIST on valid file both succeed!
        fs::remove_file(&intent_fifo).unwrap();
        assert!(publish_abort_intent(&tmp, SAMPLE_RUN, AbortCause::User).unwrap());
        assert!(publish_abort_intent(&tmp, SAMPLE_RUN, AbortCause::User).unwrap());

        let _ = fs::remove_dir_all(&tmp);
    }
}

#[cfg(test)]
mod k4_post_r3_tests {
    use super::*;

    #[test]
    fn parse_proc_stat_pgid_single_snapshot_verifies_start_and_state() {
        let alive = "1234 (my prog) S 100 555 555 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 987654 0";
        assert_eq!(parse_proc_stat_pgid_verified(alive, 987654), Some(555));
        assert_eq!(parse_proc_stat_pgid_verified(alive, 111111), None);
        let zombie = "1234 (my prog) Z 100 555 555 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 987654 0";
        assert_eq!(parse_proc_stat_pgid_verified(zombie, 987654), None);
    }

    #[test]
    fn pinned_state_root_strict_rejects_symlinks_and_corrupt_json() {
        let base = std::env::temp_dir().join(format!("af-k4-pin-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let common = base.join("common");
        let run = "0192f3a4-5b6c-7001-8000-000000000099";
        let run_dir = common.join("agent-flow").join("runs").join(run);
        fs::create_dir_all(&run_dir).unwrap();
        assert_eq!(
            read_pinned_state_root_strict(&common, run),
            PinnedStateRoot::Unscoped
        );

        fs::write(run_dir.join("scope.json"), b"{bad json").unwrap();
        assert_eq!(
            read_pinned_state_root_strict(&common, run),
            PinnedStateRoot::Invalid
        );

        let target_state = base.join("pinned-state");
        let sj = format!(
            r#"{{"schema":{},"root":"/sys/fs/cgroup/af","grade":"A","state_root":"{}"}}"#,
            SCOPE_SCHEMA,
            target_state.display()
        );
        fs::write(run_dir.join("scope.json"), sj).unwrap();
        assert_eq!(
            read_pinned_state_root_strict(&common, run),
            PinnedStateRoot::Pinned(target_state.clone())
        );

        let grade_c = json!({"schema": SCOPE_SCHEMA, "root": target_state, "grade": GRADE_C});
        fs::write(run_dir.join("scope.json"), grade_c.to_string()).unwrap();
        assert!(
            read_scope_json(&run_dir)
                .unwrap()
                .unwrap()
                .state_root
                .is_none()
        );
        assert!(matches!(
            lookup_run_scope(&common, run),
            RunScopeLookup::Error(_)
        ));
        assert!(matches!(
            resolve_run_scope(&common, run),
            Err(InitError::Io(_))
        ));

        let mut grade_c = grade_c;
        grade_c["state_root"] = json!(target_state);
        fs::write(run_dir.join("scope.json"), grade_c.to_string()).unwrap();
        assert_eq!(
            lookup_run_scope(&common, run).pinned_state_root(),
            Some(target_state.as_path())
        );
        let resolved = resolve_run_scope(&common, run).unwrap().unwrap();
        assert!(resolved.root.is_none());
        assert_eq!(
            resolved.json.state_root.as_deref(),
            Some(target_state.as_path())
        );

        let real_runs = base.join("real-runs");
        fs::rename(common.join("agent-flow").join("runs"), &real_runs).unwrap();
        std::os::unix::fs::symlink(&real_runs, common.join("agent-flow").join("runs")).unwrap();
        assert_eq!(
            read_pinned_state_root_strict(&common, run),
            PinnedStateRoot::Invalid
        );

        let victim = base.join("victim");
        fs::create_dir_all(&victim).unwrap();
        fs::write(victim.join("keep.txt"), b"safe").unwrap();
        let parent = base.join("parent");
        fs::create_dir_all(&parent).unwrap();
        std::os::unix::fs::symlink(&victim, parent.join("run-link")).unwrap();
        assert!(remove_dir_tree_nofollow(&parent, &[], "run-link").is_err());
        assert!(victim.join("keep.txt").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn unscoped_lock_timeout_maps_to_busy_code_3() {
        let run_id = "0194b8c0-1234-7000-8000-000000000001";
        let tmp = std::env::temp_dir().join(format!("af-scope-unscoped-{}", std::process::id()));
        let run_dir = tmp.join("agent-flow").join("runs").join(run_id);
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&run_dir).unwrap();
        let dir = RunDir::open(&tmp, run_id).unwrap();
        assert!(!dir.has("scope.json"));
        let held = dir.lock().unwrap();
        let tmp_c = tmp.clone();
        let handle = std::thread::spawn(move || {
            let dir2 = RunDir::open(&tmp_c, run_id).unwrap();
            dir2.lock_timeout_with_stale_or_frozen(Duration::from_millis(80))
                .map_err(|e| map_run_lock_err(run_id, e))
        });
        let err = handle
            .join()
            .unwrap()
            .err()
            .expect("contended unscoped lock must time out");
        assert_eq!(err.1, 3, "timeout must map to exit code 3 (busy): {err:?}");
        drop(held);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn scope_init_recovers_corrupt_template_outside_scope_and_refuses_in_scope() {
        let tmp =
            std::env::temp_dir().join(format!("af-scope-init-recover-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let scope_file = tmp.join("scope.json");
        fs::write(&scope_file, b"{corrupt template json").unwrap();

        let in_scope_cg = "0::/afdesk-dev/run-0194b8c0-1234-7000-8000-000000000077/worker-1\n";
        let in_err = run_init_with(
            principal::classify_scope_for_init_at(&tmp, in_scope_cg),
            &tmp,
            None,
            |_, _| unreachable!("in-scope caller must not invoke init"),
        )
        .unwrap_err();
        assert_eq!(in_err.1, 1);
        assert_eq!(fs::read(&scope_file).unwrap(), b"{corrupt template json");

        let outside_cg = "0::/user.slice/user-1000.slice/session-1.scope\n";
        let cg_target = tmp.join("cg-root");
        let res = run_init_with(
            principal::classify_scope_for_init_at(&tmp, outside_cg),
            &tmp,
            Some(&cg_target),
            |st, r| {
                let target = r.unwrap().to_path_buf();
                let payload = json!({"schema": SCOPE_SCHEMA, "root": target, "grade": "A"});
                fs::write(st.join("scope.json"), serde_json::to_vec(&payload).unwrap()).unwrap();
                Ok((target, "A".to_owned(), None))
            },
        )
        .expect("outside-scope init must proceed over corrupt template");
        assert_eq!(res.1, 0);
        let written: Value = serde_json::from_slice(&fs::read(&scope_file).unwrap()).unwrap();
        assert_eq!(written["schema"], json!(SCOPE_SCHEMA));
        assert_eq!(written["root"], json!(cg_target));

        // Real `Root::init_checked` is also reached (never trapped at `classify` rc 1).
        fs::write(&scope_file, b"{corrupt template json").unwrap();
        let real_res = run_init_with(
            principal::classify_scope_for_init_at(&tmp, outside_cg),
            &tmp,
            Some(Path::new("/nonexistent/af-unit-cg-root")),
            |st, r| {
                let root = Root::init_checked(st, r)?;
                Ok((root.path().to_path_buf(), root.grade().to_owned(), None))
            },
        );
        if let Err((msg, code)) = real_res {
            assert!(
                !msg.contains("cannot verify execution scope classification"),
                "must not trap at classify step: {msg} (code {code})"
            );
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn lock_run_bounded_ignoring_interrupt_acquires_and_times_out_cleanly() {
        if let Some(root_raw) = std::env::var_os("AF_PARITY_R2_INT_LOCK_DIR") {
            let root = PathBuf::from(root_raw);
            let run = "0192f3a4-5b6c-7000-8000-000000000077";
            fs::create_dir_all(root.join("agent-flow").join("runs").join(run)).unwrap();
            let dir = crate::store::RunDir::open(&root, run).unwrap();
            interrupt_handlers(true);
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::TERM)
                .unwrap();
            for _ in 0..40 {
                if af_sandbox::interrupted() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(af_sandbox::interrupted());

            let normal = lock_run_bounded(&dir, run);
            assert!(matches!(normal, Err((_, 130))));

            let lock = lock_run_bounded_ignoring_interrupt(&dir, run).unwrap();
            drop(lock);

            let holder = std::fs::File::open(
                root.join("agent-flow")
                    .join("runs")
                    .join(run)
                    .join(crate::store::LOCK),
            )
            .unwrap();
            holder.lock().unwrap();
            #[cfg(feature = "test-seams")]
            {
                let Err((_, code)) = lock_run_bounded_ignoring_interrupt(&dir, run) else {
                    panic!("expected busy exit 3 while holder holds flock");
                };
                assert_eq!(code, 3);
            }
            #[cfg(not(feature = "test-seams"))]
            {
                let Err(err) = dir.lock_timeout_with_stale_or_frozen_ignoring_interrupt(
                    Duration::from_millis(60),
                ) else {
                    panic!("expected busy lock error while holder holds flock");
                };
                let mapped = map_run_lock_err(run, err);
                assert_eq!(mapped.1, 3);
            }
            println!("PARITY_R2_INT_LOCK_OK");
            return;
        }

        let tmp = std::env::temp_dir().join(format!("af-scope-int-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "scope::k4_post_r3_tests::lock_run_bounded_ignoring_interrupt_acquires_and_times_out_cleanly",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("AF_PARITY_R2_INT_LOCK_DIR", &tmp)
            .env("AF_TEST_LOCK_DEADLINE_S", "1")
            .output()
            .unwrap();
        let _ = fs::remove_dir_all(&tmp);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("PARITY_R2_INT_LOCK_OK"),
            "child test failed: {stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn systemd_oomd_parser_drift_and_delegate_transition_cases() {
        assert_eq!(
            parse_systemctl_property_value("kill\n"),
            Some("kill".to_owned())
        );
        assert_eq!(
            parse_systemctl_property_value("ManagedOOMMemoryPressure=Auto\n"),
            Some("auto".to_owned())
        );
        assert_eq!(parse_systemctl_property_value("   \n"), None);
        assert_eq!(parse_oom_group_value("1\n"), Some(true));
        assert_eq!(parse_oom_group_value("0\n"), Some(false));
        assert_eq!(parse_oom_group_value("invalid"), None);

        let drifted = assess_systemd_oomd(&SystemdOomdSnapshot {
            user_service_policy: Some("kill".to_owned()),
            root_slice_policy: Some("auto".to_owned()),
            user_service_oom_group: Some(false),
        });
        assert!(drifted.drift);
        assert!(!drifted.oom_group_risk);
        let msg = drifted.warning_message().unwrap();
        assert!(msg.contains("systemd#43174") && msg.contains("-.slice"));

        let aligned_kill = assess_systemd_oomd(&SystemdOomdSnapshot {
            user_service_policy: Some("kill".to_owned()),
            root_slice_policy: Some("kill".to_owned()),
            user_service_oom_group: Some(false),
        });
        assert!(!aligned_kill.drift);
        assert!(aligned_kill.warning_message().is_none());

        let aligned_auto = assess_systemd_oomd(&SystemdOomdSnapshot {
            user_service_policy: Some("auto".to_owned()),
            root_slice_policy: Some("auto".to_owned()),
            user_service_oom_group: Some(false),
        });
        assert!(!aligned_auto.drift);
        assert!(aligned_auto.warning_message().is_none());

        let unreachable_user_bus = assess_systemd_oomd(&SystemdOomdSnapshot {
            user_service_policy: Some("kill".to_owned()),
            root_slice_policy: None,
            user_service_oom_group: Some(false),
        });
        assert!(!unreachable_user_bus.drift);
        assert!(unreachable_user_bus.warning_message().is_none());

        let oom_group = assess_systemd_oomd(&SystemdOomdSnapshot {
            user_service_policy: Some("auto".to_owned()),
            root_slice_policy: Some("auto".to_owned()),
            user_service_oom_group: Some(true),
        });
        assert!(!oom_group.drift);
        assert!(oom_group.oom_group_risk);
        assert!(
            oom_group
                .warning_message()
                .unwrap()
                .contains("memory.oom.group=1")
        );

        let reload_drop = evaluate_delegate_oomd_transition(
            &SystemdOomdSnapshot {
                user_service_policy: Some("kill".to_owned()),
                root_slice_policy: Some("kill".to_owned()),
                user_service_oom_group: Some(false),
            },
            &SystemdOomdSnapshot {
                user_service_policy: Some("kill".to_owned()),
                root_slice_policy: Some("auto".to_owned()),
                user_service_oom_group: Some(false),
            },
        );
        assert!(!reload_drop.policy_preserved);
        assert!(reload_drop.assessment.drift);
        let report_json = reload_drop.to_json();
        assert_eq!(report_json["policy_preserved"], json!(false));
        assert_eq!(report_json["before_root_slice_policy"], json!("kill"));
        assert!(
            report_json["warning"]
                .as_str()
                .unwrap()
                .contains("daemon-reload")
        );

        let preserved = evaluate_delegate_oomd_transition(
            &SystemdOomdSnapshot {
                user_service_policy: Some("auto".to_owned()),
                root_slice_policy: Some("auto".to_owned()),
                user_service_oom_group: Some(false),
            },
            &SystemdOomdSnapshot {
                user_service_policy: Some("auto".to_owned()),
                root_slice_policy: Some("auto".to_owned()),
                user_service_oom_group: Some(false),
            },
        );
        assert!(preserved.policy_preserved);
        assert!(preserved.warning.is_none());

        let raw_unit = af_install::asset_bytes("systemd/afdesk-root.service").unwrap();
        let unit_text = std::str::from_utf8(raw_unit).unwrap();
        assert!(unit_text.contains("Delegate=yes"));
        assert!(unit_text.contains("KillMode=control-group"));
        assert!(unit_text.contains("ManagedOOMMemoryPressure=auto"));
    }
}
