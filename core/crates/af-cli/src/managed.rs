//! Bounded managed worker CLI (§7.1a): one admitted generation per attempt.
//! The original supervisor is the only writer of a stop receipt. An absent
//! receipt never becomes collection permission because a PID disappeared.
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_core::ledger::{Record, sha256_hex};
use af_core::record::{AttemptCause, ManagedAllocated, Payload};
use af_git::task::journal::{
    self, Intent, Journal, LaunchClaim, LaunchOwner, Preparation, Process, Request,
};
use af_git::task::{Allocation, Git, ImportGuard, Limits, PublicationError};
use af_install::kitjson::{Installed, KitRecord};
use af_sandbox::supervise;
use serde_json::{Value, json};

use crate::gitctl::Ctl;
use crate::store::{RunDir, RunLock};
use crate::{VERSION, interp, line, runsel, start, verify, workers};
use crate::{lifecycle, scope};

type Fail = (String, u8);
type Outcome = Result<(String, u8), Fail>;
const BOUNDS: Limits = Limits {
    bytes: 64 * 1024 * 1024,
    files: 32_768,
};

#[derive(Debug)]
pub enum Options {
    Launch {
        run: String,
        provider: String,
        /// One branch of a `parallel@1` run; `None` there is the scheduler.
        task: Option<String>,
    },
    Collect {
        run: String,
        task: Option<String>,
    },
    Cancel {
        run: String,
        task: Option<String>,
    },
}

fn is_task_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}
fn pairs<'a>(args: &'a [&'a str], keys: &[&str]) -> Option<Vec<(&'a str, &'a str)>> {
    if !args.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::new();
    for chunk in args.chunks_exact(2) {
        if !keys.contains(&chunk[0]) || out.iter().any(|(k, _)| *k == chunk[0]) {
            return None;
        }
        out.push((chunk[0], chunk[1]));
    }
    Some(out)
}
pub fn parse_run(args: &[&str]) -> Option<Options> {
    if let Some(at) = args.iter().position(|a| *a == "--collect") {
        let mut rest = args.to_vec();
        rest.remove(at);
        let p = pairs(&rest, &["--run", "--task"])?;
        let run = p.iter().find(|(k, _)| *k == "--run")?.1;
        let task = p.iter().find(|(k, _)| *k == "--task").map(|(_, v)| *v);
        return (runsel::is_uuidv7(run) && task.is_none_or(is_task_id)).then(|| Options::Collect {
            run: run.into(),
            task: task.map(Into::into),
        });
    }
    let p = pairs(args, &["--run", "--provider", "--task"])?;
    let get = |key| p.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    let run = get("--run")?;
    let provider = get("--provider")?;
    let task = get("--task");
    (runsel::is_uuidv7(run)
        && af_host::launcher::is_enabled_managed_provider(provider)
        && task.is_none_or(is_task_id))
    .then(|| Options::Launch {
        run: run.into(),
        provider: provider.into(),
        task: task.map(Into::into),
    })
}
pub fn parse_cancel(args: &[&str]) -> Option<Options> {
    if let ["--run", run, "--all"] | ["--all", "--run", run] = args {
        return runsel::is_uuidv7(run).then(|| Options::Cancel {
            run: (*run).into(),
            task: None,
        });
    }
    let p = pairs(args, &["--run", "--task"])?;
    let run = p.iter().find(|(k, _)| *k == "--run")?.1;
    let task = p.iter().find(|(k, _)| *k == "--task")?.1;
    runsel::is_uuidv7(run).then(|| Options::Cancel {
        run: run.into(),
        task: Some(task.into()),
    })
}
fn fail(message: impl Into<String>) -> Fail {
    (message.into(), 2)
}
fn io_fail(error: impl std::fmt::Display) -> Fail {
    fail(format!("managed worker: {error}"))
}
fn unknown() -> Fail {
    fail(
        "managed worker unknown_unresolved: stop/result authority is unproven; generation preserved; status or abort (abort is not stop/cleanup proof)",
    )
}
pub fn enabled(records: &[Record]) -> bool {
    records
        .iter()
        .any(|r| matches!(&r.payload, Payload::RunCreated(c) if c.managed_worker == Some(true)))
}

/// A managed run of a graph with a `fan_out` (`parallel@1`): one managed
/// generation per branch attempt (proposal parallel-fanout §3.2).
pub(crate) fn parallel(records: &[Record]) -> bool {
    enabled(records)
        && af_core::next::fold(records).graph().is_some_and(|g| {
            g.graph
                .nodes
                .iter()
                .any(|n| n.kind == af_core::graph::Kind::FanOut)
        })
}

/// The generation of `(task, attempt)`: its allocation record, if any.
fn allocation_of<'a>(
    records: &'a [Record],
    task: &str,
    attempt: u64,
) -> Option<&'a ManagedAllocated> {
    records.iter().find_map(|r| match &r.payload {
        Payload::ManagedAllocated(a) if r.task.as_deref() == Some(task) && a.attempt == attempt => {
            Some(a)
        }
        _ => None,
    })
}

/// Branch generations launched and not yet stopped (the `max_parallel` count).
fn running(records: &[Record]) -> usize {
    records
        .iter()
        .filter(|r| {
            matches!(&r.payload, Payload::ManagedAllocated(a)
            if !records.iter().any(|s| s.task == r.task
                && matches!(&s.payload, Payload::ManagedStopped(x) if x.attempt == a.attempt))
            && !r.task.as_deref().is_some_and(|task| {
                af_core::next::managed_unstarted_retired(records, task, a.attempt)
                    || af_core::next::managed_pause_cancelled_retired(records, task, a.attempt)
            }))
        })
        .count()
}

/// A branch generation is resolved: failed, published or — cancelled after a
/// SPEC revision replaced it — closed unknown (`task.failed`,
/// `task.published`, `task.unknown`) for exactly `(task, attempt)`.
fn resolved(records: &[Record], task: &str, attempt: u64) -> bool {
    af_core::next::managed_unstarted_retired(records, task, attempt)
        || af_core::next::managed_pause_cancelled_retired(records, task, attempt)
        || records.iter().any(|r| {
            r.task.as_deref() == Some(task)
                && r.attempt == Some(attempt)
                && matches!(
                    r.payload,
                    Payload::TaskFailed(_) | Payload::TaskPublished(_) | Payload::TaskUnknown(_)
                )
        })
}
fn allocated(records: &[Record]) -> Option<(&str, &ManagedAllocated)> {
    let (record, allocation) = af_core::next::serial_managed_allocation(records)?;
    Some((record.task.as_deref()?, allocation))
}
fn applied(records: &[Record]) -> bool {
    records
        .iter()
        .any(|r| matches!(r.payload, Payload::ManagedApplied(_)))
}
fn cancelled(records: &[Record], task: &str, attempt: u64) -> bool {
    records.iter().any(|r| matches!(&r.payload, Payload::AttemptCancelled(c) if c.task == task && c.attempt == attempt))
}
fn rec(kind: &str, payload: Value, task: &str, attempt: u64) -> serde_json::Map<String, Value> {
    start::record(
        kind,
        payload,
        start::controller_actor(),
        Some(task),
        Some(attempt),
    )
}
struct Context {
    w: lifecycle::Where,
    run: String,
    dir: RunDir,
    root: PathBuf,
    ctl: Ctl,
    kit: KitRecord,
}
impl Context {
    fn open(run: &str) -> Result<Self, Fail> {
        Self::open_inner(run, false)
    }
    fn open_allow_repo_kit(run: &str) -> Result<Self, Fail> {
        Self::open_inner(run, true)
    }
    fn open_inner(run: &str, allow_repo_kit: bool) -> Result<Self, Fail> {
        let w = lifecycle::here()?;
        let views = runsel::all(&w.leader, &w.common);
        lifecycle::refuse_foreign(&w, &views, run)?;
        let dir = lifecycle::open_run(&w.common, run)?;
        let installed = match af_install::self_installation() {
            Some(v) => v,
            None if allow_repo_kit => {
                let layout = af_install::kitjson::Layout::new(&w.leader, &w.common);
                af_install::kitjson::read(&layout)
            }
            None => return Err(fail("managed worker requires the installed kit")),
        };
        let Installed::Present(kit) = installed else {
            return Err(fail("managed worker requires a verified installation"));
        };
        let ctl = Ctl::from_record(&kit, &w.common).ok_or_else(|| fail("pinned Git required"))?;
        let root = w.common.join("agent-flow/runs").join(run);
        Ok(Self {
            w,
            run: run.into(),
            dir,
            root,
            ctl,
            kit,
        })
    }
    fn read(&self) -> Result<Vec<Record>, Fail> {
        let records = verify::read_locked(&self.dir, &self.run)?;
        if !enabled(&records) {
            return Err(fail(
                "run was not started with --managed; existing runs cannot be converted",
            ));
        }
        if lifecycle::pinned_kit(&records).as_deref() != Some(VERSION) {
            return Err(fail("managed run kit mismatch"));
        }
        if let Err(reason) = crate::judge_rules::judge_rules_compat(&records) {
            return Err(fail(format!("managed run judge_rules mismatch: {reason}")));
        }
        Ok(records)
    }
    fn append(
        &self,
        lock: &RunLock,
        kind: &str,
        value: Value,
        task: &str,
        attempt: u64,
    ) -> Result<(), Fail> {
        verify::append_held(
            &self.dir,
            lock,
            &self.run,
            vec![rec(kind, value, task, attempt)],
            &[],
        )?;
        Ok(())
    }
    fn git(&self) -> Result<Git, Fail> {
        Git::new(self.ctl.path.clone(), Duration::from_secs(60)).map_err(io_fail)
    }
}

/// Reuses the existing handoff/decision collector under this run lock.
struct CollectionLedger<'a> {
    cx: &'a Context,
    lock: &'a RunLock,
    records: Vec<Record>,
}
impl interp::Ledger for CollectionLedger<'_> {
    fn records(&self) -> &[Record] {
        &self.records
    }
    fn push(&mut self, record: serde_json::Map<String, Value>) -> Result<u64, Fail> {
        let seq = verify::append_held(&self.cx.dir, self.lock, &self.cx.run, vec![record], &[])?[0];
        self.records = self.cx.read()?;
        Ok(seq)
    }
    fn write(&self, subdir: &str, name: &str, bytes: &[u8]) -> Result<(), Fail> {
        self.cx
            .dir
            .write_in(self.lock, subdir, name, bytes)
            .map_err(io_fail)
    }
}

/// Confirm that PID numbers in /proc have the caller's namespace meaning.
#[cfg(target_os = "linux")]
fn namespace() -> Result<(u64, u64), Fail> {
    let stat = fs::read_to_string("/proc/self/stat").map_err(io_fail)?;
    if stat
        .split_whitespace()
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        != Some(std::process::id())
    {
        return Err(fail(
            "managed worker requires /proc in the current PID namespace",
        ));
    }
    let meta = fs::metadata("/proc/self/ns/pid").map_err(io_fail)?;
    Ok((meta.dev(), meta.ino()))
}
#[cfg(not(target_os = "linux"))]
fn namespace() -> Result<(u64, u64), Fail> {
    Err(fail(
        "managed CLI currently requires Linux Landlock ABI >=6",
    ))
}

/// Read all components without following links; all task side inputs are bounded.
fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>, Fail> {
    bounded_as(path, limit, false)
}
fn bounded_as(path: &Path, limit: u64, root_tool: bool) -> Result<Vec<u8>, Fail> {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut fd = rustix::fs::open("/", flags, Mode::empty()).map_err(io_fail)?;
    let parts: Vec<_> = path.components().collect();
    for (i, part) in parts.iter().enumerate().skip(1) {
        let std::path::Component::Normal(name) = part else {
            return Err(fail("noncanonical managed input"));
        };
        if i + 1 == parts.len() {
            let file = fs::File::from(
                rustix::fs::openat(
                    &fd,
                    *name,
                    OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                    Mode::empty(),
                )
                .map_err(io_fail)?,
            );
            let meta = file.metadata().map_err(io_fail)?;
            if !meta.is_file()
                || meta.nlink() != 1
                || (meta.uid() != rustix::process::getuid().as_raw()
                    && !(root_tool && meta.uid() == 0))
                || meta.len() > limit
            {
                return Err(fail("unsafe or oversized managed input"));
            }
            let mut out = Vec::new();
            file.take(limit + 1)
                .read_to_end(&mut out)
                .map_err(io_fail)?;
            if out.len() as u64 > limit {
                return Err(fail("oversized managed input"));
            }
            return Ok(out);
        }
        fd = rustix::fs::openat(&fd, *name, flags, Mode::empty()).map_err(io_fail)?;
    }
    Err(fail("managed input is not a file"))
}
fn snapshot(parent: &Path) -> Result<(Intent, Allocation, String), Fail> {
    let base = parent.join(journal::MANAGED_JOURNAL);
    let intent: Intent = serde_json::from_slice(&bounded(&base.join("intent.json"), 256 * 1024)?)
        .map_err(io_fail)?;
    let bytes = bounded(&base.join("manifest.json"), 256 * 1024)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(io_fail)?;
    let allocation: Allocation =
        serde_json::from_value(value["allocation"].clone()).map_err(io_fail)?;
    Ok((intent, allocation, sha256_hex(&bytes)))
}
fn matching_snapshot(a: &ManagedAllocated) -> Result<(Intent, Allocation), Fail> {
    let parent = Path::new(&a.path).parent().ok_or_else(unknown)?;
    let (intent, allocation, digest) = snapshot(parent)?;
    if digest != a.manifest_digest
        || allocation.path != Path::new(&a.path)
        || allocation.base != a.base_oid
        || allocation.branch != a.task_ref
    {
        return Err(unknown());
    }
    Ok((intent, allocation))
}

fn observed_launch_owner(a: &ManagedAllocated) -> Result<Option<LaunchOwner>, Fail> {
    let (intent, allocation) = matching_snapshot(a)?;
    let parent = allocation.path.parent().ok_or_else(unknown)?;
    journal::observe_launch_owner(&parent.join(journal::MANAGED_JOURNAL), &intent, &allocation)
        .map_err(io_fail)
}

fn allocation_never_admitted(records: &[Record], task: &str, a: &ManagedAllocated) -> bool {
    !has_managed_admission_facts(records, task, a.attempt)
        && matches!(observed_launch_owner(a), Ok(None))
}

fn has_managed_admission_facts(records: &[Record], task: &str, attempt: u64) -> bool {
    records.iter().any(|r| {
        r.task.as_deref() == Some(task)
            && r.attempt == Some(attempt)
            && matches!(
                r.payload,
                Payload::ManagedStarted(_) | Payload::WorkerStarted(_) | Payload::ManagedStopped(_)
            )
    })
}

pub(crate) fn legacy_pause_safe(records: &[Record]) -> bool {
    records.iter().all(|r| {
        let Payload::ManagedAllocated(a) = &r.payload else {
            return true;
        };
        let Some(task) = r.task.as_deref() else {
            return false;
        };
        records.iter().any(|s| {
            s.task.as_deref() == Some(task)
                && s.attempt == Some(a.attempt)
                && matches!(&s.payload, Payload::ManagedStopped(stop)
                    if stop.quiescent && stop.generation == a.generation
                        && stop.invocation == a.invocation && stop.attempt == a.attempt)
        }) || allocation_never_admitted(records, task, a)
    })
}

pub(crate) fn serial_resume_safe(records: &[Record]) -> bool {
    let current = af_core::next::session_reserved(records);
    records.iter().all(|r| {
        let Payload::ManagedAllocated(a) = &r.payload else {
            return true;
        };
        let Some(task) = r.task.as_deref() else {
            return false;
        };
        !af_core::next::is_unretired_managed_allocation(records, r)
            || af_core::next::managed_stopped_during_pause(records, r)
            || (af_core::next::serial_managed_result(records, r).is_some()
                && (applied(records)
                    || check_current(records, task, a, ManagedAction::Collect).is_ok()))
            || (current.is_some_and(|attempt| attempt.task == task && attempt.attempt == a.attempt)
                && !cancelled(records, task, a.attempt)
                && allocation_never_admitted(records, task, a))
    })
}

pub(crate) fn can_supersede_session_attempt(records: &[Record], task: &str, attempt: u64) -> bool {
    allocation_of(records, task, attempt).is_none_or(|a| {
        has_managed_admission_facts(records, task, attempt)
            || cancelled(records, task, attempt)
            || matches!(observed_launch_owner(a), Ok(None))
    })
}
fn binding(records: &[Record], invocation: &str, attempt: u64, sha: &str) -> Value {
    let spec = af_core::next::spec_latest(records).map(|(rev, _)| rev);
    let plan = records.iter().rev().find_map(|r| match &r.payload {
        Payload::PlanValidated(p) => Some(p.rev),
        _ => None,
    });
    json!({"invocation": invocation, "attempt": attempt, "spec_rev": spec, "plan_rev": plan, "sha": sha})
}
/// A branch generation is still the one its instance waits for (proposal
/// parallel-fanout §3.2; unit brief P1): the latest attempt *of its task*
/// (another task's reservation never supersedes it), not cancelled, failed or
/// published, the run not ended, and no plan or spec revision since launch —
/// unless the revisions since are a SPEC revision whose plan keeps its task's
/// instance (§10.3 decision 1; undecided until that plan is validated).
fn check_current_task(records: &[Record], task: &str, a: &ManagedAllocated) -> Result<(), Fail> {
    if runsel::ended(records)
        || (!crate::seams::disabled("task_gate") && cancelled(records, task, a.attempt))
        || resolved(records, task, a.attempt)
    {
        return Err(unknown());
    }
    let latest = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::AttemptReserved(v) if v.task == task => Some(v.attempt),
            _ => None,
        })
        .ok_or_else(unknown)?;
    if latest != a.attempt {
        return Err(unknown());
    }
    let launch = records
        .iter()
        .find(|r| matches!(&r.payload, Payload::ManagedAllocated(x) if r.task.as_deref() == Some(task) && x.attempt == a.attempt))
        .ok_or_else(unknown)?;
    if af_core::next::fold(records).generation_kept(task, launch.seq) != Some(true) {
        return Err(unknown());
    }
    Ok(())
}

/// The ledger as it stood when `(task, attempt)` was launched (its
/// allocation included): the binding its worker was given.
fn at_launch<'a>(records: &'a [Record], task: &str, attempt: u64) -> &'a [Record] {
    let at = records.iter().position(|r| {
        matches!(&r.payload, Payload::ManagedAllocated(x) if r.task.as_deref() == Some(task) && x.attempt == attempt)
    });
    at.map_or(records, |i| &records[..=i])
}

enum ManagedAction {
    Admit,
    Collect,
}

fn resume_only_reservations(records: &[Record], task: &str, launch: u64, attempt: u64) -> bool {
    if af_core::next::session_task(records) != Some(task) {
        return false;
    }
    let mut previous = attempt;
    for reserved in records.iter().filter_map(|r| match &r.payload {
        Payload::AttemptReserved(a) if r.seq > launch => Some(a),
        _ => None,
    }) {
        if reserved.task != task
            || reserved.cause != AttemptCause::Resume
            || reserved.supersedes_attempt != Some(previous)
            || previous.checked_add(1) != Some(reserved.attempt)
        {
            return false;
        }
        previous = reserved.attempt;
    }
    previous != attempt
}

fn check_current(
    records: &[Record],
    task: &str,
    a: &ManagedAllocated,
    action: ManagedAction,
) -> Result<(), Fail> {
    if parallel(records) {
        return check_current_task(records, task, a);
    }
    if runsel::ended(records)
        || (!crate::seams::disabled("task_gate") && cancelled(records, task, a.attempt))
        || records.iter().any(|r| {
            r.task.as_deref() == Some(task)
                && r.attempt == Some(a.attempt)
                && matches!(r.payload, Payload::TaskFailed(_))
        })
    {
        return Err(unknown());
    }
    let state = af_core::next::fold(records);
    if state.active().is_none_or(|i| i.id != a.invocation) {
        return Err(unknown());
    }
    let latest = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::AttemptReserved(v) => Some(v),
            _ => None,
        })
        .ok_or_else(unknown)?;
    // No revision is adopted across a worker's launch binding.
    let launch = records
        .iter()
        .find(|r| {
            r.task.as_deref() == Some(task)
                && matches!(&r.payload, Payload::ManagedAllocated(allocated) if allocated == a)
        })
        .ok_or_else(unknown)?;
    if latest.task != task
        || (latest.attempt != a.attempt
            && !(matches!(action, ManagedAction::Collect)
                && resume_only_reservations(records, task, launch.seq, a.attempt)))
    {
        return Err(unknown());
    }
    if records.iter().any(|r| {
        r.seq > launch.seq
            && matches!(
                r.payload,
                Payload::PlanValidated(_) | Payload::SpecDeltaConfirmed(_)
            )
    }) {
        return Err(unknown());
    }
    Ok(())
}

fn check_current_for_admission(
    records: &[Record],
    task: &str,
    a: &ManagedAllocated,
    allocated_in_ledger: bool,
    prepared_seq: u64,
) -> Result<(), Fail> {
    if allocated_in_ledger {
        return check_current(records, task, a, ManagedAction::Admit);
    }
    if parallel(records) {
        if runsel::ended(records)
            || (!crate::seams::disabled("task_gate") && cancelled(records, task, a.attempt))
            || resolved(records, task, a.attempt)
            || allocation_of(records, task, a.attempt).is_some()
        {
            return Err(unknown());
        }
        let latest = records
            .iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::AttemptReserved(v) if v.task == task => Some(v.attempt),
                _ => None,
            })
            .ok_or_else(unknown)?;
        if latest != a.attempt {
            return Err(unknown());
        }
        if af_core::next::fold(records).generation_kept(task, prepared_seq) != Some(true) {
            return Err(unknown());
        }
        return Ok(());
    }
    if runsel::ended(records)
        || cancelled(records, task, a.attempt)
        || allocated(records).is_some()
        || records.iter().any(|r| {
            r.task.as_deref() == Some(task)
                && r.attempt == Some(a.attempt)
                && matches!(r.payload, Payload::TaskFailed(_))
        })
    {
        return Err(unknown());
    }
    let state = af_core::next::fold(records);
    if state.active().is_none_or(|i| i.id != a.invocation) {
        return Err(unknown());
    }
    let latest = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::AttemptReserved(v) => Some(v),
            _ => None,
        })
        .ok_or_else(unknown)?;
    if latest.task != task || latest.attempt != a.attempt {
        return Err(unknown());
    }
    if records.iter().any(|r| {
        r.seq > prepared_seq
            && matches!(
                r.payload,
                Payload::PlanValidated(_) | Payload::SpecDeltaConfirmed(_)
            )
    }) {
        return Err(unknown());
    }
    Ok(())
}

pub(crate) fn active_fanout_task_leaves_for_pause(
    scope_lookup: &crate::scope::RunScopeLookup,
    common: &Path,
    run: &str,
    records: &[Record],
) -> Vec<(String, u64)> {
    if !parallel(records) {
        return Vec::new();
    }
    let mut found: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    for r in records {
        let Payload::ManagedAllocated(a) = &r.payload else {
            continue;
        };
        let Some(task) = r.task.as_deref() else {
            continue;
        };
        if resolved(records, task, a.attempt) || cancelled(records, task, a.attempt) {
            continue;
        }
        if crate::scope::task_leaf_has_members(scope_lookup, common, run, task, a.attempt) {
            found.insert(task.to_owned(), a.attempt);
        }
    }
    found.into_iter().collect()
}

pub(crate) fn pause_cancelled_fanout_allocations(records: &[Record]) -> Vec<(&str, u64)> {
    if !parallel(records) {
        return Vec::new();
    }
    let Some(pause_seq) = records
        .iter()
        .rev()
        .find(|r| matches!(r.payload, Payload::RunPaused(_) | Payload::RunResumed(_)))
        .and_then(|r| matches!(r.payload, Payload::RunPaused(_)).then_some(r.seq))
    else {
        return Vec::new();
    };
    let state = af_core::next::fold(records);
    let mut out: std::collections::BTreeMap<&str, u64> = std::collections::BTreeMap::new();
    for r in records {
        if r.seq <= pause_seq {
            continue;
        }
        let Payload::AttemptCancelled(c) = &r.payload else {
            continue;
        };
        let task = c.task.as_str();
        if resolved(records, task, c.attempt) {
            continue;
        }
        let Some(alloc_rec) = records.iter().find(|ar| {
            ar.task.as_deref() == Some(task)
                && matches!(&ar.payload, Payload::ManagedAllocated(a) if a.attempt == c.attempt)
        }) else {
            continue;
        };
        if state.generation_kept(task, alloc_rec.seq) != Some(true) {
            continue;
        }
        if crate::scope::latest_attempt_for_task(records, task) == Some(c.attempt) {
            out.insert(task, c.attempt);
        }
    }
    out.into_iter().collect()
}

pub(crate) fn unstarted_fanout_allocations(records: &[Record]) -> Vec<(&str, u64)> {
    if !parallel(records) {
        return Vec::new();
    }
    let state = af_core::next::fold(records);
    records
        .iter()
        .filter_map(|record| {
            let Payload::ManagedAllocated(a) = &record.payload else {
                return None;
            };
            let task = record.task.as_deref()?;
            if cancelled(records, task, a.attempt)
                || resolved(records, task, a.attempt)
                || state.generation_kept(task, record.seq) != Some(true)
                || !allocation_never_admitted(records, task, a)
            {
                return None;
            }
            let current = records.iter().rev().find_map(|r| match &r.payload {
                Payload::AttemptReserved(a) if a.task == task => Some(a.attempt),
                _ => None,
            });
            (current == Some(a.attempt)).then_some((task, a.attempt))
        })
        .collect()
}

fn prepare_directory(path: &Path) -> Result<(), Fail> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            if fs::symlink_metadata(path).map_err(io_fail)?.is_dir() {
                Ok(())
            } else {
                Err(fail(format!(
                    "managed {} is not a directory",
                    path.display()
                )))
            }
        }
        Err(err) => Err(io_fail(err)),
    }
}

struct PendingAllocation<'a> {
    seq: u64,
    task: &'a str,
    allocation: &'a ManagedAllocated,
    cost: Option<&'a af_core::record::CostCall>,
}

impl<'a> PendingAllocation<'a> {
    fn find(records: &'a [Record], task: &str, attempt: u64) -> Option<Self> {
        use af_core::record::{CostKind, CostStatus};
        let mut allocations = records.iter().filter_map(|r| match &r.payload {
            Payload::ManagedAllocated(a)
                if r.task.as_deref() == Some(task) && a.attempt == attempt =>
            {
                Some((r, a))
            }
            _ => None,
        });
        let (record, allocation) = allocations.next()?;
        if allocations.next().is_some()
            || check_current(records, task, allocation, ManagedAction::Admit).is_err()
            || records.iter().any(|r| {
                r.task == record.task
                    && r.attempt == Some(attempt)
                    && matches!(
                        r.payload,
                        Payload::ManagedStarted(_)
                            | Payload::ManagedStopped(_)
                            | Payload::ManagedApplied(_)
                    )
            })
        {
            return None;
        }
        let mut costs = records.iter().filter_map(|r| match &r.payload {
            Payload::CostCall(call)
                if r.seq > record.seq
                    && r.task == record.task
                    && r.attempt == Some(attempt)
                    && call.kind == CostKind::Worker
                    && call.node_invocation.as_deref() == Some(&allocation.invocation) =>
            {
                Some(call)
            }
            _ => None,
        });
        let cost = costs.next();
        if cost.is_some_and(|call| call.status != CostStatus::Incomplete) || costs.next().is_some()
        {
            return None;
        }
        Some(Self {
            seq: record.seq,
            task: record.task.as_deref()?,
            allocation,
            cost,
        })
    }

    fn pre_launch_records(&self, records: &[Record]) -> Vec<Record> {
        records.iter().filter(|r| {
            r.seq != self.seq && !matches!(&r.payload, Payload::CostCall(c) if self.cost.is_some_and(|cost| c.call_id == cost.call_id))
        }).cloned().collect()
    }

    fn journal_unclaimed(&self) -> bool {
        let parent = Path::new(&self.allocation.path).parent();
        parent
            .zip(matching_snapshot(self.allocation).ok())
            .is_some_and(|(parent, (intent, allocation))| {
                matches!(
                    journal::observe_launch_owner(
                        &parent.join(journal::MANAGED_JOURNAL),
                        &intent,
                        &allocation
                    ),
                    Ok(None)
                )
            })
    }
}

pub(crate) fn managed_mcp_capable(mcp_attached: bool) -> bool {
    managed_mcp_capable_values(
        mcp_attached,
        std::env::var("AFDESK_B_OFF").ok().as_deref(),
        std::env::var("AF_B_OFF").ok().as_deref(),
    )
}

fn managed_mcp_capable_values(mcp_attached: bool, afdesk: Option<&str>, af: Option<&str>) -> bool {
    af_core::render::mcp_capable_from_values(mcp_attached, afdesk, af)
}

fn launch_model(
    registry: &[af_host::launcher::ManagedLauncherSpec],
    records: &[Record],
    provider: &str,
) -> Result<(Option<String>, Option<String>), Fail> {
    let pin = records.iter().find_map(|r| match &r.payload {
        Payload::RunCreated(c) => c.providers.iter().find(|p| p.role == "worker"),
        _ => None,
    });
    let worker = workers::recorded(records);
    if worker.is_some_and(|w| w.provider != provider) {
        return Err(fail(
            "managed provider does not match the worker recorded at start",
        ));
    }
    let Some(pin) = pin else {
        return match worker {
            Some(worker) if worker.model.is_none() => Ok((None, None)),
            _ => Err(fail("managed worker requires start --model worker=<model>")),
        };
    };
    match af_host::launcher::split_model_pin(registry, &pin.model) {
        Some((owner, model)) if owner == provider => {
            Ok((Some(model.to_owned()), pin.effort.clone()))
        }
        _ => Err(fail("managed provider does not match start model pin")),
    }
}

fn launch(
    cx: &Context,
    provider: &str,
    branch: Option<&str>,
    resolved: Option<&crate::scope::ResolvedScope>,
) -> Outcome {
    let managed_host = af_host::launcher::ManagedHost::from_name(provider)
        .map_err(|_| fail(format!("unsupported managed worker provider: {provider}")))?;
    let spec = managed_host.descriptor();
    if !spec.spawn_enabled {
        return Err(fail(format!(
            "managed worker provider {provider} is disabled in this kit"
        )));
    }
    let af_host::launcher::ManagedTransport::CliArgs(cli) = spec.transport else {
        return Err(fail(
            "managed ACP worker dispatch is not yet wired to run allocation",
        ));
    };
    let backend = af_sandbox::probe();
    if workers::usable_backend(&spec, backend).is_none() {
        return Err(fail(
            "managed worker unavailable: real Linux Landlock ABI >=6 required; no unconfined fallback",
        ));
    }
    let ns = namespace()?;
    let lock = crate::scope::lock_run_bounded(&cx.dir, &cx.run)?;
    crate::scope::check_intent_under_lock(&cx.dir, &cx.w.common, &cx.run, &lock)?;
    crate::scope::check_not_held(&cx.w.common, &cx.run)?;
    let records = cx.read()?;
    if crate::scope::ledger_is_paused(&records) {
        return Err((format!("run_not_live: run {} is paused", cx.run), 2));
    }
    let prepared_seq = records.last().map_or(0, |r| r.seq);
    let fan = parallel(&records);
    let previous = if fan {
        branch.and_then(|task| {
            let attempt = crate::scope::latest_attempt_for_task(&records, task)?;
            Some((task, allocation_of(&records, task, attempt)?))
        })
    } else {
        allocated(&records)
    };
    let recovery = previous.and_then(|(task, allocation)| {
        resolved.and_then(|_| PendingAllocation::find(&records, task, allocation.attempt))
    });
    if runsel::ended(&records) || (previous.is_some() && recovery.is_none()) {
        return Err(fail(
            "managed generation already allocated; never re-spawn it; use --collect or status",
        ));
    }
    let pending_records = recovery
        .as_ref()
        .map(|pending| pending.pre_launch_records(&records));
    let launch_records = pending_records.as_deref().unwrap_or(&records);
    let state = af_core::next::fold(launch_records);
    // A branch launch (proposal parallel-fanout §3.2): only the attempt its
    // instance reserved and waits for, never a launched generation again,
    // within `policy.max_parallel` concurrent branches.
    let spawn = match branch {
        Some(task) if fan => {
            let Some((inv, n)) = state.instance_spawn(task) else {
                return Err(fail(format!(
                    "branch {task} waits for no launch (decision {}); never re-spawn a generation; use continue or status",
                    serde_json::to_string(&state.decide()).unwrap_or_default()
                )));
            };
            let max = state
                .policy()
                .and_then(|p| p.limits.max_parallel)
                .unwrap_or(1) as usize;
            if running(launch_records) >= max {
                return Err(fail(format!(
                    "max_parallel {max} branches are running; launch {task} after one stops"
                )));
            }
            Some((task.to_owned(), inv, n))
        }
        None if fan => {
            return Err(fail("a parallel run launches one branch: --task <id>"));
        }
        _ => None,
    };
    if spawn.is_none() && state.decide() != af_core::Decision::Spawn {
        return Err(fail(
            "managed worker waits for trusted SPEC, a single-task plan and the work invocation; use continue",
        ));
    }
    let plan = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::PlanValidated(p) => Some(p),
            _ => None,
        })
        .ok_or_else(unknown)?;
    let attempt = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::AttemptReserved(a) => Some(a),
            _ => None,
        })
        .ok_or_else(unknown)?;
    let (task, n) = match &spawn {
        Some((task, _, n)) => (task.clone(), *n),
        None => {
            if plan.tasks.len() != 1 || plan.tasks[0].task_id != attempt.task {
                return Err(fail(
                    "managed first unit requires exactly one task matching the reserved attempt",
                ));
            }
            (attempt.task.clone(), attempt.attempt)
        }
    };
    let previous_generations = records.iter().filter_map(|r| match &r.payload {
        Payload::ManagedAllocated(a) if r.task.as_deref() == Some(task.as_str()) => Some(a),
        _ => None,
    });
    for old in previous_generations.clone() {
        if af_core::next::managed_unstarted_retired(&records, &task, old.attempt)
            && !allocation_never_admitted(&records, &task, old)
        {
            return Err(unknown());
        }
    }
    if !crate::seams::disabled("task_gate") && cancelled(&records, &task, n) {
        return Err(fail(format!("attempt_cancelled: {task} attempt {n}")));
    }
    if resolved.is_some()
        && !crate::seams::disabled("task_gate")
        && crate::scope::latest_attempt_for_task(&records, &task) != Some(n)
    {
        return Err(fail(format!("stale_attempt: {task} attempt {n}")));
    }
    let generation: u32 = if let Some(pending) = &recovery {
        pending.allocation.generation
    } else if spawn.is_some() {
        u32::try_from(n).map_err(io_fail)?
    } else {
        previous_generations
            .map(|a| a.generation)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(unknown)?
    };
    let inv = match &spawn {
        Some((_, inv, _)) => inv.clone(),
        None => state.active().ok_or_else(unknown)?.id.clone(),
    };
    if inv.is_empty()
        || !inv
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(fail("managed invocation id is not a render file name"));
    }
    let (model, worker_effort) = launch_model(&af_host::launcher::WORKERS, &records, provider)?;
    let pin = cx
        .kit
        .value
        .get("providers")
        .and_then(|v| v.get(provider))
        .filter(|v| v.is_object())
        .ok_or_else(|| fail("worker provider is not pinned at install"))?;
    let field = |name: &str| {
        pin.get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| fail("incomplete provider pin"))
    };
    let provider_path = field("path")?;
    let provider_version = field("version")?;
    let provider_digest = field("sha256")?;
    for value in [&provider_path, &provider_version]
        .into_iter()
        .chain(&model)
    {
        if af_core::secret::secret_shaped(value).is_some() {
            return Err(fail(
                "secret_shaped provider provenance rejected before allocation",
            ));
        }
    }
    if sha256_hex(&bounded_as(
        Path::new(&provider_path),
        128 * 1024 * 1024,
        true,
    )?) != provider_digest
    {
        return Err(fail(
            "provider digest changed; reinstall when no run is active",
        ));
    }
    let (_, integration, _, _) = runsel::integration_ws(&records).ok_or_else(unknown)?;
    let expected = String::from_utf8(
        cx.ctl
            .observe(&integration, &["rev-parse", "HEAD"])
            .map_err(io_fail)?,
    )
    .map_err(io_fail)?
    .trim()
    .to_owned();
    let budget = state
        .policy()
        .and_then(|p| p.limits.controller_budget.clone());
    af_core::budget::admission(launch_records, budget.as_ref(), 1)
        .map_err(|_| fail("managed worker budget admission refused"))?;
    let reserved = budget.as_ref().and_then(af_core::budget::reservation_usd);
    let parent = integration
        .parent()
        .ok_or_else(unknown)?
        .join(format!("task-{}-{}-g{generation}", cx.run, task));
    match fs::create_dir(&parent) {
        Ok(()) => {
            fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).map_err(io_fail)?
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io_fail(e)),
    }
    let scratch = parent.join("scratch");
    if resolved.is_some() {
        prepare_directory(&scratch)?;
    }
    let journal_path = parent.join(journal::MANAGED_JOURNAL);
    match fs::create_dir(&journal_path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io_fail(e)),
    }
    let journal = Journal::open(&journal_path).map_err(io_fail)?;
    let request = Request {
        common: cx.w.common.clone(),
        parent: parent.clone(),
        name: "checkout".into(),
        generation,
        base: expected.clone(),
        branch: if spawn.is_some() || generation > 1 {
            format!("refs/heads/af/{}/{task}-a{n}/head", cx.run)
        } else {
            format!("refs/heads/af/{}/{task}/head", cx.run)
        },
        limits: BOUNDS,
    };
    let intent = journal.begin(request).map_err(io_fail)?;
    let Preparation::Ready(allocation) = journal.prepare(&cx.git()?, &intent).map_err(io_fail)?
    else {
        return Err(unknown());
    };
    journal.publish(&intent, &allocation).map_err(io_fail)?;
    if journal
        .launch_owner(&intent, &allocation)
        .map_err(io_fail)?
        .is_some()
    {
        return Err(unknown());
    }
    let (_, _, digest) = snapshot(&parent)?;
    let a = ManagedAllocated {
        generation,
        invocation: inv.clone(),
        attempt: n,
        path: allocation.path.display().to_string(),
        base_oid: expected.clone(),
        task_ref: allocation.branch.clone(),
        expected_integration: expected.clone(),
        manifest_digest: digest,
    };
    if recovery
        .as_ref()
        .is_some_and(|pending| pending.task != task || pending.allocation != &a)
    {
        return Err(unknown());
    }
    let mut allocation_fact = if recovery.is_none() {
        Some(rec(
            "managed.allocated",
            serde_json::to_value(&a).map_err(io_fail)?,
            &task,
            n,
        ))
    } else {
        None
    };
    let mut launch_facts = Vec::new();
    prepare_directory(&parent.join("home"))?;
    if resolved.is_none() {
        prepare_directory(&scratch)?;
    }
    let view = match &spawn {
        Some((task, _, _)) => state.instance_view(task).ok_or_else(unknown)?,
        None => state.clone(),
    };
    let render = interp::render_now_with_mode(
        &cx.dir,
        &cx.run,
        &view,
        &cx.root,
        managed_mcp_capable(false),
    )
    .ok_or_else(|| fail("managed render unavailable"))?;
    let launch_binding = binding(at_launch(&records, &task, n), &inv, n, &expected);
    let mut suffix = render.suffix.clone();
    suffix.push_str(&format!("\nManaged task checkout: {}. Commit exact work history in its private Git. Leave a schema-1 final handoff at .agent-flow-scratch/handoff.json with binding {} (replace sha with the exact final commit), objective and open_decisions: []. This first unit does not support open decisions. The handoff is a candidate, never completion evidence. No external server or host broker is supported.\n", allocation.path.display(), launch_binding));
    // One set of names per launch: a sibling branch's launch (another process
    // in the same run) or a later attempt never replaces the file this
    // worker's argv, its sandbox input rules and its `render_ref` name.
    let stem = format!("managed-{inv}-{n}");
    let prefix_name = format!("{stem}-prefix.md");
    let suffix_name = format!("{stem}-suffix.md");
    let combined_name = format!("{stem}.md");
    cx.dir
        .write_in(&lock, "render", &prefix_name, render.prefix.as_bytes())
        .map_err(io_fail)?;
    cx.dir
        .write_in(&lock, "render", &suffix_name, suffix.as_bytes())
        .map_err(io_fail)?;
    let prefix = cx.root.join("render").join(&prefix_name);
    let suffix_path = cx.root.join("render").join(&suffix_name);
    let args = cli.argv(&af_host::cli::CliLaunch {
        checkout: &a.path,
        model: model.as_deref(),
        effort: worker_effort.as_deref(),
        prefix_file: &prefix.display().to_string(),
        message: &suffix,
        budget_usd: reserved,
    });
    let combined = format!("{}{}", render.prefix, suffix);
    cx.dir
        .write_in(&lock, "render", &combined_name, combined.as_bytes())
        .map_err(io_fail)?;
    let bundle = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::BundlePinned(b) => Some(b),
            _ => None,
        })
        .ok_or_else(unknown)?;
    let inv_path = view.active().ok_or_else(unknown)?.path.clone();
    let prompt_ref = state
        .graph()
        .and_then(|g| {
            g.node(&inv_path)
                .and_then(|n| n.param_str("prompt_ref"))
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let skills: Vec<Value> = bundle.skills_placements.get(&inv_path).into_iter().flatten().map(|(name, sha, _, _)| {
        let pin = bundle.skills.get(name);
        let mut skill = json!({"name": name, "sha256": sha, "bytes": pin.map_or(0, |p| p.bytes + p.inject.iter().map(|f| f.bytes).sum::<u64>()), "cause": pin.and_then(|p| p.attached_to.iter().find(|a| a.path == inv_path).map(|a| a.cause.clone())).unwrap_or_else(|| "graph".into())});
        if bundle.skills_form.get(&inv_path).is_some_and(|f| f == "index") { skill["form"] = json!("index"); }
        skill
    }).collect();
    let used: u64 = skills.iter().filter_map(|v| v["bytes"].as_u64()).sum();
    let estimated = af_core::render::est_tokens(combined.len());
    if state.policy().is_some_and(|p| {
        p.limits
            .render
            .as_ref()
            .is_some_and(|r| estimated > r.max_tokens)
    }) {
        return Err(fail("managed render_overflow; no worker launched"));
    }
    let (placement, delivery, channel) = cli.prefix.delivery();
    let mut render_payload = json!({"invocation": inv, "attempt": n, "role": "worker", "render_digest": sha256_hex(combined.as_bytes()), "prefix_digest": sha256_hex(render.prefix.as_bytes()), "suffix_digest": sha256_hex(suffix.as_bytes()), "prefix_bytes": render.prefix.len(), "suffix_bytes": suffix.len(), "est_tokens": estimated, "placement": placement, "delivery": delivery, "channel": channel, "suffix_delivery": "guaranteed", "render_ref": {"path": format!("runs/{}/render/{combined_name}", cx.run), "sha256": sha256_hex(combined.as_bytes())}, "prompt_ref": {"ref": prompt_ref, "sha256": bundle.graph.prompts.get(&prompt_ref)}, "skills": skills, "budget": {"per_node_max": 131072, "used": used, "over": used > 131072}, "truncated": [], "kit_version": VERSION});
    if let Some(skipped) = bundle
        .skills_skipped
        .get(&inv_path)
        .filter(|s| !s.is_empty())
    {
        render_payload["skipped_skills"] = serde_json::to_value(skipped).expect("serialises");
    }
    launch_facts.push(rec("render.emitted", render_payload, &task, n));
    if cli.argv_rules == af_host::cli::ArgvRules::CodexExec
        && let Err(why) = af_review::launch::validate_codex_exec_argv(&args)
    {
        return Err(fail(format!("invalid {provider} worker argv: {why}")));
    }
    if af_core::secret::argv_secret(&args).is_some() {
        return Err(fail("secret_shaped managed argv rejected before launch"));
    }
    let argv_digest = sha256_hex(&serde_json::to_vec(&args).map_err(io_fail)?);
    let prior_cost = recovery.as_ref().and_then(|pending| pending.cost);
    let mut call = if let Some(cost) = prior_cost {
        if spawn.is_none()
            || cost.model_requested != model
            || cost.effort != worker_effort
            || cost.reserved_usd != reserved
        {
            return Err(unknown());
        }
        let mut recovered = serde_json::to_value(cost).map_err(io_fail)?;
        crate::cost::stamp_v2(
            &mut recovered,
            model.as_deref(),
            worker_effort.as_deref(),
            cost.effort_observed.as_deref(),
        );
        recovered
    } else {
        let mut call = json!({"call_id": start::nonce().map_err(io_fail)?, "kind": "worker", "model_requested": model, "model_observed": null, "kit_version": VERSION, "status": "incomplete", "attempt": n, "node_invocation": inv, "started": crate::now_rfc3339(), "ended": null, "usd": null});
        crate::cost::stamp_v2(&mut call, model.as_deref(), worker_effort.as_deref(), None);
        crate::cost::stamp_usd_expected(&mut call, spec.usd_expected);
        if let Some(v) = reserved {
            call["reserved_usd"] = json!(v);
        }
        call
    };
    if spawn.is_some() && prior_cost.is_none() {
        launch_facts.push(rec("cost.call", call.clone(), &task, n));
    }
    let mut paths = af_sandbox::ManagedWorkerPaths {
        checkout: allocation.path.clone(),
        provider_home: parent.join("home"),
        scratch: scratch.clone(),
        toolchain_dirs: vec![],
        input_files: vec![
            PathBuf::from(&provider_path),
            prefix.clone(),
            suffix_path.clone(),
        ],
        protection: af_sandbox::ManagedProtection {
            controller_common: cx.w.common.clone(),
            controller_runtime: cx.w.common.join("agent-flow"),
            controller_kit: cx.w.common.join("agent-flow/kit"),
            leader: cx.w.leader.clone(),
            integration: integration.clone(),
            allocation_journal: journal_path,
            peer_provider_homes: vec![],
        },
    };
    paths
        .input_files
        .extend(crate::selected_inputs::files(&records, &cx.root).map(|(path, _)| path));
    let mut profile =
        af_sandbox::managed_worker_profile(&paths, &af_sandbox::system_view()).map_err(io_fail)?;
    profile
        .env
        .push(("AF_MANAGED_BINDING".into(), launch_binding.to_string()));
    for key in cli.auth_env {
        if let Ok(value) = std::env::var(key) {
            profile.env.push(((*key).into(), value));
        }
    }
    profile.env.extend(
        cli.env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
    );
    let mut argv: Vec<OsString> = vec![provider_path.clone().into()];
    argv.extend(args.iter().map(OsString::from));
    let leaf_name = format!("task-{task}-{n}");
    if let Some(resolved) = resolved {
        profile.env.retain(|(key, _)| key != "PATH");
        profile
            .env
            .push(("PATH".into(), crate::scope::worker_path(&resolved.json)));
        profile.env.push(("AF_RUN".into(), cx.run.clone()));
        profile
            .env
            .push(("AF_SCOPE_LEAF".into(), leaf_name.clone()));
        if let Some(state_root) = &resolved.json.state_root {
            profile.env.push((
                "AGENT_FLOW_STATE_ROOT".into(),
                state_root.to_string_lossy().into_owned(),
            ));
        }
    }
    drop(lock);
    crate::seams::fault("managed.before_admission")?;
    let lock = scope::lock_run_bounded(&cx.dir, &cx.run)?;
    scope::check_intent_under_lock(&cx.dir, &cx.w.common, &cx.run, &lock)?;
    let current = cx.read()?;
    if scope::ledger_is_paused(&current) {
        return Err(fail(format!("run_not_live: run {} is paused", cx.run)));
    }
    if resolved.is_some() && cancelled(&current, &task, n) {
        return Err(fail(format!("attempt_cancelled: {task} attempt {n}")));
    }
    if scope::latest_attempt_for_task(&current, &task) != Some(n) {
        return Err(fail(format!(
            "stale_attempt: {task} attempt {n} was superseded"
        )));
    }
    check_current_for_admission(&current, &task, &a, allocation_fact.is_none(), prepared_seq)?;
    if resolved.as_ref().is_some_and(|r| r.root.is_none()) {
        return Err(fail("no_scope: managed task requires a Grade A scope root"));
    }
    if resolved.is_none() {
        launch_facts.splice(0..0, allocation_fact.take());
        if !launch_facts.is_empty() {
            verify::append_held(
                &cx.dir,
                &lock,
                &cx.run,
                std::mem::take(&mut launch_facts),
                &[],
            )?;
        }
    }
    let mut record_admission = |lock: &RunLock,
                                id: supervise::ProcessIdentity|
     -> Result<(), Fail> {
        scope::check_intent_under_lock(&cx.dir, &cx.w.common, &cx.run, lock)?;
        scope::check_not_held(&cx.w.common, &cx.run)?;
        let records = cx.read()?;
        if scope::ledger_is_paused(&records) {
            return Err(fail(format!("run_not_live: run {} is paused", cx.run)));
        }
        check_current_for_admission(&records, &task, &a, allocation_fact.is_none(), prepared_seq)?;
        let budget_records = allocation_fact
            .is_none()
            .then(|| PendingAllocation::find(&records, &task, n))
            .flatten()
            .map(|pending| pending.pre_launch_records(&records));
        af_core::budget::admission(
            budget_records.as_deref().unwrap_or(&records),
            budget.as_ref(),
            1,
        )
        .map_err(|_| fail("managed worker budget admission refused"))?;
        let me = std::process::id();
        let start = supervise::start_time_of(me)
            .ok_or_else(|| io_fail("supervisor start time unavailable"))?;
        let owner = LaunchOwner {
            boot_epoch: id.boot_epoch.to_string(),
            attempt: n,
            invocation: inv.clone(),
            supervisor: Process {
                pid: me,
                start_time: start,
                pgid: rustix::process::getpgrp()
                    .as_raw_nonzero()
                    .get()
                    .try_into()
                    .map_err(io_fail)?,
            },
            child: Process {
                pid: id.pid,
                start_time: id.start_time,
                pgid: id.pgid,
            },
        };
        if let Some(fact) = allocation_fact.take() {
            verify::append_held(&cx.dir, lock, &cx.run, vec![fact], &[])?;
        }
        if journal
            .claim_launch(&intent, &allocation, owner)
            .map_err(io_fail)?
            != LaunchClaim::Granted
        {
            return Err(fail("generation already launched"));
        }
        let started = json!({"generation": generation, "invocation": inv, "attempt": n, "provider": provider, "model_requested": model, "provider_path": provider_path, "provider_version": provider_version, "provider_digest": provider_digest, "argv_digest": argv_digest, "boot_epoch": id.boot_epoch.to_string(), "namespace_dev": ns.0, "namespace_ino": ns.1, "supervisor_pid": me, "supervisor_start": start});
        let mut facts = std::mem::take(&mut launch_facts);
        facts.extend([
            rec("managed.started", started, &task, n),
            rec(
                "worker.started",
                json!({"kind": "spawned", "pid": id.pid, "start_time": id.start_time, "pgid": id.pgid}),
                &task,
                n,
            ),
        ]);
        if spawn.is_none() {
            facts.push(rec("cost.call", call.clone(), &task, n));
        }
        verify::append_held(&cx.dir, lock, &cx.run, facts, &[])?;
        cx.dir.confirm_durable(lock).map_err(io_fail)
    };
    let limits = supervise::Limits {
        timeout: Duration::from_secs(limit_from(
            seam_value(|key| std::env::var(key).ok()).as_deref(),
        )),
        grace: Duration::from_secs(1),
        output_limit: 1024 * 1024,
    };
    supervise::interrupt_handlers(true);
    let outcome = match resolved {
        Some(resolved) => {
            let leaf_ctx = scope::LeafRunContext {
                dir: &cx.dir,
                leader: &cx.w.leader,
                common: &cx.w.common,
                run: &cx.run,
                resolved,
                in_control_leaf: false,
                takeover_on_drop: None,
            };
            let leaf_spec = scope::LeafExecSpec {
                leaf_name: &leaf_name,
                role: "worker",
                backend,
                profile: &profile,
                protected_parents: &[],
                argv: &argv,
                limits,
                task_admission: Some(scope::TaskLeafAdmission {
                    lock,
                    task: &task,
                    attempt: n,
                    runtime_parent: Some(&scratch),
                }),
            };
            match scope::execute_in_run_leaf(&leaf_ctx, leaf_spec, &mut record_admission) {
                scope::LeafExecResult::Ran {
                    outcome,
                    deferred_task_cleanup,
                    ..
                } => Ok((outcome, deferred_task_cleanup)),
                scope::LeafExecResult::Refused { msg, code, .. } => Err((msg, code)),
                scope::LeafExecResult::ExecErr { err, .. } => Err(fail(format!(
                    "managed worker could not enter {leaf_name}: {err}"
                ))),
            }
        }
        None => {
            let mut guard = Some(lock);
            let mut refusal = None;
            let result = af_sandbox::execute_admitted_with_guard(
                backend,
                &profile,
                &[],
                &argv,
                limits,
                &mut |id| {
                    let lock = guard
                        .take()
                        .ok_or_else(|| io::Error::other("missing admission run lock"))?;
                    match record_admission(&lock, id) {
                        Ok(()) => Ok(lock),
                        Err((msg, code)) => {
                            let error = io::Error::other(msg.clone());
                            refusal = Some((msg, code));
                            Err(error)
                        }
                    }
                },
            );
            result
                .map(|outcome| (outcome, None))
                .map_err(|_| refusal.unwrap_or_else(unknown))
        }
    };
    supervise::interrupt_handlers(false);
    drop(journal);
    let (outcome, deferred_task_cleanup) = outcome?;
    let lock = crate::scope::lock_run_bounded(&cx.dir, &cx.run)?;
    let records = cx.read()?;
    if runsel::ended(&records) {
        return Err(unknown());
    }
    let cleanup_proven = (outcome.quiescent && !outcome.unreaped)
        || ((outcome.exit_code.is_some() || outcome.signal.is_some())
            && deferred_task_cleanup
                .is_some_and(|cleanup| cleanup.confirm(&lock, &cx.w.common, &cx.run)));
    let quiescent = cleanup_proven && namespace()? == ns;
    let stopped = json!({"generation": generation, "invocation": inv, "attempt": n, "quiescent": quiescent, "exit_code": outcome.exit_code, "signal": outcome.signal, "interrupted": outcome.interrupted, "timed_out": outcome.timed_out, "escaped": outcome.escaped, "output_truncated": outcome.output_truncated, "spawn_errno": outcome.spawn_errno});
    call["status"] = json!("unobserved");
    call["ended"] = json!(crate::now_rfc3339());
    if cli.usage == af_host::cli::CliUsage::ClaudeResultJson
        && let Some(u) = af_review::usage::claude_json(&outcome.stdout)
    {
        call["status"] = json!("observed");
        call["model_observed"] = json!(u.model);
        call["usd"] = json!(u.usd);
        call["input_tokens"] = json!(u.input_tokens);
        call["cache_creation_input_tokens"] = json!(u.cache_creation_input_tokens);
        call["cache_read_input_tokens"] = json!(u.cache_read_input_tokens);
        call["output_tokens"] = json!(u.output_tokens);
        crate::cost::stamp_v2(
            &mut call,
            model.as_deref(),
            worker_effort.as_deref(),
            u.effort.as_deref(),
        );
    } else if cli.usage == af_host::cli::CliUsage::CodexTotalTokens
        && let Some(total) = af_review::usage::codex_total_tokens(&outcome.stderr)
    {
        call["status"] = json!("observed");
        call["total_tokens"] = json!(total);
    }
    let end = match (outcome.exit_code, outcome.signal) {
        (Some(code), _) => af_host::collect::ProcessEnd::Exited(i64::from(code)),
        (_, Some(sig)) => af_host::collect::ProcessEnd::Signaled(sig),
        _ => af_host::collect::ProcessEnd::Unobserved,
    };
    let observed = af_host::collect::collect(managed_host.as_host(), &outcome.stdout, end);
    // Everything the stop receipt needs is computed above; the errors come
    // from `outcome.stdout` before any append. Appends run under the one held
    // run lock, each durable before the next (`append_locked` replaces the
    // ledger file), so a crash leaves a record-boundary prefix of this order:
    // provider.error* -> cost.call -> worker.exited -> managed.stopped.
    // The stop receipt is last, the commit marker: a prefix without it is an
    // unproven stop (Unknown, never a false candidate); with it, the
    // generation's errors, cost and exit are all already on the ledger.
    let mut errors = Vec::new();
    for error in &observed.provider_errors {
        let mut error = serde_json::to_value(error).map_err(io_fail)?;
        error["call_id"] = call["call_id"].clone();
        error["kind"] = json!("worker");
        error["observed_at"] = json!(crate::now_rfc3339());
        errors.push(error);
    }
    for error in errors {
        cx.append(&lock, "provider.error", error, &task, n)?;
    }
    cx.append(&lock, "cost.call", call, &task, n)?;
    cx.append(&lock, "worker.exited", json!({"exit_code": outcome.exit_code, "cause": worker_exit_cause(outcome.interrupted, outcome.timed_out, outcome.exit_code), "compactions": 0, "spool": {"records": 0, "torn": 0, "dup": 0, "late": 0}}), &task, n)?;
    cx.append(&lock, "managed.stopped", stopped, &task, n)?;
    pause("stopped");
    drop(lock);
    lifecycle::observe_for_managed(&cx.run)?;
    match &spawn {
        Some((task, _, _)) => collect_branch(cx, task),
        None => collect(cx),
    }
}

/// Only after a good stop: an explicitly absent or invalid artifact is a
/// known output failure, never a claim that the worker did not execute.
fn invalid_output(
    cx: &Context,
    lock: &RunLock,
    task: &str,
    attempt: u64,
    message: &str,
) -> Outcome {
    cx.append(
        lock,
        "task.failed",
        json!({"cause": "invalid_output"}),
        task,
        attempt,
    )?;
    Ok((
        line(
            &json!({"run": cx.run, "task": task, "attempt": attempt, "result": "closed", "cause": "invalid_output", "detail": message, "generation_preserved": true}),
        ),
        2,
    ))
}

const COLLECT_LOCK_HELD: &str = "run lock held by another process until the call's bound";

fn collection_lock(
    cx: &Context,
    deadline: Option<std::time::Instant>,
) -> Result<crate::store::RunLock, Fail> {
    match deadline {
        None => crate::scope::lock_run_bounded(&cx.dir, &cx.run),
        Some(until) => {
            let lock = cx.dir.try_lock_until(until).map_err(|e| {
                if e.kind() == io::ErrorKind::Interrupted || af_sandbox::interrupted() {
                    ("interrupted; nothing was recorded".into(), 130)
                } else if e.kind() == io::ErrorKind::TimedOut {
                    (COLLECT_LOCK_HELD.to_owned(), 2)
                } else {
                    io_fail(e)
                }
            })?;
            if std::time::Instant::now() < until {
                Ok(lock)
            } else {
                Err((COLLECT_LOCK_HELD.to_owned(), 2))
            }
        }
    }
}

fn collect(cx: &Context) -> Outcome {
    collect_with_deadline(cx, None)
}

fn collect_with_deadline(cx: &Context, deadline: Option<std::time::Instant>) -> Outcome {
    let lock = collection_lock(cx, deadline)?;
    crate::scope::check_intent_under_lock(&cx.dir, &cx.w.common, &cx.run, &lock)?;
    crate::scope::check_not_held(&cx.w.common, &cx.run)?;
    let records = cx.read()?;
    if crate::scope::ledger_is_paused(&records) {
        return Err((format!("run_not_live: run {} is paused", cx.run), 2));
    }
    let (allocation, a) = af_core::next::serial_managed_allocation(&records).ok_or_else(unknown)?;
    let task = allocation.task.as_deref().ok_or_else(unknown)?;
    if applied(&records) {
        return Ok((
            line(&json!({"run": cx.run, "result": "already_applied"})),
            0,
        ));
    }
    if !parallel(&records)
        && let Some(cause) = records.iter().rev().find_map(|r| match &r.payload {
            Payload::TaskFailed(f)
                if r.task.as_deref() == Some(task) && r.attempt == Some(a.attempt) =>
            {
                serde_json::to_value(f.cause).ok()
            }
            _ => None,
        })
    {
        return Ok((
            line(
                &json!({"run": cx.run, "task": task, "attempt": a.attempt, "result": "already_closed", "cause": cause}),
            ),
            0,
        ));
    }
    check_current(&records, task, a, ManagedAction::Collect)?;
    // Fresh canonical observations run outside this lock in `run`; only the
    // pending generation's Unknown may remain before any result effect.
    if af_core::next::fold(&records).decide()
        != af_core::Decision::Blocked(af_core::Blocked::UnknownUnresolved)
    {
        return Err(fail(
            "managed result withheld by current run observations; use status/continue",
        ));
    }
    let started = af_core::next::serial_managed_result(&records, allocation).ok_or_else(unknown)?;
    // A changed boot gives no authority to read the generation: a clean exit 0
    // stop without a worker provider error is closed by the ledger alone
    // (`task.failed{unknown}`, nothing read); another PID namespace of the same
    // boot closes nothing.
    let host = host_change(started)?;
    if matches!(host, Host::NamespaceChanged) {
        return Err(namespace_changed());
    }
    if matches!(host, Host::BootChanged) {
        cx.append(
            &lock,
            "task.failed",
            json!({"cause": "unknown"}),
            task,
            a.attempt,
        )?;
        return Ok((
            line(
                &json!({"run": cx.run, "task": task, "attempt": a.attempt, "result": "closed", "cause": "unknown", "detail": "boot changed after the stop was recorded; the result was not read", "generation_preserved": true}),
            ),
            2,
        ));
    }
    let (intent, allocation) = matching_snapshot(a)?;
    let parent = allocation.path.parent().ok_or_else(unknown)?;
    let journal = Journal::open(&parent.join(journal::MANAGED_JOURNAL)).map_err(io_fail)?;
    let owner = journal
        .launch_owner(&intent, &allocation)
        .map_err(io_fail)?
        .ok_or_else(unknown)?;
    if owner.invocation != a.invocation
        || owner.attempt != a.attempt
        || owner.boot_epoch != started.boot_epoch
        || owner.supervisor.pid != started.supervisor_pid
        || owner.supervisor.start_time != started.supervisor_start
    {
        return Err(unknown());
    }
    let path = allocation.path.join(".agent-flow-scratch/handoff.json");
    if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return invalid_output(
            cx,
            &lock,
            task,
            a.attempt,
            "managed handoff missing after proven stop; generation preserved",
        );
    }
    let bytes = bounded(&path, 16 * 1024)?;
    if interp::handoff_shape(&bytes).is_some() {
        return invalid_output(
            cx,
            &lock,
            task,
            a.attempt,
            "managed handoff invalid; private generation preserved",
        );
    }
    let handoff: Value = serde_json::from_slice(&bytes).map_err(io_fail)?;
    let candidate = handoff["binding"]["sha"].as_str().ok_or_else(unknown)?;
    if handoff["final"] != true {
        return invalid_output(
            cx,
            &lock,
            task,
            a.attempt,
            "managed handoff is not final; generation preserved",
        );
    }
    if let Err(reason) = interp::handoff_invalid(
        &records,
        &bytes,
        &binding(&records, &a.invocation, a.attempt, candidate),
    ) {
        return invalid_output(
            cx,
            &lock,
            task,
            a.attempt,
            &format!("managed handoff {reason}; generation preserved"),
        );
    }
    // This bounded unit cannot atomically publish a handoff checkpoint and
    // several decision facts. Do not publish either ref for that unsupported
    // output; stage1's handoff/decision protocol remains unchanged.
    if handoff["open_decisions"]
        .as_array()
        .is_none_or(|d| !d.is_empty())
    {
        return invalid_output(
            cx,
            &lock,
            task,
            a.attempt,
            "managed first unit unsupported open_decisions; generation preserved",
        );
    }
    let digest = sha256_hex(&bytes);
    let previous = records.iter().find_map(|r| match &r.payload {
        Payload::ManagedCollected(c) => Some(c),
        _ => None,
    });
    if previous.is_some_and(|c| {
        c.generation != a.generation
            || c.candidate != candidate
            || c.handoff_digest != digest
            || c.invocation != a.invocation
            || c.attempt != a.attempt
    }) {
        return Err(unknown());
    }
    let git = cx.git()?;
    // An interrupted quarantine is never adopted by its name; each recovery
    // validates fresh bounded object bytes into a new private quarantine.
    cx.dir
        .ensure_dir(&lock, "managed-quarantine")
        .map_err(io_fail)?;
    let name = format!("q-{}", start::nonce().map_err(io_fail)?);
    let quarantine = git
        .collect_after_stop(
            &allocation,
            &cx.root.join("managed-quarantine"),
            &name,
            candidate,
            candidate,
            BOUNDS,
        )
        .map_err(io_fail)?;
    if previous.is_none() {
        cx.dir
            .write_in(&lock, "handoff", &format!("{digest}.json"), &bytes)
            .map_err(io_fail)?;
        cx.append(&lock, "managed.collected", json!({"generation": a.generation, "invocation": a.invocation, "attempt": a.attempt, "candidate": candidate, "handoff_digest": digest}), task, a.attempt)?;
    }
    let int_ref = format!("refs/heads/int-{}", cx.run);
    let refs = git.publication_refs(&quarantine).map_err(io_fail)?;
    // A task-ref ACK lost after dispatch is recognised only at the exact
    // candidate and original int base. A foreign value is never overwritten.
    match refs.task.as_deref() {
        None => {
            match git.publish_task(
                &quarantine,
                ImportGuard {
                    integration_ref: &int_ref,
                    expected_integration: &a.expected_integration,
                    task_ref: &a.task_ref,
                    expected_task: None,
                },
                BOUNDS,
            ) {
                Ok(()) => {}
                Err(PublicationError::Unknown(_)) => {
                    let refs = git.publication_refs(&quarantine).map_err(io_fail)?;
                    if refs.task.as_deref() != Some(candidate)
                        || refs.integration.as_deref() != Some(&a.expected_integration)
                    {
                        return Err(unknown());
                    }
                }
                Err(e) => return Err(io_fail(e)),
            }
        }
        Some(found) if found == candidate => {}
        _ => return Err(unknown()),
    }
    pause("task_ref");
    let (_, integration, _, _) = runsel::integration_ws(&records).ok_or_else(unknown)?;
    let head_branch = cx
        .ctl
        .observe(&integration, &["symbolic-ref", "-q", "HEAD"])
        .map_err(io_fail)?;
    if head_branch.strip_suffix(b"\n").unwrap_or(&head_branch) != int_ref.as_bytes() {
        return Err(unknown());
    }
    // All content-sensitive Git uses the fresh quarantine configuration and
    // an empty global configuration, never the controller's filter namespace.
    let identity = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::WsAllocated(w) if w.kind == af_core::record::WsKind::Integration => {
                w.identity.as_ref()
            }
            _ => None,
        })
        .ok_or_else(unknown)?;
    let entry = cx.w.common.join("worktrees").join(&identity.entry);
    if !af_boundary::repo::entry_matches(&entry, identity.dev, identity.ino, identity.btime_ns)
        .map_err(io_fail)?
    {
        return Err(unknown());
    }
    let index = entry.join("index");
    let sterile = Ctl {
        path: cx.ctl.path.clone(),
        gitconfig: PathBuf::from("/dev/null"),
    };
    // This quarantine is the Git directory of the integration observation
    // below: it sees the same `info/exclude` ignore meaning as the tree
    // observer and the integrator's view (`carry_exclude`). Only pattern bytes
    // are added; af-git reads the quarantine's objects and refs, never this.
    carry_exclude(
        &cx.dir,
        &lock,
        &cx.w.common,
        &format!("managed-quarantine/{name}"),
    )?;
    let tree = IntegrationTree {
        ctl: &sterile,
        quarantine: quarantine.path(),
        integration: &integration,
        index: &index,
        objects: None,
    };
    let refs = git.publication_refs(&quarantine).map_err(io_fail)?;
    let materialized = match refs.integration.as_deref() {
        Some(found) if found == a.expected_integration => {
            if !tree.clean(&a.expected_integration)?
                || !tree.additions_absent(&a.expected_integration, candidate)?
            {
                return Err(fail(
                    "managed integration has user changes; nothing overwritten",
                ));
            }
            git.advance_integration(&quarantine, &a.expected_integration)
                .map_err(|_| unknown())?;
            false
        }
        Some(found) if found == candidate => {
            if tree.clean(candidate)? {
                true
            } else if tree.clean(&a.expected_integration)?
                && tree.additions_absent(&a.expected_integration, candidate)?
            {
                false
            } else {
                return Err(fail(
                    "managed integration changed after dispatch; preserved without checkout",
                ));
            }
        }
        _ => return Err(unknown()),
    };
    pause("int_ref");
    // A durable ref ACK can precede the index/tree update. Repeat only from
    // the exact original tree, or skip a checkout already fully materialized.
    if !materialized
        && tree
            .run(
                crate::gitctl::Mode::Mutate,
                &["read-tree", "-m", "-u", &a.expected_integration, candidate],
            )?
            .0
            != 0
    {
        return Err(unknown());
    }
    pause("checkout");
    let observed = cx
        .ctl
        .observe(&integration, &["rev-parse", "HEAD"])
        .map_err(io_fail)?;
    if observed.strip_suffix(b"\n").unwrap_or(&observed) != candidate.as_bytes()
        || !tree.clean(candidate)?
    {
        return Err(fail(
            "managed integration is not clean; result receipt withheld",
        ));
    }
    let evidence = tree.evidence(&records, candidate)?;
    if verify::tree_is_new(&cx.read()?, &evidence) {
        verify::append_held(
            &cx.dir,
            &lock,
            &cx.run,
            vec![start::record(
                "evidence.tree",
                evidence,
                start::controller_actor(),
                None,
                None,
            )],
            &[],
        )?;
    }
    let mut ledger = CollectionLedger {
        cx,
        lock: &lock,
        records: cx.read()?,
    };
    if interp::collect_handoff_bytes(&mut ledger, bytes, task, a.attempt)?
        .is_some_and(|p| p["valid"] != true)
    {
        return Err(unknown());
    }
    cx.append(&lock, "managed.applied", json!({"generation": a.generation, "invocation": a.invocation, "attempt": a.attempt, "candidate": candidate}), task, a.attempt)?;
    Ok((
        line(
            &json!({"run": cx.run, "result": "applied", "candidate": candidate, "path": a.path, "enforcement": "landlock_process_tree", "external_writers": "unsupported"}),
        ),
        0,
    ))
}

/// The validated plan body's `write_scope` per task and its `frozen` set
/// (`runs/<run>/plan/<rev>.json` under the digest its `plan.proposed`
/// recorded; `frozen` is empty for a plan without one): `None` when it cannot
/// be read.
type PlanScopes = (std::collections::BTreeMap<String, Vec<String>>, Vec<String>);

fn plan_scopes(dir: &RunDir, records: &[Record]) -> Option<PlanScopes> {
    let at = records
        .iter()
        .rposition(|r| matches!(r.payload, Payload::PlanValidated(_)))?;
    let Payload::PlanValidated(validated) = &records[at].payload else {
        return None;
    };
    let digest = records[..at].iter().rev().find_map(|r| match &r.payload {
        Payload::PlanProposed(p) => Some(p.plan_digest.clone()),
        _ => None,
    })?;
    let bytes = dir
        .read_in("plan", &format!("{}.json", validated.rev))
        .ok()??;
    if sha256_hex(&bytes) != digest {
        return None;
    }
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let mut out = std::collections::BTreeMap::new();
    for task in value["tasks"].as_array()? {
        let id = task["task_id"].as_str()?.to_owned();
        let scope = task["write_scope"]
            .as_array()?
            .iter()
            .map(|w| w.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        out.insert(id, scope);
    }
    Some((out, crate::plan::frozen_of(&value)))
}

/// The changed paths a branch candidate may not carry (proposal parallel-
/// fanout §3.2, orchestrate-mode §0 rule S): a path outside the task's
/// `write_scope`, a path in the plan's `frozen` set — checked again here
/// although the plan validator refused every scope that overlaps it — and a
/// gitlink (its content is not in the diff a reviewer sees).
fn not_publishable<'a>(
    paths: &'a [String],
    scope: &[String],
    frozen: &[String],
    gitlinks: &[String],
) -> Vec<&'a String> {
    paths
        .iter()
        .filter(|p| {
            !af_evidence::glob::any(scope, p)
                || af_evidence::glob::any(frozen, p)
                || gitlinks.iter().any(|g| g == *p)
        })
        .collect()
}

/// The managed worker time limit in seconds when no test seam applies.
const WORKER_TIME_LIMIT_S: u64 = 3600;

/// The managed worker time limit in seconds: 3600, or the test seam's value
/// when it parses as a `u64` above 0 and is shorter (`min(value, 3600)`). The
/// seam can only shorten the limit, never lengthen it, so it cannot grant
/// execution time or results. It is not strictly "fail only": a timeout in a
/// fan-out branch is a counted, costed retry (`task.failed{timeout}`).
/// `0`, a parse failure and `None` give 3600. Pure, so a unit test needs no
/// process env.
fn limit_from(seam: Option<&str>) -> u64 {
    seam.and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .map_or(WORKER_TIME_LIMIT_S, |v| v.min(WORKER_TIME_LIMIT_S))
}

/// The value of the managed time limit test seam
/// (`AF_TEST_MANAGED_TIMEOUT_S`), read through `get`. Only a build with the
/// default-off `test-seams` feature of af-cli reads it (for e2e tests); every
/// other build, including release and production, never looks at the
/// environment and returns `None`, and the variable name is not in the binary.
/// Release and production builds must not enable the feature.
#[cfg(feature = "test-seams")]
fn seam_value(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    get("AF_TEST_MANAGED_TIMEOUT_S")
}

/// See the `test-seams` variant: without the feature there is no reader.
#[cfg(not(feature = "test-seams"))]
fn seam_value(_get: impl Fn(&str) -> Option<String>) -> Option<String> {
    None
}

/// The `worker.exited.cause` of a stop. A worker the time limit stopped is
/// `unknown` even when it then exited 0 (it handled SIGTERM): the controller
/// ended it, so the exit code is not a success observation, and `completed`
/// would reset the provider-error counter. The order is the same as
/// `collect_branch`'s judgement (interrupted first, then the time limit),
/// then exit 0. The G-P3
/// classification (`observed.exited.cause`, computed in `launch` from the
/// provider output) is still not used here (docs/design/proposals/
/// managed-timeout-exit0.md, A5, deferred).
fn worker_exit_cause(interrupted: bool, timed_out: bool, exit_code: Option<i32>) -> &'static str {
    if interrupted {
        "cancelled"
    } else if timed_out {
        "unknown"
    } else if exit_code == Some(0) {
        "completed"
    } else {
        "unknown"
    }
}

/// The `task.failed.cause` of a branch worker's stop that is not a clean
/// exit 0. Only call it for such a stop.
fn stop_cause(stopped: &af_core::record::ManagedStopped) -> &'static str {
    debug_assert!(
        stopped.timed_out || stopped.signal.is_some() || stopped.exit_code != Some(0),
        "stop_cause is for a stop that is not a clean exit 0"
    );
    // The time limit first: the supervisor sends SIGTERM (then SIGKILL) when
    // it expires, so a timed-out worker usually carries a signal as well.
    if stopped.timed_out {
        "timeout"
    } else if stopped.signal.is_some() {
        "signal"
    } else {
        "crash"
    }
}

/// A known branch failure after a proven stop (`task.failed{cause}`): the
/// generation is preserved, nothing is published, the instance retries. The
/// close is a resolved result (`result: "closed"` on stdout, exit 2 as a
/// failed branch always had); only a refused or failed append is an error
/// (stderr).
fn branch_failed(
    cx: &Context,
    lock: &RunLock,
    task: &str,
    attempt: u64,
    cause: &str,
    message: &str,
) -> Outcome {
    cx.append(lock, "task.failed", json!({"cause": cause}), task, attempt)?;
    Ok((
        line(
            &json!({"run": cx.run, "task": task, "attempt": attempt, "result": "closed", "cause": cause, "detail": message, "generation_preserved": true}),
        ),
        2,
    ))
}

/// What the collector observes of the host compared with the one that
/// launched the generation (`managed.started`): the boot epoch first; the PID
/// namespace only when the boot is the same.
enum Host {
    Same,
    /// A successfully observed, well-formed boot epoch that differs: no
    /// authority to read the generation, the ledger alone closes it.
    BootChanged,
    /// Same boot, another PID namespace: nothing is closed.
    NamespaceChanged,
}
fn host_change(started: &af_core::record::ManagedStarted) -> Result<Host, Fail> {
    if af_sandbox::epoch::current().map_err(io_fail)?.to_string() != started.boot_epoch {
        return Ok(Host::BootChanged);
    }
    if namespace()? != (started.namespace_dev, started.namespace_ino) {
        return Ok(Host::NamespaceChanged);
    }
    Ok(Host::Same)
}
fn namespace_changed() -> Fail {
    fail(
        "managed worker: this command runs in another PID namespace than the one that launched the generation (same boot); nothing was recorded and the result was not read; collect from the original PID namespace, or abort",
    )
}

/// Collect one branch generation (proposal parallel-fanout §3.2): only after
/// the original supervisor's quiescent stop receipt. A signalled, timed-out or
/// failed worker is `task.failed` (retry), never a candidate; a valid handoff
/// whose base..candidate diff stays inside the task's `write_scope` (no
/// gitlink) is published to the branch's task ref and recorded as
/// `task.published` — a candidate, not completion. Nothing is applied to the
/// integration workspace here: the controller integrates after the join.
fn collect_branch(cx: &Context, task: &str) -> Outcome {
    collect_branch_with_deadline(cx, task, None)
}

fn collect_branch_with_deadline(
    cx: &Context,
    task: &str,
    deadline: Option<std::time::Instant>,
) -> Outcome {
    let lock = collection_lock(cx, deadline)?;
    crate::scope::check_intent_under_lock(&cx.dir, &cx.w.common, &cx.run, &lock)?;
    crate::scope::check_not_held(&cx.w.common, &cx.run)?;
    let records = cx.read()?;
    if crate::scope::ledger_is_paused(&records) {
        return Err((format!("run_not_live: run {} is paused", cx.run), 2));
    }
    let n = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::ManagedAllocated(a) if r.task.as_deref() == Some(task) => Some(a.attempt),
            _ => None,
        })
        .ok_or_else(|| fail(format!("branch {task} has no launched generation")))?;
    let a = allocation_of(&records, task, n)
        .ok_or_else(unknown)?
        .clone();
    if resolved(&records, task, n) {
        return Ok((
            line(
                &json!({"run": cx.run, "task": task, "attempt": n, "result": "already_collected"}),
            ),
            0,
        ));
    }
    // Cancelled because a SPEC revision replaced it (proposal §10.3 decision
    // 2): once its original supervisor's quiescent stop receipt is recorded,
    // the generation is closed as `task.unknown{cancelled}` — its output,
    // however complete, is never read, published or adopted; the generation
    // directory is kept.
    if af_core::next::replaced_and_cancelled(&records, task, n) {
        let stopped = records.iter().any(|r| {
            r.task.as_deref() == Some(task)
                && matches!(&r.payload, Payload::ManagedStopped(s) if s.attempt == n && s.quiescent)
        });
        if !stopped {
            return Err(unknown());
        }
        cx.append(
            &lock,
            "task.unknown",
            json!({"reason": "cancelled"}),
            task,
            n,
        )?;
        return Ok((
            line(
                &json!({"run": cx.run, "task": task, "attempt": n, "result": "cancelled", "generation_preserved": true}),
            ),
            0,
        ));
    }
    check_current_task(&records, task, &a)?;
    let mine = |r: &&Record| r.task.as_deref() == Some(task) && r.attempt == Some(n);
    let stopped = records
        .iter()
        .filter(mine)
        .find_map(|r| match &r.payload {
            Payload::ManagedStopped(s)
                if s.generation == a.generation && s.invocation == a.invocation =>
            {
                Some(s.clone())
            }
            _ => None,
        })
        .ok_or_else(unknown)?;
    // Only the original live supervisor attests quiescence; anything it did
    // not prove stays Unknown (abort-only), never a retry or a candidate.
    if !stopped.collector_accepts() {
        return Err(unknown());
    }
    let started = records
        .iter()
        .filter(mine)
        .find_map(|r| match &r.payload {
            Payload::ManagedStarted(s) => Some(s.clone()),
            _ => None,
        })
        .ok_or_else(unknown)?;
    // A changed boot closes by the ledger alone below (the generation is
    // never read); another PID namespace of the same boot closes nothing.
    let host = host_change(&started)?;
    if matches!(host, Host::NamespaceChanged) {
        return Err(namespace_changed());
    }
    // What stopped the worker, in the order the controller can prove it
    // (proposal parallel-fanout §10.5): the signal or timeout it sent itself,
    // then what the provider reported, then a plain non-zero exit.
    if stopped.signal.is_some() || stopped.timed_out {
        let cause = stop_cause(&stopped);
        return branch_failed(
            cx,
            &lock,
            task,
            n,
            cause,
            &format!("worker stopped ({cause})"),
        );
    }
    // A worker's provider error, whatever its exit code: never a candidate,
    // its handoff is not read. A consuming category (G-P1) is a counted
    // failure of this attempt (the branch retries); any other one closes this
    // generation alone as Unknown — an automatic worker provider retry is a
    // separate design, so only abort is left.
    let errors: Vec<af_core::taxonomy::ProviderCategory> = records
        .iter()
        .filter(mine)
        .filter_map(|r| match &r.payload {
            // Only what the provider itself reported ended the worker: an
            // `api_retry` is the CLI's own retry of a call that went on, and
            // an `exit_code` observation is a worker that started to answer
            // and died — a crash (`provider_reported`).
            Payload::ProviderError(p)
                if p.kind == af_core::taxonomy::ProviderKind::Worker && p.provider_reported() =>
            {
                Some(p.category)
            }
            _ => None,
        })
        .collect();
    let name = |category: af_core::taxonomy::ProviderCategory| {
        serde_json::to_value(category)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    if !errors.is_empty() {
        if let Some(cause) = errors
            .iter()
            .find(|c| c.consumes_attempt())
            .map(|c| name(*c))
        {
            return branch_failed(
                cx,
                &lock,
                task,
                n,
                &cause,
                &format!("worker reported a provider error ({cause})"),
            );
        }
        let category = name(errors[0]);
        cx.append(
            &lock,
            "task.unknown",
            json!({"reason": "provider_error"}),
            task,
            n,
        )?;
        return Ok((
            line(
                &json!({"run": cx.run, "task": task, "attempt": n, "result": "closed_unknown", "reason": "provider_error", "detail": format!("worker provider error ({category}); closed unknown, generation preserved, nothing published; unless a SPEC or plan revision gives the branch a new attempt (or drops it), the run ends at unknown_unresolved, where abort is the only exit"), "generation_preserved": true}),
            ),
            2,
        ));
    }
    if stopped.exit_code != Some(0) {
        return branch_failed(cx, &lock, task, n, "crash", "worker stopped (crash)");
    }
    // Clean exit 0, nothing the provider reported: the result would have to be
    // read from the generation, which a changed boot gives no authority for.
    if matches!(host, Host::BootChanged) {
        return branch_failed(
            cx,
            &lock,
            task,
            n,
            "unknown",
            "boot changed after the stop was recorded; the result was not read",
        );
    }
    let (intent, allocation) = matching_snapshot(&a)?;
    let parent = allocation.path.parent().ok_or_else(unknown)?;
    let journal = Journal::open(&parent.join(journal::MANAGED_JOURNAL)).map_err(io_fail)?;
    let owner = journal
        .launch_owner(&intent, &allocation)
        .map_err(io_fail)?
        .ok_or_else(unknown)?;
    if owner.invocation != a.invocation
        || owner.attempt != a.attempt
        || owner.boot_epoch != started.boot_epoch
        || owner.supervisor.pid != started.supervisor_pid
        || owner.supervisor.start_time != started.supervisor_start
    {
        return Err(unknown());
    }
    let path = allocation.path.join(".agent-flow-scratch/handoff.json");
    if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        return branch_failed(
            cx,
            &lock,
            task,
            n,
            "invalid_output",
            "handoff missing after a proven stop",
        );
    }
    let bytes = bounded(&path, 16 * 1024)?;
    if interp::handoff_shape(&bytes).is_some() {
        return branch_failed(cx, &lock, task, n, "invalid_output", "handoff invalid");
    }
    let handoff: Value = serde_json::from_slice(&bytes).map_err(io_fail)?;
    let Some(candidate) = handoff["binding"]["sha"].as_str().map(str::to_owned) else {
        return branch_failed(
            cx,
            &lock,
            task,
            n,
            "invalid_output",
            "handoff names no candidate",
        );
    };
    if handoff["final"] != true
        || handoff["open_decisions"]
            .as_array()
            .is_none_or(|d| !d.is_empty())
    {
        return branch_failed(
            cx,
            &lock,
            task,
            n,
            "invalid_output",
            "handoff not final or with open decisions",
        );
    }
    // The binding the worker was given at launch: a generation a SPEC
    // revision kept (decision 1) was bound to the revs of its launch.
    if let Err(reason) = interp::handoff_invalid(
        &records,
        &bytes,
        &binding(at_launch(&records, task, n), &a.invocation, n, &candidate),
    ) {
        return branch_failed(
            cx,
            &lock,
            task,
            n,
            "invalid_output",
            &format!("handoff {reason}"),
        );
    }
    // An empty outer diff is never a candidate (unit brief P4): work that
    // landed only in an ignored nested repository is not in it.
    if candidate == a.base_oid {
        return branch_failed(
            cx,
            &lock,
            task,
            n,
            "invalid_output",
            "the candidate changes nothing",
        );
    }
    let digest = sha256_hex(&bytes);
    let git = cx.git()?;
    cx.dir
        .ensure_dir(&lock, "managed-quarantine")
        .map_err(io_fail)?;
    let name = format!("q-{}", start::nonce().map_err(io_fail)?);
    let quarantine = git
        .collect_after_stop(
            &allocation,
            &cx.root.join("managed-quarantine"),
            &name,
            &candidate,
            &candidate,
            BOUNDS,
        )
        .map_err(io_fail)?;
    if !records
        .iter()
        .filter(mine)
        .any(|r| matches!(r.payload, Payload::ManagedCollected(_)))
    {
        cx.dir
            .write_in(&lock, "handoff", &format!("{digest}.json"), &bytes)
            .map_err(io_fail)?;
        cx.append(&lock, "managed.collected", json!({"generation": a.generation, "invocation": a.invocation, "attempt": n, "candidate": candidate, "handoff_digest": digest}), task, n)?;
    }
    // The branch scope check (§3.2), on the quarantine's own objects through
    // a sterile Git: every changed path inside this task's write_scope (the
    // spec artifact is the run's, not a branch's), no gitlink (its content is
    // not in the diff a reviewer sees), and a complete list (fail closed).
    let sterile = Ctl {
        path: cx.ctl.path.clone(),
        gitconfig: PathBuf::from("/dev/null"),
    };
    let gitdir = format!("--git-dir={}", quarantine.path().display());
    let raw = sterile
        .run(
            quarantine.path(),
            crate::gitctl::Mode::Observe,
            &[
                &gitdir,
                "diff-tree",
                "-r",
                "-z",
                "--no-renames",
                "--raw",
                &a.base_oid,
                &candidate,
            ],
        )
        .map_err(io_fail)?;
    if raw.0 != 0 {
        return Err(unknown());
    }
    let mut changed: Vec<u8> = Vec::new();
    let mut gitlinks: Vec<String> = Vec::new();
    let mut fields = raw.1.split(|b| *b == 0).filter(|f| !f.is_empty());
    while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
        let meta = String::from_utf8_lossy(meta);
        let mut modes = meta.trim_start_matches(':').split(' ');
        let (old, new) = (modes.next().unwrap_or(""), modes.next().unwrap_or(""));
        if old == "160000" || new == "160000" {
            gitlinks.push(String::from_utf8_lossy(path).into_owned());
        }
        changed.extend_from_slice(path);
        changed.push(0);
    }
    let max = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::PolicyPinned(p) => Some(p.changed_paths_max as usize),
            _ => None,
        })
        .unwrap_or(10_000);
    let paths = af_evidence::changed::changed_paths(&changed, max);
    let (scope, frozen) = plan_scopes(&cx.dir, &records)
        .and_then(|(scopes, frozen)| Some((scopes.get(task).cloned()?, frozen)))
        .ok_or_else(|| {
            fail("the plan body of this run cannot be read under its digest; nothing published")
        })?;
    let outside = not_publishable(&paths.paths, &scope, &frozen, &gitlinks);
    if paths.truncated || !outside.is_empty() || !gitlinks.is_empty() {
        let in_frozen = outside
            .iter()
            .filter(|p| af_evidence::glob::any(&frozen, p))
            .count();
        let frozen_note = if in_frozen > 0 {
            format!(" ({in_frozen} in the plan's frozen set)")
        } else {
            String::new()
        };
        return branch_failed(
            cx,
            &lock,
            task,
            n,
            "write_scope",
            &format!(
                "{} changed path(s) outside the task's write_scope{frozen_note}",
                outside.len().max(1)
            ),
        );
    }
    let tree = sterile
        .run(
            quarantine.path(),
            crate::gitctl::Mode::Observe,
            &[
                &gitdir,
                "rev-parse",
                "--verify",
                &format!("{candidate}^{{tree}}"),
            ],
        )
        .map_err(io_fail)?;
    if tree.0 != 0 {
        return Err(unknown());
    }
    let tree_hash = String::from_utf8(tree.1)
        .map_err(io_fail)?
        .trim()
        .to_owned();
    let int_ref = format!("refs/heads/int-{}", cx.run);
    // The publication verifies the integration ref where the ledger records
    // it: the head at launch, or — for a generation a SPEC revision kept
    // (proposal §10.3 decision 1) — the head the controller's SPEC commit
    // made since.
    let launched = records
        .iter()
        .find(|r| matches!(&r.payload, Payload::ManagedAllocated(x) if r.task.as_deref() == Some(task) && x.attempt == n))
        .map_or(0, |r| r.seq);
    let expected_integration = if records
        .iter()
        .any(|r| r.seq > launched && matches!(r.payload, Payload::SpecDeltaConfirmed(_)))
    {
        af_core::next::fold(&records)
            .int_chain()
            .last()
            .cloned()
            .unwrap_or_else(|| a.expected_integration.clone())
    } else {
        a.expected_integration.clone()
    };
    let refs = git.publication_refs(&quarantine).map_err(io_fail)?;
    match refs.task.as_deref() {
        None => match git.publish_task(
            &quarantine,
            ImportGuard {
                integration_ref: &int_ref,
                expected_integration: &expected_integration,
                task_ref: &a.task_ref,
                expected_task: None,
            },
            BOUNDS,
        ) {
            Ok(()) => {}
            Err(PublicationError::Unknown(_)) => {
                let refs = git.publication_refs(&quarantine).map_err(io_fail)?;
                if refs.task.as_deref() != Some(candidate.as_str()) {
                    return Err(unknown());
                }
            }
            Err(e) => return Err(io_fail(e)),
        },
        Some(found) if found == candidate => {}
        _ => return Err(unknown()),
    }
    cx.append(
        &lock,
        "task.published",
        json!({"generation": a.generation, "invocation": a.invocation, "attempt": n,
               "candidate": candidate, "tree_hash": tree_hash, "base_oid": a.base_oid,
               "task_ref": a.task_ref, "changed_paths": paths.paths,
               "changed_paths_digest": paths.digest, "changed_paths_truncated": paths.truncated}),
        task,
        n,
    )?;
    Ok((
        line(
            &json!({"run": cx.run, "task": task, "attempt": n, "result": "published", "candidate": candidate,
                     "path": a.path, "enforcement": "landlock_process_tree"}),
        ),
        0,
    ))
}

/// Every branch that has a launched generation, in launch order.
fn launched_branches(records: &[Record]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in records {
        if let (Payload::ManagedAllocated(_), Some(task)) = (&r.payload, r.task.as_deref())
            && !out.iter().any(|t| t == task)
        {
            out.push(task.to_owned());
        }
    }
    out
}

/// Branch generations with a quiescent stop receipt that are neither
/// failed nor published yet (`continue` collects them first).
fn collectible_branches(records: &[Record]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in records {
        if let Payload::ManagedStopped(s) = &r.payload
            && s.quiescent
            && let Some(task) = r.task.as_deref()
            && !resolved(records, task, s.attempt)
            && !out.iter().any(|t| t == task)
        {
            out.push(task.to_owned());
        }
    }
    out
}

/// A quarantine object database plus the controller-owned integration index.
/// No worker config or trusted-machine filter names can affect these calls.
pub(crate) struct IntegrationTree<'a> {
    pub(crate) ctl: &'a Ctl,
    pub(crate) quarantine: &'a Path,
    pub(crate) integration: &'a Path,
    pub(crate) index: &'a Path,
    pub(crate) objects: Option<&'a Path>,
}
impl IntegrationTree<'_> {
    pub(crate) fn run(
        &self,
        mode: crate::gitctl::Mode,
        args: &[&str],
    ) -> Result<(i32, Vec<u8>, Vec<u8>), Fail> {
        let gitdir = format!("--git-dir={}", self.quarantine.display());
        let worktree = format!("--work-tree={}", self.integration.display());
        let mut argv = vec![gitdir.as_str(), worktree.as_str()];
        argv.extend_from_slice(args);
        let mut env = vec![("GIT_INDEX_FILE", self.index)];
        if let Some(objects) = self.objects {
            env.push(("GIT_OBJECT_DIRECTORY", objects));
        }
        self.ctl
            .run_with(self.quarantine, mode, &argv, &env)
            .map_err(io_fail)
    }
    pub(crate) fn clean(&self, oid: &str) -> Result<bool, Fail> {
        // Porcelain diff rechecks stale stat data but can refresh its index
        // despite GIT_OPTIONAL_LOCKS=0. Give observations a bounded private
        // copy; only the explicit read-tree checkout uses the actual index.
        let index = self.quarantine.join(format!(
            "observe-index-{}",
            start::nonce().map_err(io_fail)?
        ));
        let bytes = bounded(self.index, BOUNDS.bytes)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&index)
            .map_err(io_fail)?;
        file.write_all(&bytes).map_err(io_fail)?;
        let observation = IntegrationTree {
            ctl: self.ctl,
            quarantine: self.quarantine,
            integration: self.integration,
            index: &index,
            objects: self.objects,
        };
        for args in [
            vec!["diff", "--cached", "--quiet", "--no-ext-diff", oid, "--"],
            vec!["diff", "--quiet", "--no-ext-diff", "--"],
        ] {
            if observation.run(crate::gitctl::Mode::Observe, &args)?.0 != 0 {
                return Ok(false);
            }
        }
        let (rc, out, _) = observation.run(
            crate::gitctl::Mode::Observe,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )?;
        // An untracked runtime record v2 itself writes (the host session's
        // `.agent-flow-scratch/` spool and handoff — `orchestrate@1`'s
        // orchestrator works in this workspace) is no change of the tree, as
        // for the host's own observation (`verify::dirty`).
        let changed = out.split(|b| *b == 0).filter(|p| !p.is_empty()).any(|p| {
            let path = String::from_utf8_lossy(p);
            !af_boundary::snapshot::RUNTIME_RECORD_PREFIXES
                .iter()
                .any(|prefix| path.starts_with(prefix))
        });
        Ok(rc == 0 && !changed)
    }
    /// Whether the workspace (index, worktree and untracked files, runtime
    /// records aside) differs from the tree of `oid` at no path but `path`
    /// (proposal parallel-fanout §10.3 decision 4: the SPEC artifact).
    pub(crate) fn differs_only_at(&self, oid: &str, path: &str) -> Result<bool, Fail> {
        let index = self.quarantine.join(format!(
            "observe-index-{}",
            start::nonce().map_err(io_fail)?
        ));
        let bytes = bounded(self.index, BOUNDS.bytes)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&index)
            .map_err(io_fail)?;
        file.write_all(&bytes).map_err(io_fail)?;
        let observation = IntegrationTree {
            ctl: self.ctl,
            quarantine: self.quarantine,
            integration: self.integration,
            index: &index,
            objects: self.objects,
        };
        let mut names: Vec<String> = Vec::new();
        for args in [
            vec![
                "diff",
                "--cached",
                "--name-only",
                "-z",
                "--no-renames",
                "--no-ext-diff",
                oid,
                "--",
            ],
            vec![
                "diff",
                "--name-only",
                "-z",
                "--no-renames",
                "--no-ext-diff",
                "--",
            ],
            vec!["ls-files", "--others", "--exclude-standard", "-z"],
        ] {
            let (rc, out, _) = observation.run(crate::gitctl::Mode::Observe, &args)?;
            if rc != 0 {
                return Ok(false);
            }
            names.extend(
                out.split(|b| *b == 0)
                    .filter(|p| !p.is_empty())
                    .map(|p| String::from_utf8_lossy(p).into_owned())
                    .filter(|p| {
                        !af_boundary::snapshot::RUNTIME_RECORD_PREFIXES
                            .iter()
                            .any(|prefix| p.starts_with(prefix))
                    }),
            );
        }
        let _ = fs::remove_file(&index);
        Ok(names.iter().all(|n| n == path))
    }

    /// The paths two commits differ at (`None`: git could not tell).
    pub(crate) fn changed(&self, from: &str, to: &str) -> Result<Option<Vec<String>>, Fail> {
        let (rc, out, _) = self.run(
            crate::gitctl::Mode::Observe,
            &[
                "diff-tree",
                "-r",
                "--name-only",
                "-z",
                "--no-renames",
                from,
                to,
            ],
        )?;
        Ok((rc == 0).then(|| {
            out.split(|b| *b == 0)
                .filter(|p| !p.is_empty())
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .collect()
        }))
    }

    /// The parents of a commit (`None`: git could not tell).
    pub(crate) fn parents(&self, commit: &str) -> Result<Option<Vec<String>>, Fail> {
        let (rc, out, _) = self.run(
            crate::gitctl::Mode::Observe,
            &["rev-list", "--parents", "-n", "1", commit],
        )?;
        Ok((rc == 0).then(|| {
            String::from_utf8_lossy(&out)
                .split_whitespace()
                .skip(1)
                .map(str::to_owned)
                .collect()
        }))
    }

    /// The recorded integration head the workspace stands on apart from the
    /// SPEC artifact (decision 4): the head itself, or one commit on it that
    /// changes only the artifact (the host session's own SPEC commit), with
    /// every other path of the workspace as that head has it. Heads: the last
    /// recorded one, and the one before while a recorded step has not moved
    /// or not been checked out.
    pub(crate) fn spec_overlay_base(
        &self,
        heads: &[&String],
        head: &str,
        spec: &str,
    ) -> Result<Option<String>, Fail> {
        for (n, base) in heads.iter().enumerate() {
            // The head before the last one is also what the workspace stands
            // on while the last recorded merge's ref has moved and its
            // checkout has not: HEAD is the last head, the index and the
            // worktree are still the previous head's (a SPEC edit on them
            // is the host session's, as on any other head).
            let on_base = head == base.as_str()
                || (n > 0 && heads.first().is_some_and(|last| head == last.as_str()))
                || (self.parents(head)?.as_deref() == Some(std::slice::from_ref(*base))
                    && self.changed(base, head)?.as_deref() == Some(&[spec.to_owned()][..]));
            if on_base && self.differs_only_at(base, spec)? {
                return Ok(Some((*base).clone()));
            }
        }
        Ok(None)
    }

    fn additions_absent(&self, base: &str, candidate: &str) -> Result<bool, Fail> {
        let (rc, out, _) = self.run(
            crate::gitctl::Mode::Observe,
            &[
                "diff",
                "--no-renames",
                "--name-only",
                "--diff-filter=A",
                "-z",
                base,
                candidate,
                "--",
            ],
        )?;
        if rc != 0 {
            return Err(unknown());
        }
        for path in out.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            use std::os::unix::ffi::OsStrExt;
            match fs::symlink_metadata(self.integration.join(std::ffi::OsStr::from_bytes(path))) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }
    fn evidence(&self, records: &[Record], head: &str) -> Result<Value, Fail> {
        let base = verify::base_oid(records).ok_or_else(unknown)?;
        let clean = self.clean(head)?;
        let treeish = format!("{head}^{{tree}}");
        let (rc, tree_hash, _) = self.run(
            crate::gitctl::Mode::Observe,
            &["rev-parse", "--verify", &treeish],
        )?;
        if rc != 0 {
            return Err(unknown());
        }
        let tree_hash = String::from_utf8(tree_hash)
            .map_err(io_fail)?
            .trim()
            .to_owned();
        let (rc, diff, _) = self.run(
            crate::gitctl::Mode::Observe,
            &[
                "diff-tree",
                "-r",
                "--name-only",
                "-z",
                "--no-renames",
                &base,
                head,
            ],
        )?;
        if rc != 0 {
            return Err(unknown());
        }
        let max = records
            .iter()
            .find_map(|r| match &r.payload {
                Payload::PolicyPinned(p) => Some(p.changed_paths_max as usize),
                _ => None,
            })
            .unwrap_or(10_000);
        let changed = af_evidence::changed::changed_paths(&diff, max);
        Ok(
            json!({"sha": head, "clean": clean, "diff": {"base_oid": base, "target_oid": head}, "changed_paths": changed.paths, "changed_paths_digest": changed.digest, "changed_paths_truncated": changed.truncated, "tree_hash": tree_hash}),
        )
    }
}

/// Give the private metadata view at `<run dir>/<view>` the repository's
/// ignore meaning: `<common>/info/exclude` becomes the view's `info/exclude`
/// (none when the repository has none). Patterns are data; neither config nor
/// attributes are imported. Both observers of the integration workspace
/// (`observe_tree` and the integrator's `integrate::run`/`spec_commit`) call
/// this, so a path ignored only through `info/exclude` is clean or dirty to
/// all of them alike.
pub(crate) fn carry_exclude(
    dir: &RunDir,
    lock: &RunLock,
    common: &Path,
    view: &str,
) -> Result<(), Fail> {
    let exclude = common.join("info/exclude");
    match fs::symlink_metadata(&exclude) {
        Ok(_) => dir
            .write_in(
                lock,
                &format!("{view}/info"),
                "exclude",
                &bounded(&exclude, 1024 * 1024)?,
            )
            .map_err(io_fail),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_fail(e)),
    }
}

/// Managed int content observations must not combine candidate attributes
/// with trusted global or common-local filter commands. This fresh private
/// metadata view reads only explicit controller objects, index and worktree,
/// and the same `info/exclude` ignore meaning as the integrator's view
/// (`carry_exclude`).
pub(crate) fn observe_tree(
    ctl: &Ctl,
    dir: &RunDir,
    lock: &RunLock,
    root: &Path,
    ws: &Path,
    records: &[Record],
) -> Result<Option<Value>, String> {
    let observe = || -> Result<Option<Value>, Fail> {
        let Some(head) = ctl.commit_of(ws, "HEAD").map_err(io_fail)? else {
            return Ok(None);
        };
        let common = root.ancestors().nth(3).ok_or_else(unknown)?;
        let identity = records
            .iter()
            .find_map(|r| match &r.payload {
                Payload::WsAllocated(w) if w.kind == af_core::record::WsKind::Integration => {
                    w.identity.as_ref()
                }
                _ => None,
            })
            .ok_or_else(unknown)?;
        let entry = common.join("worktrees").join(&identity.entry);
        if !af_boundary::repo::entry_matches(&entry, identity.dev, identity.ino, identity.btime_ns)
            .map_err(io_fail)?
        {
            return Err(unknown());
        }
        let index = entry.join("index");
        dir.ensure_dir(lock, "managed-observe").map_err(io_fail)?;
        let name = format!("v-{}", start::nonce().map_err(io_fail)?);
        let view = root.join("managed-observe").join(&name);
        let sterile = Ctl {
            path: ctl.path.clone(),
            gitconfig: PathBuf::from("/dev/null"),
        };
        let (rc, _, _) = sterile
            .run(
                root,
                crate::gitctl::Mode::Mutate,
                &[
                    "init",
                    "--bare",
                    "--template=",
                    "--object-format=sha1",
                    view.to_str().ok_or_else(unknown)?,
                ],
            )
            .map_err(io_fail)?;
        if rc != 0 {
            return Err(unknown());
        }
        carry_exclude(dir, lock, common, &format!("managed-observe/{name}"))?;
        let objects = common.join("objects");
        let tree = IntegrationTree {
            ctl: &sterile,
            quarantine: &view,
            integration: ws,
            index: &index,
            objects: Some(&objects),
        };
        // A recorded merge whose ref has moved but whose checkout has not
        // happened: the workspace stands on the new head and still holds
        // exactly the previous head's tree. That content belongs to the
        // previous commit, so it is recorded as that commit, clean — the
        // controller's own pending step. A workspace with anything else
        // (a user's untracked file, an edit) is recorded as it is, dirty:
        // `int_moved` is told by the content, never by the head alone.
        if parallel(records)
            && records
                .iter()
                .any(|r| matches!(r.payload, Payload::IntegrationMerged(_)))
        {
            let chain = af_core::next::fold(records).int_chain();
            if let [.., previous, last] = chain.as_slice()
                && last.as_str() == head
                && !tree.clean(&head)?
                && tree.clean(previous)?
            {
                return tree.evidence(records, previous).map(Some);
            }
        }
        // The controller-only integration workspace of a fan-out run after
        // its first fan_out (proposal parallel-fanout §10.3 decision 4): a
        // change limited to the run's SPEC artifact is the run's
        // `spec.observed`, not a moved integration branch — the tree recorded
        // is the head it stands on, marked `spec_overlay`.
        let state = af_core::next::fold(records);
        let spec = records.iter().find_map(|r| match &r.payload {
            Payload::SpecBaselined(b) => Some(b.artifact_path.clone()),
            _ => None,
        });
        if parallel(records)
            && state.fanned_out()
            && let Some(spec) = spec
        {
            let chain = state.int_chain();
            let heads: Vec<&String> = chain.iter().rev().take(2).collect();
            let plain = heads.first().is_some_and(|h| h.as_str() == head) && tree.clean(&head)?;
            if !plain && let Some(base) = tree.spec_overlay_base(&heads, &head, &spec)? {
                let mut evidence = tree.evidence(records, &base)?;
                evidence["clean"] = json!(true);
                evidence["spec_overlay"] = json!(true);
                return Ok(Some(evidence));
            }
        }
        tree.evidence(records, &head).map(Some)
    };
    observe().map_err(|e| e.0)
}

/// Fail-only deterministic crash cut; it cannot grant execution or results.
fn pause(stage: &str) {
    if std::env::var("AF_TEST_MANAGED_PAUSE").ok().as_deref() == Some(stage) {
        let _ =
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::STOP);
    }
}

#[cfg(target_os = "linux")]
fn signal_supervisor(records: &[Record], a: &ManagedAllocated) -> Result<(), Fail> {
    let started = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::ManagedStarted(s)
                if s.invocation == a.invocation && s.attempt == a.attempt =>
            {
                Some(s)
            }
            _ => None,
        })
        .ok_or_else(unknown)?;
    let (intent, allocation) = matching_snapshot(a)?;
    let journal = allocation
        .path
        .parent()
        .ok_or_else(unknown)?
        .join(journal::MANAGED_JOURNAL);
    let owner = journal::observe_launch_owner(&journal, &intent, &allocation)
        .map_err(io_fail)?
        .ok_or_else(unknown)?;
    if owner.supervisor.pid != started.supervisor_pid
        || owner.supervisor.start_time != started.supervisor_start
        || owner.boot_epoch != started.boot_epoch
        || owner.invocation != a.invocation
        || owner.attempt != a.attempt
    {
        return Err(unknown());
    }
    if namespace()? != (started.namespace_dev, started.namespace_ino)
        || af_sandbox::epoch::current().map_err(io_fail)?.to_string() != started.boot_epoch
    {
        return Err(unknown());
    }
    let pid =
        rustix::process::Pid::from_raw(i32::try_from(started.supervisor_pid).map_err(io_fail)?)
            .ok_or_else(unknown)?;
    // Open first, then verify identity: a PID recycled after this open cannot
    // redirect the eventual signal to the new process.
    let pidfd =
        rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()).map_err(io_fail)?;
    let ns = fs::metadata(format!("/proc/{}/ns/pid", started.supervisor_pid)).map_err(io_fail)?;
    if (ns.dev(), ns.ino()) != (started.namespace_dev, started.namespace_ino)
        || supervise::start_time_of(started.supervisor_pid) != Some(started.supervisor_start)
    {
        return Err(unknown());
    }
    rustix::process::pidfd_send_signal(&pidfd, rustix::process::Signal::TERM).map_err(io_fail)
}
#[cfg(not(target_os = "linux"))]
fn signal_supervisor(_: &[Record], _: &ManagedAllocated) -> Result<(), Fail> {
    Err(unknown())
}

/// The stop request for a branch generation a SPEC revision replaced
/// (proposal parallel-fanout §10.3 decision 2), after its `attempt.cancelled`
/// is recorded: to its original supervisor only (the supervisor ends the
/// process group and records the stop receipt). `false` when it could not be
/// sent — the next `continue` asks again while the generation runs.
pub(crate) fn stop_replaced(records: &[Record], task: &str, attempt: u64) -> bool {
    allocation_of(records, task, attempt)
        .is_some_and(|a| !resolved(records, task, attempt) && signal_supervisor(records, a).is_ok())
}

/// Cancel running branch generations (one task, or all for abort): an
/// `attempt.cancelled` and a stop request to the original supervisor only.
fn finish_cancel_after_record(
    cx: &Context,
    records: &[Record],
    targets: &[(String, ManagedAllocated)],
    deadline: Option<std::time::Instant>,
) -> Outcome {
    let kill_dl = deadline.unwrap_or_else(|| std::time::Instant::now() + Duration::from_secs(5));
    let mut any_unscoped = false;
    let mut all_scoped_empty = true;
    for (task, a) in targets {
        match crate::scope::kill_and_confirm_task_leaf(
            &cx.w.common,
            &cx.run,
            task,
            a.attempt,
            kill_dl,
        )? {
            crate::scope::TaskLeafKill::Unscoped => {
                any_unscoped = true;
            }
            crate::scope::TaskLeafKill::EmptiedAndRemoved => {}
            crate::scope::TaskLeafKill::StillPopulatedOrRemaining => {
                all_scoped_empty = false;
            }
        }
    }
    let mut signalled = false;
    if any_unscoped || all_scoped_empty {
        for (_, a) in targets {
            if signal_supervisor(records, a).is_ok() {
                signalled = true;
            }
        }
    }
    let stopped = !any_unscoped && all_scoped_empty;
    let code = if stopped || any_unscoped { 0 } else { 4 };
    Ok((
        line(
            &json!({"run": cx.run, "result": "cancel_requested", "signal_requested": signalled, "stopped": stopped, "generation_preserved": true}),
        ),
        code,
    ))
}

fn cancel_branches(
    cx: &Context,
    requested: Option<&str>,
    deadline: Option<std::time::Instant>,
) -> Outcome {
    let lock = match deadline {
        Some(d) => cx
            .dir
            .lock_timeout(d.saturating_duration_since(std::time::Instant::now()))
            .map_err(io_fail)?,
        None => crate::scope::lock_run_bounded(&cx.dir, &cx.run)?,
    };
    let records = cx.read()?;
    if runsel::ended(&records) {
        return Err(fail("managed run has ended; nothing signalled"));
    }
    let mut targets: Vec<(String, ManagedAllocated)> = Vec::new();
    for r in &records {
        if let Payload::ManagedAllocated(a) = &r.payload
            && let Some(task) = r.task.as_deref()
            && requested.is_none_or(|t| t == task)
            && !resolved(&records, task, a.attempt)
        {
            let stopped_recorded = records.iter().any(|s| {
                s.task.as_deref() == Some(task)
                    && matches!(&s.payload, Payload::ManagedStopped(x) if x.attempt == a.attempt)
            });
            if !stopped_recorded
                || crate::scope::task_leaf_exists(&cx.w.common, &cx.run, task, a.attempt)
            {
                targets.push((task.to_owned(), a.clone()));
            }
        }
    }
    if targets.is_empty() {
        return Err(fail(
            "cancel target is not a running branch of this run; nothing recorded",
        ));
    }
    for (task, a) in &targets {
        if !cancelled(&records, task, a.attempt) {
            cx.append(&lock, "attempt.cancelled", json!({"task": task, "attempt": a.attempt, "authorized_by": crate::principal::of_run(&records).authorized_by()}), task, a.attempt)?;
        }
    }
    cx.dir.confirm_durable(&lock).map_err(io_fail)?;
    crate::seams::fault("cancel_task.recorded")?;
    drop(lock);
    finish_cancel_after_record(cx, &records, &targets, deadline)
}

fn cancel(cx: &Context, requested: Option<&str>) -> Outcome {
    cancel_with_deadline(cx, requested, None)
}

fn cancel_with_deadline(
    cx: &Context,
    requested: Option<&str>,
    deadline: Option<std::time::Instant>,
) -> Outcome {
    if parallel(&cx.read()?) {
        return cancel_branches(cx, requested, deadline);
    }
    let lock = match deadline {
        Some(d) => cx
            .dir
            .lock_timeout(d.saturating_duration_since(std::time::Instant::now()))
            .map_err(io_fail)?,
        None => crate::scope::lock_run_bounded(&cx.dir, &cx.run)?,
    };
    let records = cx.read()?;
    let (task, a) = allocated(&records).ok_or_else(unknown)?;
    if requested.is_some_and(|wanted| wanted != task) {
        return Err(fail(
            "cancel target is not this run's managed task; nothing recorded",
        ));
    }
    if applied(&records) || runsel::ended(&records) {
        return Err(fail(
            "managed run or generation has ended; nothing signalled",
        ));
    }
    if !cancelled(&records, task, a.attempt) {
        cx.append(&lock, "attempt.cancelled", json!({"task": task, "attempt": a.attempt, "authorized_by": crate::principal::of_run(&records).authorized_by()}), task, a.attempt)?;
        cx.dir.confirm_durable(&lock).map_err(io_fail)?;
    }
    crate::seams::fault("cancel_task.recorded")?;
    drop(lock);
    let targets = [(task.to_owned(), a.clone())];
    finish_cancel_after_record(cx, &records, &targets, deadline)
}

/// Own-abort keeps its existing authorization; this is only a best-effort
/// stop request, never permission to delete a private generation or relaunch.
///
/// Uses a non-blocking read + bounded lock (never blocks indefinitely on `dir.lock()`)
/// and ALWAYS signals the managed supervisor(s) even when `abort.intent` has already
/// been published by `af abort` (never aborted early by `AppendError::AbortedIntent`).
pub(crate) fn abort_stop_until(run: &str, deadline: std::time::Instant) {
    let Ok(cx) = Context::open_allow_repo_kit(run) else {
        return;
    };
    let Ok(records) = cx.read() else {
        return;
    };
    // Only skip if the run reached `run.done`; if `run.aborted` was already promoted by
    // sweep/gate, we MUST STILL signal any active managed supervisor (#129 M7)!
    if records.iter().any(|r| r.kind == "run.done") {
        return;
    }
    let Ok(intent) = cx.dir.read_abort_intent() else {
        return;
    };
    let has_intent = intent.is_some();
    let lock_wait = deadline
        .saturating_duration_since(std::time::Instant::now())
        .min(Duration::from_secs(5));
    if parallel(&records) {
        let mut targets: Vec<(String, ManagedAllocated)> = Vec::new();
        for r in &records {
            if let Payload::ManagedAllocated(a) = &r.payload
                && let Some(task) = r.task.as_deref()
                && !resolved(&records, task, a.attempt) && !records.iter().any(|s| {
                s.task.as_deref() == Some(task)
                    && matches!(&s.payload, Payload::ManagedStopped(x) if x.attempt == a.attempt)
            }) {
                targets.push((task.to_owned(), a.clone()));
            }
        }
        if targets.is_empty() {
            return;
        }
        if !has_intent
            && !lock_wait.is_zero()
            && let Ok(lock) = cx.dir.lock_timeout(lock_wait)
        {
            for (task, a) in &targets {
                if !cancelled(&records, task, a.attempt) {
                    let _ = cx.append(
                        &lock,
                        "attempt.cancelled",
                        json!({"task": task, "attempt": a.attempt, "authorized_by": crate::principal::of_run(&records).authorized_by()}),
                        task,
                        a.attempt,
                    );
                }
            }
            let _ = cx.dir.confirm_durable(&lock);
        }
        for (_, a) in &targets {
            let _ = signal_supervisor(&records, a);
        }
        return;
    }

    let Some((task, a)) = allocated(&records) else {
        return;
    };
    if applied(&records) {
        return;
    }
    if !has_intent
        && !cancelled(&records, task, a.attempt)
        && !lock_wait.is_zero()
        && let Ok(lock) = cx.dir.lock_timeout(lock_wait)
    {
        let _ = cx.append(
            &lock,
            "attempt.cancelled",
            json!({"task": task, "attempt": a.attempt, "authorized_by": crate::principal::of_run(&records).authorized_by()}),
            task,
            a.attempt,
        );
        let _ = cx.dir.confirm_durable(&lock);
    }
    let _ = signal_supervisor(&records, a);
}

pub(crate) fn has_collectible(records: &[Record]) -> bool {
    if parallel(records) {
        return !collectible_branches(records).is_empty();
    }
    let Some((task, a)) = allocated(records) else {
        return false;
    };
    // An attempt a collector already closed (`task.failed`, also the
    // invalid_output close) is not collected again: `continue` reports the
    // run's Decision.
    let closed = records.iter().any(|r| {
        r.task.as_deref() == Some(task)
            && r.attempt == Some(a.attempt)
            && matches!(r.payload, Payload::TaskFailed(_))
    });
    !closed
        && !applied(records)
        && records.iter().any(|r| {
            r.task.as_deref() == Some(task)
                && r.attempt == Some(a.attempt)
                && matches!(&r.payload, Payload::ManagedStopped(s)
                    if s.attempt == a.attempt && s.generation == a.generation
                        && s.invocation == a.invocation && s.serial_result_collectible())
        })
}

/// One branch's collection as a report row: `closed`/`closed_unknown` (a
/// close appended), `published`/`already_collected`/... (the collector's own
/// `result`), or `refused` with the message (nothing was recorded).
fn branch_row(run: &str, records: &[Record], task: &str, outcome: Outcome) -> Value {
    match outcome {
        Ok((text, _)) => text
            .lines()
            .next()
            .and_then(|l| serde_json::from_str::<Value>(l).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({"task": task, "result": "collected"})),
        Err((message, _)) => json!({
            "run": run,
            "task": task,
            "attempt": latest_attempt(records, task),
            "result": "refused",
            "message": message,
        }),
    }
}

/// The attempt of a branch's latest generation (None before any launch).
fn latest_attempt(records: &[Record], task: &str) -> Option<u64> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::ManagedAllocated(a) if r.task.as_deref() == Some(task) => Some(a.attempt),
        _ => None,
    })
}

/// `continue`'s collection before it reads the Decision. A fan-out branch's
/// close or refusal is its own recorded state, the run's Decision reads it and
/// `continue` goes on; every branch is attempted and the closes and refusals
/// are returned for the report's `collected` field.
/// The single path returns its own close as one row (same shape as a fan-out
/// row); any other result returns no row, and a refusal there is the error.
pub(crate) fn collect_for_continue_bounded(
    run: &str,
    rows: &mut Vec<Value>,
    deadline: Option<std::time::Instant>,
) -> Result<bool, Fail> {
    if deadline.is_some_and(|dl| std::time::Instant::now() >= dl) {
        return Ok(false);
    }
    let cx = Context::open(run)?;
    let records = cx.read()?;
    if scope::ledger_is_paused(&records) {
        return Err(fail(format!("run_not_live: run {run} is paused")));
    }
    if parallel(&records) {
        for task in collectible_branches(&records) {
            if deadline.is_some_and(|dl| std::time::Instant::now() >= dl) {
                return Ok(false);
            }
            let outcome = collect_branch_with_deadline(&cx, &task, deadline);
            if matches!(&outcome, Err((message, _)) if message == COLLECT_LOCK_HELD) {
                return Ok(false);
            }
            if let Err((message, 2)) = &outcome
                && message.starts_with("run_not_live:")
            {
                return Err((message.clone(), 2));
            }
            let row = branch_row(&cx.run, &records, &task, outcome);
            if matches!(
                row["result"].as_str(),
                Some("closed" | "closed_unknown" | "refused")
            ) {
                rows.push(row);
            }
        }
        return Ok(true);
    }
    let outcome = collect_with_deadline(&cx, deadline);
    if matches!(&outcome, Err((message, _)) if message == COLLECT_LOCK_HELD) {
        return Ok(false);
    }
    let row = branch_row(&cx.run, &records, "", Ok(outcome?));
    if matches!(row["result"].as_str(), Some("closed" | "closed_unknown")) {
        rows.push(row);
    }
    Ok(true)
}

/// The branch scheduler (`run-tasks` without `--task` on a parallel run,
/// proposal parallel-fanout §3.2): launch every branch whose instance waits
/// for its launch, in `task_id` order, at most `policy.max_parallel` running,
/// each as its own `run-tasks --task` supervisor process; wait for all.
fn repo_had_cleared_pause_hold(common: &Path) -> Result<bool, Fail> {
    let Some(ctl) =
        crate::control::read(common).map_err(|e| (format!("control ledger read: {e}"), 1u8))?
    else {
        return Ok(false);
    };
    if ctl.active_hold.is_some() {
        return Ok(false);
    }
    Ok(ctl.records.iter().any(|r| {
        matches!(
            &r.payload,
            crate::control::ControlPayload::HoldSet(h) if h.mode == "pause"
        )
    }))
}

fn hold_cancelled_fanout_allocations<'a>(
    lookup: &crate::scope::RunScopeLookup,
    common: &Path,
    run: &str,
    records: &'a [Record],
) -> Vec<(&'a str, u64)> {
    if !parallel(records) {
        return Vec::new();
    }
    let state = af_core::next::fold(records);
    let mut out: std::collections::BTreeMap<&'a str, u64> = std::collections::BTreeMap::new();
    for r in records {
        let Payload::AttemptCancelled(c) = &r.payload else {
            continue;
        };
        if r.actor.kind != af_core::record::ActorKind::Controller {
            continue;
        }
        let task = c.task.as_str();
        if resolved(records, task, c.attempt) {
            continue;
        }
        let has_stopped = records.iter().any(|s| {
            s.task.as_deref() == Some(task)
                && matches!(&s.payload, Payload::ManagedStopped(x) if x.attempt == c.attempt)
        });
        if has_stopped {
            continue;
        }
        let Some(alloc_rec) = records.iter().find(|ar| {
            ar.task.as_deref() == Some(task)
                && matches!(&ar.payload, Payload::ManagedAllocated(a) if a.attempt == c.attempt)
        }) else {
            continue;
        };
        if state.generation_kept(task, alloc_rec.seq) != Some(true) {
            continue;
        }
        if crate::scope::latest_attempt_for_task(records, task) != Some(c.attempt) {
            continue;
        }
        if !crate::scope::task_leaf_proven_empty(lookup, common, run, task, c.attempt) {
            continue;
        }
        out.insert(task, c.attempt);
    }
    out.into_iter().collect()
}

fn reserve_hold_cancelled_fanout_tasks(cx: &Context) -> Result<(), Fail> {
    if !repo_had_cleared_pause_hold(&cx.w.common)? {
        return Ok(());
    }
    let lock = crate::scope::lock_run_bounded(&cx.dir, &cx.run)?;
    crate::scope::check_not_held(&cx.w.common, &cx.run)?;
    let bytes = cx.dir.read_ledger().map_err(io_fail)?;
    let read = af_core::read(&bytes, &cx.run);
    if read.error.is_some() {
        return Err(io_fail("ledger is unreadable"));
    }
    let records = &read.ledger.records;
    if crate::scope::is_run_paused(records) || runsel::ended(records) {
        return Ok(());
    }
    let lookup = crate::scope::lookup_run_scope(&cx.w.common, &cx.run);
    let candidates = hold_cancelled_fanout_allocations(&lookup, &cx.w.common, &cx.run, records);
    if candidates.is_empty() {
        return Ok(());
    }
    let principal = crate::principal::of_run_scoped(Some(&cx.w.common), Some(&cx.run), records);
    let mut reserve_records = Vec::with_capacity(candidates.len());
    for (branch, previous) in candidates {
        let attempt = previous
            .checked_add(1)
            .ok_or_else(|| (format!("attempt number overflow for task {branch}"), 1u8))?;
        let nonce = crate::start::nonce().map_err(|e| (format!("random: {e}"), 1u8))?;
        let mut record = crate::start::record(
            "attempt.reserved",
            json!({
                "task": branch,
                "attempt": attempt,
                "nonce": nonce,
                "cause": "resume",
                "supersedes_attempt": previous,
                "principal": principal.kind(),
                "recorded_by": crate::principal::recorded_by_agent(),
            }),
            crate::start::controller_actor(),
            Some(branch),
            Some(attempt),
        );
        record.insert("run".into(), json!(cx.run));
        reserve_records.push(record);
    }
    let tail_hash = read.ledger.tail_hash().to_owned();
    match cx
        .dir
        .append_batch_locked(&lock, reserve_records, &tail_hash)
    {
        Ok(_) => Ok(()),
        Err(crate::store::AppendError::AbortedIntent) => {
            Err(("run_not_live: run has pending abort intent".to_owned(), 2))
        }
        Err(crate::store::AppendError::Conflict) => Err((
            "the ledger changed under the run lock; nothing more appended".to_owned(),
            1,
        )),
        Err(crate::store::AppendError::DurabilityPending(e)) => Err((
            format!("cannot confirm durability of reserved attempts: {e}"),
            1,
        )),
        Err(crate::store::AppendError::Io(e)) => Err(io_fail(e)),
    }
}

fn schedule(cx: &Context, provider: &str, scoped: bool) -> Outcome {
    crate::scope::check_not_held(&cx.w.common, &cx.run)?;
    reserve_hold_cancelled_fanout_tasks(cx)?;
    let records = cx.read()?;
    if crate::scope::is_run_paused(&records) {
        return Err((format!("run_not_live: run {} is paused", cx.run), 2));
    }
    let state = af_core::next::fold(&records);
    let tasks = state.spawnable();
    let max = state
        .policy()
        .and_then(|p| p.limits.max_parallel)
        .unwrap_or(1) as usize;
    let room = max.saturating_sub(running(&records));
    let mut retry = Vec::new();
    if scoped {
        for record in &records {
            let (Some(task), Payload::ManagedAllocated(allocation)) =
                (&record.task, &record.payload)
            else {
                continue;
            };
            if let Some(pending) = PendingAllocation::find(&records, task, allocation.attempt) {
                let projected = pending.pre_launch_records(&records);
                if running(&projected) < max
                    && af_core::next::fold(&projected).instance_spawn(task)
                        == Some((allocation.invocation.clone(), allocation.attempt))
                    && pending.journal_unclaimed()
                {
                    retry.push(task.clone());
                }
            }
        }
    }
    if tasks.is_empty() && retry.is_empty() {
        return Err(fail(format!(
            "no branch waits for a launch (decision {}); use continue or status",
            serde_json::to_string(&state.decide()).unwrap_or_default()
        )));
    }
    retry.extend(tasks.into_iter().take(room));
    af_core::sort::ord(&mut retry);
    let exe = std::env::current_exe().map_err(io_fail)?;
    let mut children = Vec::new();
    for task in &retry {
        let child = std::process::Command::new(&exe)
            .args([
                "run-tasks",
                "--run",
                &cx.run,
                "--provider",
                provider,
                "--task",
                task,
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .map_err(io_fail)?;
        children.push(child);
    }
    let mut out = String::new();
    let mut code = 0u8;
    for child in children {
        let done = child.wait_with_output().map_err(io_fail)?;
        out.push_str(&String::from_utf8_lossy(&done.stdout));
        if !done.status.success() {
            code = 2;
        }
    }
    Ok((out, code))
}

fn validate_run_tasks_caller_scope(common: &Path, run: &str) -> Result<bool, Fail> {
    if crate::seams::disabled("runtasks_outside") {
        return Ok(false);
    }
    let (cls, detail) = crate::principal::classify_scope_detail(Some(common), Some(run));
    let owner = crate::principal::caller_scope(Some(common), Some(run));
    match cls {
        crate::principal::ScopeClass::Outside => Ok(true),
        crate::principal::ScopeClass::ControlOrTaskLeaf => match owner {
            crate::principal::CallerScope::Run(caller_run) if caller_run == run => {
                if crate::principal::caller_in_control_leaf(common, run) {
                    Ok(false)
                } else {
                    Err((
                        format!(
                            "forbidden_in_leaf: 범위 밖에서 afx run-tasks --run {run}을 부르라(데스크톱이면 진행 루프가 부른다)"
                        ),
                        2,
                    ))
                }
            }
            crate::principal::CallerScope::Run(caller_run) => Err((
                format!(
                    "forbidden_in_leaf: cross-run scope reuse denied for caller run {caller_run} and target run {run}"
                ),
                2,
            )),
            _ => Err((
                format!("forbidden_in_leaf: caller scope cannot prove ownership of run {run}"),
                2,
            )),
        },
        crate::principal::ScopeClass::RoleScope => Err((
            "forbidden_role: run-tasks is not allowed inside a role scope".to_owned(),
            2,
        )),
        crate::principal::ScopeClass::WorkerLeaf | crate::principal::ScopeClass::StartScope => {
            Err((
                format!(
                    "forbidden_in_leaf: 범위 밖에서 afx run-tasks --run {run}을 부르라(데스크톱이면 진행 루프가 부른다)"
                ),
                2,
            ))
        }
        crate::principal::ScopeClass::Error => Err((
            detail.unwrap_or_else(|| "scope_error: failed to inspect cgroup scope".to_owned()),
            1,
        )),
    }
}

pub fn run(opts: &Options) -> Outcome {
    let run = match opts {
        Options::Launch { run, .. }
        | Options::Collect { run, .. }
        | Options::Cancel { run, .. } => run,
    };
    let cx = match opts {
        Options::Cancel { .. } => Context::open_allow_repo_kit(run)?,
        Options::Launch { .. } | Options::Collect { .. } => Context::open(run)?,
    };
    match opts {
        Options::Cancel { task, .. } => cancel(&cx, task.as_deref()),
        Options::Launch { provider, task, .. } => {
            let enter_control = validate_run_tasks_caller_scope(&cx.w.common, run)?;
            if !enter_control && crate::seams::disabled("runtasks_outside") {
                lifecycle::observe_for_managed(run)?;
                if task.is_none() && parallel(&cx.read()?) {
                    return schedule(&cx, provider, false);
                }
                return launch(&cx, provider, task.as_deref(), None);
            }
            let is_parallel_scheduler = task.is_none() && parallel(&cx.read()?);
            if is_parallel_scheduler && enter_control {
                crate::scope::reexec_for_run(&cx.w.common, run)?;
                lifecycle::observe_for_managed(run)?;
                let lock = crate::scope::lock_run_bounded(&cx.dir, run)?;
                let (scope, lock) = crate::scope::enter_control_scope_locked(
                    &cx.dir,
                    &cx.w.leader,
                    &cx.w.common,
                    run,
                    lock,
                    false,
                    None,
                )?;
                drop(lock);
                let scoped = matches!(&scope, crate::scope::WorkScopeContext::PerInvocation { .. });
                let result = schedule(&cx, provider, scoped);
                drop(scope);
                return result;
            }
            crate::scope::reexec_for_run(&cx.w.common, run)?;
            lifecycle::observe_for_managed(run)?;
            let lock = crate::scope::lock_run_bounded(&cx.dir, run)?;
            let (resolved, lock) = crate::scope::resolve_managed_launch_scope_locked(
                &cx.dir,
                &cx.w.common,
                run,
                lock,
            )?;
            drop(lock);
            if is_parallel_scheduler {
                return schedule(&cx, provider, resolved.is_some());
            }
            launch(&cx, provider, task.as_deref(), resolved.as_ref())
        }
        Options::Collect { task, .. } => {
            let _ = validate_run_tasks_caller_scope(&cx.w.common, run)?;
            lifecycle::observe_for_managed(run)?;
            let records = cx.read()?;
            if parallel(&records) {
                // One contract: `--task` is the single-branch form (a refusal
                // is a stderr error); without it every branch is a report row.
                if let Some(t) = task {
                    return collect_branch(&cx, t);
                }
                let mut tasks = collectible_branches(&records);
                if tasks.is_empty() {
                    // Nothing collectible: every launched branch is either
                    // already resolved (a summary, exit 0) or still unresolved
                    // without a quiescent stop (refused rows, exit 2).
                    let launched = launched_branches(&records);
                    if launched.is_empty() {
                        return Err(unknown());
                    }
                    let (done, open): (Vec<String>, Vec<String>) =
                        launched.into_iter().partition(|t| {
                            latest_attempt(&records, t).is_some_and(|n| resolved(&records, t, n))
                        });
                    if open.is_empty() {
                        return Ok((
                            line(
                                &json!({"run": cx.run, "result": "already_collected", "tasks": done}),
                            ),
                            0,
                        ));
                    }
                    tasks = open;
                }
                // Every branch is collected whatever the others did; each
                // row is one line, a refusal is exit 2 but never hides a close.
                let mut out = String::new();
                let mut code = 0u8;
                for t in &tasks {
                    let outcome = collect_branch(&cx, t);
                    if outcome.is_err() {
                        code = 2;
                    } else if let Ok((_, c)) = &outcome {
                        code = code.max(*c);
                    }
                    out.push_str(&line(&branch_row(&cx.run, &records, t, outcome)));
                }
                return Ok((out, code));
            }
            collect(&cx)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Allocation, Intent, Journal, LaunchClaim, LaunchOwner, Limits, ManagedAllocated, Payload,
        Process, Record, Request, bounded, bounded_as, can_supersede_session_attempt,
        legacy_pause_safe, limit_from, not_publishable, seam_value, snapshot, stop_cause,
        worker_exit_cause,
    };
    use af_core::record::ManagedStopped;

    #[test]
    fn resumed_collection_uses_original_generation_without_admission() {
        use super::{ManagedAction, check_current, interp};
        use serde_json::{Map, Value, json};

        let actor: af_core::record::Actor =
            serde_json::from_value(crate::start::controller_actor()).unwrap();
        let fact = |seq, kind: &str, attempt: Option<u64>, payload| Record {
            seq,
            ts: String::new(),
            kind: kind.into(),
            task: attempt.map(|_| "t1".into()),
            attempt,
            actor: actor.clone(),
            payload,
            hash: String::new(),
        };
        let reservation = |attempt: u64, cause: &str, supersedes_attempt: Option<u64>| {
            Payload::AttemptReserved(
                serde_json::from_value(json!({
                    "task": "t1", "attempt": attempt, "cause": cause,
                    "supersedes_attempt": supersedes_attempt, "nonce": "fixture",
                }))
                .unwrap(),
            )
        };
        let allocation = ManagedAllocated {
            generation: 1,
            invocation: "i1".into(),
            attempt: 1,
            path: "/task".into(),
            base_oid: "a".repeat(40),
            task_ref: "refs/heads/af/r/t1/head".into(),
            expected_integration: "a".repeat(40),
            manifest_digest: "d".repeat(64),
        };
        let candidate = "b".repeat(40);
        let mut records = vec![
            fact(
                1,
                "attempt.reserved",
                Some(1),
                reservation(1, "initial", None),
            ),
            fact(
                2,
                "node.entered",
                None,
                Payload::NodeEntered(
                    serde_json::from_value(json!({
                        "invocation": "i1", "path": "work", "kind": "agent_step",
                        "scope": "task", "cause": "start", "inputs": {},
                    }))
                    .unwrap(),
                ),
            ),
            fact(
                3,
                "managed.allocated",
                Some(1),
                Payload::ManagedAllocated(allocation.clone()),
            ),
            fact(
                4,
                "managed.stopped",
                Some(1),
                Payload::ManagedStopped(stopped(Some(0), None, false)),
            ),
            fact(
                5,
                "attempt.reserved",
                Some(2),
                reservation(2, "resume", Some(1)),
            ),
            fact(
                6,
                "attempt.reserved",
                Some(3),
                reservation(3, "resume", Some(2)),
            ),
            fact(
                7,
                "evidence.tree",
                None,
                Payload::EvidenceTree(
                    serde_json::from_value(json!({
                        "sha": candidate, "clean": true,
                        "diff": {"base_oid": allocation.base_oid, "target_oid": candidate},
                        "changed_paths": [], "changed_paths_digest": "e".repeat(64),
                        "changed_paths_truncated": false,
                    }))
                    .unwrap(),
                ),
            ),
        ];
        assert!(check_current(&records, "t1", &allocation, ManagedAction::Admit).is_err());
        assert!(check_current(&records, "t1", &allocation, ManagedAction::Collect).is_ok());
        let wrong_generation = ManagedAllocated {
            generation: 2,
            ..allocation.clone()
        };
        assert!(check_current(&records, "t1", &wrong_generation, ManagedAction::Collect).is_err());
        for replacement in [
            reservation(3, "retry", Some(2)),
            reservation(3, "resume", Some(1)),
        ] {
            let original = std::mem::replace(&mut records[5].payload, replacement);
            assert!(check_current(&records, "t1", &allocation, ManagedAction::Collect).is_err());
            records[5].payload = original;
        }

        struct HandoffLedger(Vec<Record>, Vec<Map<String, Value>>);
        impl interp::Ledger for HandoffLedger {
            fn records(&self) -> &[Record] {
                &self.0
            }
            fn push(&mut self, record: Map<String, Value>) -> Result<u64, super::Fail> {
                self.1.push(record);
                Ok(8)
            }
            fn write(&self, _: &str, _: &str, _: &[u8]) -> Result<(), super::Fail> {
                Ok(())
            }
        }
        let mut ledger = HandoffLedger(records, Vec::new());
        for attempt in [3, 1] {
            let bytes = serde_json::to_vec(&json!({
                "schema": 1, "objective": "fixture work", "open_decisions": [], "final": true,
                "binding": {"invocation": "i1", "attempt": attempt, "sha": candidate,
                            "spec_rev": null, "plan_rev": null},
            }))
            .unwrap();
            let recorded = interp::collect_handoff_bytes(&mut ledger, bytes, "t1", 1)
                .unwrap()
                .unwrap();
            assert_eq!(recorded["valid"], attempt == 1);
            assert_eq!(ledger.1.last().unwrap()["attempt"], 1);
        }
        assert_eq!(
            af_core::next::session_reserved(&ledger.0).unwrap().attempt,
            3
        );
    }

    fn stopped(exit_code: Option<i32>, signal: Option<i32>, timed_out: bool) -> ManagedStopped {
        ManagedStopped {
            generation: 1,
            invocation: "i1".into(),
            attempt: 1,
            quiescent: true,
            exit_code,
            signal,
            interrupted: false,
            timed_out,
            escaped: false,
            output_truncated: false,
            spawn_errno: None,
        }
    }

    /// A scratch directory under a canonical temp root (no symlink in its own
    /// path, which `bounded` would refuse) that removes itself.
    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            let root = std::fs::canonicalize(std::env::temp_dir()).expect("canonical temp dir");
            let dir = root.join(format!("af-managed-bounded-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("scratch dir");
            Self(dir)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn pause_and_resume_require_the_durable_managed_admission_state() {
        use af_git::task::Identity;
        use std::os::unix::fs::MetadataExt;

        #[derive(serde::Serialize)]
        struct PreparedFixture<'a> {
            schema: u32,
            intent: &'a Intent,
            allocation: &'a Allocation,
        }

        let scratch = Scratch::new("pause-admission");
        let source = scratch.0.join("source.git");
        let parent = scratch.0.join("generation");
        let journal_path = parent.join(super::journal::MANAGED_JOURNAL);
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&journal_path).unwrap();
        let checkout = parent.join("checkout");
        let objects = checkout.join(".git/objects");
        std::fs::create_dir_all(&objects).unwrap();
        let identity = |path: &std::path::Path| {
            let metadata = std::fs::metadata(path).unwrap();
            Identity {
                dev: metadata.dev(),
                ino: metadata.ino(),
            }
        };
        let request = Request {
            common: source.clone(),
            parent: parent.clone(),
            name: "checkout".into(),
            generation: 1,
            base: "a".repeat(40),
            branch: "refs/heads/af/fixture/t1/head".into(),
            limits: Limits {
                bytes: 1024 * 1024,
                files: 1000,
            },
        };
        let allocation = Allocation {
            root_identity: identity(&checkout),
            git_identity: identity(&checkout.join(".git")),
            objects_identity: identity(&objects),
            controller_identity: identity(&source),
            path: checkout,
            base: request.base.clone(),
            branch: request.branch.clone(),
            controller_path: source,
        };
        let journal = Journal::open(&journal_path).unwrap();
        let intent = journal.begin(request).unwrap();
        let prepared = PreparedFixture {
            schema: 1,
            intent: &intent,
            allocation: &allocation,
        };
        std::fs::write(
            journal_path.join("prepared.json"),
            serde_json::to_vec(&prepared).unwrap(),
        )
        .unwrap();
        journal.publish(&intent, &allocation).unwrap();
        let Allocation {
            path, base, branch, ..
        } = &allocation;
        let actor: af_core::record::Actor =
            serde_json::from_value(crate::start::controller_actor()).unwrap();
        let fact = |seq, kind: &str, payload| Record {
            seq,
            ts: String::new(),
            kind: kind.into(),
            task: Some("t1".into()),
            attempt: Some(1),
            actor: actor.clone(),
            payload,
            hash: String::new(),
        };
        let initial = fact(
            0,
            "attempt.reserved",
            serde_json::from_value(serde_json::json!({
                "task": "t1", "attempt": 1, "nonce": "fixture", "cause": "initial"
            }))
            .map(Payload::AttemptReserved)
            .unwrap(),
        );
        let mut records = vec![
            initial,
            fact(
                1,
                "managed.allocated",
                Payload::ManagedAllocated(ManagedAllocated {
                    generation: 1,
                    invocation: "i1".into(),
                    attempt: 1,
                    path: path.display().to_string(),
                    base_oid: base.clone(),
                    task_ref: branch.clone(),
                    expected_integration: base.clone(),
                    manifest_digest: snapshot(&parent).unwrap().2,
                }),
            ),
        ];
        assert!(legacy_pause_safe(&records));
        assert!(can_supersede_session_attempt(&records, "t1", 1));
        assert!(super::serial_resume_safe(&records));

        let owner = LaunchOwner {
            boot_epoch: "linux:11111111222243338444555555555555".into(),
            attempt: 1,
            invocation: "i1".into(),
            supervisor: Process {
                pid: 41,
                start_time: 7,
                pgid: 40,
            },
            child: Process {
                pid: 42,
                start_time: 8,
                pgid: 42,
            },
        };
        assert_eq!(
            journal.claim_launch(&intent, &allocation, owner).unwrap(),
            LaunchClaim::Granted
        );
        assert!(!legacy_pause_safe(&records));
        assert!(!can_supersede_session_attempt(&records, "t1", 1));
        assert!(!super::serial_resume_safe(&records));

        let mut stop = stopped(None, Some(9), false);
        stop.quiescent = false;
        records.push(fact(
            2,
            "managed.stopped",
            Payload::ManagedStopped(stop.clone()),
        ));
        assert!(!legacy_pause_safe(&records));
        stop.quiescent = true;
        stop.invocation = "another-invocation".into();
        records[2].payload = Payload::ManagedStopped(stop.clone());
        assert!(!legacy_pause_safe(&records));
        stop.invocation = "i1".into();
        records[2].payload = Payload::ManagedStopped(stop.clone());
        assert!(legacy_pause_safe(&records));
        assert!(can_supersede_session_attempt(&records, "t1", 1));
        assert!(!super::serial_resume_safe(&records));

        records.pop();
        let mut started = af_core::record::ManagedStarted {
            generation: 1,
            invocation: "i1".into(),
            attempt: 1,
            provider: "codex".into(),
            model_requested: Some("fixture".into()),
            provider_path: "/tool".into(),
            provider_version: "1".into(),
            provider_digest: "d".into(),
            argv_digest: "d".into(),
            boot_epoch: "boot".into(),
            namespace_dev: 1,
            namespace_ino: 2,
            supervisor_pid: 41,
            supervisor_start: 7,
        };
        records.push(fact(
            2,
            "managed.started",
            Payload::ManagedStarted(started.clone()),
        ));
        assert!(!super::serial_resume_safe(&records));
        records.push(fact(
            3,
            "managed.stopped",
            Payload::ManagedStopped(stop.clone()),
        ));
        assert!(!super::serial_resume_safe(&records));
        let mut stopped_record = records.pop().unwrap();
        stopped_record.seq = 4;
        let pause = fact(
            3,
            "run.paused",
            Payload::RunPaused(af_core::record::RunPaused {
                cause: af_core::record::PauseCause::User,
                hold_gen: None,
            }),
        );
        let mut paused = records.clone();
        paused.push(pause);
        paused.push(stopped_record);
        assert!(super::serial_resume_safe(&paused));
        let mut clean = paused.clone();
        let mut entered = fact(
            0,
            "node.entered",
            Payload::NodeEntered(
                serde_json::from_value(serde_json::json!({
                    "invocation": "i1", "path": "work", "kind": "agent_step",
                    "scope": "task", "cause": "start", "inputs": {},
                }))
                .unwrap(),
            ),
        );
        entered.task = None;
        entered.attempt = None;
        clean[4].payload = Payload::ManagedStopped(stopped(Some(0), None, false));
        clean.swap(3, 4);
        clean.insert(0, entered);
        let worker_error = Payload::ProviderError(
            serde_json::from_value(serde_json::json!({
                "call_id": "fixture", "kind": "worker", "category": "overloaded",
                "observed_from": "result", "observed_at": "2026-11-23T00:00:00Z",
            }))
            .unwrap(),
        );
        clean.insert(4, fact(0, "provider.error", worker_error));
        for (index, record) in clean.iter_mut().enumerate() {
            record.seq = index as u64 + 1;
        }
        assert!(!super::serial_resume_safe(&clean));
        assert!(af_core::recovery::managed_unknown_unproven(&clean));
        clean[4].attempt = Some(2);
        assert!(super::serial_resume_safe(&clean));
        assert!(!af_core::recovery::managed_unknown_unproven(&clean));
        clean[4].attempt = Some(1);
        clean[4].task = Some("other".into());
        assert!(super::serial_resume_safe(&clean));
        assert!(!af_core::recovery::managed_unknown_unproven(&clean));
        clean[4].task = Some("t1".into());
        let Payload::ProviderError(error) = &mut clean[4].payload else {
            unreachable!();
        };
        error.kind = af_core::taxonomy::ProviderKind::Reviewer;
        assert!(super::serial_resume_safe(&clean));
        assert!(!af_core::recovery::managed_unknown_unproven(&clean));
        clean[2].task = None;
        assert!(!super::serial_resume_safe(&clean));
        assert!(af_core::recovery::managed_unknown_unproven(&clean));
        stop.timed_out = true;
        paused[4].payload = Payload::ManagedStopped(stop.clone());
        assert!(super::serial_resume_safe(&paused));
        stop.quiescent = false;
        paused[4].payload = Payload::ManagedStopped(stop);
        assert!(!super::serial_resume_safe(&paused));
        paused[4].payload = Payload::ManagedStopped(stopped(None, Some(9), true));
        started.generation = 2;
        paused[2].payload = Payload::ManagedStarted(started);
        assert!(!super::serial_resume_safe(&paused));
        records.truncate(2);

        std::fs::write(journal_path.join("launch.json"), b"broken").unwrap();
        assert!(!legacy_pause_safe(&records));
        assert!(!can_supersede_session_attempt(&records, "t1", 1));
        assert!(!super::serial_resume_safe(&records));
    }

    /// `bounded` is `bounded_as(.., false)`; the `root_tool` mode (a trusted
    /// root-owned tool, `true`) loosens only the owner check, so every other
    /// refusal must hold in BOTH modes and each test below runs them all.
    const MODES: [bool; 2] = [false, true];

    #[test]
    fn bounded_returns_the_exact_bytes_of_a_regular_file_within_the_limit() {
        let dir = Scratch::new("regular");
        let file = dir.0.join("input.txt");
        let bytes: &[u8] = b"exact\nbytes\x00\xff";
        std::fs::write(&file, bytes).expect("write");
        assert_eq!(bounded(&file, 64).expect("a regular file"), bytes);
        // The limit is inclusive: a file of exactly `limit` bytes is read.
        let limit = bytes.len() as u64;
        assert_eq!(bounded(&file, limit).expect("at the limit"), bytes);
        for root_tool in MODES {
            assert_eq!(
                bounded_as(&file, 64, root_tool).expect("a regular file"),
                bytes,
                "root_tool = {root_tool}"
            );
            assert_eq!(
                bounded_as(&file, limit, root_tool).expect("at the limit"),
                bytes,
                "root_tool = {root_tool}"
            );
        }
    }

    #[test]
    fn bounded_refuses_a_file_over_the_limit() {
        let dir = Scratch::new("oversize");
        let file = dir.0.join("input.txt");
        std::fs::write(&file, vec![b'x'; 11]).expect("write");
        assert!(bounded(&file, 10).is_err(), "limit + 1 bytes");
        assert!(bounded(&file, 11).is_ok(), "exactly the limit");
        assert!(
            bounded(&file, 0).is_err(),
            "a zero limit refuses any content"
        );
        for root_tool in MODES {
            assert!(
                bounded_as(&file, 10, root_tool).is_err(),
                "limit + 1 bytes, root_tool = {root_tool}"
            );
            assert!(
                bounded_as(&file, 11, root_tool).is_ok(),
                "exactly the limit, root_tool = {root_tool}"
            );
            assert!(
                bounded_as(&file, 0, root_tool).is_err(),
                "a zero limit refuses any content, root_tool = {root_tool}"
            );
        }
    }

    #[test]
    fn bounded_refuses_a_symlink_as_the_last_component() {
        let dir = Scratch::new("last-link");
        let target = dir.0.join("target.txt");
        std::fs::write(&target, b"secret").expect("write");
        let link = dir.0.join("link.txt");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        for root_tool in MODES {
            assert!(
                bounded_as(&link, 64, root_tool).is_err(),
                "a final symlink is not followed, root_tool = {root_tool}"
            );
            assert!(
                bounded_as(&target, 64, root_tool).is_ok(),
                "the target itself is readable, root_tool = {root_tool}"
            );
        }
    }

    #[test]
    fn bounded_refuses_a_symlink_in_a_middle_component() {
        let dir = Scratch::new("middle-link");
        let real = dir.0.join("real");
        std::fs::create_dir_all(&real).expect("dir");
        std::fs::write(real.join("input.txt"), b"secret").expect("write");
        let link = dir.0.join("linked");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        for root_tool in MODES {
            assert!(
                bounded_as(&link.join("input.txt"), 64, root_tool).is_err(),
                "a symlinked directory is not followed, root_tool = {root_tool}"
            );
            assert!(
                bounded_as(&real.join("input.txt"), 64, root_tool).is_ok(),
                "the same file by its real path is readable, root_tool = {root_tool}"
            );
        }
    }

    #[test]
    fn bounded_refuses_a_file_with_a_second_hard_link() {
        let dir = Scratch::new("hard-link");
        let file = dir.0.join("input.txt");
        std::fs::write(&file, b"data").expect("write");
        for root_tool in MODES {
            assert!(
                bounded_as(&file, 64, root_tool).is_ok(),
                "one link, root_tool = {root_tool}"
            );
        }
        let second = dir.0.join("alias.txt");
        std::fs::hard_link(&file, &second).expect("hard link");
        assert!(bounded(&file, 64).is_err(), "nlink = 2 by the first name");
        for root_tool in MODES {
            assert!(
                bounded_as(&file, 64, root_tool).is_err(),
                "nlink = 2 by the first name, root_tool = {root_tool}"
            );
            assert!(
                bounded_as(&second, 64, root_tool).is_err(),
                "nlink = 2 by the second name, root_tool = {root_tool}"
            );
        }
    }

    // The owner rule: a file owned by the caller is read in both modes; a file
    // owned by uid 0 is read only when `root_tool` is set; a file owned by any
    // other uid is refused in both modes. Which cases can be built depends on
    // who runs the tests, so the rule is split by what is always possible, and
    // no part can pass without having run: a missing precondition is a failure
    // (or an `#[ignore]` that the test summary counts as ignored), never an
    // early `return` that libtest reports as ok.

    /// A plain file owned by uid 0 that this process neither created nor can
    /// link: a canonical path (no symlink on the way), nlink 1, readable.
    fn uid_zero_system_file() -> Option<std::path::PathBuf> {
        use std::os::unix::fs::MetadataExt;
        // macOS: /etc is a symlink to /private/etc, so only the latter is canonical.
        [
            "/etc/passwd",
            "/etc/hostname",
            "/etc/group",
            "/etc/shells",
            "/private/etc/passwd",
            "/private/etc/group",
            "/private/etc/shells",
        ]
        .into_iter()
        .map(std::path::PathBuf::from)
        .find(|path| {
            std::fs::canonicalize(path).is_ok_and(|real| &real == path)
                && std::fs::metadata(path)
                    .is_ok_and(|m| m.is_file() && m.uid() == 0 && m.nlink() == 1)
                && std::fs::File::open(path).is_ok()
        })
    }

    #[test]
    fn a_uid_zero_system_file_for_the_owner_tests_exists_on_this_machine() {
        // The non-root owner cases need such a file; if a machine has none this
        // fails (with the reason) instead of letting those cases drop out.
        assert!(
            uid_zero_system_file().is_some(),
            "none of the /etc or /private/etc candidates (passwd, hostname, group, shells) is a canonical plain \
             file owned by uid 0 with nlink 1: the owner tests cannot build their uid-0 file"
        );
    }

    #[test]
    fn a_file_owned_by_the_caller_is_read_in_both_modes() {
        let dir = Scratch::new("owner-own");
        let own = dir.0.join("own.txt");
        std::fs::write(&own, b"mine").expect("write");
        let mut executed = 0;
        for root_tool in MODES {
            assert!(
                bounded_as(&own, 64, root_tool).is_ok(),
                "the caller's own file, root_tool = {root_tool}"
            );
            executed += 1;
        }
        assert_eq!(executed, MODES.len(), "both modes ran");
    }

    #[test]
    fn a_file_of_another_owner_is_refused_without_root_tool_and_for_a_root_caller_in_both_modes() {
        use std::os::unix::fs::MetadataExt;
        let caller = rustix::process::getuid().as_raw();
        let dir = Scratch::new("owner-other");
        let mut refused = 0;
        if caller == 0 {
            // uid 0 IS the caller here, so the uid-0 acceptance cannot be told
            // apart from the caller-owned one (see the ignored test below);
            // the other-uid case is built with `chown`, and `root_tool` does
            // not accept it.
            let other = dir.0.join("other.txt");
            std::fs::write(&other, b"theirs").expect("write");
            std::os::unix::fs::chown(&other, Some(65534), Some(65534)).expect("chown to nobody");
            assert_eq!(std::fs::metadata(&other).expect("stat").uid(), 65534);
            for root_tool in MODES {
                assert!(
                    bounded_as(&other, 64, root_tool).is_err(),
                    "a file of another uid is refused, root_tool = {root_tool}"
                );
                refused += 1;
            }
            assert_eq!(refused, MODES.len(), "the root branch ran in both modes");
        } else {
            // As a non-root user no file can be chowned: the uid-0 file is an
            // existing system file. Without `root_tool` it is another owner's.
            let file =
                uid_zero_system_file().expect("a uid-0 system file (see the precondition test)");
            assert!(
                bounded_as(&file, 16 * 1024 * 1024, false).is_err(),
                "a uid-0 file is refused for a non-root caller without root_tool"
            );
            refused += 1;
            assert_eq!(refused, 1, "the non-root branch ran");
        }
        assert!(refused >= 1, "no refusal case was executed");
    }

    #[test]
    #[ignore = "needs a NON-ROOT runner and a plain uid-0 file under /etc (as root, uid 0 is the caller and acceptance cannot be told apart from ownership); run with --ignored"]
    fn root_tool_accepts_a_uid_zero_file_for_a_non_root_caller_and_still_applies_the_limit() {
        let caller = rustix::process::getuid().as_raw();
        assert_ne!(
            caller, 0,
            "this test only means something as a non-root caller; run it with --ignored as a non-root user"
        );
        let file = uid_zero_system_file().expect("a uid-0 system file (see the precondition test)");
        let limit = 16 * 1024 * 1024;
        assert!(
            bounded_as(&file, limit, false).is_err(),
            "a uid-0 file is refused for a non-root caller without root_tool"
        );
        assert!(
            bounded_as(&file, limit, true).is_ok(),
            "a uid-0 file is accepted with root_tool"
        );
        assert!(
            bounded_as(&file, 0, true).is_err(),
            "root_tool does not lift the size limit"
        );
    }

    #[test]
    fn a_timed_out_worker_is_a_timeout_even_though_the_supervisor_ended_it_with_a_signal() {
        // The supervisor sets `timed_out` and sends SIGTERM (then SIGKILL after
        // the grace), so a timed-out worker usually carries a signal too: the
        // limit is the cause, the signal is how it ended.
        assert_eq!(stop_cause(&stopped(None, Some(15), true)), "timeout");
        assert_eq!(stop_cause(&stopped(None, Some(9), true)), "timeout");
        // A worker that handled SIGTERM and exited on its own after the limit.
        assert_eq!(stop_cause(&stopped(Some(0), None, true)), "timeout");
        assert_eq!(stop_cause(&stopped(Some(3), None, true)), "timeout");
    }

    #[test]
    fn worker_exit_cause_is_not_completed_when_the_time_limit_stopped_the_worker() {
        // (interrupted, timed_out, exit_code)
        assert_eq!(worker_exit_cause(false, false, Some(0)), "completed");
        assert_eq!(worker_exit_cause(false, false, Some(1)), "unknown");
        assert_eq!(worker_exit_cause(false, false, None), "unknown");
        // A worker the time limit stopped that then exited 0 (it handled
        // SIGTERM) is not a completion.
        assert_eq!(worker_exit_cause(false, true, Some(0)), "unknown");
        assert_eq!(worker_exit_cause(false, true, Some(1)), "unknown");
        assert_eq!(worker_exit_cause(false, true, None), "unknown");
        assert_eq!(worker_exit_cause(true, false, Some(0)), "cancelled");
        assert_eq!(worker_exit_cause(true, false, None), "cancelled");
        // The two never hold together (supervise.rs); the order is fixed.
        assert_eq!(worker_exit_cause(true, true, Some(0)), "cancelled");
    }

    #[test]
    fn limit_from_is_3600_unless_a_seam_value_shortens_it() {
        assert_eq!(limit_from(None), 3600);
        assert_eq!(limit_from(Some("0")), 3600);
        assert_eq!(limit_from(Some("x")), 3600);
        assert_eq!(limit_from(Some("-1")), 3600);
        assert_eq!(limit_from(Some("3601")), 3600);
        assert_eq!(limit_from(Some("999999999999")), 3600);
        assert_eq!(limit_from(Some("2")), 2);
        assert_eq!(limit_from(Some("3600")), 3600);
    }

    #[cfg(not(feature = "test-seams"))]
    #[test]
    fn the_default_build_ignores_the_time_limit_seam() {
        // Whatever the environment says, a build without `test-seams` has no
        // reader: the lookup is never even consulted.
        assert_eq!(seam_value(|_| Some("2".into())), None);
        assert_eq!(
            limit_from(seam_value(|_| Some("2".into())).as_deref()),
            3600
        );
    }

    #[cfg(feature = "test-seams")]
    #[test]
    fn the_test_seams_build_reads_only_the_time_limit_seam() {
        assert_eq!(seam_value(|_| Some("2".into())), Some("2".into()));
        assert_eq!(
            seam_value(|key| (key == "AF_TEST_MANAGED_TIMEOUT_S").then(|| "2".into())),
            Some("2".into())
        );
        assert_eq!(seam_value(|_| None), None);
        assert_eq!(limit_from(seam_value(|_| Some("2".into())).as_deref()), 2);
    }

    #[test]
    fn a_signal_without_the_time_limit_is_a_signal_and_a_plain_failure_is_a_crash() {
        assert_eq!(stop_cause(&stopped(None, Some(9), false)), "signal");
        assert_eq!(stop_cause(&stopped(Some(1), None, false)), "crash");
    }

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_frozen_path_is_never_published_even_inside_the_write_scope() {
        // Proposal orchestrate-mode §0 rule S (§7 O4): the plan validator refuses
        // every scope that overlaps `frozen`; collection holds the line again.
        let paths = list(&["src/layout/Sidebar.tsx", "src/screens/a/x.tsx"]);
        assert!(not_publishable(&paths, &list(&["src/**"]), &[], &[]).is_empty());
        assert_eq!(
            not_publishable(
                &paths,
                &list(&["src/**"]),
                &list(&["src/layout/Sidebar.tsx"]),
                &[]
            ),
            vec![&paths[0]]
        );
        assert_eq!(
            not_publishable(&paths, &list(&["src/**"]), &list(&["src/layout/"]), &[]),
            vec![&paths[0]]
        );
        // Outside the scope, and a gitlink, as before (proposal parallel-fanout §3.2).
        assert_eq!(
            not_publishable(&paths, &list(&["src/screens/**"]), &[], &[]),
            vec![&paths[0]]
        );
        assert_eq!(
            not_publishable(
                &paths,
                &list(&["src/**"]),
                &[],
                &list(&["src/screens/a/x.tsx"])
            ),
            vec![&paths[1]]
        );
    }

    #[test]
    fn managed_mcp_capable_requires_attachment_and_respects_b_off() {
        use super::{managed_mcp_capable, managed_mcp_capable_values};

        assert!(!managed_mcp_capable(false));
        assert!(!managed_mcp_capable_values(false, None, None));
        assert!(managed_mcp_capable_values(true, None, None));
        assert!(!managed_mcp_capable_values(true, Some("1"), None));
        assert!(!managed_mcp_capable_values(true, Some(" 1 "), None));
        assert!(!managed_mcp_capable_values(true, None, Some("1")));
        assert!(!managed_mcp_capable_values(true, Some("0"), Some(" 1 ")));
        assert!(managed_mcp_capable_values(true, Some("0"), Some("0")));
        assert!(managed_mcp_capable_values(
            true,
            Some("true"),
            Some("false")
        ));
    }

    #[test]
    fn a_launch_uses_the_recorded_worker_and_never_another_provider() {
        use af_host::launcher::WORKERS;
        use serde_json::{Value, json};
        let created = |extra: Value| {
            let mut payload = json!({
                "kit_version": "x", "render_format": "r", "pricing_digest": "d",
                "prompt_protocol_digest": "d", "providers": [],
                "host_compat": {"host": "generic", "registered": true, "roles": []},
                "enforcement": "none", "integration_base_oid": "a",
                "cost": {"coverage": "c"}, "managed_worker": true,
            });
            for (key, value) in extra.as_object().unwrap() {
                payload[key] = value.clone();
            }
            vec![Record {
                seq: 1,
                ts: String::new(),
                kind: "run.created".into(),
                task: None,
                attempt: None,
                actor: serde_json::from_value(crate::start::controller_actor()).unwrap(),
                payload: Payload::RunCreated(serde_json::from_value(payload).unwrap()),
                hash: String::new(),
            }]
        };
        let launch = |records: &[Record], provider: &str| {
            super::launch_model(&WORKERS, records, provider).map_err(|e| e.0)
        };
        let worker = |model: Value, origin: &str| json!({"provider": "codex", "path": "managed", "model": model, "model_origin": origin});

        let default = created(json!({"worker": worker(Value::Null, "provider_default")}));
        assert_eq!(launch(&default, "codex"), Ok((None, None)));
        assert!(
            launch(&default, "claude")
                .unwrap_err()
                .contains("does not match the worker recorded at start")
        );

        let session_only = created(json!({"worker": worker(json!("gpt-6.1-sol"), "requested")}));
        assert!(
            launch(&session_only, "codex")
                .unwrap_err()
                .contains("requires start --model")
        );

        let pin = json!([{"role": "worker", "model": "codex:gpt-6.1-sol", "effort": "high"}]);
        let expected = Ok((Some("gpt-6.1-sol".to_owned()), Some("high".to_owned())));
        let requested = created(json!({
            "worker": worker(json!("gpt-6.1-sol"), "requested"), "providers": pin,
        }));
        assert_eq!(launch(&requested, "codex"), expected);

        let earlier = created(json!({"providers": pin}));
        assert_eq!(launch(&earlier, "codex"), expected);
        assert!(launch(&earlier, "claude").is_err());
        let bare = created(json!({"providers": [{"role": "worker", "model": "claude-opus-5-5"}]}));
        assert_eq!(
            launch(&bare, "claude"),
            Ok((Some("claude-opus-5-5".to_owned()), None))
        );
        assert!(launch(&bare, "codex").is_err());
        assert!(launch(&created(json!({})), "claude").is_err());
    }
}
